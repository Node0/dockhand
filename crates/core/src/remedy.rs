//! `Remedy` is the only vocabulary for "do this first": DH-8.
use crate::host::{Elevation, Privilege};
use crate::ids::StableId;
use crate::provider::ProbeResult;
use serde::{Deserialize, Serialize};

/// The four managers. Each owns its own cursor, form, and undo stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Manager {
    Partition,
    Filesystem,
    Mdadm,
    Zfs,
}

impl Manager {
    pub const ALL: [Manager; 4] = [Manager::Partition, Manager::Filesystem, Manager::Mdadm, Manager::Zfs];

    pub fn title(self) -> &'static str {
        match self {
            Manager::Partition => "Partition Manager",
            Manager::Filesystem => "Filesystem Manager",
            Manager::Mdadm => "MDADM Manager",
            Manager::Zfs => "ZFS Manager",
        }
    }

    /// The key that selects this manager, 1 to 4.
    pub fn number(self) -> u8 {
        self as u8 + 1
    }
}

/// A state the inventory must reach before the origin can continue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Predicate {
    VerifiedLinuxRaidPartitions,
    VerifiedArray,
    VerifiedFilesystem,
    ProviderReady,
    PveStorageDisabled,
    PveGuestsStopped,
}

/// How far Dockhand actually checked an install command. The wording on screen
/// is bound to the grade: DH-6.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Grade {
    Simulated,
    Indexed,
    IndexMissing,
    NotOffered,
    Documented,
}

impl Grade {
    /// The only sentence the screen may use for this grade.
    pub fn wording(self, manager_name: &str) -> String {
        match self {
            Grade::Simulated => format!("Checked: {manager_name} can install this now"),
            Grade::Indexed => "Found in your package index".to_owned(),
            Grade::IndexMissing => "Your package index is empty. Refresh it first".to_owned(),
            Grade::NotOffered => "Your enabled repositories do not offer this".to_owned(),
            Grade::Documented => "From the distribution's documentation, not checked here".to_owned(),
        }
    }
}

/// What backs a grade. `Simulated` wording needs captured dry-run evidence.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Evidence {
    pub probes: Vec<ProbeResult>,
    /// Package name, version, and repository, when a dry run named them.
    pub package: Option<String>,
    pub version: Option<String>,
    pub repository: Option<String>,
    pub new_packages: u32,
    /// Packages the dry run would remove. Shown prominently: T-31.
    pub removed: Vec<String>,
    /// Age of the package lists in days, when known.
    pub index_age_days: Option<u32>,
    /// One-line notices, such as the Proxmox enterprise repository line.
    pub notices: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "remedy", rename_all = "snake_case")]
pub enum Remedy {
    GoTo {
        manager: Manager,
        predicate: Predicate,
        targets: Vec<StableId>,
    },
    /// Display data. No code path passes it to a process launcher: T-33.
    RunCommand {
        argv: Vec<String>,
        privilege: Privilege,
        grade: Grade,
        evidence: Evidence,
    },
    EditConfig {
        file: String,
        lines: Vec<String>,
        then: String,
    },
    ReadDocs {
        url: String,
        because: String,
    },
    Reboot {
        because: String,
    },
    NoneAvailable {
        because: String,
    },
}

/// A command as the screen shows it: an optional lead-in line, then the command
/// alone on its line so it can be selected with a mouse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayedCommand {
    pub lead_in: Option<&'static str>,
    pub line: String,
}

impl Remedy {
    /// Sudo is a display decision, made from who started Dockhand: DH-15, T-35.
    /// Returns `None` for remedies that are not commands.
    pub fn displayed_command(&self, elevation: Elevation) -> Option<DisplayedCommand> {
        let Remedy::RunCommand { argv, privilege, .. } = self else {
            return None;
        };
        let bare = argv.join(" ");
        Some(match (privilege, elevation) {
            (Privilege::AnyUser, _) | (Privilege::Root, Elevation::AlreadyRoot) => {
                DisplayedCommand { lead_in: None, line: bare }
            }
            (Privilege::Root, Elevation::SudoPresent) => {
                DisplayedCommand { lead_in: None, line: format!("sudo {bare}") }
            }
            (Privilege::Root, Elevation::NoSudo) => DisplayedCommand { lead_in: Some("Run this as root:"), line: bare },
        })
    }

    /// One line for diagnostics and plain-text output. Never contains sudo.
    pub fn summary(&self) -> String {
        match self {
            Remedy::GoTo { manager, .. } => format!("Open {}", manager.title()),
            Remedy::RunCommand { argv, grade, .. } => match grade {
                Grade::Simulated => format!("Checked command: {}", argv.join(" ")),
                _ => format!("Command: {}", argv.join(" ")),
            },
            Remedy::EditConfig { file, .. } => format!("Add the shown lines to {file}"),
            Remedy::ReadDocs { url, because } => format!("{because} See {url}"),
            Remedy::Reboot { because } => format!("Reboot: {because}"),
            Remedy::NoneAvailable { because } => because.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn install() -> Remedy {
        Remedy::RunCommand {
            argv: vec!["apt".into(), "install".into(), "mdadm".into()],
            privilege: Privilege::Root,
            grade: Grade::Simulated,
            evidence: Evidence::default(),
        }
    }

    // T-35: the same remedy renders correctly for root, sudo, and no sudo.
    #[test]
    fn t35_sudo_is_added_only_at_display_time() {
        let remedy = install();
        let root = remedy.displayed_command(Elevation::AlreadyRoot).unwrap();
        assert_eq!((root.lead_in, root.line.as_str()), (None, "apt install mdadm"));
        let sudo = remedy.displayed_command(Elevation::SudoPresent).unwrap();
        assert_eq!((sudo.lead_in, sudo.line.as_str()), (None, "sudo apt install mdadm"));
        let none = remedy.displayed_command(Elevation::NoSudo).unwrap();
        assert_eq!(none.lead_in, Some("Run this as root:"));
        assert_eq!(none.line, "apt install mdadm");
        assert!(!remedy.summary().contains("sudo"));
    }

    #[test]
    fn grade_wording_is_fixed_per_grade() {
        assert_eq!(Grade::Simulated.wording("apt"), "Checked: apt can install this now");
        assert!(Grade::Documented.wording("apt").contains("not checked here"));
    }
}
