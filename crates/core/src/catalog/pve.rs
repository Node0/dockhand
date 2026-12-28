//! Appendix F. Proxmox VE catalog.
use super::CheckId::*;
use super::Hazard::*;
use super::{OpId, Operation, Requirement, Tool};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum PveOp {
    ListStorage,
    ListConsumers,
    BootReport,
    ShowRegistration,
    ReplaceBootDisk,
}

const READER: Requirement = Requirement::root(Tool::RootReader);

impl PveOp {
    pub const ALL: [PveOp; 5] =
        [PveOp::ListStorage, PveOp::ListConsumers, PveOp::BootReport, PveOp::ShowRegistration, PveOp::ReplaceBootDisk];

    pub fn operation(self) -> Operation {
        let id = OpId::Pve(self);
        let op = |name, hazard, needs, does| Operation::new(id, name, hazard, needs, does);
        match self {
            PveOp::ListStorage => {
                op("pve.list_storage", Observe, READER, "List registered Proxmox storage and what backs it.")
                    .simulated()
            }
            PveOp::ListConsumers => op(
                "pve.list_consumers",
                Observe,
                READER,
                "List guests, passed-through devices, and replication jobs that use local storage.",
            )
            .simulated(),
            PveOp::BootReport => op(
                "pve.boot_report",
                Observe,
                READER,
                "Report boot disks, boot partitions, and any listed partition that no longer exists.",
            )
            .simulated(),
            // Dockhand displays the line and never runs it: DH-19.
            PveOp::ShowRegistration => op(
                "pve.show_registration",
                Observe,
                Requirement::user(Tool::Internal),
                "Print the pvesm add line for a dataset. Never runs it.",
            )
            .simulated(),
            PveOp::ReplaceBootDisk => op(
                "pve.replace_boot_disk",
                Destructive,
                Requirement::root(Tool::Zpool),
                "Replace a disk in a redundant rpool so that the new disk can boot.",
            )
            .scope("the new disk only")
            .checks(&[Fresh, PveConfigReadable, NotInUse, DiskBlank, RedundancyRemains, BootModeMatches])
            .verify(&[GptCrcBoth, LeafStateIs, ScanStateIs]),
        }
    }
}
