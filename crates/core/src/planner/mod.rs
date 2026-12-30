//! The planner absorbs complexity. Geometry, slot order, chunk math, version
//! differences, and prerequisites belong here. Planning never writes.
mod block;
mod md;
mod takeaway;
mod zfs;

pub use block::{MOUNT_OPTIONS, partition_kname};
pub use md::{PROXMOX_MD_NOTICE, spec_label};
pub use zfs::{NOT_PORTABLE_NOTE, PORTABLE_RAIDZ_COST, pool_label};

use crate::diagnostic::{DiagCode, Diagnostic};
use crate::ids::{ArrayUuid, DeviceRef, DiskId, PoolGuid, StableId};
use crate::inventory::Inventory;
use crate::layout::{MdArraySpec, PoolSpec};
use crate::plan::PlanOutcome;
use crate::provider::Provider;
use crate::remedy::Remedy;
use serde::{Deserialize, Serialize};

/// What a format draft points at.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FormatTarget {
    Existing(DeviceRef),
    /// An MD output that is still a draft. No format action can target an
    /// unresolved output, so this always answers with a handoff.
    PendingArray {
        name: String,
    },
}

/// What a new pool is for. Decides whether the Proxmox registration line is
/// shown: open decision 6.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PoolPurpose {
    GuestDisks,
    ThisHostOnly,
}

/// A change to one dataset that takes it away from, or alters it under, its owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DatasetChange {
    Destroy,
    Rename,
    Rollback,
    Snapshot,
    Unmount,
    SetMountpoint,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Intent {
    /// Give each blank disk a GPT and one Linux RAID partition.
    RaidPartitions {
        disks: Vec<DiskId>,
    },
    MdCreate {
        spec: MdArraySpec,
    },
    MdFail {
        array: ArrayUuid,
        member: DeviceRef,
    },
    FsFormat {
        target: FormatTarget,
        label: String,
    },
    FsMount {
        device: DeviceRef,
        mountpoint: String,
    },
    ZpoolCreate {
        spec: PoolSpec,
        /// The child dataset to create, with its mountpoint. The pool root
        /// itself keeps mountpoint=none: DH-20.
        dataset: Option<(String, String)>,
        purpose: PoolPurpose,
        /// The deliberate exception to the uniformity rule (E-11).
        allow_mixed: bool,
    },
    ZpoolExport {
        pool: PoolGuid,
    },
    ZpoolDestroy {
        pool: PoolGuid,
    },
    ZpoolReplace {
        pool: PoolGuid,
        new_disk: DiskId,
    },
    ZpoolRaidzExpand {
        pool: PoolGuid,
        new_disk: DiskId,
    },
    DatasetChange {
        dataset: String,
        change: DatasetChange,
    },
}

/// What to build from three spare NVMe drives for a disposable fast cache.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CacheRecommendation {
    /// A Linux MD RAID 0 of Linux RAID partitions.
    MdRaid0,
    /// A three-disk ZFS stripe: same capacity and exposure as RAID 0, and
    /// Proxmox understands it without an extra package (DH-22).
    ZfsStripe,
}

pub struct Planner;

impl Planner {
    /// On Proxmox VE the recommended cache is a ZFS stripe; elsewhere MD RAID 0. T-63.
    pub fn cache_recommendation(inventory: &Inventory) -> CacheRecommendation {
        if inventory.host.product.is_proxmox() { CacheRecommendation::ZfsStripe } else { CacheRecommendation::MdRaid0 }
    }

    /// Returns `Ready(Plan)`, `Needs(remedies)`, or `Blocked(diagnostics)`.
    pub fn plan(inventory: &Inventory, intent: &Intent) -> PlanOutcome {
        match intent {
            Intent::RaidPartitions { disks } => block::raid_partitions(inventory, disks),
            Intent::MdCreate { spec } => md::create(inventory, spec),
            Intent::MdFail { array, member } => md::fail(inventory, array, member),
            Intent::FsFormat { target, label } => block::format(inventory, target, label),
            Intent::FsMount { device, mountpoint } => block::mount(inventory, device, mountpoint),
            Intent::ZpoolCreate { spec, dataset, purpose, allow_mixed } => {
                zfs::create(inventory, spec, dataset.as_ref(), *purpose, *allow_mixed)
            }
            Intent::ZpoolExport { pool } => takeaway::export(inventory, *pool),
            Intent::ZpoolDestroy { pool } => takeaway::destroy(inventory, *pool),
            Intent::ZpoolReplace { pool, new_disk } => zfs::replace(inventory, *pool, new_disk),
            Intent::ZpoolRaidzExpand { pool, new_disk } => zfs::raidz_expand(inventory, *pool, new_disk),
            Intent::DatasetChange { dataset, change } => takeaway::dataset_change(inventory, dataset, *change),
        }
    }
}

/// Names are validated against a conservative allowlist. No leading dash, no
/// reserved device keywords.
pub(crate) fn check_name(kind: &str, name: &str) -> Option<Diagnostic> {
    const RESERVED: [&str; 12] =
        ["mirror", "raidz", "raidz1", "raidz2", "raidz3", "draid", "spare", "log", "cache", "special", "dedup", "disk"];
    let first_ok = name.chars().next().is_some_and(|c| c.is_ascii_lowercase());
    let rest_ok = name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
    // zpool reads these words as vdev types, so they cannot name a pool or dataset.
    let keyword = matches!(kind, "pool" | "dataset") && RESERVED.contains(&name);
    let kernel_node = name.strip_prefix("md").is_some_and(|rest| rest.chars().all(|c| c.is_ascii_digit()));
    let reserved = keyword || kernel_node;
    if first_ok && rest_ok && name.len() <= 32 && !reserved {
        return None;
    }
    let cause = if reserved {
        format!("\"{name}\" is a reserved word and cannot name a {kind}.")
    } else {
        format!("\"{name}\" is not a valid {kind} name.")
    };
    Some(
        Diagnostic::error(DiagCode::InvalidName, cause)
            .with_advice("Use a lowercase letter first, then lowercase letters, digits, - or _, up to 32 characters."),
    )
}

/// The remedy for a provider that is not ready, as a `Needs` outcome.
pub(crate) fn provider_needs(inventory: &Inventory, provider: Provider) -> Option<PlanOutcome> {
    let status = inventory.provider(provider)?;
    if status.state.is_usable() {
        return None;
    }
    let remedy = status.remedy.clone().unwrap_or(Remedy::NoneAvailable {
        because: format!("{} is not ready, and no remedy is known for this host.", provider.display_name()),
    });
    Some(PlanOutcome::Needs {
        because: format!("{} is not ready on this host.", provider.display_name()),
        remedies: vec![remedy],
    })
}

pub(crate) fn fingerprints(
    inventory: &Inventory,
    devices: impl IntoIterator<Item = DeviceRef>,
) -> Vec<(StableId, String)> {
    devices
        .into_iter()
        .filter_map(|device| {
            let id = StableId::Device(device);
            inventory.fingerprint(&id).map(|print| (id, print))
        })
        .collect()
}

/// `524288` as `512K`, `1572864` as `1.5M`. For plan hints.
pub fn short_bytes(bytes: u64) -> String {
    const UNITS: [(&str, u64); 4] = [("T", 1 << 40), ("G", 1 << 30), ("M", 1 << 20), ("K", 1 << 10)];
    for (unit, size) in UNITS {
        if bytes >= size {
            let whole = bytes / size;
            let tenths = (bytes % size) * 10 / size;
            return if tenths == 0 { format!("{whole}{unit}") } else { format!("{whole}.{tenths}{unit}") };
        }
    }
    format!("{bytes}B")
}

/// `2000398934016` as `1.82 TiB`. For tables.
pub fn human_bytes(bytes: u64) -> String {
    const UNITS: [(&str, u64); 4] = [("TiB", 1 << 40), ("GiB", 1 << 30), ("MiB", 1 << 20), ("KiB", 1 << 10)];
    for (unit, size) in UNITS {
        if bytes >= size {
            let hundredths = ((u128::from(bytes) * 100 + u128::from(size) / 2) / u128::from(size)) as u64;
            return format!("{}.{:02} {unit}", hundredths / 100, hundredths % 100);
        }
    }
    format!("{bytes} B")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_the_allowlist() {
        assert!(check_name("array", "cache").is_none());
        assert!(check_name("array", "fifty-l0").is_none());
        for bad in ["-rf", "Cache", "", "md127", "a b", "tank;rm"] {
            assert!(check_name("array", bad).is_some(), "{bad:?} must be refused");
        }
        assert!(check_name("pool", "mirror").is_some());
        assert!(check_name("pool", "cache").is_some());
    }

    #[test]
    fn byte_formats() {
        assert_eq!(short_bytes(524_288), "512K");
        assert_eq!(short_bytes(1_572_864), "1.5M");
        assert_eq!(short_bytes(131_072), "128K");
        assert_eq!(human_bytes(2_000_398_934_016), "1.82 TiB");
    }
}
