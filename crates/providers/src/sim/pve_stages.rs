//! The Proxmox VE stages. They replace the USB disk with an NVMe boot disk in
//! the installer's layout (S-11). Everything here is synthetic: it models what
//! was read in Proxmox source, and is not evidence about a real Proxmox host.
use super::parts::{self, NVME_BYTES, PVE_BOOT_BYTES};
use super::stage::{self, Stage};
use dockhand_core::host::{Elevation, KernelOrigin, Product};
use dockhand_core::ids::{DeviceRef, PartId};
use dockhand_core::inventory::{
    BlockSource, DatasetKind, Disk, Inventory, LeafState, PartType, ProviderStatus, SigKind, Transport, VdevKind,
    VolumeGroup,
};
use dockhand_core::layout::{LayoutKey, Parity, PoolSpec};
use dockhand_core::planner::{Intent, PoolPurpose};
use dockhand_core::provider::{ModuleState, Provider, ProviderState};
use dockhand_core::pve::{
    GuestKind, GuestVolume, PveConfig, PveGuest, PveStorage, PveStorageKind, PveUnreadable, PveView,
};

pub const SUPPORT_NOTICE: &str =
    "Proxmox VE does not support Linux software RAID. mdadm comes from Debian's repository.";
pub const ENTERPRISE_NOTICE: &str =
    "The Proxmox enterprise repository needs a subscription key. mdadm comes from Debian and is not affected.";

const EFI_UUID: &str = "5E1F-B007";

struct BootDisk {
    disk: Disk,
    efi: PartId,
    system: PartId,
}

/// The installer's layout: a 1 MiB BIOS boot partition (omitted on 4Kn
/// disks), an EFI partition of 1024 MiB on disks over 100 GiB, and a third
/// partition holding LVM or ZFS. S-11.
fn boot_disk(id: &str, kname: &str, model: &str, serial: &str, bytes: u64, logical: u32, system: SigKind) -> BootDisk {
    let mut disk = parts::disk(id, kname, model, serial, Transport::Nvme, bytes);
    disk.geometry.logical_sector = logical;
    disk.pci_address = Some("0000:01:00.0".to_owned());
    let per_mib = u64::from(1024 * 1024 / logical);
    if logical == 512 {
        parts::add_partition(&mut disk, per_mib, PartType::BiosBoot, None);
    }
    let efi = parts::add_partition(
        &mut disk,
        1024 * per_mib,
        PartType::Efi,
        Some(parts::signature(SigKind::Vfat, EFI_UUID, None)),
    );
    let used = disk.partitions.last().expect("efi").extent.last_lba + 1;
    let rest = disk.geometry.usable().expect("valid").last_lba - used - 2 * per_mib;
    let (part_type, label) = match system {
        SigKind::LvmPv => (PartType::LinuxLvm, None),
        _ => (PartType::Zfs, Some("rpool")),
    };
    let system =
        parts::add_partition(&mut disk, rest, part_type, Some(parts::signature(system, "pv-or-pool-uuid", label)));
    BootDisk { disk, efi, system }
}

fn pve_host(elevation: Elevation) -> dockhand_core::host::Host {
    parts::host("pve1", Product::ProxmoxVe(parts::version("9.3.1")), KernelOrigin::Proxmox, "7.0.14-37-pve", elevation)
}

/// mdadm is not preinstalled on Proxmox VE (S-1). ZFS comes with the kernel (S-2).
fn pve_providers(mdadm: bool) -> Vec<ProviderStatus> {
    let md = if mdadm {
        parts::ready(Provider::Mdadm, "4.4", None)
    } else {
        ProviderStatus {
            provider: Provider::Mdadm,
            state: ProviderState::ToolMissing { module: ModuleState::Loaded },
            remedy: Some(parts::install_remedy("mdadm", "4.4-11", "trixie", 1, &[SUPPORT_NOTICE, ENTERPRISE_NOTICE])),
        }
    };
    vec![md, parts::ready(Provider::Zfs, "2.4.1-pve2", Some("2.4.1-pve2"))]
}

fn storage(name: &str, kind: PveStorageKind, content: &[&str]) -> PveStorage {
    PveStorage {
        name: name.to_owned(),
        kind,
        enabled: true,
        content: content.iter().map(|c| (*c).to_owned()).collect(),
    }
}

fn local_dir() -> PveStorage {
    storage("local", PveStorageKind::Dir { path: "/var/lib/vz".to_owned() }, &["iso", "vztmpl", "backup"])
}

/// A host whose root is on rpool, on `boot` (and `mirror`, when given).
fn rpool_host(boot: BootDisk, mirror: Option<(BootDisk, LeafState)>, cache_first: usize, mdadm: bool) -> Inventory {
    let system = |b: &BootDisk, state| dockhand_core::inventory::PoolLeaf {
        path: format!("{}-part{}", b.disk.stable_path, b.disk.partitions.len()),
        device: Some(DeviceRef::Part(b.system.clone())),
        state,
    };
    let mut leaves = vec![system(&boot, LeafState::Online)];
    let mut disks = vec![boot.disk];
    if let Some((second, state)) = mirror {
        leaves.push(system(&second, state));
        disks.push(second.disk);
    }
    let raw = PVE_BOOT_BYTES;
    let kind = if leaves.len() > 1 { VdevKind::Mirror } else { VdevKind::Disk };
    let name = if leaves.len() > 1 { "mirror-0" } else { "boot" };
    let datasets = vec![
        parts::dataset("rpool", DatasetKind::Filesystem, Some("/rpool"), 12 << 30, raw - (12 << 30)),
        parts::dataset("rpool/ROOT", DatasetKind::Filesystem, None, 8 << 30, raw - (12 << 30)),
        parts::dataset("rpool/ROOT/pve-1", DatasetKind::Filesystem, Some("/"), 8 << 30, raw - (12 << 30)),
        parts::dataset("rpool/data", DatasetKind::Filesystem, Some("/rpool/data"), 4 << 30, raw - (12 << 30)),
    ];
    // Pools created by the Proxmox installer get no compatibility setting (S-9).
    let rpool = parts::pool("rpool", 0x9c3e_11d2_77a0_4be1, vec![parts::vdev(kind, name, leaves)], raw, datasets, None);
    disks.extend(stage::cache_nvmes(cache_first));
    disks.extend(stage::hdds());
    let mut inventory = stage::base(pve_host(Elevation::AlreadyRoot), disks, pve_providers(mdadm));
    inventory.mounts = parts::dataset_mounts(&rpool);
    inventory.pools.push(rpool);
    inventory.protected_pools.clear();
    inventory.pve = PveView::Read(PveConfig {
        storages: vec![
            local_dir(),
            storage("local-zfs", PveStorageKind::ZfsPool { dataset: "rpool/data".to_owned() }, &["images", "rootdir"]),
        ],
        guests: Vec::new(),
        // Boot partitions are not kept mounted; their UUIDs are listed: S-12.
        boot_uuids: vec![EFI_UUID.to_owned()],
    });
    inventory
}

fn std_boot(system: SigKind) -> BootDisk {
    boot_disk("disk-boot", "nvme0n1", "LabNVMe 1TB", "LAB-BOOT", PVE_BOOT_BYTES, 512, system)
}

fn guest(vmid: u32, kind: GuestKind, running: bool, volumes: &[(&str, &str)]) -> PveGuest {
    PveGuest {
        vmid,
        kind,
        running,
        volumes: volumes
            .iter()
            .map(|(s, v)| GuestVolume { storage: (*s).to_owned(), volume: (*v).to_owned() })
            .collect(),
        device_paths: Vec::new(),
        pci_addresses: Vec::new(),
        bind_mounts: Vec::new(),
    }
}

pub(super) fn inventory(stage: Stage) -> Inventory {
    match stage {
        Stage::PveLvmBoot => {
            let boot = std_boot(SigKind::LvmPv);
            let mut disks = vec![boot.disk];
            disks.extend(stage::cache_nvmes(1));
            disks.extend(stage::hdds());
            let mut inventory = stage::base(pve_host(Elevation::AlreadyRoot), disks, pve_providers(true));
            inventory.protected_pools.clear();
            inventory
                .volume_groups
                .push(VolumeGroup { name: "pve".to_owned(), physical_volumes: vec![DeviceRef::Part(boot.system)] });
            inventory.mounts.push(parts::mount(BlockSource::LogicalVolume { vg: "pve".to_owned() }, "/", "ext4"));
            inventory.mounts.push(parts::mount(BlockSource::Device(DeviceRef::Part(boot.efi)), "/boot/efi", "vfat"));
            inventory.swaps.push(BlockSource::LogicalVolume { vg: "pve".to_owned() });
            inventory.pve = PveView::Read(PveConfig {
                storages: vec![
                    local_dir(),
                    storage("local-lvm", PveStorageKind::LvmThin { vg: "pve".to_owned() }, &["images", "rootdir"]),
                ],
                guests: Vec::new(),
                boot_uuids: Vec::new(),
            });
            inventory
        }
        Stage::PveRpoolBoot => rpool_host(std_boot(SigKind::ZfsMember), None, 1, true),
        Stage::PveMdadmMissing => rpool_host(std_boot(SigKind::ZfsMember), None, 1, false),
        Stage::PveRpoolMirrorDegraded => {
            let second =
                boot_disk("disk-boot2", "nvme1n1", "LabNVMe 1TB", "LAB-BOOT2", PVE_BOOT_BYTES, 512, SigKind::ZfsMember);
            let mut second = second;
            second.disk.pci_address = Some("0000:05:00.0".to_owned());
            rpool_host(std_boot(SigKind::ZfsMember), Some((second, LeafState::Faulted)), 2, true)
        }
        Stage::PveLookalikeBoot => {
            // Same model and size as the cache disks. Only observed use tells them apart.
            let boot =
                boot_disk("disk-boot", "nvme0n1", "LabNVMe 2TB", "LAB-NV-BOOT", NVME_BYTES, 512, SigKind::ZfsMember);
            rpool_host(boot, None, 1, true)
        }
        Stage::PveBoot4kn => {
            let boot =
                boot_disk("disk-boot", "nvme0n1", "LabNVMe 1TB", "LAB-BOOT", PVE_BOOT_BYTES, 4096, SigKind::ZfsMember);
            rpool_host(boot, None, 1, true)
        }
        Stage::PveConfigUnreadable => {
            // Started as an ordinary user: only root and www-data can read /etc/pve (S-5).
            let mut inventory = rpool_host(std_boot(SigKind::ZfsMember), None, 1, true);
            inventory.host.elevation = Elevation::NoSudo;
            inventory.pve = PveView::Unreadable(PveUnreadable::NeedsRoot);
            inventory
        }
        Stage::PveClusterFsDown => {
            let mut inventory = rpool_host(std_boot(SigKind::ZfsMember), None, 1, true);
            inventory.pve = PveView::Unreadable(PveUnreadable::ClusterFsNotMounted);
            inventory
        }
        Stage::PveStorageRegistered => {
            // A pool for guests on the eight HDDs, created the way Dockhand
            // creates one, then registered and used by one VM and one container.
            let mut host = super::SimHost::new(rpool_host(std_boot(SigKind::ZfsMember), None, 1, true));
            let spec =
                PoolSpec::compose("tank", LayoutKey::ZfsRaidz(Parity::Two), &stage::hdd_ids(host.inventory()), 12)
                    .expect("eight disks make a RAIDZ2");
            let dataset = Some(("guests".to_owned(), "/tank/guests".to_owned()));
            stage::must(
                &mut host,
                &Intent::ZpoolCreate { spec, dataset, purpose: PoolPurpose::GuestDisks, allow_mixed: false },
            );
            let mut inventory = host.inventory().clone();
            let tank = inventory.pools.iter_mut().find(|p| p.name == "tank").expect("tank exists");
            let free = tank.free_bytes;
            let mut vm_disk = parts::dataset("tank/guests/vm-102-disk-0", DatasetKind::Volume, None, 64 << 30, free);
            vm_disk.open = true;
            tank.datasets.push(vm_disk);
            tank.datasets.push(parts::dataset(
                "tank/guests/subvol-101-disk-0",
                DatasetKind::Filesystem,
                Some("/tank/guests/subvol-101-disk-0"),
                8 << 30,
                free,
            ));
            if let PveView::Read(config) = &mut inventory.pve {
                config.storages.push(storage(
                    "tank-guests",
                    PveStorageKind::ZfsPool { dataset: "tank/guests".to_owned() },
                    &["images", "rootdir"],
                ));
                config.guests.push(guest(102, GuestKind::Vm, true, &[("tank-guests", "vm-102-disk-0")]));
                config.guests.push(guest(101, GuestKind::Container, false, &[("tank-guests", "subvol-101-disk-0")]));
            }
            inventory
        }
        Stage::PvePassthrough => {
            // VM 102 is stopped. It owns the second cache drive through its
            // PCI address and one HDD by path. Both look blank to the host: S-14.
            let mut inventory = rpool_host(std_boot(SigKind::ZfsMember), None, 1, true);
            let by_path = inventory.disks.iter().find(|d| d.kname == "sdb").expect("sdb").stable_path.clone();
            let by_pci = inventory.disks.iter().find(|d| d.kname == "nvme2n1").expect("nvme2n1").pci_address.clone();
            if let PveView::Read(config) = &mut inventory.pve {
                let mut vm = guest(102, GuestKind::Vm, false, &[("local-zfs", "vm-102-disk-0")]);
                vm.device_paths.push(by_path);
                // Passed without a function number, as `hostpci0: 0000:03:00` is.
                vm.pci_addresses.push(by_pci.expect("address").trim_end_matches(".0").to_owned());
                config.guests.push(vm);
            }
            inventory
        }
        other => unreachable!("{other:?} is not a Proxmox stage"),
    }
}
