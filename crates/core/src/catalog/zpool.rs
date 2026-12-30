//! Appendix B, pools.
use super::CheckId::*;
use super::Hazard::*;
use super::{OpId, Operation, Requirement, Tool};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum ZpoolOp {
    List,
    Status,
    Get,
    Version,
    Iostat,
    History,
    Events,
    ImportScan,
    UpgradeReport,
    Create,
    Add,
    Attach,
    RaidzExpand,
    Detach,
    Replace,
    Offline,
    Online,
    Clear,
    Reopen,
    Remove,
    Split,
    Checkpoint,
    CheckpointDiscard,
    Scrub,
    ScrubPause,
    ScrubStop,
    Resilver,
    Trim,
    Initialize,
    Set,
    Upgrade,
    Reguid,
    Sync,
    Wait,
    Prefetch,
    Ddtprune,
    Export,
    Import,
    ImportReadonly,
    ImportForeign,
    ImportMissingLog,
    ImportRecover,
    ImportRewind,
    ImportDestroyed,
    Destroy,
    Labelclear,
}

const READ: Requirement = Requirement::user(Tool::Zpool);
const ROOT: Requirement = Requirement::root(Tool::Zpool);
/// Taking storage away from Proxmox or a guest is blocked first: DH-18.
const TAKE_AWAY: &[super::CheckId] = &[Fresh, NotProtected, PveConfigReadable, NoPveConsumer, NoOpenVolume];
const NEW_DISK: &[super::CheckId] = &[Fresh, NotProtected, NotInUse, NoForeignSignature, PveConfigReadable];
const IMPORTABLE: &[super::CheckId] = &[Fresh, PoolNotActiveElsewhere, FeaturesSupported, KeysAvailable];

impl ZpoolOp {
    pub const ALL: [ZpoolOp; 46] = [
        ZpoolOp::List,
        ZpoolOp::Status,
        ZpoolOp::Get,
        ZpoolOp::Version,
        ZpoolOp::Iostat,
        ZpoolOp::History,
        ZpoolOp::Events,
        ZpoolOp::ImportScan,
        ZpoolOp::UpgradeReport,
        ZpoolOp::Create,
        ZpoolOp::Add,
        ZpoolOp::Attach,
        ZpoolOp::RaidzExpand,
        ZpoolOp::Detach,
        ZpoolOp::Replace,
        ZpoolOp::Offline,
        ZpoolOp::Online,
        ZpoolOp::Clear,
        ZpoolOp::Reopen,
        ZpoolOp::Remove,
        ZpoolOp::Split,
        ZpoolOp::Checkpoint,
        ZpoolOp::CheckpointDiscard,
        ZpoolOp::Scrub,
        ZpoolOp::ScrubPause,
        ZpoolOp::ScrubStop,
        ZpoolOp::Resilver,
        ZpoolOp::Trim,
        ZpoolOp::Initialize,
        ZpoolOp::Set,
        ZpoolOp::Upgrade,
        ZpoolOp::Reguid,
        ZpoolOp::Sync,
        ZpoolOp::Wait,
        ZpoolOp::Prefetch,
        ZpoolOp::Ddtprune,
        ZpoolOp::Export,
        ZpoolOp::Import,
        ZpoolOp::ImportReadonly,
        ZpoolOp::ImportForeign,
        ZpoolOp::ImportMissingLog,
        ZpoolOp::ImportRecover,
        ZpoolOp::ImportRewind,
        ZpoolOp::ImportDestroyed,
        ZpoolOp::Destroy,
        ZpoolOp::Labelclear,
    ];

    pub fn operation(self) -> Operation {
        let id = OpId::Zpool(self);
        let op = |name, hazard, needs, does| Operation::new(id, name, hazard, needs, does);
        match self {
            ZpoolOp::List => op("zpool.list", Observe, READ, "List pools with raw size, allocation, and health.")
                .lab()
                .simulated()
                .verbs(&["zpool list"]),
            ZpoolOp::Status => {
                op("zpool.status", Observe, READ, "Show a pool's vdev tree, leaf states, errors, and scan state.")
                    .lab()
                    .simulated()
                    .verbs(&["zpool status"])
            }
            ZpoolOp::Get => {
                op("zpool.get", Observe, READ, "Read pool properties and feature flags.").lab().verbs(&["zpool get"])
            }
            ZpoolOp::Version => op("zpool.version", Observe, READ, "Report the OpenZFS tools and module versions.")
                .lab()
                .verbs(&["zpool version"]),
            ZpoolOp::Iostat => {
                op("zpool.iostat", Observe, READ, "Show I/O statistics per pool and vdev.").verbs(&["zpool iostat"])
            }
            ZpoolOp::History => {
                op("zpool.history", Observe, ROOT, "Show the commands that changed a pool.").verbs(&["zpool history"])
            }
            ZpoolOp::Events => {
                op("zpool.events", Observe, READ, "Show the kernel's ZFS event log.").verbs(&["zpool events"])
            }
            ZpoolOp::ImportScan => {
                op("zpool.import_scan", Observe, ROOT, "Scan for pools that could be imported. Imports nothing.")
                    .lab()
                    .verbs(&["zpool import"])
            }
            ZpoolOp::UpgradeReport => {
                op("zpool.upgrade_report", Observe, READ, "List the features a pool has and lacks. Changes nothing.")
                    .lab()
            }
            ZpoolOp::Create => {
                op("zpool.create", Destructive, ROOT, "Create a pool from the planned vdevs and support devices.")
                    .scope("every disk")
                    .checks(&[
                        Fresh,
                        NotProtected,
                        NotInUse,
                        NoForeignSignature,
                        PveConfigReadable,
                        NameFree,
                        UniformVdevs,
                        SupportVdevRedundancy,
                        PortabilityAnswered,
                        DryRunMatchesPlan,
                    ])
                    .verify(&[PoolGuidMatches, VdevShapeMatches, LeafStateIs, PoolPropertiesMatch])
                    .lab()
                    .simulated()
                    .verbs(&["zpool create"])
            }
            ZpoolOp::Add => op(
                "zpool.add",
                OneWay,
                ROOT,
                "Add a vdev or support device to a pool. Permanent when the pool contains RAIDZ.",
            )
            .scope("destructive to the added disks")
            .checks(&[
                Fresh,
                NotProtected,
                NotInUse,
                NoForeignSignature,
                PveConfigReadable,
                UniformVdevs,
                SupportVdevRedundancy,
                DryRunMatchesPlan,
            ])
            .verify(&[VdevShapeMatches, LeafStateIs])
            .lab()
            .verbs(&["zpool add"]),
            ZpoolOp::Attach => op("zpool.attach", Reversible, ROOT, "Turn a disk into a mirror, or widen a mirror.")
                .scope("destructive to the added disk")
                .checks(NEW_DISK)
                .verify(&[VdevShapeMatches, ScanStateIs])
                .lab()
                .verbs(&["zpool attach"]),
            ZpoolOp::RaidzExpand => {
                op("zpool.raidz_expand", OneWay, ROOT.zfs_min(2, 3), "Widen a RAIDZ vdev by one disk.")
                    .scope("destructive to the added disk")
                    .checks(&[Fresh, NotProtected, NotInUse, NoForeignSignature, PveConfigReadable, FeaturesSupported])
                    .verify(&[VdevShapeMatches, ScanStateIs])
            }
            ZpoolOp::Detach => {
                op("zpool.detach", Reversible, ROOT, "Remove one side of a mirror. Blocked if the pool would be lost.")
                    .checks(&[Fresh, NotProtected, RedundancyRemains])
                    .verify(&[VdevShapeMatches])
                    .lab()
                    .verbs(&["zpool detach"])
            }
            ZpoolOp::Replace => op("zpool.replace", Destructive, ROOT, "Rebuild one leaf onto a new disk.")
                .scope("the new disk only")
                .checks(NEW_DISK)
                .verify(&[VdevShapeMatches, LeafStateIs, ScanStateIs])
                .lab()
                .verbs(&["zpool replace"]),
            ZpoolOp::Offline => {
                op("zpool.offline", Reversible, ROOT, "Take one leaf offline. Blocked if the pool would be lost.")
                    .checks(&[Fresh, NotProtected, RedundancyRemains])
                    .verify(&[LeafStateIs])
                    .lab()
                    .verbs(&["zpool offline"])
            }
            ZpoolOp::Online => op("zpool.online", Reversible, ROOT, "Bring an offline leaf back.")
                .checks(&[Fresh])
                .verify(&[LeafStateIs])
                .lab()
                .verbs(&["zpool online"]),
            ZpoolOp::Clear => op("zpool.clear", Reversible, ROOT, "Clear a pool's error counters, after showing them.")
                .checks(&[Fresh])
                .verify(&[LeafStateIs])
                .verbs(&["zpool clear"]),
            ZpoolOp::Reopen => op("zpool.reopen", Reversible, ROOT, "Reopen a pool's devices.")
                .checks(&[Fresh])
                .verify(&[LeafStateIs])
                .verbs(&["zpool reopen"]),
            ZpoolOp::Remove => {
                op("zpool.remove", OneWay, ROOT, "Evacuate and remove a vdev. Not for pools with top-level RAIDZ.")
                    .checks(&[Fresh, NotProtected, NoTopLevelRaidz, RedundancyRemains, DryRunMatchesPlan])
                    .verify(&[VdevShapeMatches])
                    .lab()
                    .verbs(&["zpool remove"])
            }
            ZpoolOp::Split => op("zpool.split", OneWay, ROOT, "Make a second pool from one side of every mirror.")
                .checks(&[Fresh, NotProtected, NameFree, RedundancyRemains, DryRunMatchesPlan])
                .verify(&[VdevShapeMatches, PoolGuidMatches])
                .lab()
                .verbs(&["zpool split"]),
            ZpoolOp::Checkpoint => {
                op("zpool.checkpoint", Reversible, ROOT, "Record a pool-wide checkpoint to rewind to.")
                    .checks(&[Fresh, NotProtected])
                    .verify(&[PoolPropertiesMatch])
                    .lab()
                    .verbs(&["zpool checkpoint"])
            }
            ZpoolOp::CheckpointDiscard => op("zpool.checkpoint_discard", OneWay, ROOT, "Discard the pool checkpoint.")
                .checks(&[Fresh, NotProtected])
                .verify(&[PoolPropertiesMatch])
                .lab(),
            // Scrub stays available on a protected rpool: spec section 16.
            ZpoolOp::Scrub => op("zpool.scrub", Reversible, ROOT, "Read and verify every block in the pool.")
                .checks(&[Fresh])
                .verify(&[ScanStateIs])
                .lab()
                .verbs(&["zpool scrub"]),
            ZpoolOp::ScrubPause => op("zpool.scrub_pause", Reversible, ROOT, "Pause a running scrub.")
                .checks(&[Fresh])
                .verify(&[ScanStateIs])
                .lab(),
            ZpoolOp::ScrubStop => op("zpool.scrub_stop", Reversible, ROOT, "Stop a running scrub.")
                .checks(&[Fresh])
                .verify(&[ScanStateIs]),
            ZpoolOp::Resilver => op("zpool.resilver", Reversible, ROOT, "Restart a deferred resilver.")
                .checks(&[Fresh])
                .verify(&[ScanStateIs])
                .verbs(&["zpool resilver"]),
            ZpoolOp::Trim => op("zpool.trim", Reversible, ROOT, "Start, suspend, or cancel a TRIM of free space.")
                .checks(&[Fresh, NotProtected])
                .verify(&[ScanStateIs])
                .lab()
                .verbs(&["zpool trim"]),
            ZpoolOp::Initialize => {
                op("zpool.initialize", Reversible, ROOT, "Start, suspend, or cancel writing to free space only.")
                    .checks(&[Fresh, NotProtected])
                    .verify(&[ScanStateIs])
                    .lab()
                    .verbs(&["zpool initialize"])
            }
            ZpoolOp::Set => op("zpool.set", Reversible, ROOT, "Set an allowlisted pool property.")
                .checks(&[Fresh, NotProtected, PropertyAllowlisted])
                .verify(&[PoolPropertiesMatch])
                .verbs(&["zpool set"]),
            ZpoolOp::Upgrade => {
                op("zpool.upgrade", OneWay, ROOT, "Enable newer pool features. Repeats the portability question.")
                    .checks(&[Fresh, NotProtected, PortabilityAnswered])
                    .verify(&[FeaturesAsExpected])
                    .verbs(&["zpool upgrade"])
            }
            ZpoolOp::Reguid => op("zpool.reguid", OneWay, ROOT, "Give a pool a new GUID.")
                .checks(&[Fresh, NotProtected])
                .verify(&[PoolGuidMatches])
                .verbs(&["zpool reguid"]),
            ZpoolOp::Sync => op("zpool.sync", Reversible, READ, "Force pending writes to disk.")
                .checks(&[Fresh])
                .verify(&[PoolPropertiesMatch])
                .verbs(&["zpool sync"]),
            ZpoolOp::Wait => {
                op("zpool.wait", Reversible, READ, "Wait for a pool activity to finish, tracking progress.")
                    .checks(&[Fresh])
                    .verify(&[ScanStateIs])
                    .lab()
                    .verbs(&["zpool wait"])
            }
            ZpoolOp::Prefetch => {
                op("zpool.prefetch", Reversible, ROOT.zfs_min(2, 3), "Load pool metadata into memory.")
                    .checks(&[Fresh])
                    .verify(&[PoolPropertiesMatch])
                    .verbs(&["zpool prefetch"])
            }
            ZpoolOp::Ddtprune => op(
                "zpool.ddtprune",
                OneWay,
                ROOT.zfs_min(2, 3),
                "Prune old single-reference entries from the dedup table.",
            )
            .checks(&[Fresh, NotProtected])
            .verify(&[PoolPropertiesMatch])
            .verbs(&["zpool ddtprune"]),
            // Refused while a volume is open: E-25, DH-24.
            ZpoolOp::Export => op(
                "zpool.export",
                Reversible,
                ROOT,
                "Export a pool so another host can import it. Refused while a volume is open.",
            )
            .checks(TAKE_AWAY)
            .verify(&[PoolAbsent])
            .lab()
            .simulated()
            .verbs(&["zpool export"]),
            ZpoolOp::Import => op("zpool.import", Reversible, ROOT, "Import a pool by GUID, without mounting.")
                .checks(IMPORTABLE)
                .verify(&[PoolGuidMatches, VdevShapeMatches])
                .lab(),
            ZpoolOp::ImportReadonly => {
                op("zpool.import_readonly", Reversible, ROOT, "Import a pool read-only by GUID.")
                    .checks(IMPORTABLE)
                    .verify(&[PoolGuidMatches, PoolPropertiesMatch])
            }
            ZpoolOp::ImportForeign => op(
                "zpool.import_foreign",
                Salvage,
                ROOT,
                "Import a pool last used by another host. Shows that host and when.",
            )
            .checks(&[Fresh, LastHostShown, FeaturesSupported, KeysAvailable])
            .verify(&[PoolGuidMatches, VdevShapeMatches]),
            ZpoolOp::ImportMissingLog => op(
                "zpool.import_missing_log",
                Salvage,
                ROOT,
                "Import a pool whose log device is gone. Recent synchronous writes are lost.",
            )
            .checks(&[Fresh, PoolNotActiveElsewhere, FeaturesSupported, VictimsListed])
            .verify(&[PoolGuidMatches, VdevShapeMatches]),
            ZpoolOp::ImportRecover => op(
                "zpool.import_recover",
                Salvage,
                ROOT,
                "Import by discarding the last transactions, always after its dry run.",
            )
            .checks(&[Fresh, PoolNotActiveElsewhere, FeaturesSupported, RewindLossShown])
            .verify(&[PoolGuidMatches, VdevShapeMatches]),
            ZpoolOp::ImportRewind => op(
                "zpool.import_rewind",
                Destructive,
                ROOT,
                "Import and rewind to the checkpoint. Everything after it is lost.",
            )
            .scope("everything written after the checkpoint")
            .checks(&[Fresh, PoolNotActiveElsewhere, FeaturesSupported, VictimsListed])
            .verify(&[PoolGuidMatches, PoolPropertiesMatch]),
            ZpoolOp::ImportDestroyed => {
                op("zpool.import_destroyed", Salvage, ROOT, "Find and import a pool that was destroyed.")
                    .checks(&[Fresh, PoolNotActiveElsewhere, FeaturesSupported])
                    .verify(&[PoolGuidMatches, VdevShapeMatches])
                    .lab()
            }
            ZpoolOp::Destroy => {
                op("zpool.destroy", Destructive, ROOT, "Destroy a pool. Lists datasets, snapshots, and mounts first.")
                    .checks(&[Fresh, NotProtected, PveConfigReadable, NoPveConsumer, NoOpenVolume, VictimsListed])
                    .verify(&[PoolAbsent])
                    .lab()
                    .verbs(&["zpool destroy"])
            }
            ZpoolOp::Labelclear => op(
                "zpool.labelclear",
                Destructive,
                ROOT,
                "Erase the ZFS label on one device. Never a member of an importable pool.",
            )
            .scope("one device")
            .checks(&[Fresh, NotProtected, NotInUse])
            .verify(&[SignatureAbsent])
            .lab()
            .verbs(&["zpool labelclear"]),
        }
    }
}
