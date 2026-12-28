//! The closed world: every operation Dockhand can perform is one typed entry.
//! If it is not here, it does not exist: DH-3, DH-12.
mod block;
mod checks;
mod md;
mod pve;
mod zfs;
mod zpool;

pub use block::{FsOp, GptOp};
pub use checks::CheckId;
pub use md::MdOp;
pub use pve::PveOp;
pub use zfs::ZfsOp;
pub use zpool::ZpoolOp;

use crate::remedy::Manager;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Hazard {
    /// Changes nothing.
    Observe,
    /// Another catalogued operation undoes it without data loss.
    Reversible,
    /// Keeps data, but cannot be undone.
    OneWay,
    /// Discards data or metadata on the named devices.
    Destructive,
    /// A last resort for damaged storage, which may discard recent writes.
    Salvage,
}

impl Hazard {
    pub fn name(self) -> &'static str {
        match self {
            Hazard::Observe => "observe",
            Hazard::Reversible => "reversible",
            Hazard::OneWay => "one_way",
            Hazard::Destructive => "destructive",
            Hazard::Salvage => "salvage",
        }
    }
}

/// A platform an operation can be `lab_verified` on. Ubuntu and Proxmox VE are
/// separate gates, and passing one never counts toward the other: DH-2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Ubuntu2204,
    Ubuntu2404,
    ProxmoxVe9,
}

/// A name promises a state. `LabVerified` needs captured output from that platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Planned,
    Simulated,
    LabVerified(&'static [Platform]),
}

impl Status {
    pub fn name(self) -> &'static str {
        match self {
            Status::Planned => "planned",
            Status::Simulated => "simulated",
            Status::LabVerified(_) => "lab_verified",
        }
    }
}

/// The program or interface an operation drives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tool {
    Mdadm,
    Zpool,
    Zfs,
    Mkfs,
    Mount,
    Wipefs,
    /// Kernel interfaces read directly: sysfs, procfs, udev data.
    Kernel,
    /// Dockhand's own GPT writer.
    Internal,
    /// The root reader's closed request list.
    RootReader,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Requirement {
    pub tool: Tool,
    pub tool_min: Option<(u16, u16)>,
    pub module_min: Option<(u16, u16)>,
    pub needs_root: bool,
}

impl Requirement {
    pub(crate) const fn user(tool: Tool) -> Self {
        Self { tool, tool_min: None, module_min: None, needs_root: false }
    }

    pub(crate) const fn root(tool: Tool) -> Self {
        Self { tool, tool_min: None, module_min: None, needs_root: true }
    }

    /// Needs this OpenZFS version in both tools and module: E-12.
    pub(crate) const fn zfs_min(mut self, major: u16, minor: u16) -> Self {
        self.tool_min = Some((major, minor));
        self.module_min = Some((major, minor));
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Operation {
    pub id: OpId,
    /// The dotted name, such as `md.create`.
    pub name: &'static str,
    /// One plain sentence, shown in the UI.
    pub does: &'static str,
    pub hazard: Hazard,
    /// What the hazard applies to, when it is not the array or pool itself.
    pub scope: Option<&'static str>,
    pub needs: Requirement,
    /// Predicates that must hold just before launch.
    pub checks: &'static [CheckId],
    /// Predicates that must hold afterward.
    pub verify: &'static [CheckId],
    pub status: Status,
    /// Exercised in the lab, with captured output in `fixtures/`.
    pub lab: bool,
    /// The tool verbs this entry covers, for catalog-check.
    pub verbs: &'static [&'static str],
}

impl Operation {
    pub(crate) const fn new(
        id: OpId,
        name: &'static str,
        hazard: Hazard,
        needs: Requirement,
        does: &'static str,
    ) -> Self {
        Self {
            id,
            name,
            does,
            hazard,
            scope: None,
            needs,
            checks: &[],
            verify: &[],
            status: Status::Planned,
            lab: false,
            verbs: &[],
        }
    }

    pub(crate) const fn checks(mut self, checks: &'static [CheckId]) -> Self {
        self.checks = checks;
        self
    }

    pub(crate) const fn verify(mut self, verify: &'static [CheckId]) -> Self {
        self.verify = verify;
        self
    }

    pub(crate) const fn scope(mut self, scope: &'static str) -> Self {
        self.scope = Some(scope);
        self
    }

    pub(crate) const fn lab(mut self) -> Self {
        self.lab = true;
        self
    }

    pub(crate) const fn simulated(mut self) -> Self {
        self.status = Status::Simulated;
        self
    }

    pub(crate) const fn verbs(mut self, verbs: &'static [&'static str]) -> Self {
        self.verbs = verbs;
        self
    }

    /// The manager whose screen reaches this operation.
    pub fn manager(&self) -> Manager {
        self.id.manager()
    }
}

/// An enum, so that adding an operation without planning, narrating, and
/// verifying it is a compile error: DH-12.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(into = "&'static str")]
pub enum OpId {
    Md(MdOp),
    Zpool(ZpoolOp),
    Zfs(ZfsOp),
    Gpt(GptOp),
    Fs(FsOp),
    Pve(PveOp),
}

impl From<OpId> for &'static str {
    fn from(id: OpId) -> Self {
        id.name()
    }
}

impl OpId {
    pub fn operation(self) -> Operation {
        match self {
            OpId::Md(op) => op.operation(),
            OpId::Zpool(op) => op.operation(),
            OpId::Zfs(op) => op.operation(),
            OpId::Gpt(op) => op.operation(),
            OpId::Fs(op) => op.operation(),
            OpId::Pve(op) => op.operation(),
        }
    }

    pub fn name(self) -> &'static str {
        self.operation().name
    }

    pub fn manager(self) -> Manager {
        match self {
            OpId::Md(_) => Manager::Mdadm,
            OpId::Zpool(_) | OpId::Zfs(_) | OpId::Pve(_) => Manager::Zfs,
            OpId::Gpt(_) => Manager::Partition,
            OpId::Fs(_) => Manager::Filesystem,
        }
    }
}

/// The whole catalog, in appendix order.
pub struct Catalog;

impl Catalog {
    pub fn all() -> Vec<Operation> {
        let md = MdOp::ALL.iter().map(|op| op.operation());
        let zpool = ZpoolOp::ALL.iter().map(|op| op.operation());
        let zfs = ZfsOp::ALL.iter().map(|op| op.operation());
        let gpt = GptOp::ALL.iter().map(|op| op.operation());
        let fs = FsOp::ALL.iter().map(|op| op.operation());
        let pve = PveOp::ALL.iter().map(|op| op.operation());
        md.chain(zpool).chain(zfs).chain(gpt).chain(fs).chain(pve).collect()
    }

    pub fn find(name: &str) -> Option<Operation> {
        Self::all().into_iter().find(|op| op.name == name)
    }

    /// Tool verbs that are deliberately not operations, with the reason. Spec
    /// appendices A and B, "Excluded, with reasons", plus help-only words.
    pub const EXCLUDED_VERBS: &'static [(&'static str, &'static str)] = &[
        ("mdadm --build", "creates arrays without metadata"),
        ("mdadm --assume-clean", "a hand-recovery technique Dockhand cannot verify"),
        ("mdadm --auto-detect", "belongs to the kernel"),
        ("mdadm --incremental", "belongs to udev"),
        ("mdadm --follow", "the distribution's monitor service stays in charge"),
        ("mdadm --misc", "a mode selector; its actions are catalogued one by one"),
        ("mdadm --manage", "a mode selector; its actions are catalogued one by one"),
        ("mdadm --help", "help text"),
        ("mdadm --help-options", "help text"),
        ("mdadm --version", "reported by provider diagnosis, not an operation"),
        ("mdadm --verbose", "an output switch"),
        ("mdadm --quiet", "an output switch"),
        ("mdadm --brief", "an output switch"),
        ("mdadm --force", "exists only inside md.assemble_forced: DH-10"),
        ("mdadm --config", "Dockhand never scans a configuration file"),
        ("mdadm --scan", "never assemble by broad scan"),
        ("mdadm --alert", "the distribution's monitor service stays in charge"),
        ("mdadm --mail", "the distribution's monitor service stays in charge"),
        ("mdadm --program", "the distribution's monitor service stays in charge"),
        ("mdadm --delay", "the distribution's monitor service stays in charge"),
        ("mdadm --daemonise", "the distribution's monitor service stays in charge"),
        ("mdadm --pid-file", "the distribution's monitor service stays in charge"),
        ("mdadm --syslog", "the distribution's monitor service stays in charge"),
        ("mdadm --increment", "the distribution's monitor service stays in charge"),
        ("mdadm --data-offset", "a hand-recovery geometry setting Dockhand cannot verify"),
        ("mdadm --logical-block-size", "not offered: the members' own sector size is used"),
        ("mdadm --write-zeroes", "not offered and not lab-tested"),
        ("mdadm --rebuild-map", "belongs to udev"),
        ("mdadm --super-minor", "0.90 metadata is recognized but never created"),
        ("mdadm --wait", "Dockhand waits on observed kernel state itself, with a deadline"),
        ("zfs program", "runs arbitrary scripts inside the pool"),
        ("zfs zone", "belongs to container managers"),
        ("zfs unzone", "belongs to container managers"),
        ("zfs jail", "FreeBSD only"),
        ("zfs unjail", "FreeBSD only"),
        ("zpool labelclear -f", "a generic force switch: DH-10"),
    ];
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn names_are_unique_and_prefixed_by_family() {
        let mut seen = BTreeSet::new();
        for op in Catalog::all() {
            assert!(seen.insert(op.name), "duplicate {}", op.name);
            let prefix = match op.id {
                OpId::Md(_) => "md.",
                OpId::Zpool(_) => "zpool.",
                OpId::Zfs(_) => "zfs.",
                OpId::Gpt(_) => "gpt.",
                OpId::Fs(_) => "fs.",
                OpId::Pve(_) => "pve.",
            };
            assert!(op.name.starts_with(prefix), "{} lacks {prefix}", op.name);
        }
        assert_eq!(seen.len(), 141);
    }

    // The catalog-check rule, also enforced here so `cargo test` catches it.
    #[test]
    fn every_change_has_a_verify_predicate() {
        for op in Catalog::all() {
            if op.hazard != Hazard::Observe {
                assert!(!op.verify.is_empty(), "{} changes something but verifies nothing", op.name);
            }
            assert!(!op.does.is_empty());
        }
    }

    #[test]
    fn nothing_is_lab_verified_without_captured_platform_output() {
        for op in Catalog::all() {
            assert!(!matches!(op.status, Status::LabVerified(_)), "{} claims lab_verified", op.name);
        }
    }
}
