//! The real host. The only file in this crate that launches a process, and it
//! launches nothing but a `Probe`: T-33.
use crate::facts::{ChildIdentity, CommandResult, DirEntry, HostFacts, Invoker, Probe, TOOL_DIRS};
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime};

/// Enough for the longest dry run seen in the lab, and still bounded.
const CAPTURE_LIMIT: usize = 256 * 1024;
const FILE_LIMIT: u64 = 1024 * 1024;
const NOBODY: u32 = 65534;

#[derive(Debug, Clone)]
pub struct LiveHost {
    invoker: Invoker,
}

impl Default for LiveHost {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveHost {
    /// Records who started the process. Call before any privilege is dropped: DH-15.
    pub fn new() -> Self {
        let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        let effective_uid = status
            .lines()
            .find_map(|line| line.strip_prefix("Uid:"))
            .and_then(|rest| rest.split_whitespace().nth(1))
            .and_then(|uid| uid.parse::<u32>().ok());
        // Doubt resolves toward the stricter rule: unknown counts as root, so
        // every probe is dropped to nobody.
        let invoker = if effective_uid.is_some_and(|uid| uid != 0) { Invoker::OrdinaryUser } else { Invoker::Root };
        Self { invoker }
    }

    fn executable(program: &str) -> Option<String> {
        TOOL_DIRS.iter().map(|dir| format!("{dir}/{program}")).find(|path| Path::new(path).is_file())
    }

    /// Reads one pipe to its end so the child never blocks, keeping a bounded prefix.
    fn capture(mut pipe: impl Read + Send + 'static) -> mpsc::Receiver<Vec<u8>> {
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let mut kept = Vec::new();
            let mut chunk = [0u8; 8192];
            while let Ok(read) = pipe.read(&mut chunk) {
                if read == 0 {
                    break;
                }
                let room = CAPTURE_LIMIT.saturating_sub(kept.len());
                kept.extend_from_slice(&chunk[..read.min(room)]);
            }
            let _ = sender.send(kept);
        });
        receiver
    }
}

impl HostFacts for LiveHost {
    fn invoker(&self) -> Invoker {
        self.invoker
    }

    fn read_file(&self, path: &str) -> Option<String> {
        let mut text = String::new();
        std::fs::File::open(path).ok()?.take(FILE_LIMIT).read_to_string(&mut text).ok()?;
        Some(text)
    }

    fn list_dir(&self, path: &str) -> Option<Vec<DirEntry>> {
        let now = SystemTime::now();
        let entries = std::fs::read_dir(path).ok()?.flatten().map(|entry| {
            let modified = entry.metadata().and_then(|meta| meta.modified()).ok();
            let age = modified.map(|at| now.duration_since(at).unwrap_or_default());
            DirEntry {
                name: entry.file_name().to_string_lossy().into_owned(),
                age_days: age.map(|age| u32::try_from(age.as_secs() / 86_400).unwrap_or(u32::MAX)),
            }
        });
        Some(entries.collect())
    }

    fn path_exists(&self, path: &str) -> bool {
        Path::new(path).exists()
    }

    fn run(&self, probe: &Probe) -> CommandResult {
        let argv = probe.argv();
        let Some(executable) = Self::executable(&argv[0]) else {
            return CommandResult::not_run();
        };
        let mut command = Command::new(executable);
        command
            .args(&argv[1..])
            .env_clear()
            .env("LC_ALL", "C")
            .env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin")
            .env("HOME", "/nonexistent")
            .current_dir("/")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if self.invoker.child_identity() == ChildIdentity::Nobody {
            // Applied in the child before exec. std also clears the
            // supplementary groups when a root parent sets a uid: E-23, T-36.
            command.gid(NOBODY).uid(NOBODY);
        }
        let Ok(mut child) = command.spawn() else {
            return CommandResult::not_run();
        };
        let stdout = child.stdout.take().map(Self::capture);
        let stderr = child.stderr.take().map(Self::capture);
        let started = Instant::now();
        let exit = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status.code(),
                Ok(None) if started.elapsed() < Probe::DEADLINE => std::thread::sleep(Duration::from_millis(5)),
                // A timeout is reported as such, never guessed around: T-32.
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
            }
        };
        let mut bytes = Vec::new();
        for receiver in [stdout, stderr].into_iter().flatten() {
            // A grandchild may still hold the pipe open, so do not wait forever.
            bytes.extend(receiver.recv_timeout(Duration::from_millis(250)).unwrap_or_default());
        }
        CommandResult { exit, output: String::from_utf8_lossy(&bytes).into_owned() }
    }
}
