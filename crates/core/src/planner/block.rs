//! Partition and filesystem planning.
use super::{fingerprints, human_bytes, short_bytes};
use crate::catalog::{FsOp, GptOp, OpId};
use crate::diagnostic::{DiagCode, Diagnostic};
use crate::geometry::LINUX_RAID_TYPE_GUID;
use crate::ids::{DeviceRef, DiskId, StableId};
use crate::inventory::{Health, Inventory, PartitionTable, SigKind};
use crate::plan::{Action, Plan, PlanOutcome, Step};
use crate::planner::FormatTarget;
use crate::remedy::{Manager, Predicate, Remedy};

/// A distinct GUID per disk and per partition. Derived from the disk identity
/// and the generation so that a plan is reproducible; the live writer must
/// draw these from the system's random source instead (see working notes).
fn derived_guid(disk: &DiskId, generation: u64, salt: u64) -> String {
    let mut words = [0u64; 2];
    for (index, word) in words.iter_mut().enumerate() {
        let seed = format!("{}/{generation}/{salt}/{index}", disk.0);
        *word = seed.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    }
    let (a, b) = (words[0], words[1]);
    // Version 4, variant 1, as GPT expects of a random GUID.
    format!(
        "{:08X}-{:04X}-4{:03X}-{:04X}-{:012X}",
        a >> 32,
        (a >> 16) & 0xffff,
        a & 0xfff,
        0x8000 | (b >> 48) & 0x3fff,
        b & 0xffff_ffff_ffff
    )
}

pub(super) fn raid_partitions(inventory: &Inventory, disks: &[DiskId]) -> PlanOutcome {
    let mut problems = Vec::new();
    let mut steps = Vec::new();
    for (index, id) in disks.iter().enumerate() {
        if disks[..index].contains(id) {
            problems.push(Diagnostic::error(DiagCode::InvalidGeometry, format!("Disk {id} was chosen twice.")));
            continue;
        }
        let blockers = inventory.disk_blockers(id);
        if !blockers.is_empty() {
            problems.extend(blockers);
            continue;
        }
        let Some(disk) = inventory.disk(id) else {
            continue;
        };
        // First live scope: blank disks. Existing partitions are never moved or removed.
        if !disk.is_blank() {
            let what = match (&disk.signature, disk.table) {
                (Some(signature), _) => format!("a {} signature", signature.kind.label()),
                (None, PartitionTable::None) => "partitions".to_owned(),
                (None, _) => "a partition table".to_owned(),
            };
            problems.push(
                Diagnostic::error(DiagCode::AmbiguousSignature, format!("{} is not blank: it has {what}.", disk.kname))
                    .with_advice("A signature-free probe does not prove a disk holds nothing of value. Only blank disks are initialized."),
            );
            continue;
        }
        let extent = match disk.geometry.raid_member_extent() {
            Ok(extent) => extent,
            Err(error) => {
                problems.push(Diagnostic::error(
                    DiagCode::InvalidGeometry,
                    format!("{} has geometry Dockhand cannot partition safely: {error:?}.", disk.kname),
                ));
                continue;
            }
        };
        let logical = disk.geometry.logical_sector;
        let generation = inventory.generation.0;
        steps.push(Step {
            op: OpId::Gpt(GptOp::Initialize),
            targets: vec![disk.kname.clone()],
            does: format!("write a new, empty GPT to blank disk {}", disk.kname),
            why: format!(
                "{} logical / {} physical sectors, {} sectors in all; both GPT copies are reserved",
                logical,
                disk.geometry.physical_sector,
                disk.geometry.total_sectors().unwrap_or(0)
            ),
            verify: "both GPT copies re-read with valid CRCs, protective MBR present".to_owned(),
            action: Action::GptInitialize {
                disk: id.clone(),
                path: disk.stable_path.clone(),
                disk_guid: derived_guid(id, generation, 0),
                geometry: disk.geometry,
            },
            origin: "partition.disks",
        });
        steps.push(Step {
            op: OpId::Gpt(GptOp::AddPartition),
            targets: vec![disk.kname.clone()],
            does: format!("add one Linux RAID partition spanning the aligned usable region of {}", disk.kname),
            why: format!(
                "starts at 1 MiB (LBA {}), ends on a 1 MiB boundary (LBA {}) leaving 1 MiB free so a slightly smaller replacement still fits; {}",
                extent.first_lba,
                extent.last_lba,
                human_bytes(extent.bytes(logical).unwrap_or(0))
            ),
            verify: format!("both GPT copies re-read with valid CRCs, kernel node {} present", partition_kname(&disk.kname, 1)),
            action: Action::GptAddPartition {
                disk: id.clone(),
                path: disk.stable_path.clone(),
                number: 1,
                extent,
                type_guid: LINUX_RAID_TYPE_GUID.to_owned(),
                part_guid: derived_guid(id, generation, 1),
                label: "Linux RAID".to_owned(),
            },
            origin: "partition.extent",
        });
    }
    if disks.is_empty() {
        problems.push(Diagnostic::error(DiagCode::LayoutTooFew, "No disk is selected."));
    }
    if !problems.is_empty() {
        return PlanOutcome::Blocked { diagnostics: problems };
    }
    PlanOutcome::Ready(Box::new(Plan {
        title: format!(
            "partition {} blank disk{} for Linux RAID",
            disks.len(),
            if disks.len() == 1 { "" } else { "s" }
        ),
        summary: Some(
            "each disk is written separately and has its own outcome; a failure after one disk skips the rest"
                .to_owned(),
        ),
        generation: inventory.generation,
        steps,
        notices: Vec::new(),
        acknowledgements: Vec::new(),
        afterward: Vec::new(),
        fingerprints: fingerprints(inventory, disks.iter().cloned().map(DeviceRef::Disk)),
    }))
}

/// `nvme0n1` + 1 is `nvme0n1p1`; `sda` + 1 is `sda1`.
pub fn partition_kname(disk_kname: &str, number: u32) -> String {
    if disk_kname.ends_with(|c: char| c.is_ascii_digit()) {
        format!("{disk_kname}p{number}")
    } else {
        format!("{disk_kname}{number}")
    }
}

fn check_label(label: &str) -> Option<Diagnostic> {
    let ok = !label.is_empty()
        && label.len() <= 16
        && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && !label.starts_with('-');
    (!ok).then(|| {
        Diagnostic::error(DiagCode::InvalidName, format!("\"{label}\" is not a valid ext4 label."))
            .with_advice("Use 1 to 16 letters, digits, - or _, not starting with a dash.")
    })
}

pub(super) fn format(inventory: &Inventory, target: &FormatTarget, label: &str) -> PlanOutcome {
    let device = match target {
        // No format action can target an unresolved output.
        FormatTarget::PendingArray { name } => {
            return PlanOutcome::Needs {
                because: format!("/dev/md/{name} has no verified block device yet."),
                remedies: vec![Remedy::GoTo {
                    manager: Manager::Mdadm,
                    predicate: Predicate::VerifiedArray,
                    targets: Vec::new(),
                }],
            };
        }
        FormatTarget::Existing(device) => device,
    };
    let name = inventory.device_label(device);
    let Some(path) = inventory.device_path(device) else {
        return PlanOutcome::blocked(Diagnostic::error(
            DiagCode::IdentityChanged,
            format!("{name} is no longer in the inventory."),
        ));
    };
    // A member goes to its owner for inspection. No automatic dismantling or wipe.
    if let Some(array) = inventory.array_holding(device) {
        return PlanOutcome::Needs {
            because: format!("{name} is a member of array \"{}\". Members are never formatted.", array.name),
            remedies: vec![Remedy::GoTo {
                manager: Manager::Mdadm,
                predicate: Predicate::VerifiedArray,
                targets: vec![StableId::Device(DeviceRef::Array(array.uuid.clone()))],
            }],
        };
    }
    if let Some(pool) = inventory.pool_holding(device) {
        return PlanOutcome::Needs {
            because: format!("{name} belongs to pool {}. Never route a pool member through mkfs.", pool.name),
            remedies: vec![Remedy::GoTo {
                manager: Manager::Zfs,
                predicate: Predicate::ProviderReady,
                targets: vec![StableId::Pool(pool.guid)],
            }],
        };
    }
    let mut problems: Vec<Diagnostic> = check_label(label).into_iter().collect();
    if let Some(block) = inventory.pve_write_block() {
        problems.push(block);
    }
    match device {
        DeviceRef::Disk(_) => problems.push(
            Diagnostic::error(DiagCode::InvalidGeometry, format!("{name} is a whole disk."))
                .with_advice("Format a partition or an assembled array. A blank disk needs an extent first, in the Partition Manager."),
        ),
        DeviceRef::Part(part) => {
            if let Some((disk, _)) = inventory.partition(part) {
                problems.extend(inventory.disk_blockers(&disk.id).into_iter().filter(|d| d.code != DiagCode::InUse));
            }
        }
        DeviceRef::Array(uuid) => {
            // Composite health, never the outer array's own word: E-10.
            if inventory.array_health(uuid) != Health::Healthy {
                problems.push(Diagnostic::error(DiagCode::InUse, format!("Array \"{name}\" is not healthy, so it is not formatted.")));
            }
        }
    }
    if !inventory.mounts_of(device).is_empty() {
        problems.push(Diagnostic::error(DiagCode::InUse, format!("{name} is mounted.")));
    }
    if let Some(signature) = inventory.device_signature(device) {
        let kind = signature.kind.label().to_owned();
        let advice = match signature.kind {
            SigKind::Ext4 | SigKind::Xfs => {
                "It already holds a filesystem. Mount it instead, or clear the signature as its own reviewed operation."
            }
            _ => {
                "Clearing a stale signature is its own destructive operation, fs.clear_signature. It is never implied by Format."
            }
        };
        problems.push(
            Diagnostic::error(DiagCode::AmbiguousSignature, format!("{name} already carries a {kind} signature."))
                .with_advice(advice),
        );
    }
    if !problems.is_empty() {
        return PlanOutcome::Blocked { diagnostics: problems };
    }
    // mkfs picks stride and stripe width up from the block device (E-7). Show
    // what it will choose, and verify it afterward.
    let geometry = match device {
        DeviceRef::Array(uuid) => inventory.array(uuid).and_then(|a| {
            let chunk = a.chunk_bytes?;
            let data = a.level.data_slots(a.slots.len() as u32);
            Some((chunk, data))
        }),
        _ => None,
    };
    let why = match geometry {
        Some((chunk, data)) => format!(
            "mkfs reads the array geometry: stride {} blocks ({} chunk), stripe width {} blocks ({} x {data} data slots)",
            chunk / 4096,
            short_bytes(chunk),
            chunk / 4096 * u64::from(data),
            short_bytes(chunk)
        ),
        None => "a standalone partition has no stripe geometry".to_owned(),
    };
    let size = inventory.device_size(device).unwrap_or(0);
    PlanOutcome::Ready(Box::new(Plan {
        title: format!("format {name} as ext4 \"{label}\"  {}", human_bytes(size)),
        summary: Some("mounting is a separate review; this plan only creates the filesystem".to_owned()),
        generation: inventory.generation,
        steps: vec![Step {
            op: OpId::Fs(FsOp::FormatExt4),
            targets: vec![name.clone()],
            does: format!("create an ext4 filesystem labelled {label} on {name}; no member is formatted"),
            why,
            verify: "probe again, capture the new filesystem UUID, stride and stripe width match the array".to_owned(),
            action: Action::MkfsExt4 { device: device.clone(), path, label: label.to_owned() },
            origin: "filesystem.label",
        }],
        notices: Vec::new(),
        acknowledgements: Vec::new(),
        afterward: Vec::new(),
        fingerprints: fingerprints(inventory, [device.clone()]),
    }))
}

/// Safe options, displayed before approval.
pub const MOUNT_OPTIONS: &str = "nodev,nosuid,noexec";

pub(super) fn mount(inventory: &Inventory, device: &DeviceRef, mountpoint: &str) -> PlanOutcome {
    let name = inventory.device_label(device);
    let Some(path) = inventory.device_path(device) else {
        return PlanOutcome::blocked(Diagnostic::error(
            DiagCode::IdentityChanged,
            format!("{name} is no longer in the inventory."),
        ));
    };
    let mut problems = Vec::new();
    let root = inventory.mount_root.trim_end_matches('/');
    // Only under the configured local root, with no traversal.
    let inside = mountpoint.strip_prefix(root).is_some_and(|rest| rest.starts_with('/') && rest.len() > 1);
    let clean = mountpoint.split('/').skip(1).all(|part| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && part.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    });
    if !inside || !clean {
        problems.push(
            Diagnostic::error(DiagCode::InvalidName, format!("{mountpoint} is not a plain directory under {root}."))
                .with_advice(format!(
                    "Mounts stay under {root}, with no .. and no symlink traversal. Try {root}/{name}."
                )),
        );
    }
    if inventory.mounts.iter().any(|m| m.target == mountpoint) {
        problems.push(Diagnostic::error(DiagCode::InUse, format!("Something is already mounted at {mountpoint}.")));
    }
    if !inventory.mounts_of(device).is_empty() {
        problems.push(Diagnostic::error(DiagCode::InUse, format!("{name} is already mounted.")));
    }
    match inventory.device_signature(device).map(|s| &s.kind) {
        Some(SigKind::Ext4 | SigKind::Xfs) => {}
        Some(other) => problems.push(Diagnostic::error(
            DiagCode::AmbiguousSignature,
            format!("{name} holds {}, not a filesystem Dockhand mounts.", other.label()),
        )),
        None => {
            return PlanOutcome::Needs {
                because: format!("{name} has no filesystem yet."),
                remedies: vec![Remedy::GoTo {
                    manager: Manager::Filesystem,
                    predicate: Predicate::VerifiedFilesystem,
                    targets: vec![StableId::Device(device.clone())],
                }],
            };
        }
    }
    if let Some(block) = inventory.pve_write_block() {
        problems.push(block);
    }
    if !problems.is_empty() {
        return PlanOutcome::Blocked { diagnostics: problems };
    }
    PlanOutcome::Ready(Box::new(Plan {
        title: format!("mount {name} at {mountpoint}"),
        summary: Some("a session mount: it does not survive a reboot, and Dockhand does not edit fstab".to_owned()),
        generation: inventory.generation,
        steps: vec![Step {
            op: OpId::Fs(FsOp::Mount),
            targets: vec![name.clone()],
            does: format!("mount the filesystem on {name} at {mountpoint}"),
            why: format!(
                "{mountpoint} is an empty directory under {root}; options {MOUNT_OPTIONS} are the safe defaults"
            ),
            verify: format!("exactly one mount at {mountpoint}, on this filesystem"),
            action: Action::Mount {
                device: device.clone(),
                path,
                mountpoint: mountpoint.to_owned(),
                options: MOUNT_OPTIONS.to_owned(),
            },
            origin: "filesystem.mountpoint",
        }],
        notices: Vec::new(),
        acknowledgements: Vec::new(),
        afterward: vec![crate::plan::Afterward {
            title: "to mount at boot, add this line to /etc/fstab yourself".to_owned(),
            lines: vec![format!("UUID=<filesystem uuid>  {mountpoint}  ext4  {MOUNT_OPTIONS},nofail  0  2")],
            grade: None,
        }],
        fingerprints: fingerprints(inventory, [device.clone()]),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn derived_guids_are_distinct_and_well_formed() {
        let a = derived_guid(&DiskId("disk-a".into()), 42, 0);
        let b = derived_guid(&DiskId("disk-a".into()), 42, 1);
        let c = derived_guid(&DiskId("disk-b".into()), 42, 0);
        assert!(a != b && a != c && b != c);
        assert_eq!(a.len(), 36);
        assert_eq!(a.as_bytes()[14], b'4');
        assert!(matches!(a.as_bytes()[19], b'8' | b'9' | b'A' | b'B'));
    }

    #[test]
    fn partition_names_follow_the_kernel() {
        assert_eq!(partition_kname("nvme0n1", 1), "nvme0n1p1");
        assert_eq!(partition_kname("sda", 2), "sda2");
    }
}
