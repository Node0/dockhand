//! Boot and system disk protection. Protection follows what the system uses,
//! never what kind of device it is: DH-21. Transport, size, model, and kernel
//! name are not evidence.
use super::{BlockSource, Inventory, PartType};
use crate::ids::{DeviceRef, DiskId};
use crate::pve::PveView;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProtectReason {
    /// Backs the filesystem mounted at this path: `/`, `/boot`, or an EFI mount.
    BacksMount(String),
    /// Carries an EFI system partition, mounted or not.
    EfiPartition,
    ActiveSwap,
    /// Carries a partition named in Proxmox's boot partition list: S-12.
    PveBootPartition,
    /// Belongs to the pool that holds the running root filesystem.
    RootPool(String),
    /// Belongs to a pool the configuration lists as protected.
    ProtectedPool(String),
}

impl ProtectReason {
    pub fn explain(&self) -> String {
        match self {
            ProtectReason::BacksMount(path) => format!("backs the filesystem mounted at {path}"),
            ProtectReason::EfiPartition => "carries an EFI system partition".to_owned(),
            ProtectReason::ActiveSwap => "backs active swap".to_owned(),
            ProtectReason::PveBootPartition => "carries a partition in Proxmox's boot partition list".to_owned(),
            ProtectReason::RootPool(pool) => {
                format!("belongs to pool {pool}, which holds the running system")
            }
            ProtectReason::ProtectedPool(pool) => format!("belongs to protected pool {pool}"),
        }
    }

    /// System reasons report BOOT_DISK; a configured pool reports PROTECTED.
    pub fn is_system(&self) -> bool {
        !matches!(self, ProtectReason::ProtectedPool(_))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Protection {
    pub disks: BTreeMap<DiskId, Vec<ProtectReason>>,
    /// Pool names that allow no mutation by default.
    pub pools: Vec<String>,
    /// Set when the chain from the root filesystem to a physical disk could
    /// not be followed to its end. Then no disk on the host is eligible.
    pub chain_broken: Option<String>,
}

impl Protection {
    pub fn reasons(&self, disk: &DiskId) -> &[ProtectReason] {
        self.disks.get(disk).map_or(&[], Vec::as_slice)
    }

    pub fn is_protected(&self, disk: &DiskId) -> bool {
        self.chain_broken.is_some() || self.disks.contains_key(disk)
    }

    fn add(&mut self, disks: Vec<DiskId>, reason: ProtectReason) {
        for disk in disks {
            let reasons = self.disks.entry(disk).or_default();
            if !reasons.contains(&reason) {
                reasons.push(reason.clone());
            }
        }
    }
}

const SYSTEM_MOUNTS: [&str; 4] = ["/", "/boot", "/boot/efi", "/efi"];

impl Inventory {
    /// Every physical disk under a block source, through any chain of
    /// partition, LVM, MD, or ZFS. `Err` names the link that could not be followed.
    pub fn backing_disks(&self, source: &BlockSource) -> Result<Vec<DiskId>, String> {
        match source {
            BlockSource::Device(device) => self.backing_disks_of_device(device, 0),
            BlockSource::Dataset(name) => {
                let pool_name = name.split('/').next().unwrap_or(name);
                let pool =
                    self.pool_named(pool_name).ok_or_else(|| format!("pool {pool_name} is not in the inventory"))?;
                let mut out = Vec::new();
                for leaf in pool.leaves() {
                    let device = leaf
                        .device
                        .as_ref()
                        .ok_or_else(|| format!("leaf {} of pool {pool_name} is not a known device", leaf.path))?;
                    out.extend(self.backing_disks_of_device(device, 0)?);
                }
                Ok(out)
            }
            BlockSource::LogicalVolume { vg } => {
                let group = self
                    .volume_groups
                    .iter()
                    .find(|g| &g.name == vg)
                    .ok_or_else(|| format!("volume group {vg} is not in the inventory"))?;
                let mut out = Vec::new();
                for pv in &group.physical_volumes {
                    out.extend(self.backing_disks_of_device(pv, 0)?);
                }
                Ok(out)
            }
            BlockSource::Unknown(what) => Err(format!("{what} is not a device Dockhand can follow")),
        }
    }

    fn backing_disks_of_device(&self, device: &DeviceRef, depth: u8) -> Result<Vec<DiskId>, String> {
        if depth > 4 {
            return Err("the device chain is too deep to follow".to_owned());
        }
        match device {
            DeviceRef::Disk(id) => {
                self.disk(id).map(|d| vec![d.id.clone()]).ok_or_else(|| format!("disk {id} is not in the inventory"))
            }
            DeviceRef::Part(id) => self
                .partition(id)
                .map(|(disk, _)| vec![disk.id.clone()])
                .ok_or_else(|| format!("partition {id} is not in the inventory")),
            DeviceRef::Array(uuid) => {
                let array =
                    self.array(uuid).ok_or_else(|| format!("array {} is not in the inventory", uuid.short()))?;
                let mut out = Vec::new();
                for slot in &array.slots {
                    if let Some(member) = &slot.device {
                        out.extend(self.backing_disks_of_device(member, depth + 1)?);
                    }
                }
                Ok(out)
            }
        }
    }

    /// Which disks and pools the system depends on.
    pub fn protection(&self) -> Protection {
        let mut protection = Protection::default();
        let mut root_seen = false;
        for mount in &self.mounts {
            if !SYSTEM_MOUNTS.contains(&mount.target.as_str()) {
                continue;
            }
            root_seen |= mount.target == "/";
            match self.backing_disks(&mount.source) {
                Ok(disks) => {
                    protection.add(disks, ProtectReason::BacksMount(mount.target.clone()));
                    if let BlockSource::Dataset(name) = &mount.source {
                        let pool = name.split('/').next().unwrap_or(name).to_owned();
                        if let Ok(disks) = self.backing_disks(&mount.source) {
                            protection.add(disks, ProtectReason::RootPool(pool.clone()));
                        }
                        if !protection.pools.contains(&pool) {
                            protection.pools.push(pool);
                        }
                    }
                }
                Err(why) => {
                    protection.chain_broken =
                        Some(format!("The filesystem at {} cannot be traced to a disk: {why}.", mount.target));
                }
            }
        }
        if !root_seen {
            protection.chain_broken = Some("No root filesystem is visible in the mount table.".to_owned());
        }
        for swap in &self.swaps {
            match self.backing_disks(swap) {
                Ok(disks) => protection.add(disks, ProtectReason::ActiveSwap),
                Err(why) => protection.chain_broken = Some(format!("Active swap cannot be traced to a disk: {why}.")),
            }
        }
        let boot_uuids: &[String] = match &self.pve {
            PveView::Read(config) => &config.boot_uuids,
            _ => &[],
        };
        for disk in &self.disks {
            for part in &disk.partitions {
                if part.part_type == PartType::Efi {
                    protection.add(vec![disk.id.clone()], ProtectReason::EfiPartition);
                }
                let uuid = part.signature.as_ref().and_then(|s| s.uuid.as_ref());
                if uuid.is_some_and(|uuid| boot_uuids.contains(uuid)) {
                    protection.add(vec![disk.id.clone()], ProtectReason::PveBootPartition);
                }
            }
        }
        for name in &self.protected_pools {
            if !protection.pools.contains(name) {
                protection.pools.push(name.clone());
            }
            if let Ok(disks) = self.backing_disks(&BlockSource::Dataset(name.clone())) {
                protection.add(disks, ProtectReason::ProtectedPool(name.clone()));
            }
        }
        protection
    }
}
