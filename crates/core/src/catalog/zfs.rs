//! Appendix B, datasets.
use super::CheckId::*;
use super::Hazard::*;
use super::{CheckId, OpId, Operation, Requirement, Tool};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
pub enum ZfsOp {
    List,
    Get,
    Version,
    Wait,
    Userspace,
    Groupspace,
    Projectspace,
    Holds,
    Diff,
    Create,
    CreateVolume,
    Set,
    Inherit,
    Rename,
    Mount,
    Unmount,
    Share,
    Unshare,
    Snapshot,
    Bookmark,
    Hold,
    Release,
    Clone,
    Promote,
    Rollback,
    Send,
    Receive,
    Redact,
    LoadKey,
    UnloadKey,
    ChangeKey,
    Allow,
    Unallow,
    Project,
    Upgrade,
    Rewrite,
    Destroy,
}

const READ: Requirement = Requirement::user(Tool::Zfs);
const ROOT: Requirement = Requirement::root(Tool::Zfs);
/// Guest volumes can be inspected but not changed: T-62.
const OWNED: &[CheckId] = &[Fresh, NotProtected, PveConfigReadable, NotPveOwnedVolume];
/// Unmount, rename, and mountpoint changes take storage away: DH-18.
const TAKE_AWAY: &[CheckId] = &[Fresh, NotProtected, PveConfigReadable, NotPveOwnedVolume, NoPveConsumer];

impl ZfsOp {
    pub const ALL: [ZfsOp; 37] = [
        ZfsOp::List,
        ZfsOp::Get,
        ZfsOp::Version,
        ZfsOp::Wait,
        ZfsOp::Userspace,
        ZfsOp::Groupspace,
        ZfsOp::Projectspace,
        ZfsOp::Holds,
        ZfsOp::Diff,
        ZfsOp::Create,
        ZfsOp::CreateVolume,
        ZfsOp::Set,
        ZfsOp::Inherit,
        ZfsOp::Rename,
        ZfsOp::Mount,
        ZfsOp::Unmount,
        ZfsOp::Share,
        ZfsOp::Unshare,
        ZfsOp::Snapshot,
        ZfsOp::Bookmark,
        ZfsOp::Hold,
        ZfsOp::Release,
        ZfsOp::Clone,
        ZfsOp::Promote,
        ZfsOp::Rollback,
        ZfsOp::Send,
        ZfsOp::Receive,
        ZfsOp::Redact,
        ZfsOp::LoadKey,
        ZfsOp::UnloadKey,
        ZfsOp::ChangeKey,
        ZfsOp::Allow,
        ZfsOp::Unallow,
        ZfsOp::Project,
        ZfsOp::Upgrade,
        ZfsOp::Rewrite,
        ZfsOp::Destroy,
    ];

    pub fn operation(self) -> Operation {
        let id = OpId::Zfs(self);
        let op = |name, hazard, needs, does| Operation::new(id, name, hazard, needs, does);
        match self {
            ZfsOp::List => op("zfs.list", Observe, READ, "List datasets, volumes, and snapshots with their space.")
                .lab()
                .simulated()
                .verbs(&["zfs list"]),
            ZfsOp::Get => op("zfs.get", Observe, READ, "Read dataset properties, with local or inherited source.")
                .lab()
                .verbs(&["zfs get"]),
            ZfsOp::Version => op("zfs.version", Observe, READ, "Report the OpenZFS tools and module versions.")
                .lab()
                .verbs(&["zfs version"]),
            ZfsOp::Wait => op("zfs.wait", Observe, READ, "Wait for a dataset's background deletion to finish.")
                .verbs(&["zfs wait"]),
            ZfsOp::Userspace => {
                op("zfs.userspace", Observe, ROOT, "Show space used per user.").verbs(&["zfs userspace"])
            }
            ZfsOp::Groupspace => {
                op("zfs.groupspace", Observe, ROOT, "Show space used per group.").verbs(&["zfs groupspace"])
            }
            ZfsOp::Projectspace => {
                op("zfs.projectspace", Observe, ROOT, "Show space used per project.").verbs(&["zfs projectspace"])
            }
            ZfsOp::Holds => op("zfs.holds", Observe, READ, "List the holds on a snapshot.").verbs(&["zfs holds"]),
            ZfsOp::Diff => {
                op("zfs.diff", Observe, ROOT, "Show what changed between two snapshots.").verbs(&["zfs diff"])
            }
            ZfsOp::Create => {
                op("zfs.create", Reversible, ROOT, "Create a filesystem dataset with a reviewed mountpoint.")
                    .checks(&[Fresh, NotProtected, PveConfigReadable, NameFree, MountpointEmptyUnderRoot])
                    .verify(&[DatasetPresent, DatasetPropertiesMatch])
                    .lab()
                    .simulated()
                    .verbs(&["zfs create"])
            }
            ZfsOp::CreateVolume => op("zfs.create_volume", Reversible, ROOT, "Create a volume of a fixed size.")
                .checks(&[Fresh, NotProtected, PveConfigReadable, NameFree])
                .verify(&[DatasetPresent, DatasetPropertiesMatch]),
            ZfsOp::Set => op("zfs.set", Reversible, ROOT, "Set an allowlisted dataset property.")
                .checks(&[
                    Fresh,
                    NotProtected,
                    PveConfigReadable,
                    NotPveOwnedVolume,
                    NoPveConsumer,
                    PropertyAllowlisted,
                ])
                .verify(&[DatasetPropertiesMatch])
                .verbs(&["zfs set"]),
            ZfsOp::Inherit => op("zfs.inherit", Reversible, ROOT, "Return a dataset property to its inherited value.")
                .checks(&[
                    Fresh,
                    NotProtected,
                    PveConfigReadable,
                    NotPveOwnedVolume,
                    NoPveConsumer,
                    PropertyAllowlisted,
                ])
                .verify(&[DatasetPropertiesMatch])
                .verbs(&["zfs inherit"]),
            ZfsOp::Rename => op("zfs.rename", Reversible, ROOT, "Rename a dataset or snapshot.")
                .checks(&[Fresh, NotProtected, PveConfigReadable, NotPveOwnedVolume, NoPveConsumer, NameFree])
                .verify(&[DatasetPresent])
                .verbs(&["zfs rename"]),
            ZfsOp::Mount => op("zfs.mount", Reversible, ROOT, "Mount one dataset at its mountpoint.")
                .checks(&[Fresh, KeysAvailable, MountpointEmptyUnderRoot])
                .verify(&[MountPresent])
                .verbs(&["zfs mount"]),
            ZfsOp::Unmount => op("zfs.unmount", Reversible, ROOT, "Unmount one dataset.")
                .checks(TAKE_AWAY)
                .verify(&[MountAbsent])
                .verbs(&["zfs unmount"]),
            ZfsOp::Share => op("zfs.share", Reversible, ROOT, "Share a dataset over NFS or SMB as its properties say.")
                .checks(&[Fresh])
                .verify(&[DatasetPropertiesMatch])
                .verbs(&["zfs share"]),
            ZfsOp::Unshare => op("zfs.unshare", Reversible, ROOT, "Stop sharing a dataset.")
                .checks(&[Fresh])
                .verify(&[DatasetPropertiesMatch])
                .verbs(&["zfs unshare"]),
            ZfsOp::Snapshot => op("zfs.snapshot", Reversible, ROOT, "Take a snapshot.")
                .checks(OWNED)
                .verify(&[SnapshotPresent])
                .lab()
                .verbs(&["zfs snapshot"]),
            ZfsOp::Bookmark => op("zfs.bookmark", Reversible, ROOT, "Bookmark a snapshot for later incremental sends.")
                .checks(&[Fresh])
                .verify(&[SnapshotPresent])
                .lab()
                .verbs(&["zfs bookmark"]),
            ZfsOp::Hold => op("zfs.hold", Reversible, ROOT, "Place a hold so a snapshot cannot be destroyed.")
                .checks(&[Fresh])
                .verify(&[HoldsMatch])
                .lab()
                .verbs(&["zfs hold"]),
            ZfsOp::Release => op("zfs.release", Reversible, ROOT, "Release a hold on a snapshot.")
                .checks(&[Fresh])
                .verify(&[HoldsMatch])
                .lab()
                .verbs(&["zfs release"]),
            ZfsOp::Clone => op("zfs.clone", Reversible, ROOT, "Create a writable dataset from a snapshot.")
                .checks(&[Fresh, NotProtected, NameFree])
                .verify(&[DatasetPresent])
                .lab()
                .verbs(&["zfs clone"]),
            ZfsOp::Promote => op("zfs.promote", Reversible, ROOT, "Make a clone independent of its origin.")
                .checks(OWNED)
                .verify(&[DatasetPropertiesMatch])
                .lab()
                .verbs(&["zfs promote"]),
            ZfsOp::Rollback => op(
                "zfs.rollback",
                Destructive,
                ROOT,
                "Return a dataset to a snapshot. Lists newer snapshots and data that would be lost.",
            )
            .scope("everything written after the snapshot")
            .checks(&[Fresh, NotProtected, PveConfigReadable, NotPveOwnedVolume, VictimsListed])
            .verify(&[DatasetPropertiesMatch])
            .lab()
            .verbs(&["zfs rollback"]),
            ZfsOp::Send => op("zfs.send", Reversible, ROOT, "Send a snapshot stream to another local pool.")
                .checks(&[Fresh])
                .verify(&[StreamReceived])
                .lab()
                .verbs(&["zfs send"]),
            ZfsOp::Receive => {
                op("zfs.receive", Reversible, ROOT, "Receive a snapshot stream, including resume and abort.")
                    .checks(&[Fresh, NotProtected, NameFree])
                    .verify(&[StreamReceived])
                    .lab()
                    .verbs(&["zfs receive"])
            }
            ZfsOp::Redact => op("zfs.redact", Reversible, ROOT, "Create a redaction bookmark for a redacted send.")
                .checks(&[Fresh])
                .verify(&[SnapshotPresent])
                .verbs(&["zfs redact"]),
            // Passphrases go by pipe only, never argv: T-44.
            ZfsOp::LoadKey => {
                op("zfs.load_key", Reversible, ROOT, "Load an encryption key. The passphrase goes by pipe only.")
                    .checks(&[Fresh])
                    .verify(&[KeyStatusIs])
                    .verbs(&["zfs load-key"])
            }
            ZfsOp::UnloadKey => op("zfs.unload_key", Reversible, ROOT, "Unload an encryption key.")
                .checks(&[Fresh, NotMounted])
                .verify(&[KeyStatusIs])
                .verbs(&["zfs unload-key"]),
            ZfsOp::ChangeKey => {
                op("zfs.change_key", Reversible, ROOT, "Change an encryption key. The passphrase goes by pipe only.")
                    .checks(&[Fresh, KeysAvailable])
                    .verify(&[KeyStatusIs])
                    .verbs(&["zfs change-key"])
            }
            ZfsOp::Allow => op("zfs.allow", Reversible, ROOT, "Delegate a permission on a dataset.")
                .checks(&[Fresh])
                .verify(&[PermissionsMatch])
                .verbs(&["zfs allow"]),
            ZfsOp::Unallow => op("zfs.unallow", Reversible, ROOT, "Remove a delegated permission.")
                .checks(&[Fresh])
                .verify(&[PermissionsMatch])
                .verbs(&["zfs unallow"]),
            ZfsOp::Project => op("zfs.project", Reversible, ROOT, "Set or clear project IDs on directories.")
                .checks(&[Fresh])
                .verify(&[DatasetPropertiesMatch])
                .verbs(&["zfs project"]),
            ZfsOp::Upgrade => op("zfs.upgrade", OneWay, ROOT, "Upgrade a dataset's on-disk filesystem version.")
                .checks(&[Fresh, NotProtected, PortabilityAnswered])
                .verify(&[DatasetPropertiesMatch])
                .verbs(&["zfs upgrade"]),
            ZfsOp::Rewrite => op(
                "zfs.rewrite",
                OneWay,
                ROOT.zfs_min(2, 4),
                "Rewrite existing files so new properties apply. Snapshots keep the old blocks.",
            )
            .checks(&[Fresh, NotProtected, NotPveOwnedVolume])
            .verify(&[DatasetPropertiesMatch])
            .verbs(&["zfs rewrite"]),
            ZfsOp::Destroy => op(
                "zfs.destroy",
                Destructive,
                ROOT,
                "Destroy a dataset or snapshot, after a dry run. Recursion lists every victim.",
            )
            .checks(&[
                Fresh,
                NotProtected,
                PveConfigReadable,
                NotPveOwnedVolume,
                NoPveConsumer,
                VictimsListed,
                DryRunMatchesPlan,
            ])
            .verify(&[DatasetAbsent])
            .lab()
            .verbs(&["zfs destroy"]),
        }
    }
}
