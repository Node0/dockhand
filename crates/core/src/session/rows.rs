//! The list each manager shows. Rows are computed from the inventory and the
//! draft; observed and pending states are labelled separately.
use super::Session;
use crate::diagnostic::DiagCode;
use crate::ids::{DeviceRef, DiskId, PoolGuid};
use crate::inventory::{DatasetKind, Inventory, PartType, PartitionTable};
use crate::planner::{FormatTarget, human_bytes};
use crate::remedy::Manager;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RowTarget {
    Disk(DiskId),
    Device(DeviceRef),
    /// An MD output that exists only as a draft.
    PendingArray(String),
    Pool(PoolGuid),
    Dataset(String),
}

/// Locked, dirty, stale, and failed are shown as text and symbols, not color alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RowState {
    /// Can be chosen for the current draft.
    Free,
    /// Checked, at this position in the draft (a slot number for MD).
    Checked(usize),
    /// Cannot be chosen. The reason is one short word plus a full sentence.
    Locked { word: String, reason: String },
    /// Exists only in a draft.
    Pending,
    /// An existing object shown for inspection.
    Observed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    pub target: RowTarget,
    /// DEVICE, SIZE, then two manager-specific columns.
    pub cells: [String; 4],
    pub state: RowState,
}

impl Row {
    pub fn is_selectable(&self) -> bool {
        matches!(self.state, RowState::Free | RowState::Checked(_))
    }
}

/// One short word for why a disk is locked, from the first blocker.
fn lock_word(code: DiagCode) -> &'static str {
    match code {
        DiagCode::BootDisk => "boot",
        DiagCode::Protected => "protected",
        DiagCode::DevicePassedThrough => "guest",
        DiagCode::PveConfigUnreadable => "needs root",
        DiagCode::InUse => "in use",
        _ => "locked",
    }
}

fn disk_lock(inventory: &Inventory, id: &DiskId) -> Option<RowState> {
    let blockers = inventory.disk_blockers(id);
    // The most specific reason first: a boot disk is also "in use".
    let first = blockers.iter().find(|d| d.code != DiagCode::PveConfigUnreadable).or(blockers.first())?;
    Some(RowState::Locked { word: lock_word(first.code).to_owned(), reason: first.cause.clone() })
}

impl Session {
    pub fn rows(&self, inventory: &Inventory) -> Vec<Row> {
        match self.active {
            Manager::Partition => self.partition_rows(inventory),
            Manager::Filesystem => self.filesystem_rows(inventory),
            Manager::Mdadm => self.md_rows(inventory),
            Manager::Zfs => self.zfs_rows(inventory),
        }
    }

    pub fn current_row(&self, inventory: &Inventory) -> Option<Row> {
        self.rows(inventory).into_iter().nth(self.cursor())
    }

    fn partition_rows(&self, inventory: &Inventory) -> Vec<Row> {
        inventory
            .disks
            .iter()
            .map(|disk| {
                let table = match disk.table {
                    PartitionTable::None => "none",
                    PartitionTable::Gpt => "GPT",
                    PartitionTable::Mbr => "MBR",
                    PartitionTable::Unknown => "unknown",
                };
                let staged = self.partition.staged.iter().position(|d| d == &disk.id);
                let (state, role) = match (staged, disk_lock(inventory, &disk.id)) {
                    (Some(index), _) => (RowState::Checked(index), "GPT + Linux RAID, staged".to_owned()),
                    (None, Some(lock)) => (lock, String::new()),
                    (None, None) if disk.is_blank() => (RowState::Free, "blank".to_owned()),
                    (None, None) => (
                        RowState::Locked { word: "has data".into(), reason: format!("{} is not blank.", disk.kname) },
                        format!("{} partition(s)", disk.partitions.len()),
                    ),
                };
                Row {
                    target: RowTarget::Disk(disk.id.clone()),
                    cells: [disk.kname.clone(), human_bytes(disk.geometry.size_bytes), table.to_owned(), role],
                    state,
                }
            })
            .collect()
    }

    /// The pending MD output, when the MD draft would produce one.
    pub fn pending_array(&self, inventory: &Inventory) -> Option<String> {
        let drafted =
            !self.md.checked.is_empty() || matches!(&self.filesystem.target, Some(FormatTarget::PendingArray { .. }));
        (drafted && inventory.array_named(&self.md.name).is_none()).then(|| self.md.name.clone())
    }

    fn filesystem_rows(&self, inventory: &Inventory) -> Vec<Row> {
        let mut rows = Vec::new();
        if let Some(name) = self.pending_array(inventory) {
            rows.push(Row {
                target: RowTarget::PendingArray(name.clone()),
                cells: [format!("md/{name}"), "pending".into(), "no filesystem".into(), String::new()],
                state: RowState::Pending,
            });
        }
        let mounted_at =
            |device: &DeviceRef| inventory.mounts_of(device).first().map(|m| m.target.clone()).unwrap_or_default();
        for array in &inventory.arrays {
            let device = DeviceRef::Array(array.uuid.clone());
            // A leg belongs to its outer array, and is not a volume.
            if inventory.array_holding(&device).is_some() {
                continue;
            }
            let kind = array.signature.as_ref().map_or("no filesystem", |s| s.kind.label()).to_owned();
            rows.push(Row {
                cells: [format!("md/{}", array.name), human_bytes(array.size_bytes), kind, mounted_at(&device)],
                target: RowTarget::Device(device),
                state: RowState::Observed,
            });
        }
        for disk in &inventory.disks {
            for part in &disk.partitions {
                let device = DeviceRef::Part(part.id.clone());
                let size = part.extent.bytes(disk.geometry.logical_sector).unwrap_or(0);
                let kind = part.signature.as_ref().map_or("no filesystem", |s| s.kind.label()).to_owned();
                rows.push(Row {
                    cells: [part.kname.clone(), human_bytes(size), kind, mounted_at(&device)],
                    target: RowTarget::Device(device),
                    state: RowState::Observed,
                });
            }
        }
        for dataset in inventory.pools.iter().flat_map(|p| &p.datasets).filter(|d| d.kind == DatasetKind::Filesystem) {
            rows.push(Row {
                target: RowTarget::Dataset(dataset.name.clone()),
                cells: [
                    dataset.name.clone(),
                    human_bytes(dataset.used_bytes),
                    "zfs".into(),
                    dataset.mountpoint.clone().unwrap_or_else(|| "none".into()),
                ],
                state: RowState::Observed,
            });
        }
        rows
    }

    fn md_rows(&self, inventory: &Inventory) -> Vec<Row> {
        let mut rows = Vec::new();
        let slot = |device: &DeviceRef| self.md.checked.iter().position(|d| d == device);
        for disk in &inventory.disks {
            let whole = DeviceRef::Disk(disk.id.clone());
            let lock = disk_lock(inventory, &disk.id);
            let raid_parts: Vec<_> = disk.partitions.iter().filter(|p| p.part_type == PartType::LinuxRaid).collect();
            if raid_parts.is_empty() {
                // A blank disk is a candidate that still needs its partition.
                let (state, role) = match (slot(&whole), lock) {
                    (Some(index), _) => (RowState::Checked(index), format!("slot {index}, needs partition")),
                    (None, Some(lock)) => (lock, String::new()),
                    (None, None) if disk.is_blank() => (RowState::Free, "blank, needs partition".to_owned()),
                    (None, None) => continue,
                };
                rows.push(Row {
                    target: RowTarget::Device(whole),
                    cells: [disk.kname.clone(), human_bytes(disk.geometry.size_bytes), disk.serial.clone(), role],
                    state,
                });
                continue;
            }
            for part in raid_parts {
                let device = DeviceRef::Part(part.id.clone());
                let size = part.extent.bytes(disk.geometry.logical_sector).unwrap_or(0);
                let (state, role) = match (slot(&device), inventory.array_holding(&device), &part.signature) {
                    (Some(index), _, _) => (RowState::Checked(index), format!("slot {index}")),
                    (None, Some(array), _) => (
                        RowState::Locked {
                            word: "member".into(),
                            reason: format!("{} is a member of array \"{}\".", part.kname, array.name),
                        },
                        format!("in {}", array.name),
                    ),
                    (None, None, Some(signature)) => (
                        RowState::Locked {
                            word: "signature".into(),
                            reason: format!("{} already carries a {} signature.", part.kname, signature.kind.label()),
                        },
                        signature.kind.label().to_owned(),
                    ),
                    (None, None, None) => (RowState::Free, "clean".to_owned()),
                };
                rows.push(Row {
                    target: RowTarget::Device(device),
                    cells: [part.kname.clone(), human_bytes(size), disk.serial.clone(), role],
                    state,
                });
            }
        }
        for array in &inventory.arrays {
            let health = inventory.array_health(&array.uuid);
            rows.push(Row {
                target: RowTarget::Device(DeviceRef::Array(array.uuid.clone())),
                cells: [
                    format!("md/{}", array.name),
                    human_bytes(array.size_bytes),
                    format!("{} x{}", array.level.display_name(), array.slots.len()),
                    // Computed from the leaves, never read from the outer array: DH-9.
                    health.label().to_owned(),
                ],
                state: RowState::Observed,
            });
        }
        rows
    }

    fn zfs_rows(&self, inventory: &Inventory) -> Vec<Row> {
        let mut rows = Vec::new();
        for disk in &inventory.disks {
            let checked = self.zfs.checked.iter().position(|d| d == &disk.id);
            let (state, role) = match (checked, disk_lock(inventory, &disk.id)) {
                (Some(index), _) => (RowState::Checked(index), format!("disk {index}")),
                (None, Some(lock)) => (lock, String::new()),
                (None, None) if disk.is_blank() => (RowState::Free, "blank".to_owned()),
                (None, None) => (
                    RowState::Locked { word: "has data".into(), reason: format!("{} is not blank.", disk.kname) },
                    String::new(),
                ),
            };
            rows.push(Row {
                target: RowTarget::Disk(disk.id.clone()),
                cells: [disk.kname.clone(), human_bytes(disk.geometry.size_bytes), disk.serial.clone(), role],
                state,
            });
        }
        for pool in &inventory.pools {
            // Raw pool allocation is shown separately from dataset space.
            rows.push(Row {
                target: RowTarget::Pool(pool.guid),
                cells: [
                    format!("pool {}", pool.name),
                    format!("{} raw", human_bytes(pool.size_bytes)),
                    format!("{} vdev(s)", pool.vdevs.len()),
                    format!("{:?}", pool.state).to_uppercase(),
                ],
                state: RowState::Observed,
            });
            for dataset in &pool.datasets {
                rows.push(Row {
                    target: RowTarget::Dataset(dataset.name.clone()),
                    cells: [
                        format!("  {}", dataset.name),
                        format!("{} used", human_bytes(dataset.used_bytes)),
                        dataset.mountpoint.clone().unwrap_or_else(|| "none".into()),
                        if dataset.open { "open".into() } else { String::new() },
                    ],
                    state: RowState::Observed,
                });
            }
        }
        rows
    }
}
