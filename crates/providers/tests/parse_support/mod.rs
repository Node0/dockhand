//! Reads the captured logs in `fixtures/`: `$ command`, combined output, then
//! `[exit N]`. See `fixtures/README.md`.
// Each test file compiles this module separately and uses a different part.
#![allow(dead_code)]

use dockhand_core::ids::{ArrayUuid, DeviceRef, DiskId};
use dockhand_providers::md::MemberName;
use std::path::Path;

pub const GA_22: &str = "ubuntu-22.04-ga/storage.log";
pub const GA_24: &str = "ubuntu-24.04-ga/storage.log";
pub const GA_26: &str = "ubuntu-26.04-ga/storage.log";
pub const RERUN_24: &str = "ubuntu-24.04-ga/raid50-rerun.log";
pub const STANDIN_ZFS: &str = "proxmox-ve-standin/zfs.log";

/// One captured command.
#[derive(Debug, Clone)]
pub struct Captured {
    pub output: String,
    pub exit: i32,
}

pub struct FixtureLog {
    path: String,
    text: String,
}

impl FixtureLog {
    /// Opens a log by its path under `fixtures/`.
    pub fn open(relative: &str) -> FixtureLog {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures").join(relative);
        let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        FixtureLog { path: relative.to_owned(), text }
    }

    /// Every capture of exactly this command, in file order.
    pub fn all(&self, command: &str) -> Vec<Captured> {
        let mut found = Vec::new();
        let mut lines = self.text.lines();
        while let Some(line) = lines.next() {
            if line.strip_prefix("$ ") != Some(command) {
                continue;
            }
            let mut output = String::new();
            let exit = loop {
                let line = lines.next().unwrap_or_else(|| panic!("{}: `{command}` has no [exit N]", self.path));
                if let Some(status) = line.strip_prefix("[exit ").and_then(|l| l.strip_suffix(']')) {
                    break status.parse().unwrap_or_else(|_| panic!("{}: bad exit line {line:?}", self.path));
                }
                output.push_str(line);
                output.push('\n');
            };
            found.push(Captured { output, exit });
        }
        found
    }

    /// The Nth capture of this command, counting from 0.
    pub fn nth(&self, command: &str, n: usize) -> Captured {
        let mut all = self.all(command);
        assert!(n < all.len(), "{}: `{command}` was captured {} times, wanted index {n}", self.path, all.len());
        all.swap_remove(n)
    }

    /// The first command line that starts with this text, without the `$ `.
    /// For commands that carry a throwaway UUID in their arguments.
    pub fn command_starting(&self, start: &str) -> &str {
        let found = self.text.lines().filter_map(|l| l.strip_prefix("$ ")).find(|c| c.starts_with(start));
        found.unwrap_or_else(|| panic!("{}: no command starts with `{start}`", self.path))
    }

    pub fn first(&self, command: &str) -> Captured {
        self.nth(command, 0)
    }
}

/// Stands in for the inventory in tests. A disk is identified by its kernel
/// name. An array member is looked up in `arrays`, which maps the paths and
/// kernel names a capture used to the leg's UUID.
pub struct LabResolver {
    pub arrays: Vec<(&'static str, ArrayUuid)>,
}

impl LabResolver {
    pub fn disks_only() -> LabResolver {
        LabResolver { arrays: Vec::new() }
    }

    pub fn disk(kname: &str) -> DeviceRef {
        DeviceRef::Disk(DiskId(kname.to_owned()))
    }

    pub fn resolve(&self, member: MemberName<'_>) -> Option<DeviceRef> {
        let name = match member {
            MemberName::Kernel(name) | MemberName::Path(name) => name,
        };
        if let Some((_, uuid)) = self.arrays.iter().find(|(known, _)| *known == name) {
            return Some(DeviceRef::Array(uuid.clone()));
        }
        let kname = name.strip_prefix("/dev/").unwrap_or(name);
        (!kname.contains('/') && !kname.starts_with("md")).then(|| Self::disk(kname))
    }
}

impl dockhand_providers::md::MemberResolver for LabResolver {
    fn resolve(&self, member: MemberName<'_>) -> Option<DeviceRef> {
        LabResolver::resolve(self, member)
    }
}
