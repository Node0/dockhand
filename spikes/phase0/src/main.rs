//! Phase 0 spike binary: `tui`, `mcp`, `udev`, `gpt`, `split`.
mod split;
use rmcp::{ServiceExt, handler::server::wrapper::Parameters, schemars, tool, tool_router, transport::stdio};

#[derive(Clone)]
struct Probe;

#[derive(serde::Deserialize, schemars::JsonSchema)]
struct EchoArgs { text: String }

#[tool_router(server_handler)]
impl Probe {
    #[tool(description = "Echo text back")]
    async fn echo(&self, Parameters(EchoArgs { text }): Parameters<EchoArgs>) -> String { text }
}

/// Parse one /run/udev/data record into sorted KEY=VALUE lines (E: only).
fn udev_data(devnum: &str) -> Option<Vec<String>> {
    let raw = std::fs::read_to_string(format!("/run/udev/data/b{devnum}")).ok()?;
    let mut out: Vec<String> = raw.lines().filter_map(|l| l.strip_prefix("E:")).map(str::to_owned).collect();
    out.sort();
    Some(out)
}

fn udev_compare() -> anyhow::Result<()> {
    let (mut same, mut differ, mut absent) = (0, 0, 0);
    for entry in std::fs::read_dir("/sys/class/block")? {
        let name = entry?.file_name().into_string().unwrap_or_default();
        let devnum = std::fs::read_to_string(format!("/sys/class/block/{name}/dev"))?.trim().to_owned();
        let Some(mine) = udev_data(&devnum) else { absent += 1; println!("{name}: no udev data file"); continue };
        let out = std::process::Command::new("udevadm").args(["info", "--query=property", "--name", &name]).output()?;
        // udevadm adds properties that come from the kernel uevent, not the database.
        let kernel = ["DEVPATH=", "DEVNAME=", "DEVTYPE=", "MAJOR=", "MINOR=", "SUBSYSTEM=", "DEVLINKS=", "TAGS=",
            "CURRENT_TAGS=", "USEC_INITIALIZED=", "DISKSEQ=", "PARTN=", "PARTNAME=", "PARTUUID=", "DM_", "MD_"];
        let db: std::collections::BTreeSet<&str> = mine.iter().map(String::as_str).collect();
        let theirs: Vec<&str> = std::str::from_utf8(&out.stdout)?.lines().collect();
        let missing: Vec<&&str> = theirs.iter().filter(|l| !db.contains(**l) && !kernel.iter().any(|k| l.starts_with(k))).collect();
        let extra: Vec<&&str> = db.iter().filter(|l| !theirs.contains(l)).collect();
        if missing.is_empty() && extra.is_empty() { same += 1 } else { differ += 1; println!("{name}: missing {missing:?} extra {extra:?}") }
    }
    println!("udev compare: same={same} differ={differ} absent={absent}");
    Ok(())
}

fn gpt_roundtrip() -> anyhow::Result<()> {
    let mut cur = std::io::Cursor::new(vec![0u8; 64 << 20]);
    let mut gpt = gptman::GPT::new_from(&mut cur, 512, [0xD0; 16])?;
    gpt[1] = gptman::GPTPartitionEntry {
        partition_type_guid: [0xA1; 16], unique_partition_guid: [0x11; 16],
        starting_lba: 2048, ending_lba: gpt.header.last_usable_lba, attribute_bits: 0,
        partition_name: "cache".into(),
    };
    gpt.write_into(&mut cur)?;
    let back = gptman::GPT::read_from(&mut cur, 512)?;
    println!("gpt ok: first={} last={}", back[1].starting_lba, back[1].ending_lba);
    Ok(())
}

fn main() -> anyhow::Result<()> {
    match std::env::args().nth(1).as_deref() {
        Some("tui") => textual_rs::App::new(|| Box::new(phase0_spike::SpikeScreen)).with_css(phase0_spike::CSS).run(),
        Some("mcp") => tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(async {
            let service = Probe.serve(stdio()).await?;
            service.waiting().await?;
            Ok(())
        }),
        Some("split") => {
            let report = split::front_half()?;
            eprintln!("split: {report}");
            if std::env::args().nth(2).as_deref() == Some("--check") { return Ok(()); }
            textual_rs::App::new(|| Box::new(phase0_spike::SpikeScreen)).with_css(phase0_spike::CSS).run()
        }
        Some("udev") => udev_compare(),
        Some("gpt") => gpt_roundtrip(),
        _ => anyhow::bail!("usage: phase0-spike tui|mcp|udev|gpt"),
    }
}
