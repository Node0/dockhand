//! Repository gates: spec section 11. Each fails closed: a gate that cannot
//! measure is red.
mod catalog_check;
mod doc_check;
mod hazard_check;
mod loc_check;
mod remedy_check;

use std::path::PathBuf;
use std::process::ExitCode;

/// The outcome of one gate: what it found wrong, and what it looked at.
pub struct Report {
    pub problems: Vec<String>,
    pub notes: Vec<String>,
}

impl Report {
    pub fn new() -> Self {
        Self { problems: Vec::new(), notes: Vec::new() }
    }
}

/// The repository root, from where xtask itself lives.
pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask sits in the repository").to_path_buf()
}

/// Every production source file under `crates/`, with its text cut at the
/// first test module.
pub fn production_sources() -> Result<Vec<(String, String)>, String> {
    fn walk(dir: &std::path::Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            if path.is_dir() {
                walk(&path, out)?;
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
        Ok(())
    }
    let root = root();
    let mut files = Vec::new();
    for entry in std::fs::read_dir(root.join("crates")).map_err(|e| e.to_string())? {
        let src = entry.map_err(|e| e.to_string())?.path().join("src");
        if src.is_dir() {
            walk(&src, &mut files).map_err(|e| e.to_string())?;
        }
    }
    files.sort();
    let mut out = Vec::new();
    for path in files {
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let production = text.split("#[cfg(test)]").next().unwrap_or("").to_owned();
        let name = path.strip_prefix(&root).unwrap_or(&path).to_string_lossy().into_owned();
        out.push((name, production));
    }
    if out.is_empty() {
        return Err("no source files were found".to_owned());
    }
    Ok(out)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let bless = args.iter().any(|a| a == "--bless");
    let gates: Vec<&str> = match args.first().map(String::as_str) {
        Some("all") => vec!["catalog-check", "hazard-check", "remedy-check", "loc-check", "doc-check"],
        Some(name) => vec![name],
        None => {
            eprintln!("usage: cargo xtask <catalog-check|hazard-check|remedy-check|loc-check|doc-check|all> [--bless]");
            return ExitCode::from(2);
        }
    };
    let mut red = false;
    for gate in gates {
        let result = match gate {
            "catalog-check" => catalog_check::run(),
            "hazard-check" => hazard_check::run(bless),
            "remedy-check" => remedy_check::run(),
            "loc-check" => loc_check::run(),
            "doc-check" => doc_check::run(),
            other => Err(format!("unknown gate {other}")),
        };
        match result {
            Ok(report) => {
                for note in &report.notes {
                    println!("{gate}: {note}");
                }
                for problem in &report.problems {
                    println!("{gate}: ✖ {problem}");
                }
                let green = report.problems.is_empty();
                println!("{gate}: {}", if green { "green" } else { "RED" });
                red |= !green;
            }
            // A gate that cannot measure is red.
            Err(why) => {
                println!("{gate}: RED, could not measure: {why}");
                red = true;
            }
        }
    }
    if red { ExitCode::FAILURE } else { ExitCode::SUCCESS }
}
