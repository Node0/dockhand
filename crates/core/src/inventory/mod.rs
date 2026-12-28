//! One inventory graph. Storage dependencies are modelled explicitly: a disk
//! contains partitions, a partition can back an MD slot, an array can back a
//! slot of another array, a ZFS leaf belongs to a vdev and a pool. Spec section 7.
mod consumers;
mod health;
mod protect;

pub use consumers::PoolConsumers;
pub use health::Health;
pub use protect::{ProtectReason, Protection};

use crate::geometry::{DiskGeometry, Extent};
use crate::host::Host;
use crate::ids::{ArrayUuid, DeviceRef, DiskId, Generation, PartId, PoolGuid};
use crate::layout::MdLevel;
use crate::provider::{Provider, ProviderState};
use crate::pve::PveView;
use crate::remedy::Remedy;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Transport {
    Nvme,
    Sata,
    Sas,
    Usb,
    Virtio,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartitionTable {
    None,
    Gpt,
    Mbr,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SigKind {
    Ext4,
    Xfs,
    Vfat,
    Swap,
    LinuxRaidMember,
    ZfsMember,
    LvmPv,
    Other(String),
}

impl SigKind {
    pub fn label(&self) -> &str {
        match self {
            SigKind::Ext4 => "ext4",
            SigKind::Xfs => "xfs",
            SigKind::Vfat => "vfat",
            SigKind::Swap => "swap",
            SigKind::LinuxRaidMember => "MD member",
            SigKind::ZfsMember => "ZFS member",
            SigKind::LvmPv => "LVM PV",
            SigKind::Other(name) => name,
        }
    }
}

/// Without root, signatures are known only as udev last recorded them. Those
/// are labelled "reported by udev", not "probed": E-14.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SigSource {
    ReportedByUdev,
    Probed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Signature {
    pub kind: SigKind,
    pub uuid: Option<String>,
    pub label: Option<String>,
    pub source: SigSource,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PartType {
    LinuxRaid,
    Efi,
    BiosBoot,
    LinuxFilesystem,
    LinuxLvm,
    Zfs,
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Partition {
    pub id: PartId,
    pub kname: String,
    pub number: u32,
    pub extent: Extent,
    pub part_type: PartType,
    pub part_uuid: Option<String>,
    pub signature: Option<Signature>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Disk {
    /// Built from WWN or namespace ID plus serial. Never the kernel name,
    /// which changes when the kernel renumbers drives.
    pub id: DiskId,
    pub kname: String,
    pub model: String,
    pub serial: String,
    pub wwn: Option<String>,
    pub transport: Transport,
    pub geometry: DiskGeometry,
    pub table: PartitionTable,
    pub partitions: Vec<Partition>,
    /// A signature on the whole disk, outside any partition.
    pub signature: Option<Signature>,
    /// The PCI address of the controller, for passthrough resolution (S-14).
    pub pci_address: Option<String>,
    /// The stable path shown in plans, under /dev/disk/by-id.
    pub stable_path: String,
}

impl Disk {
    pub fn is_blank(&self) -> bool {
        self.table == PartitionTable::None && self.partitions.is_empty() && self.signature.is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemberState {
    InSync,
    Faulty,
    Spare,
    Rebuilding,
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MdSlot {
    pub slot: u32,
    /// `None` when the slot's device is gone.
    pub device: Option<DeviceRef>,
    pub state: MemberState,
}

/// What the kernel says about this array alone. For the outer layer of a
/// nested array it is meaningless: E-10. Use `Inventory::array_health`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArrayState {
    Clean,
    Active,
    Degraded,
    Failed,
    Inactive,
    ReadOnly,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MdArray {
    pub uuid: ArrayUuid,
    /// The kernel node, such as `md127`. Arrays are resolved by UUID, never by
    /// their /dev/md name, which can be absent after a successful create: E-4.
    pub kname: String,
    pub name: String,
    pub level: MdLevel,
    pub metadata: String,
    pub chunk_bytes: Option<u64>,
    pub slots: Vec<MdSlot>,
    pub state: ArrayState,
    pub size_bytes: u64,
    pub signature: Option<Signature>,
    pub sync_action: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VdevClass {
    Data,
    Special,
    Dedup,
    Log,
    Cache,
    Spare,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VdevKind {
    Disk,
    Mirror,
    Raidz(u8),
    Draid(u8),
    Other(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum LeafState {
    Online,
    Degraded,
    Faulted,
    Offline,
    Unavail,
    Removed,
    Avail,
    Inuse,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoolLeaf {
    /// The path as `zpool status -P` printed it.
    pub path: String,
    /// The inventory device behind the path, when it could be resolved.
    pub device: Option<DeviceRef>,
    pub state: LeafState,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoolVdev {
    pub class: VdevClass,
    pub kind: VdevKind,
    /// The vdev's own name, such as `mirror-0`.
    pub name: String,
    pub state: LeafState,
    pub leaves: Vec<PoolLeaf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DatasetKind {
    Filesystem,
    Volume,
    Snapshot,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Dataset {
    pub name: String,
    pub kind: DatasetKind,
    /// `None` for `mountpoint=none` and for volumes.
    pub mountpoint: Option<String>,
    pub mounted: bool,
    pub used_bytes: u64,
    pub available_bytes: u64,
    /// A volume that something has open. Export would hang: E-25.
    pub open: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pool {
    pub guid: PoolGuid,
    pub name: String,
    pub state: LeafState,
    pub vdevs: Vec<PoolVdev>,
    /// Raw bytes, including parity. Never shown in one column with usable space.
    pub size_bytes: u64,
    pub allocated_bytes: u64,
    pub free_bytes: u64,
    /// The `compatibility` property, when set (DH-11, E-15).
    pub compatibility: Option<String>,
    pub ashift: Option<u8>,
    pub scan: Option<String>,
    pub datasets: Vec<Dataset>,
}

impl Pool {
    pub fn leaves(&self) -> impl Iterator<Item = &PoolLeaf> {
        self.vdevs.iter().flat_map(|v| v.leaves.iter())
    }

    pub fn has_open_volume(&self) -> bool {
        self.datasets.iter().any(|d| d.open)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VolumeGroup {
    pub name: String,
    pub physical_volumes: Vec<DeviceRef>,
}

/// What a mount or swap sits on. Unknown holders stay visible even when they
/// cannot be managed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockSource {
    Device(DeviceRef),
    Dataset(String),
    LogicalVolume { vg: String },
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mount {
    pub source: BlockSource,
    pub target: String,
    pub fstype: String,
    pub options: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderStatus {
    pub provider: Provider,
    pub state: ProviderState,
    /// What to do when the provider is not usable.
    pub remedy: Option<Remedy>,
}

/// The inventory at one generation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Inventory {
    pub generation: Generation,
    pub host: Host,
    pub disks: Vec<Disk>,
    pub arrays: Vec<MdArray>,
    pub pools: Vec<Pool>,
    pub volume_groups: Vec<VolumeGroup>,
    pub mounts: Vec<Mount>,
    pub swaps: Vec<BlockSource>,
    pub providers: Vec<ProviderStatus>,
    pub pve: PveView,
    /// Pool names the configuration lists as protected, such as the vault.
    pub protected_pools: Vec<String>,
    /// The directory mounts must stay under. Initially /srv.
    pub mount_root: String,
    /// Reasons this view of the host is incomplete. Any entry blocks writes.
    pub incomplete: Vec<String>,
}

impl Inventory {
    pub fn disk(&self, id: &DiskId) -> Option<&Disk> {
        self.disks.iter().find(|d| &d.id == id)
    }

    pub fn partition(&self, id: &PartId) -> Option<(&Disk, &Partition)> {
        self.disks.iter().find_map(|d| d.partitions.iter().find(|p| &p.id == id).map(|p| (d, p)))
    }

    pub fn array(&self, uuid: &ArrayUuid) -> Option<&MdArray> {
        self.arrays.iter().find(|a| &a.uuid == uuid)
    }

    pub fn array_named(&self, name: &str) -> Option<&MdArray> {
        self.arrays.iter().find(|a| a.name == name)
    }

    pub fn pool(&self, guid: PoolGuid) -> Option<&Pool> {
        self.pools.iter().find(|p| p.guid == guid)
    }

    pub fn pool_named(&self, name: &str) -> Option<&Pool> {
        self.pools.iter().find(|p| p.name == name)
    }

    pub fn provider(&self, provider: Provider) -> Option<&ProviderStatus> {
        self.providers.iter().find(|p| p.provider == provider)
    }

    /// The whole disk a device sits on, when it sits on exactly one.
    pub fn parent_disk(&self, device: &DeviceRef) -> Option<&Disk> {
        match device {
            DeviceRef::Disk(id) => self.disk(id),
            DeviceRef::Part(id) => self.partition(id).map(|(disk, _)| disk),
            DeviceRef::Array(_) => None,
        }
    }

    /// A short name the user recognizes: the kernel name for disks and
    /// partitions, the chosen name for arrays.
    pub fn device_label(&self, device: &DeviceRef) -> String {
        match device {
            DeviceRef::Disk(id) => self.disk(id).map_or_else(|| id.0.clone(), |d| d.kname.clone()),
            DeviceRef::Part(id) => self.partition(id).map_or_else(|| id.0.clone(), |(_, p)| p.kname.clone()),
            DeviceRef::Array(uuid) => self.array(uuid).map_or_else(|| uuid.short().to_owned(), |a| a.name.clone()),
        }
    }

    /// The path a plan shows for a device. Arrays are named by kernel node,
    /// which was resolved from the UUID (E-4).
    pub fn device_path(&self, device: &DeviceRef) -> Option<String> {
        match device {
            DeviceRef::Disk(id) => self.disk(id).map(|d| d.stable_path.clone()),
            DeviceRef::Part(id) => {
                self.partition(id).map(|(disk, part)| format!("{}-part{}", disk.stable_path, part.number))
            }
            DeviceRef::Array(uuid) => self.array(uuid).map(|a| format!("/dev/{}", a.kname)),
        }
    }

    pub fn device_size(&self, device: &DeviceRef) -> Option<u64> {
        match device {
            DeviceRef::Disk(id) => self.disk(id).map(|d| d.geometry.size_bytes),
            DeviceRef::Part(id) => {
                self.partition(id).and_then(|(disk, part)| part.extent.bytes(disk.geometry.logical_sector))
            }
            DeviceRef::Array(uuid) => self.array(uuid).map(|a| a.size_bytes),
        }
    }

    pub fn device_signature(&self, device: &DeviceRef) -> Option<&Signature> {
        match device {
            DeviceRef::Disk(id) => self.disk(id)?.signature.as_ref(),
            DeviceRef::Part(id) => self.partition(id)?.1.signature.as_ref(),
            DeviceRef::Array(uuid) => self.array(uuid)?.signature.as_ref(),
        }
    }

    /// The array that holds a device in one of its slots.
    pub fn array_holding(&self, device: &DeviceRef) -> Option<&MdArray> {
        self.arrays.iter().find(|a| a.slots.iter().any(|s| s.device.as_ref() == Some(device)))
    }

    /// The pool that has a device, or a partition of it, as a leaf.
    pub fn pool_holding(&self, device: &DeviceRef) -> Option<&Pool> {
        self.pools.iter().find(|pool| {
            pool.leaves().any(|leaf| match (&leaf.device, device) {
                (Some(leaf_device), device) if leaf_device == device => true,
                // ZFS partitions a whole disk it is given, so the leaf is a partition.
                (Some(DeviceRef::Part(part)), DeviceRef::Disk(disk)) => {
                    self.partition(part).is_some_and(|(parent, _)| &parent.id == disk)
                }
                _ => false,
            })
        })
    }

    pub fn mounts_of(&self, device: &DeviceRef) -> Vec<&Mount> {
        self.mounts.iter().filter(|m| m.source == BlockSource::Device(device.clone())).collect()
    }
}
