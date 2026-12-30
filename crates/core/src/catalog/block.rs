//! Appendix E. Partition and filesystem catalog.
use super::CheckId::*;
use super::Hazard::*;
use super::{OpId, Operation, Requirement, Tool};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum GptOp {
    Inspect,
    Initialize,
    AddPartition,
    CloneLayout,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum FsOp {
    Inspect,
    Probe,
    FormatExt4,
    FormatXfs,
    Mount,
    Unmount,
    ClearSignature,
}

const GPT_READ: Requirement = Requirement::user(Tool::Kernel);
const GPT_WRITE: Requirement = Requirement::root(Tool::Internal);
const MKFS: Requirement = Requirement::root(Tool::Mkfs);
const MOUNT: Requirement = Requirement::root(Tool::Mount);

impl GptOp {
    pub const ALL: [GptOp; 4] = [GptOp::Inspect, GptOp::Initialize, GptOp::AddPartition, GptOp::CloneLayout];

    pub fn operation(self) -> Operation {
        let id = OpId::Gpt(self);
        let op = |name, hazard, needs, does| Operation::new(id, name, hazard, needs, does);
        match self {
            GptOp::Inspect => {
                op("gpt.inspect", Observe, GPT_READ, "Show a disk's partition table and free extents.").simulated()
            }
            GptOp::Initialize => {
                op("gpt.initialize", Destructive, GPT_WRITE, "Write a new, empty GPT to a blank disk.")
                    .scope("blank disks only")
                    .checks(&[Fresh, NotProtected, NotInUse, DiskBlank])
                    .verify(&[GptCrcBoth])
                    .simulated()
            }
            GptOp::AddPartition => op(
                "gpt.add_partition",
                OneWay,
                GPT_WRITE,
                "Add one partition into verified free space. Existing partitions are never moved or removed.",
            )
            .checks(&[Fresh, NotProtected, NotInUse, FreeSpaceVerified])
            .verify(&[GptCrcBoth, KernelPartitionNodes])
            .simulated(),
            GptOp::CloneLayout => op(
                "gpt.clone_layout",
                Destructive,
                GPT_WRITE,
                "Copy a proposed layout onto other blank disks, with new GUIDs and a separate outcome per disk.",
            )
            .scope("blank disks only")
            .checks(&[Fresh, NotProtected, NotInUse, DiskBlank])
            .verify(&[GptCrcBoth, KernelPartitionNodes]),
        }
    }
}

impl FsOp {
    pub const ALL: [FsOp; 7] = [
        FsOp::Inspect,
        FsOp::Probe,
        FsOp::FormatExt4,
        FsOp::FormatXfs,
        FsOp::Mount,
        FsOp::Unmount,
        FsOp::ClearSignature,
    ];

    pub fn operation(self) -> Operation {
        let id = OpId::Fs(self);
        let op = |name, hazard, needs, does| Operation::new(id, name, hazard, needs, does);
        match self {
            FsOp::Inspect => op(
                "fs.inspect",
                Observe,
                GPT_READ,
                "Show signatures, UUID, label, capacity, use, owner, and mount options.",
            )
            .simulated(),
            FsOp::Probe => op(
                "fs.probe",
                Observe,
                Requirement::root(Tool::Kernel),
                "Probe one device for signatures directly. Without root, signatures are only as udev last recorded them.",
            ),
            FsOp::FormatExt4 => op(
                "fs.format_ext4",
                Destructive,
                MKFS,
                "Create an ext4 filesystem on an empty partition or an assembled idle array.",
            )
            .checks(&[Fresh, NotProtected, NotInUse, NoForeignSignature, ArrayIdle])
            .verify(&[FsUuidCaptured, StripeGeometryMatches])
            .lab()
            .simulated(),
            FsOp::FormatXfs => op(
                "fs.format_xfs",
                Destructive,
                MKFS,
                "Create an XFS filesystem on an empty partition or an assembled idle array.",
            )
            .checks(&[Fresh, NotProtected, NotInUse, NoForeignSignature, ArrayIdle])
            .verify(&[FsUuidCaptured, StripeGeometryMatches])
            .lab(),
            FsOp::Mount => {
                op("fs.mount", Reversible, MOUNT, "Mount a filesystem for this session. It does not survive a reboot.")
                    .checks(&[Fresh, MountpointEmptyUnderRoot])
                    .verify(&[MountPresent])
                    .simulated()
            }
            FsOp::Unmount => op("fs.unmount", Reversible, MOUNT, "Unmount a filesystem. Never lazy or forced.")
                .checks(&[Fresh, NoPveConsumer])
                .verify(&[MountAbsent]),
            FsOp::ClearSignature => op(
                "fs.clear_signature",
                Destructive,
                Requirement::root(Tool::Wipefs),
                "Erase one signature: one device, one signature type, one offset.",
            )
            .scope("one device, one signature type, one offset")
            .checks(&[Fresh, NotProtected, NotInUse])
            .verify(&[SignatureAbsent]),
        }
    }
}
