//! hazard-check guards dangerous flags. It lists every place in production
//! code whose string literals contain one, and compares the list with the
//! committed baseline. An undeclared site fails. The tripwire is visibility.
use crate::{Report, production_sources, root};
use std::collections::BTreeMap;

const DANGEROUS: [&str; 9] =
    ["-f", "-F", "--force", "--run", "--assume-clean", "--zero-superblock", "destroy", "labelclear", "wipefs"];

/// String literals of a Rust source, without comments. Good enough for a
/// tripwire: it does not understand raw strings with hashes.
fn literals(source: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in source.lines() {
        let code = line.split("//").next().unwrap_or("");
        let mut inside = false;
        let mut current = String::new();
        let mut previous = ' ';
        for c in code.chars() {
            if c == '"' && previous != '\\' {
                if inside {
                    out.push(std::mem::take(&mut current));
                }
                inside = !inside;
            } else if inside {
                current.push(c);
            }
            previous = c;
        }
    }
    out
}

type Sites = BTreeMap<String, BTreeMap<String, u64>>;

fn scan() -> Result<Sites, String> {
    let mut sites = Sites::new();
    for (file, source) in production_sources()? {
        for literal in literals(&source) {
            // A flag may be glued to a value or stand alone.
            for token in literal.split(|c: char| c.is_whitespace() || c == '=' || c == ',') {
                if DANGEROUS.contains(&token) {
                    *sites.entry(file.clone()).or_default().entry(token.to_owned()).or_default() += 1;
                }
            }
        }
    }
    Ok(sites)
}

pub fn run(bless: bool) -> Result<Report, String> {
    let mut report = Report::new();
    let path = root().join("xtask/hazard-baseline.json");
    let found = scan()?;
    if bless {
        let text = serde_json::to_string_pretty(&found).map_err(|e| e.to_string())?;
        std::fs::write(&path, text + "\n").map_err(|e| e.to_string())?;
        report.notes.push(format!("baseline rewritten: review the diff of {}", path.display()));
    }
    let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let baseline: Sites = serde_json::from_str(&text).map_err(|e| format!("baseline: {e}"))?;
    for (file, tokens) in &found {
        for (token, count) in tokens {
            let declared = baseline.get(file).and_then(|t| t.get(token)).copied().unwrap_or(0);
            if *count > declared {
                report.problems.push(format!("{file} can emit `{token}` at {count} site(s), {declared} declared"));
            }
        }
    }
    for (file, tokens) in &baseline {
        for (token, declared) in tokens {
            let now = found.get(file).and_then(|t| t.get(token)).copied().unwrap_or(0);
            if now < *declared {
                report.problems.push(format!(
                    "{file} declares {declared} site(s) of `{token}` but has {now}: update the baseline"
                ));
            }
        }
    }
    let total: u64 = found.values().flat_map(|t| t.values()).sum();
    report.notes.push(format!("{total} site(s) in {} file(s)", found.len()));
    Ok(report)
}
