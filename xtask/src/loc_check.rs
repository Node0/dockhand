//! loc-check reports production lines against the budgets of spec section 9.
//! A production line is a non-blank, non-comment line before the first test module.
use crate::{Report, production_sources, root};
use std::collections::BTreeMap;

/// The budgets, read from the component table in the spec so that the table
/// and the gate cannot drift apart.
fn budgets(spec: &str) -> Result<BTreeMap<String, u64>, String> {
    let start = spec
        .find("| Component | Responsibility | Budget, production lines |")
        .ok_or("the budget table was not found in the spec")?;
    let mut out = BTreeMap::new();
    for line in spec[start..].lines().skip(2) {
        let cells: Vec<&str> = line.split('|').map(str::trim).collect();
        if cells.len() < 5 {
            break;
        }
        let budget: u64 =
            cells[3].replace(',', "").parse().map_err(|_| format!("budget {:?} is not a number", cells[3]))?;
        out.insert(cells[1].to_owned(), budget);
    }
    if out.len() < 10 {
        return Err(format!("only {} budget rows were parsed", out.len()));
    }
    Ok(out)
}

fn count(source: &str) -> u64 {
    source.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with("//")).count() as u64
}

pub fn run() -> Result<Report, String> {
    let mut report = Report::new();
    let spec = std::fs::read_to_string(root().join("design_docs/Dockhand-spec.md")).map_err(|e| e.to_string())?;
    let budgets = budgets(&spec)?;
    let mut actual: BTreeMap<String, u64> = BTreeMap::new();
    for (file, source) in production_sources()? {
        // crates/<component>/src/...
        let component = file.split('/').nth(1).unwrap_or("").to_owned();
        *actual.entry(component).or_default() += count(&source);
        let whole = std::fs::read_to_string(root().join(&file)).map_err(|e| e.to_string())?;
        // No source file should pass 500 lines.
        if whole.lines().count() > 500 {
            report.problems.push(format!("{file} has {} lines; no source file should pass 500", whole.lines().count()));
        }
    }
    let xtask: u64 = std::fs::read_dir(root().join("xtask/src"))
        .map_err(|e| e.to_string())?
        .flatten()
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .map(|text| count(text.split("#[cfg(test)]").next().unwrap_or("")))
        .sum();
    actual.insert("xtask".to_owned(), xtask);
    let mut total = (0, 0);
    for (component, budget) in &budgets {
        let lines = actual.get(component).copied().unwrap_or(0);
        total = (total.0 + lines, total.1 + budget);
        let mark = if lines > *budget { "OVER" } else { "" };
        report.notes.push(format!("{component:<10} {lines:>6} of {budget:>6}  {mark}"));
        if lines > *budget {
            report.problems.push(format!("{component} has {lines} production lines, over its budget of {budget}: change the budget in the spec with a reason, or shrink it"));
        }
    }
    for component in actual.keys().filter(|c| !budgets.contains_key(*c)) {
        report.problems.push(format!("component {component} has no budget row in spec section 9"));
    }
    report.notes.push(format!("{:<10} {:>6} of {:>6}", "total", total.0, total.1));
    Ok(report)
}
