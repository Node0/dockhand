//! catalog-check keeps the closed world honest.
use crate::{Report, root};
use dockhand_core::catalog::{Catalog, Hazard, Status};
use std::collections::{BTreeMap, BTreeSet};

/// The operation rows of appendices A, B, E, and F: name to hazard.
pub fn appendix_rows(spec: &str) -> Result<BTreeMap<String, String>, String> {
    let start = spec.find("## Appendix A. MD catalog").ok_or("appendix A not found in the spec")?;
    let mut rows = BTreeMap::new();
    for line in spec[start..].lines() {
        let cells: Vec<&str> = line.split('|').map(str::trim).collect();
        // | names | hazard | notes |
        if cells.len() < 4 || !cells[1].contains('.') || cells[1].contains(' ') && !cells[1].contains(',') {
            continue;
        }
        let names: Vec<&str> = cells[1].split(',').map(str::trim).collect();
        if !names.iter().all(|n| {
            n.split_once('.').is_some_and(|(family, op)| {
                matches!(family, "md" | "zpool" | "zfs" | "gpt" | "fs" | "pve") && !op.is_empty()
            })
        }) {
            continue;
        }
        let hazards: Vec<&str> = cells[2].split(',').map(str::trim).collect();
        for (index, name) in names.iter().enumerate() {
            // "reversible, one_way" gives one hazard per name; otherwise one for all.
            let hazard = if hazards.len() == names.len() { hazards[index] } else { hazards[0] };
            rows.insert((*name).to_owned(), hazard.to_owned());
        }
    }
    if rows.len() < 100 {
        return Err(format!("only {} appendix rows were parsed; the table format changed", rows.len()));
    }
    Ok(rows)
}

/// The verbs in captured help output: `zpool scrub`, `zfs send`, `mdadm --grow`.
fn help_verbs(dir: &std::path::Path) -> Result<BTreeSet<String>, String> {
    let mut verbs = BTreeSet::new();
    let mut files = 0;
    for entry in std::fs::read_dir(dir).map_err(|e| format!("{}: {e}", dir.display()))? {
        let path = entry.map_err(|e| e.to_string())?.path();
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let Some(tool) = ["zpool", "zfs", "mdadm"].into_iter().find(|t| name.starts_with(&format!("{t}-"))) else {
            continue;
        };
        files += 1;
        let text = std::fs::read_to_string(&path).map_err(|e| e.to_string())?;
        for line in text.lines() {
            if tool == "mdadm" {
                // Options at the start of a help line, and the major modes in the usage lines.
                let trimmed = line.trim_start();
                let option = trimmed.strip_prefix("mdadm ").unwrap_or(trimmed);
                if let Some(rest) = option.strip_prefix("--") {
                    let word: String = rest.chars().take_while(|c| c.is_ascii_lowercase() || *c == '-').collect();
                    if !word.is_empty() && line.starts_with(' ') {
                        verbs.insert(format!("mdadm --{word}"));
                    }
                }
            } else if let Some(rest) = line.strip_prefix('\t') {
                // One tab, then the verb. Continuation lines are indented further.
                let word: String = rest.chars().take_while(|c| c.is_ascii_lowercase() || *c == '-').collect();
                if !word.is_empty() && !rest.starts_with(' ') && !rest.starts_with('\t') {
                    verbs.insert(format!("{tool} {word}"));
                }
            }
        }
    }
    if files < 9 {
        return Err(format!("expected nine help captures in {}, found {files}", dir.display()));
    }
    Ok(verbs)
}

pub fn run() -> Result<Report, String> {
    let mut report = Report::new();
    let root = root();
    let all = Catalog::all();
    let goldens_dir = root.join("crates/providers/tests/golden");
    let mut goldens = String::new();
    for entry in std::fs::read_dir(&goldens_dir).map_err(|e| format!("{}: {e}", goldens_dir.display()))? {
        goldens
            .push_str(&std::fs::read_to_string(entry.map_err(|e| e.to_string())?.path()).map_err(|e| e.to_string())?);
    }
    for op in &all {
        if op.does.is_empty() {
            report.problems.push(format!("{} has no description", op.name));
        }
        if op.hazard != Hazard::Observe && op.verify.is_empty() {
            report.problems.push(format!("{} changes something but has no verify predicate", op.name));
        }
        if matches!(op.status, Status::LabVerified(platforms) if platforms.is_empty()) {
            report.problems.push(format!("{} is lab_verified for no platform", op.name));
        }
        // An entry at simulated or above has a rendered-plan golden file. A
        // nested create renders as md.create steps with pending legs.
        if op.status != Status::Planned && op.hazard != Hazard::Observe {
            let marker =
                if op.name == "md.create_nested" { "@fifty-l0".to_owned() } else { format!("  {}  ", op.name) };
            if !goldens.contains(&marker) {
                report.problems.push(format!("{} is {} but no golden plan exercises it", op.name, op.status.name()));
            }
        }
    }
    // Every appendix entry exists in the code, and the reverse, with the same hazard.
    let spec = std::fs::read_to_string(root.join("design_docs/Dockhand-spec.md")).map_err(|e| e.to_string())?;
    let rows = appendix_rows(&spec)?;
    for op in &all {
        match rows.get(op.name) {
            None => report.problems.push(format!("{} is in the code but not in the appendices", op.name)),
            Some(hazard) if hazard != op.hazard.name() => {
                report.problems.push(format!(
                    "{} is {} in the code and {hazard} in the spec",
                    op.name,
                    op.hazard.name()
                ));
            }
            Some(_) => {}
        }
    }
    for name in rows.keys().filter(|name| !all.iter().any(|op| op.name == name.as_str())) {
        report.problems.push(format!("{name} is in the appendices but not in the code"));
    }
    // Every verb in the captured help maps to an entry or a recorded exclusion.
    let covered: BTreeSet<&str> = all
        .iter()
        .flat_map(|op| op.verbs.iter().copied())
        .chain(Catalog::EXCLUDED_VERBS.iter().map(|(verb, _)| *verb))
        .collect();
    let verbs = help_verbs(&root.join("fixtures/help"))?;
    for verb in &verbs {
        if !covered.contains(verb.as_str()) {
            report
                .problems
                .push(format!("`{verb}` appears in captured help but maps to no catalog entry or exclusion"));
        }
    }
    report.notes.push(format!(
        "{} operations, {} appendix rows, {} help verbs, {} recorded exclusions",
        all.len(),
        rows.len(),
        verbs.len(),
        Catalog::EXCLUDED_VERBS.len()
    ));
    report.notes.push(
        "observe entries at `simulated` are checked for a description only: an observation has no plan to render"
            .to_owned(),
    );
    Ok(report)
}
