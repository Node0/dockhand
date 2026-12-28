//! The files written by `lab/capture-proxmox.sh`, so that parsers can be run
//! against a capture (T-65).
//!
//! Two layouts. Command logs hold `$ command`, its output, and `[exit N]`.
//! `proxmox-config.log` holds `### name` sections with filtered file text.
//!
//! The only capture so far is `fixtures/proxmox-ve-standin/`, which is Ubuntu
//! with an invented `/etc/pve` and a fake `pveversion`. It shows what the
//! script writes. It is not evidence about Proxmox VE and verifies nothing.
use crate::{ClusterFs, FileRead, GuestFile, NodeName, ParseReason, ProductEvidence, PveEvidence, PveParseError};
use dockhand_core::pve::GuestKind;
use std::collections::BTreeSet;

/// One `$ command` block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureCommand {
    pub command: String,
    pub output: String,
    pub exit: i32,
}

/// One command log, such as `identity.log` or `proxmox.log`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CaptureLog {
    pub commands: Vec<CaptureCommand>,
    /// Lines outside any block, such as the note that ZFS was skipped.
    pub notes: Vec<String>,
}

impl CaptureLog {
    pub fn parse(file: &str, text: &str) -> Result<Self, PveParseError> {
        let mut log = Self::default();
        let mut open: Option<(usize, CaptureCommand)> = None;
        for (index, line) in text.lines().enumerate() {
            match &mut open {
                Some((_, command)) => match Self::exit_status(line) {
                    Some(exit) => {
                        command.exit = exit;
                        log.commands.extend(open.take().map(|(_, command)| command));
                    }
                    None => {
                        command.output.push_str(line);
                        command.output.push('\n');
                    }
                },
                None => match line.strip_prefix("$ ") {
                    Some(command) => {
                        let command = CaptureCommand { command: command.to_owned(), output: String::new(), exit: 0 };
                        open = Some((index + 1, command));
                    }
                    None if line.trim().is_empty() => {}
                    None => log.notes.push(line.to_owned()),
                },
            }
        }
        match open {
            Some((line, _)) => Err(PveParseError::new(file, line, ParseReason::UnterminatedCapture)),
            None => Ok(log),
        }
    }

    /// The first block whose command line contains `needle`.
    pub fn find(&self, needle: &str) -> Option<&CaptureCommand> {
        self.commands.iter().find(|command| command.command.contains(needle))
    }

    fn exit_status(line: &str) -> Option<i32> {
        line.strip_prefix("[exit ")?.strip_suffix(']')?.parse().ok()
    }
}

/// `proxmox-config.log`: the configuration files, already filtered by the
/// capture script's allowlists.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConfigCapture {
    pub storage_cfg: Option<String>,
    pub pci_mappings: Option<String>,
    pub guests: Vec<GuestFile>,
}

enum Target {
    Storage,
    Mappings,
    Guest,
    /// `replication jobs`: nothing in section 16 consumes it yet.
    Ignored,
}

impl ConfigCapture {
    const FILE: &str = "proxmox-config.log";

    pub fn parse(text: &str) -> Result<Self, PveParseError> {
        let mut capture = Self::default();
        let mut target = None;
        for (index, line) in text.lines().enumerate() {
            let err = |reason| PveParseError::new(Self::FILE, index + 1, reason);
            if let Some(name) = line.strip_prefix("### ") {
                target = Some(capture.open(name.trim()).ok_or_else(|| err(ParseReason::UnknownCaptureSection))?);
                continue;
            }
            let body = match target {
                Some(Target::Storage) => capture.storage_cfg.as_mut(),
                Some(Target::Mappings) => capture.pci_mappings.as_mut(),
                Some(Target::Guest) => capture.guests.last_mut().and_then(|guest| match &mut guest.read {
                    FileRead::Text(text) => Some(text),
                    _ => None,
                }),
                Some(Target::Ignored) => None,
                None if line.trim().is_empty() => None,
                None => return Err(err(ParseReason::UnrecognizedLine)),
            };
            if let Some(body) = body {
                body.push_str(line);
                body.push('\n');
            }
        }
        Ok(capture)
    }

    fn open(&mut self, name: &str) -> Option<Target> {
        let guest = |dir: &str| name.strip_prefix(dir)?.strip_suffix(".conf")?.parse::<u32>().ok();
        let kind = match name {
            "storage.cfg" => {
                self.storage_cfg = Some(String::new());
                return Some(Target::Storage);
            }
            "mapping/pci.cfg" => {
                self.pci_mappings = Some(String::new());
                return Some(Target::Mappings);
            }
            "replication jobs" => return Some(Target::Ignored),
            _ if name.starts_with("qemu-server/") => GuestKind::Vm,
            _ if name.starts_with("lxc/") => GuestKind::Container,
            _ => return None,
        };
        let vmid = guest("qemu-server/").or_else(|| guest("lxc/"))?;
        self.guests.push(GuestFile { vmid, kind, read: FileRead::Text(String::new()) });
        Some(Target::Guest)
    }
}

impl PveEvidence {
    /// The evidence a capture holds, from `identity.log`, `proxmox.log`, and
    /// `proxmox-config.log` (absent when the script could read no file).
    ///
    /// The script runs as root, so a file it did not write was absent, not
    /// forbidden. It masks node names, so the node is `Masked`.
    pub fn from_capture(identity: &CaptureLog, proxmox: &CaptureLog, config: Option<&ConfigCapture>) -> Self {
        // Either sign makes the host Proxmox VE. If they disagree the stricter
        // reading stands (section 16).
        let by_tool = identity.find("pveversion").is_some_and(|c| c.output.starts_with("pve-manager/"));
        let by_package =
            identity.find("dpkg-query -W").is_some_and(|c| c.output.lines().any(|l| l.starts_with("ii  pve-manager ")));
        let fs_type = proxmox
            .commands
            .iter()
            .flat_map(|command| command.output.lines())
            .find_map(|line| line.strip_prefix("filesystem type of /etc/pve: "));
        let mut running = BTreeSet::new();
        for (needle, suffix) in [("/run/qemu-server", ".pid"), ("/sys/fs/cgroup/lxc", "")] {
            let lines = proxmox.find(needle).map(|command| command.output.lines()).into_iter().flatten();
            running.extend(lines.filter_map(|line| line.trim().strip_suffix(suffix)?.parse::<u32>().ok()));
        }
        let text = |body: Option<&String>| body.map_or(FileRead::Absent, |body| FileRead::Text(body.clone()));
        Self {
            product: if by_tool || by_package { ProductEvidence::ProxmoxVe } else { ProductEvidence::NotProxmoxVe },
            cluster_fs: fs_type.map_or(ClusterFs::NotMounted, ClusterFs::from_fs_type),
            node: NodeName::Masked,
            storage_cfg: text(config.and_then(|config| config.storage_cfg.as_ref())),
            pci_mappings: text(config.and_then(|config| config.pci_mappings.as_ref())),
            guests: config.map(|config| config.guests.clone()).unwrap_or_default(),
            boot_uuids: match identity.find("cat /etc/kernel/proxmox-boot-uuids") {
                Some(command) if command.exit == 0 => FileRead::Text(command.output.clone()),
                _ => FileRead::Absent,
            },
            running,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_logs_split_into_blocks() {
        let text = "note before\n$ uname -r\n7.0.0\n[exit 0]\n\n$ cat /missing\ncat: no\n$ not a command\n[exit 1]\n";
        let log = CaptureLog::parse("x.log", text).unwrap();
        assert_eq!(log.notes, ["note before"]);
        assert_eq!(log.commands.len(), 2);
        assert_eq!(log.find("uname").unwrap().output, "7.0.0\n");
        assert_eq!(log.commands[1].exit, 1);
        assert_eq!(log.commands[1].output, "cat: no\n$ not a command\n");
        let cut = CaptureLog::parse("x.log", "\n$ zpool status\n  pool: tank\n").unwrap_err();
        assert_eq!((cut.line, cut.reason), (2, ParseReason::UnterminatedCapture));
    }

    #[test]
    fn config_sections_are_named_and_closed() {
        let text = "### storage.cfg\ndir: local\n\tpath /var/lib/vz\n\n### lxc/101.conf\nrootfs: a:b\n\n### replication jobs\nlocal: 101-0\n";
        let capture = ConfigCapture::parse(text).unwrap();
        assert_eq!(capture.storage_cfg.as_deref(), Some("dir: local\n\tpath /var/lib/vz\n\n"));
        assert_eq!(capture.pci_mappings, None);
        assert_eq!(capture.guests.len(), 1);
        assert_eq!((capture.guests[0].vmid, capture.guests[0].kind), (101, GuestKind::Container));
        let reason = |text| ConfigCapture::parse(text).unwrap_err().reason;
        assert_eq!(reason("### priv/token.cfg\n"), ParseReason::UnknownCaptureSection);
        assert_eq!(reason("### qemu-server/x.conf\n"), ParseReason::UnknownCaptureSection);
        assert_eq!(reason("stray\n"), ParseReason::UnrecognizedLine);
    }
}
