//! The single dockhand executable: every mode is this one file (DH-23).
mod catalog;
mod frontends;

use dockhand_core::pve::{PveUnreadable, PveView};
use dockhand_core::rootreq::{RootAnswer, RootRequest};
use dockhand_executor::{PrivilegeSplit, ReaderClient, RootSystem, Split};
use dockhand_providers::sim::{Driver, Stage};
use dockhand_provision::{Diagnosis, LiveHost};
use dockhand_tui::{ColorMode, Shared};
use std::cell::RefCell;
use std::process::ExitCode;
use std::rc::Rc;

const USAGE: &str = "\
dockhand            live inspection, read-only
dockhand demo       the same interface over synthetic disks; changes nothing
                    --stage <name>   start from a fixture stage (see --stages)
                    --stages         list the fixture stages
dockhand doctor     provider diagnosis as plain text
                    --stage <name>   the same for a fixture stage
dockhand catalog    every operation and its status
dockhand inventory  the live inventory as plain text
dockhand mcp        MCP over stdio: inspect and propose only, live and read-only
dockhand mcp --demo [--stage <name>]   the same over synthetic disks
dockhand tui --write   live writes: disabled until operations are lab-verified
";

fn demo(args: &[String]) -> anyhow::Result<ExitCode> {
    if args.iter().any(|a| a == "--stages") {
        for stage in Stage::ALL {
            println!("{}", stage.name());
        }
        return Ok(ExitCode::SUCCESS);
    }
    let stage = match args.iter().position(|a| a == "--stage").map(|at| args.get(at + 1)) {
        None => Stage::Blank,
        Some(name) => match name.and_then(|n| Stage::from_name(n)) {
            Some(stage) => stage,
            None => {
                eprintln!("Unknown stage. Run `dockhand demo --stages` for the list.");
                return Ok(ExitCode::from(2));
            }
        },
    };
    let frontend: Shared = Rc::new(RefCell::new(Driver::new(stage)));
    dockhand_tui::run(frontend, ColorMode::detect())?;
    Ok(ExitCode::SUCCESS)
}

/// MCP over stdio. Stdout carries only protocol messages.
fn mcp(args: &[String], reader: Option<ReaderClient>) -> anyhow::Result<ExitCode> {
    let source: dockhand_mcp::InventorySource = if args.iter().any(|a| a == "--demo") {
        // The prepared fixture, generation 42, unless another stage is named.
        let stage = match args.iter().position(|a| a == "--stage").and_then(|at| args.get(at + 1)) {
            None => Stage::Prepared,
            Some(name) => match Stage::from_name(name) {
                Some(stage) => stage,
                None => {
                    eprintln!("Unknown stage. Run `dockhand demo --stages` for the list.");
                    return Ok(ExitCode::from(2));
                }
            },
        };
        let inventory = stage.inventory();
        std::sync::Arc::new(move || Ok(inventory.clone()))
    } else {
        // A fresh read-only scan per call, with a generation that moves forward.
        let generation = std::sync::atomic::AtomicU64::new(0);
        let reader = std::sync::Mutex::new(reader);
        std::sync::Arc::new(move || {
            let pve = reader.lock().ok().and_then(|mut guard| guard.as_mut().map(pve_view));
            let next = generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            dockhand_runtime::LiveScan::inventory_with(next, pve)
        })
    };
    dockhand_mcp::serve(source)?;
    Ok(ExitCode::SUCCESS)
}

/// The Proxmox view, as the root reader reads it. The root half reads the
/// files itself and never asks Proxmox's own tools (DH-17).
fn pve_view(reader: &mut ReaderClient) -> PveView {
    match reader.ask(&RootRequest::PveStorage) {
        RootAnswer::Pve(config) => PveView::Read(config),
        RootAnswer::PveUnreadable(why) => PveView::Unreadable(why),
        _ => PveView::Unreadable(PveUnreadable::NeedsRoot),
    }
}

fn live(reader: Option<ReaderClient>) -> anyhow::Result<ExitCode> {
    let pve: Option<dockhand_runtime::PveSource> =
        reader.map(|mut reader| Box::new(move || pve_view(&mut reader)) as _);
    let session = dockhand_runtime::LiveSession::start(pve).map_err(anyhow::Error::msg)?;
    let frontend: Shared = Rc::new(RefCell::new(frontends::Live(session)));
    dockhand_tui::run(frontend, ColorMode::detect())?;
    Ok(ExitCode::SUCCESS)
}

fn run() -> anyhow::Result<ExitCode> {
    // Started as root, Dockhand splits before it parses input, draws a
    // screen, or speaks MCP. The interface gives up root permanently and a
    // separate root half keeps it. If any step fails, exit: DH-16.
    let reader = match PrivilegeSplit::enter(|| Box::new(RootSystem::scan(1))) {
        Ok(Split::Unprivileged) => None,
        Ok(Split::Front(reader)) => Some(reader),
        Err(error) => {
            eprintln!("dockhand: {error}");
            return Ok(ExitCode::from(4));
        }
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => live(reader),
        Some("demo") => demo(&args[1..]),
        Some("doctor") if args.iter().any(|a| a == "--stage") => {
            let name = args.iter().position(|a| a == "--stage").and_then(|at| args.get(at + 1));
            match name.and_then(|n| Stage::from_name(n)) {
                Some(stage) => {
                    print!("{}", frontends::providers_text(&stage.inventory()));
                    Ok(ExitCode::SUCCESS)
                }
                None => {
                    eprintln!("Unknown stage. Run `dockhand demo --stages` for the list.");
                    Ok(ExitCode::from(2))
                }
            }
        }
        Some("doctor") => {
            print!("{}", Diagnosis::probe(&LiveHost::new()).doctor_text());
            Ok(ExitCode::SUCCESS)
        }
        Some("catalog") => {
            print!("{}", catalog::table());
            Ok(ExitCode::SUCCESS)
        }
        Some("inventory") => {
            let inventory = dockhand_runtime::LiveScan::inventory(1).map_err(anyhow::Error::msg)?;
            print!("{}", frontends::inventory_text(&inventory));
            Ok(ExitCode::SUCCESS)
        }
        Some("mcp") => mcp(&args[1..], reader),
        Some("tui") if args.iter().any(|a| a == "--write") => {
            // No operation is lab_verified on any platform yet, and the
            // privilege split has not been proven as root. Fail closed.
            eprintln!("Live writes are disabled: no operation has been verified in the lab on this platform.");
            eprintln!("Use `dockhand` for read-only inspection or `dockhand demo` to try the interface.");
            Ok(ExitCode::from(3))
        }
        Some("tui") => live(reader),
        Some("--help" | "-h" | "help") => {
            print!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        Some(other) => {
            eprintln!("Unknown mode: {other}\n\n{USAGE}");
            Ok(ExitCode::from(2))
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("dockhand: {error}");
            ExitCode::FAILURE
        }
    }
}
