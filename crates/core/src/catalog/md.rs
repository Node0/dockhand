//! Appendix A. MD catalog.
use super::CheckId::*;
use super::Hazard::*;
use super::{OpId, Operation, Requirement, Tool};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum MdOp {
    List,
    Detail,
    Examine,
    ExamineBitmap,
    ExamineBadblocks,
    Query,
    Platform,
    Readiness,
    MonitorOnce,
    Create,
    CreateNested,
    Assemble,
    AssembleReadonly,
    AssembleDegraded,
    AssembleForced,
    Stop,
    SetReadonly,
    SetReadwrite,
    AddSpare,
    ReAdd,
    Fail,
    Remove,
    Replace,
    SetWriteMostly,
    SetFailfast,
    ScrubCheck,
    ScrubStop,
    ScrubRepair,
    SetSyncSpeed,
    SetBitmap,
    SetConsistency,
    AddJournal,
    GrowMembers,
    GrowSize,
    ShrinkMembers,
    SetArraySize,
    ChangeLevel,
    ChangeChunk,
    ChangeLayout,
    ResumeReshape,
    Rename,
    ZeroSuperblock,
}

const SYSFS: Requirement = Requirement::user(Tool::Kernel);
const SYSFS_ROOT: Requirement = Requirement::root(Tool::Kernel);
const MDADM: Requirement = Requirement::root(Tool::Mdadm);

impl MdOp {
    pub const ALL: [MdOp; 42] = [
        MdOp::List,
        MdOp::Detail,
        MdOp::Examine,
        MdOp::ExamineBitmap,
        MdOp::ExamineBadblocks,
        MdOp::Query,
        MdOp::Platform,
        MdOp::Readiness,
        MdOp::MonitorOnce,
        MdOp::Create,
        MdOp::CreateNested,
        MdOp::Assemble,
        MdOp::AssembleReadonly,
        MdOp::AssembleDegraded,
        MdOp::AssembleForced,
        MdOp::Stop,
        MdOp::SetReadonly,
        MdOp::SetReadwrite,
        MdOp::AddSpare,
        MdOp::ReAdd,
        MdOp::Fail,
        MdOp::Remove,
        MdOp::Replace,
        MdOp::SetWriteMostly,
        MdOp::SetFailfast,
        MdOp::ScrubCheck,
        MdOp::ScrubStop,
        MdOp::ScrubRepair,
        MdOp::SetSyncSpeed,
        MdOp::SetBitmap,
        MdOp::SetConsistency,
        MdOp::AddJournal,
        MdOp::GrowMembers,
        MdOp::GrowSize,
        MdOp::ShrinkMembers,
        MdOp::SetArraySize,
        MdOp::ChangeLevel,
        MdOp::ChangeChunk,
        MdOp::ChangeLayout,
        MdOp::ResumeReshape,
        MdOp::Rename,
        MdOp::ZeroSuperblock,
    ];

    pub fn operation(self) -> Operation {
        let id = OpId::Md(self);
        let op = |name, hazard, needs, does| Operation::new(id, name, hazard, needs, does);
        match self {
            MdOp::List => op("md.list", Observe, SYSFS, "List MD arrays from sysfs and udev.").lab(),
            MdOp::Detail => op("md.detail", Observe, MDADM, "Show one array's members, state, and geometry.")
                .lab()
                .verbs(&["mdadm --detail", "mdadm --test"]),
            MdOp::Examine => op("md.examine", Observe, MDADM, "Read the MD superblock on one member.")
                .lab()
                .verbs(&["mdadm --examine"]),
            MdOp::ExamineBitmap => {
                op("md.examine_bitmap", Observe, MDADM, "Read the write-intent bitmap on one member.")
                    .verbs(&["mdadm --examine-bitmap"])
            }
            MdOp::ExamineBadblocks => {
                op("md.examine_badblocks", Observe, MDADM, "List the bad block log of one member.")
                    .verbs(&["mdadm --examine-badblocks"])
            }
            MdOp::Query => op("md.query", Observe, MDADM, "Say whether a device is an array or a member.")
                .verbs(&["mdadm --query"]),
            MdOp::Platform => {
                op("md.platform", Observe, MDADM, "Report firmware RAID capabilities. Firmware RAID is reported only.")
                    .verbs(&["mdadm --detail-platform"])
            }
            MdOp::Readiness => op(
                "md.readiness",
                Observe,
                SYSFS,
                "Report whether the array will come back after a reboot, with the exact lines to add.",
            ),
            MdOp::MonitorOnce => op(
                "md.monitor_once",
                Observe,
                MDADM,
                "Check every array once. The distribution's monitor service stays in charge.",
            )
            .verbs(&["mdadm --monitor", "mdadm --oneshot"]),
            MdOp::Create => op("md.create", Destructive, MDADM, "Create one array: linear, RAID 0, 1, 4, 5, 6, or 10.")
                .scope("every member")
                .checks(&[Fresh, NotProtected, NotInUse, NoForeignSignature, NameFree, MembersVerified, SectorsMatch])
                .verify(&[ArrayByUuid, SlotsMatch, LevelChunkMatch, HoldersMatch, SizeWithinOnePercent, ArrayStateIs])
                .lab()
                .simulated()
                .verbs(&["mdadm --create", "mdadm --bitmap-chunk", "mdadm --rounding", "mdadm --spare-devices"]),
            MdOp::CreateNested => op(
                "md.create_nested",
                Destructive,
                MDADM,
                "Create a two-layer array such as RAID 1+0, 0+1, 50, or 60: each leg, then the outer array.",
            )
            .scope("every member")
            .checks(&[
                Fresh,
                NotProtected,
                NotInUse,
                NoForeignSignature,
                NameFree,
                MembersVerified,
                SectorsMatch,
                LegsVerified,
            ])
            .verify(&[ArrayByUuid, SlotsMatch, LevelChunkMatch, HoldersMatch, SizeWithinOnePercent, ArrayStateIs])
            .lab()
            .simulated(),
            MdOp::Assemble => {
                op("md.assemble", Reversible, MDADM, "Assemble a stopped array by UUID from named members.")
                    .checks(&[Fresh, MembersVerified])
                    .verify(&[ArrayByUuid, SlotsMatch, ArrayStateIs])
                    .lab()
                    .verbs(&["mdadm --assemble", "mdadm --uuid", "mdadm --no-degraded"])
            }
            MdOp::AssembleReadonly => op(
                "md.assemble_readonly",
                Reversible,
                MDADM,
                "Assemble an array read-only, for inspection before trusting it.",
            )
            .checks(&[Fresh, MembersVerified])
            .verify(&[ArrayByUuid, ArrayStateIs]),
            MdOp::AssembleDegraded => op(
                "md.assemble_degraded",
                Salvage,
                MDADM,
                "Start an array with members missing. Shows what is missing.",
            )
            .checks(&[Fresh, MembersVerified, EventCountsShown])
            .verify(&[ArrayByUuid, ArrayStateIs])
            .verbs(&["mdadm --run"]),
            MdOp::AssembleForced => op(
                "md.assemble_forced",
                Salvage,
                MDADM,
                "Assemble from members whose event counts disagree. Shows what would be discarded.",
            )
            .checks(&[Fresh, MembersVerified, EventCountsShown])
            .verify(&[ArrayByUuid, ArrayStateIs]),
            MdOp::Stop => op("md.stop", Reversible, MDADM, "Stop an idle array. The outer array before its legs.")
                .checks(&[Fresh, NotInUse, OuterStoppedFirst])
                .verify(&[ArrayAbsent])
                .lab()
                .verbs(&["mdadm --stop"]),
            MdOp::SetReadonly => op("md.set_readonly", Reversible, MDADM, "Make an array read-only.")
                .checks(&[Fresh, NotMounted])
                .verify(&[ArrayStateIs])
                .verbs(&["mdadm --readonly"]),
            MdOp::SetReadwrite => op("md.set_readwrite", Reversible, MDADM, "Make a read-only array writable again.")
                .checks(&[Fresh])
                .verify(&[ArrayStateIs])
                .verbs(&["mdadm --readwrite"]),
            MdOp::AddSpare => op("md.add_spare", Destructive, MDADM, "Add a disk to an array as a spare.")
                .scope("the added disk only")
                .checks(&[Fresh, NotProtected, NotInUse, NoForeignSignature, SectorsMatch])
                .verify(&[MemberStateIs])
                .lab()
                .verbs(&["mdadm --add", "mdadm --add-spare"]),
            MdOp::ReAdd => op(
                "md.re_add",
                Reversible,
                MDADM,
                "Return a recently removed member, using the bitmap for a short resync.",
            )
            .checks(&[Fresh, MembersVerified])
            .verify(&[MemberStateIs])
            .lab()
            .verbs(&["mdadm --re-add"]),
            MdOp::Fail => {
                op("md.fail", Reversible, MDADM, "Mark one member as failed. Blocked if the array would be lost.")
                    .checks(&[Fresh, RedundancyRemains])
                    .verify(&[MemberStateIs, ArrayStateIs])
                    .lab()
                    .verbs(&["mdadm --fail", "mdadm --set-faulty"])
            }
            MdOp::Remove => op("md.remove", Reversible, MDADM, "Remove a failed or spare member from an array.")
                .checks(&[Fresh, MemberFailedOrSpare, RedundancyRemains])
                .verify(&[SlotsMatch])
                .lab()
                .verbs(&["mdadm --remove"]),
            MdOp::Replace => op(
                "md.replace",
                Destructive,
                MDADM,
                "Copy a member onto a new disk while the old one stays in service.",
            )
            .scope("the new disk only")
            .checks(&[Fresh, NotProtected, NotInUse, NoForeignSignature, SectorsMatch])
            .verify(&[MemberStateIs, SlotsMatch])
            .lab()
            .verbs(&["mdadm --replace", "mdadm --with"]),
            MdOp::SetWriteMostly => {
                op("md.set_write_mostly", Reversible, MDADM, "Mark a mirror member so reads prefer the others.")
                    .checks(&[Fresh])
                    .verify(&[MemberStateIs])
                    .verbs(&["mdadm --write-mostly", "mdadm --writemostly", "mdadm --readwrite"])
            }
            MdOp::SetFailfast => {
                op("md.set_failfast", Reversible, MDADM, "Make a mirror member fail fast on I/O errors.")
                    .checks(&[Fresh])
                    .verify(&[MemberStateIs])
                    .verbs(&["mdadm --failfast", "mdadm --nofailfast"])
            }
            MdOp::ScrubCheck => {
                op("md.scrub_check", Reversible, SYSFS_ROOT, "Read every stripe and count mismatches. Changes no data.")
                    .checks(&[Fresh])
                    .verify(&[SyncActionIs])
                    .lab()
                    .verbs(&["mdadm --action"])
            }
            MdOp::ScrubStop => op("md.scrub_stop", Reversible, SYSFS_ROOT, "Stop a running check.")
                .checks(&[Fresh])
                .verify(&[SyncActionIs])
                .lab(),
            MdOp::ScrubRepair => op(
                "md.scrub_repair",
                OneWay,
                SYSFS_ROOT,
                "Rewrite mismatched stripes. On RAID 1 it cannot know which copy was right.",
            )
            .checks(&[Fresh])
            .verify(&[SyncActionIs]),
            MdOp::SetSyncSpeed => {
                op("md.set_sync_speed", Reversible, SYSFS_ROOT, "Set the resync speed limits of one array.")
                    .checks(&[Fresh])
                    .verify(&[ArrayStateIs])
            }
            MdOp::SetBitmap => {
                op("md.set_bitmap", Reversible, MDADM, "Add or remove the internal write-intent bitmap.")
                    .checks(&[Fresh])
                    .verify(&[BitmapIs])
                    .lab()
                    .verbs(&["mdadm --bitmap"])
            }
            MdOp::SetConsistency => {
                op("md.set_consistency", Reversible, MDADM, "Choose resync or a partial parity log for a RAID 5.")
                    .checks(&[Fresh])
                    .verify(&[ConsistencyIs])
                    .lab()
                    .verbs(&["mdadm --consistency-policy"])
            }
            MdOp::AddJournal => {
                op("md.add_journal", Destructive, MDADM, "Add a write journal device to a RAID 4, 5, or 6.")
                    .scope("the journal disk")
                    .checks(&[Fresh, NotProtected, NotInUse, NoForeignSignature])
                    .verify(&[ConsistencyIs, MemberStateIs])
                    .lab()
                    .verbs(&["mdadm --add-journal", "mdadm --write-journal"])
            }
            MdOp::GrowMembers => op("md.grow_members", OneWay, MDADM, "Reshape an array onto more members.")
                .checks(&[Fresh, NotProtected, NotInUse, NoForeignSignature, SectorsMatch])
                .verify(&[SlotsMatch, SizeWithinOnePercent, ArrayStateIs])
                .lab()
                .verbs(&["mdadm --grow", "mdadm --raid-devices"]),
            MdOp::GrowSize => op(
                "md.grow_size",
                OneWay,
                MDADM,
                "Use the extra space after every member was replaced by a larger one.",
            )
            .checks(&[Fresh])
            .verify(&[SizeWithinOnePercent, ArrayStateIs])
            .verbs(&["mdadm --size"]),
            MdOp::ShrinkMembers => op("md.shrink_members", Destructive, MDADM, "Reshape an array onto fewer members.")
                .checks(&[Fresh, FilesystemShrunk, RedundancyRemains, BackupFileOffArray])
                .verify(&[SlotsMatch, SizeWithinOnePercent, ArrayStateIs]),
            MdOp::SetArraySize => {
                op("md.set_array_size", Destructive, MDADM, "Reduce the size the array presents, before a shrink.")
                    .checks(&[Fresh, FilesystemShrunk])
                    .verify(&[SizeWithinOnePercent])
                    .verbs(&["mdadm --array-size"])
            }
            MdOp::ChangeLevel => {
                op("md.change_level", OneWay, MDADM, "Change the RAID level along the explicit transition table.")
                    .checks(&[Fresh, BackupFileOffArray])
                    .verify(&[LevelChunkMatch, ArrayStateIs])
                    .lab()
                    .verbs(&["mdadm --level", "mdadm --backup-file"])
            }
            MdOp::ChangeChunk => op("md.change_chunk", OneWay, MDADM, "Change the chunk size by reshaping.")
                .checks(&[Fresh, BackupFileOffArray])
                .verify(&[LevelChunkMatch, ArrayStateIs])
                .verbs(&["mdadm --chunk"]),
            MdOp::ChangeLayout => {
                op("md.change_layout", OneWay, MDADM, "Change the parity or copy layout by reshaping.")
                    .checks(&[Fresh, BackupFileOffArray])
                    .verify(&[LevelChunkMatch, ArrayStateIs])
                    .verbs(&["mdadm --layout", "mdadm --parity"])
            }
            MdOp::ResumeReshape => op("md.resume_reshape", OneWay, MDADM, "Continue a reshape after an interruption.")
                .checks(&[Fresh, BackupFileOffArray])
                .verify(&[ArrayStateIs])
                .verbs(&["mdadm --continue"]),
            MdOp::Rename => op("md.rename", Reversible, MDADM, "Update the array's name or home host at assembly.")
                .checks(&[Fresh, ArrayStopped, NameFree])
                .verify(&[ArrayByUuid])
                .verbs(&["mdadm --update", "mdadm --name", "mdadm --homehost"]),
            MdOp::ZeroSuperblock => op(
                "md.zero_superblock",
                Destructive,
                MDADM,
                "Erase the MD superblock on one member of a stopped array.",
            )
            .scope("one stopped member at a time")
            .checks(&[Fresh, NotProtected, NotInUse, ArrayStopped])
            .verify(&[SuperblockAbsent])
            .lab()
            .verbs(&["mdadm --zero-superblock"]),
        }
    }
}
