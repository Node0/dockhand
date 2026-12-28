//! T-66: no code path runs pvesm, pvesh, qm, pct, or proxmox-boot-tool, and
//! nothing opens `/etc/pve/priv` (section 9). Asking Proxmox for status can
//! import a pool (S-7), so this is a safety rule.
//!
//! The check is structural. It reads every `.rs` file under `crates/`, drops
//! comments, and separates string literals from code. Two rules:
//!
//! 1. A file that can start a process (see `LAUNCH_MARKERS`) must not contain
//!    a string literal that names one of the tools as a program, and must not
//!    call one of core's builders for `pvesm` lines. Showing a `pvesm` line
//!    is expected (DH-19), so the text lives in files that cannot launch
//!    anything, and the files that launch never spell the names.
//! 2. No file contains a literal path under `/etc/pve/priv`, nor a `priv`
//!    path component next to an `/etc/pve` literal.
//!
//! In-module `#[cfg(test)]` code is scanned too. Cutting a file at its test
//! module would leave a place to hide. Only `tests/` directories are skipped.
//!
//! Limits, stated so nobody trusts this further than it reaches. It is
//! lexical: it cannot see a name assembled at run time (`format!`, `concat`,
//! bytes), read from a file or the environment, or an argv built in one file
//! and handed as plain strings to a launcher in another, unless it came from
//! a builder in `ARGV_BUILDERS`. It does not know every way to start a
//! process, only the markers listed. The executor should therefore also
//! refuse these program names at run time; this test does not replace that.
use std::path::{Path, PathBuf};

const TOOLS: [&str; 5] = ["pvesm", "pvesh", "qm", "pct", "proxmox-boot-tool"];

/// Code that marks a file as able to start a process.
const LAUNCH_MARKERS: [&str; 11] = [
    "Command::new",
    "process::Command",
    "process::{",
    "process::*",
    "tokio::process",
    "CommandExt",
    "execv",
    "posix_spawn",
    "fork(",
    "libc::system",
    "duct::",
];

/// Core functions that return a `pvesm` argv for display.
const ARGV_BUILDERS: [&str; 4] = ["registration_argv", "disable_argv", "enable_argv", "remove_argv"];

/// A source file split into code (comments removed, literals blanked) and the
/// contents of its string literals.
struct Lexed {
    code: String,
    literals: Vec<String>,
}

impl Lexed {
    fn new(source: &str) -> Self {
        let chars: Vec<char> = source.chars().collect();
        let (mut code, mut literals) = (String::new(), Vec::new());
        let at = |i: usize| chars.get(i).copied().unwrap_or('\0');
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c == '/' && at(i + 1) == '/' {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            } else if c == '/' && at(i + 1) == '*' {
                let mut depth = 1;
                i += 2;
                while i < chars.len() && depth > 0 {
                    if chars[i] == '/' && at(i + 1) == '*' {
                        depth += 1;
                        i += 1;
                    } else if chars[i] == '*' && at(i + 1) == '/' {
                        depth -= 1;
                        i += 1;
                    }
                    i += 1;
                }
            } else if c == 'r' && (at(i + 1) == '"' || at(i + 1) == '#') && !Self::ident(at(i.wrapping_sub(1)), i) {
                let mut hashes = 0;
                while at(i + 1 + hashes) == '#' {
                    hashes += 1;
                }
                if at(i + 1 + hashes) != '"' {
                    code.push(c);
                    i += 1;
                    continue;
                }
                let start = i + 2 + hashes;
                let mut end = start;
                while end < chars.len() && !(chars[end] == '"' && (1..=hashes).all(|k| at(end + k) == '#')) {
                    end += 1;
                }
                literals.push(chars[start..end.min(chars.len())].iter().collect());
                code.push_str("\"\"");
                i = end + 1 + hashes;
            } else if c == '"' {
                let mut end = i + 1;
                while end < chars.len() && chars[end] != '"' {
                    end += if chars[end] == '\\' { 2 } else { 1 };
                }
                literals.push(chars[i + 1..end.min(chars.len())].iter().collect());
                code.push_str("\"\"");
                i = end + 1;
            } else if c == '\'' && (at(i + 1) == '\\' || at(i + 2) == '\'') {
                // A character literal, such as '"' or '\''. Lifetimes fall through.
                i += if at(i + 1) == '\\' { 3 } else { 2 };
                while i < chars.len() && chars[i] != '\'' {
                    i += 1;
                }
                i += 1;
            } else {
                code.push(c);
                i += 1;
            }
        }
        Self { code, literals }
    }

    fn ident(c: char, index: usize) -> bool {
        // `b` is allowed so that br"..." is still a raw string.
        index > 0 && (c.is_alphanumeric() || c == '_') && c != 'b'
    }

    fn can_launch(&self) -> bool {
        LAUNCH_MARKERS.iter().any(|marker| self.code.contains(marker))
    }

    /// Whether a literal reads as a program name or a command line starting
    /// with one: `pvesm`, `/usr/sbin/qm`, `pct list`.
    fn names_tool(literal: &str) -> bool {
        let program = literal.split_whitespace().next().unwrap_or("");
        TOOLS.contains(&program.rsplit('/').next().unwrap_or(program))
    }

    fn violations(&self) -> Vec<String> {
        let mut found = Vec::new();
        if self.can_launch() {
            for literal in self.literals.iter().filter(|literal| Self::names_tool(literal)) {
                found.push(format!("starts processes and names a Proxmox tool in the literal {literal:?}"));
            }
            for builder in ARGV_BUILDERS.iter().filter(|builder| self.code.contains(*builder)) {
                found.push(format!("starts processes and calls {builder}, which returns a pvesm line"));
            }
        }
        let mentions_pve = self.literals.iter().any(|literal| literal.contains("/etc/pve"));
        for literal in &self.literals {
            let component = literal.split('/').any(|part| part == "priv");
            if literal.contains("/etc/pve/priv") || (mentions_pve && component) {
                found.push(format!("names the Proxmox private directory in the literal {literal:?}"));
            }
        }
        found
    }
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())) {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            if name != "tests" && name != "target" {
                rust_files(&path, out);
            }
        } else if name.ends_with(".rs") {
            out.push(path);
        }
    }
}

#[test]
fn t66_no_source_file_can_run_a_proxmox_tool_or_open_priv() {
    let crates = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut files = Vec::new();
    rust_files(&crates, &mut files);
    files.sort();

    let mut violations = Vec::new();
    let mut display_text_seen = false;
    for path in &files {
        let lexed = Lexed::new(&std::fs::read_to_string(path).unwrap());
        if path.ends_with("core/src/pve.rs") {
            display_text_seen = lexed.literals.iter().any(|literal| Lexed::names_tool(literal));
        }
        violations.extend(lexed.violations().into_iter().map(|what| format!("{}: {what}", path.display())));
    }

    // Guards against passing by looking at nothing: the walk must reach the
    // workspace, and the lexer must see the display argv that core is known
    // to hold (DH-19). If core moves that text, update this anchor.
    assert!(files.len() >= 20, "only {} files scanned", files.len());
    assert!(files.iter().any(|path| path.ends_with("proxmox/src/guest.rs")));
    assert!(display_text_seen, "the pvesm display argv in core/src/pve.rs was not seen");
    assert!(
        violations.is_empty(),
        "T-66. Keep Proxmox tool names out of files that start processes, and never name /etc/pve/priv:\n{}",
        violations.join("\n")
    );
}

/// The checker must catch what it claims to catch.
#[test]
fn t66_the_checker_flags_launches_and_priv_paths() {
    let flagged = [
        r#"use std::process::Command; fn f() { Command::new("pvesm").arg("status"); }"#,
        r#"fn f() { std::process::Command::new("/usr/sbin/qm").status(); }"#,
        r#"use std::process::{Command, Stdio}; const ARGV: [&str; 2] = ["pct", "list"];"#,
        r#"fn f() { tokio::process::Command::new("sh").arg("-c").arg("proxmox-boot-tool status"); }"#,
        "use std::os::unix::process::CommandExt; const P: &str = r\"pvesh\";",
        r##"fn f() { run(Command::new(prog)); } const T: &str = r#"pvesm status"#;"##,
        r#"fn f(s: &PveStorage) { let a = s.disable_argv(); Command::new(&a[0]).args(&a[1..]); }"#,
        r#"fn f() { nix::unistd::execvp(c"qm", &args); }"#,
        r#"fn f() { std::fs::read("/etc/pve/priv/token.cfg"); }"#,
        r#"fn f() { Path::new("/etc/pve").join("priv").join("x"); }"#,
        r#"fn f() { Path::new("/etc/pve").join("priv/authkey.key"); }"#,
        "fn f() { /* note */ Command::new(\"pct\"); // trailing\n }",
        r#"fn f<'a>(x: &'a str) { let q = '"'; Command::new("qm"); }"#,
    ];
    for source in flagged {
        assert!(!Lexed::new(source).violations().is_empty(), "not flagged: {source}");
    }
}

/// And it must not flag display text, comments, or unrelated launches.
#[test]
fn t66_the_checker_allows_display_text_and_comments() {
    let allowed = [
        r#"fn argv(name: &str) -> Vec<&str> { vec!["pvesm", "set", name, "--disable", "1"] }"#,
        r#"fn hint() -> &'static str { "Run this in another terminal: pvesm set tank --disable 1" }"#,
        "// Command::new(\"pvesm\") is what we never do.\nfn f() {}",
        "/* Command::new(\"qm\") /* nested */ still a comment */ fn f() {}",
        r#"fn f() { std::process::Command::new("zpool").arg("status"); std::process::exit(2); }"#,
        r#"fn f() { std::fs::read_to_string("/etc/pve/storage.cfg"); }"#,
        r#"fn f() { let privileged = "priv"; }"#,
        r#"fn f() { Command::new("mdadm"); let text = "the qm tool is never run"; }"#,
    ];
    for source in allowed {
        let found = Lexed::new(source).violations();
        assert!(found.is_empty(), "wrongly flagged: {source}\n{found:?}");
    }
}
