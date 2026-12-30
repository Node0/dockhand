//! doc-check: the specification and the program agree. This gate checks what
//! it can measure and stays red while part of the document is unchecked,
//! because a gate that cannot measure is red.
use crate::catalog_check::appendix_rows;
use crate::{Report, production_sources, root};
use dockhand_core::catalog::Catalog;
use dockhand_core::diagnostic::DiagCode;
use dockhand_providers::sim::Stage;

pub fn run() -> Result<Report, String> {
    let mut report = Report::new();
    let spec = std::fs::read_to_string(root().join("design_docs/Dockhand-spec.md")).map_err(|e| e.to_string())?;

    // Appendix rows: the same comparison catalog-check makes.
    let rows = appendix_rows(&spec)?;
    for op in Catalog::all() {
        if rows.get(op.name).map(String::as_str) != Some(op.hazard.name()) {
            report.problems.push(format!("appendix row for {} does not match the program", op.name));
        }
    }

    // Every diagnostic code the spec names exists, and the reverse.
    let codes: Vec<&str> = DiagCode::ALL.iter().map(|c| c.code()).collect();
    let section = spec
        .split("### Diagnostics")
        .nth(1)
        .and_then(|s| s.split("### MCP surface").next())
        .ok_or("the Diagnostics section was not found")?;
    let named: Vec<String> = section
        .split(|c: char| !(c.is_ascii_uppercase() || c == '_'))
        .filter(|w| w.len() > 4 && w.contains('_') || ["PROTECTED", "PARTIAL", "UNCERTAIN"].contains(w))
        .map(str::to_owned)
        .collect();
    for code in &named {
        if !codes.contains(&code.as_str()) {
            report.problems.push(format!("the spec names diagnostic {code}, which the program does not have"));
        }
    }
    for code in &codes {
        if !named.iter().any(|n| n == code) {
            report.problems.push(format!("the program has diagnostic {code}, which spec section 10 does not list"));
        }
    }

    // Every fixture stage the spec lists exists.
    let stages = spec
        .split("Fixtures are deterministic stages:")
        .nth(1)
        .and_then(|s| s.split("Model 3").next())
        .ok_or("the fixture stage list was not found")?;
    for name in stages
        .split(|c: char| !(c.is_ascii_lowercase() || c == '_' || c.is_ascii_digit()))
        .filter(|w| w.contains('_') || *w == "blank" || *w == "prepared" || *w == "formatted" || *w == "mounted")
    {
        if Stage::from_name(name).is_none() {
            report.problems.push(format!("the spec lists fixture stage {name}, which does not exist"));
        }
    }

    // The enum variants in the spec's code blocks exist in the source.
    let sources: String = production_sources()?.into_iter().map(|(_, text)| text).collect();
    for variant in [
        "ToolMissing",
        "ModuleNotLoaded",
        "ModuleAbsent",
        "VersionSkew",
        "EnvironmentBlocked",
        "GoTo",
        "RunCommand",
        "EditConfig",
        "ReadDocs",
        "Reboot",
        "NoneAvailable",
        "AlreadyRoot",
        "SudoPresent",
        "NoSudo",
        "ProxmoxVe",
        "Simulated",
        "Indexed",
        "IndexMissing",
        "NotOffered",
        "Documented",
    ] {
        if !sources.contains(variant) {
            report.problems.push(format!("the spec's code names {variant}, which the program does not define"));
        }
    }

    report.notes.push(format!(
        "checked: {} appendix rows, {} diagnostic codes, fixture stage names, enum variants of sections 5 to 8",
        rows.len(),
        codes.len()
    ));
    // Say plainly what is not covered, and stay red for it.
    report.problems.push(
        "not yet checked: key hints of section 4, the text mock-ups of sections 6 and 16, the plan example of section 10, and the appendix C table".to_owned(),
    );
    Ok(report)
}
