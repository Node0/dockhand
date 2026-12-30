//! Who uses a device or a pool. Used to decide eligibility and to explain a
//! refusal in names the user recognizes.
use super::{BlockSource, Inventory, Pool};
use crate::diagnostic::{DiagCode, Diagnostic};
use crate::host::Privilege;
use crate::ids::{DeviceRef, DiskId};
use crate::pve::{PveGuest, PveStorage, PveStorageKind, PveUnreadable, PveView};
use crate::remedy::{Evidence, Grade, Remedy};
use serde::Serialize;

/// The Proxmox consumers of one pool, for screen 09 and PVE_STORAGE_ACTIVE.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PoolConsumers {
    pub storages: Vec<PveStorage>,
    /// Each guest with the number of its volumes on this pool that are open.
    pub guests: Vec<(PveGuest, u32)>,
}

impl PoolConsumers {
    pub fn is_empty(&self) -> bool {
        self.storages.is_empty() && self.guests.is_empty()
    }

    pub fn enabled_storages(&self) -> impl Iterator<Item = &PveStorage> {
        self.storages.iter().filter(|s| s.enabled)
    }

    pub fn running_guests(&self) -> impl Iterator<Item = &PveGuest> {
        self.guests.iter().map(|(g, _)| g).filter(|g| g.running)
    }
}

impl Inventory {
    /// The diagnostic that blocks every write when the Proxmox configuration
    /// could not be read: DH-17, T-54. `None` when writes may be planned.
    pub fn pve_write_block(&self) -> Option<Diagnostic> {
        let PveView::Unreadable(why) = &self.pve else {
            return None;
        };
        let diagnostic = Diagnostic::error(DiagCode::PveConfigUnreadable, why.explain());
        Some(match why {
            // An unprivileged start on Proxmox VE may browse, compare layouts,
            // and see guidance, but not plan writes: open decision 5.
            PveUnreadable::NeedsRoot => diagnostic
                .with_advice("Start Dockhand as root. The interface gives up root immediately and a small root reader keeps it.")
                .with_remedy(Remedy::RunCommand {
                    argv: vec!["dockhand".to_owned()],
                    privilege: Privilege::Root,
                    grade: Grade::Documented,
                    evidence: Evidence::default(),
                }),
            PveUnreadable::ClusterFsNotMounted => diagnostic.with_advice(
                "Start the Proxmox cluster filesystem (pve-cluster), then check again. An empty /etc/pve does not mean nothing is registered.",
            ),
            PveUnreadable::ParseError(_) => {
                diagnostic.with_advice("Dockhand blocks writes until it can read every registration.")
            }
        })
    }

    /// Storage registrations and guests that use a pool: DH-18.
    pub fn pool_consumers(&self, pool: &Pool) -> PoolConsumers {
        let PveView::Read(config) = &self.pve else {
            return PoolConsumers::default();
        };
        let on_pool = |dataset: &str| dataset == pool.name || dataset.starts_with(&format!("{}/", pool.name));
        let storages: Vec<PveStorage> = config
            .storages
            .iter()
            .filter(|s| match &s.kind {
                PveStorageKind::ZfsPool { dataset } => on_pool(dataset),
                PveStorageKind::Dir { path } => pool
                    .datasets
                    .iter()
                    .any(|d| d.mountpoint.as_deref().is_some_and(|m| path == m || path.starts_with(&format!("{m}/")))),
                _ => false,
            })
            .cloned()
            .collect();
        let guests = config
            .guests
            .iter()
            .filter_map(|guest| {
                let mut uses = false;
                let mut open = 0;
                for volume in &guest.volumes {
                    let Some(storage) = storages.iter().find(|s| s.name == volume.storage) else {
                        continue;
                    };
                    uses = true;
                    if let PveStorageKind::ZfsPool { dataset } = &storage.kind {
                        let full = format!("{dataset}/{}", volume.volume);
                        if pool.datasets.iter().any(|d| d.name == full && d.open) {
                            open += 1;
                        }
                    }
                }
                uses.then(|| (guest.clone(), open))
            })
            .collect();
        PoolConsumers { storages, guests }
    }

    /// The guest a disk is passed through to, by path or by PCI address. A
    /// stopped guest still counts, and the disk may look blank: S-14, T-57.
    pub fn passthrough_owner(&self, disk: &DiskId) -> Option<&PveGuest> {
        let PveView::Read(config) = &self.pve else {
            return None;
        };
        let disk = self.disk(disk)?;
        config.guests.iter().find(|guest| {
            let by_path = guest.device_paths.iter().any(|path| {
                path == &disk.stable_path
                    || path == &format!("/dev/{}", disk.kname)
                    || path.starts_with(&format!("{}-part", disk.stable_path))
            });
            let by_pci = disk.pci_address.as_ref().is_some_and(|address| {
                // A passed-through address may omit the function: 0000:01:00 covers 0000:01:00.0.
                guest.pci_addresses.iter().any(|a| address == a || address.starts_with(&format!("{a}.")))
            });
            by_path || by_pci
        })
    }

    /// Every reason a whole disk may not be given to a new array or pool.
    /// Empty means eligible.
    pub fn disk_blockers(&self, id: &DiskId) -> Vec<Diagnostic> {
        let Some(disk) = self.disk(id) else {
            return vec![
                Diagnostic::error(DiagCode::IdentityChanged, format!("Disk {id} is no longer in the inventory."))
                    .with_advice("Press R to refresh, then choose the disks again."),
            ];
        };
        let mut out = Vec::new();
        if let Some(block) = self.pve_write_block() {
            out.push(block);
        }
        for reason in &self.incomplete {
            out.push(Diagnostic::error(
                DiagCode::StaleInventory,
                format!("This view of the host is incomplete: {reason}"),
            ));
        }
        let protection = self.protection();
        if let Some(why) = &protection.chain_broken {
            out.push(
                Diagnostic::error(DiagCode::Protected, why.clone())
                    .with_advice("Until the system's own disks are known, no disk on this host can be written."),
            );
        }
        let reasons = protection.reasons(id);
        if let Some(reason) = reasons.first() {
            let code = if reason.is_system() { DiagCode::BootDisk } else { DiagCode::Protected };
            out.push(
                Diagnostic::error(code, format!("{} {}.", disk.kname, reason.explain())).with_advice(
                    "Protection follows what the system uses, not the kind of device. There is no override.",
                ),
            );
        }
        if let Some(guest) = self.passthrough_owner(id) {
            let state = if guest.running { "running" } else { "stopped" };
            out.push(
                Diagnostic::error(
                    DiagCode::DevicePassedThrough,
                    format!(
                        "{} is passed through to {} ({state}). It belongs to that guest even if it looks blank.",
                        disk.kname,
                        guest.label()
                    ),
                )
                .with_advice(format!("Remove the device from {} in Proxmox first, then check again.", guest.label())),
            );
        }
        let whole = DeviceRef::Disk(id.clone());
        let mut users: Vec<String> = Vec::new();
        for device in
            std::iter::once(whole.clone()).chain(disk.partitions.iter().map(|p| DeviceRef::Part(p.id.clone())))
        {
            if let Some(array) = self.array_holding(&device) {
                users.push(format!("array \"{}\"", array.name));
            }
            for mount in self.mounts_of(&device) {
                users.push(format!("the mount at {}", mount.target));
            }
            if self.swaps.contains(&BlockSource::Device(device.clone())) {
                users.push("active swap".to_owned());
            }
            if self.volume_groups.iter().any(|g| g.physical_volumes.contains(&device)) {
                users.push("an LVM volume group".to_owned());
            }
        }
        if let Some(pool) = self.pool_holding(&whole) {
            users.push(format!("pool {}", pool.name));
        }
        users.dedup();
        if !users.is_empty() && reasons.is_empty() {
            out.push(Diagnostic::error(DiagCode::InUse, format!("{} is used by {}.", disk.kname, users.join(" and "))));
        }
        out
    }
}
