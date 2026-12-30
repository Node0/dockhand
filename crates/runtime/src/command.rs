//! The read-only command runner for live inventory. Fixed argument vectors,
//! fixed executable directories, a minimal environment, C locale, closed
//! stdin, and a deadline. Nothing here can change the host.
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Every command the live inventory may run. A closed list: there is no way
/// to pass an arbitrary argument vector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadOnly {
    ZpoolStatus,
    ZpoolList,
    ZpoolGet,
    ZfsList,
}

impl ReadOnly {
    pub const ALL: [ReadOnly; 4] = [ReadOnly::ZpoolStatus, ReadOnly::ZpoolList, ReadOnly::ZpoolGet, ReadOnly::ZfsList];

    /// The bare argument vector. None of these import, mount, or write.
    pub fn argv(self) -> &'static [&'static str] {
        match self {
            // -P prints full paths; topology comes from its indentation (E-20).
            ReadOnly::ZpoolStatus => &["zpool", "status", "-P"],
            ReadOnly::ZpoolList => &["zpool", "list", "-H", "-p", "-o", "name,size,allocated,free,health,guid"],
            ReadOnly::ZpoolGet => &["zpool", "get", "-H", "-p", "ashift,compatibility"],
            ReadOnly::ZfsList => &[
                "zfs",
                "list",
                "-H",
                "-p",
                "-t",
                "filesystem,volume",
                "-o",
                "name,type,used,available,mountpoint,mounted",
            ],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// The tool is not installed.
    Missing,
    /// No answer before the deadline. Treated as unknown, never as empty.
    TimedOut,
    Finished {
        exit: Option<i32>,
        output: String,
    },
}

const TOOL_DIRS: [&str; 5] = ["/usr/sbin", "/sbin", "/usr/bin", "/bin", "/run/current-system/sw/bin"];
const DEADLINE: Duration = Duration::from_secs(5);
const OUTPUT_LIMIT: u64 = 4 << 20;

impl ReadOnly {
    pub fn run(self) -> Outcome {
        let argv = self.argv();
        // Look in the usual absolute directories, not PATH: on Debian-family
        // systems the sbin directories are often absent from a user's PATH.
        let Some(program) =
            TOOL_DIRS.iter().map(|d| format!("{d}/{}", argv[0])).find(|p| std::path::Path::new(p).exists())
        else {
            return Outcome::Missing;
        };
        let child = Command::new(program)
            .args(&argv[1..])
            .env_clear()
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let Ok(mut child) = child else { return Outcome::Missing };
        let started = Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    let mut output = String::new();
                    for pipe in [
                        child.stdout.take().map(|p| Box::new(p) as Box<dyn Read>),
                        child.stderr.take().map(|p| Box::new(p) as Box<dyn Read>),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        let _ = pipe.take(OUTPUT_LIMIT).read_to_string(&mut output);
                    }
                    return Outcome::Finished { exit: status.code(), output };
                }
                Ok(None) if started.elapsed() > DEADLINE => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Outcome::TimedOut;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(20)),
                Err(_) => return Outcome::TimedOut,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_is_an_observation() {
        const WRITES: [&str; 14] = [
            "create", "destroy", "import", "export", "add", "remove", "attach", "detach", "replace", "set", "mount",
            "-f", "-F", "upgrade",
        ];
        for command in ReadOnly::ALL {
            let argv = command.argv();
            assert!(matches!(argv[0], "zpool" | "zfs"));
            assert!(matches!(argv[1], "status" | "list" | "get"), "{argv:?}");
            assert!(!argv.iter().any(|a| WRITES.contains(a) || *a == "sudo"), "{argv:?}");
        }
    }
}
