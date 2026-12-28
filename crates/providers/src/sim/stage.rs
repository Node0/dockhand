//! Deterministic fixture stages: spec section 12. Later stages are built by
//! planning and applying the same operations a user would, so a stage can
//! never drift from what the planner and the simulator actually produce.
use super::parts::{self, HDD_BYTES, NVME_BYTES, USB_BYTES};
use super::{SimHost, pve_stages};
use dockhand_core::host::{Elevation, KernelOrigin, Product};
use dockhand_core::ids::{DeviceRef, DiskId, Generation};
use dockhand_core::inventory::{
    BlockSource, Disk, Inventory, MemberState, PartType, ProviderStatus, SigKind, Transport,
};
use dockhand_core::layout::{LayoutKey, MdArraySpec, MdLevel, NestedKind, Parity, PoolSpec};
use dockhand_core::planner::{FormatTarget, Intent, Planner, PoolPurpose};
use dockhand_core::provider::{ModuleState, Provider, ProviderState};
use dockhand_core::pve::PveView;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stage {
    Blank,
    /// Generation 42: the three NVMe drives carry verified Linux RAID partitions.
    Prepared,
    ArrayActive,
    Formatted,
    Mounted,
    VaultOnline,
    Raid50Active,
    Raid50LegFailed,
    MirrorsOnline,
    MdadmMissing,
    ZfsToolsMissing,
    ZfsModuleMissing,
    PveLvmBoot,
    PveRpoolBoot,
    PveRpoolMirrorDegraded,
    PveStorageRegistered,
    PvePassthrough,
    PveConfigUnreadable,
    PveMdadmMissing,
    /// The variant whose boot disk has the same model and size as the cache disks (DH-21).
    PveLookalikeBoot,
    /// The cluster filesystem is not mounted: registrations are unknown (T-55).
    PveClusterFsDown,
    /// A 4Kn boot disk, which has no BIOS boot partition, and a boot
    /// partition that is listed but not mounted (T-61).
    PveBoot4kn,
}

impl Stage {
    pub const ALL: [Stage; 22] = [
        Stage::Blank,
        Stage::Prepared,
        Stage::ArrayActive,
        Stage::Formatted,
        Stage::Mounted,
        Stage::VaultOnline,
        Stage::Raid50Active,
        Stage::Raid50LegFailed,
        Stage::MirrorsOnline,
        Stage::MdadmMissing,
        Stage::ZfsToolsMissing,
        Stage::ZfsModuleMissing,
        Stage::PveLvmBoot,
        Stage::PveRpoolBoot,
        Stage::PveRpoolMirrorDegraded,
        Stage::PveStorageRegistered,
        Stage::PvePassthrough,
        Stage::PveConfigUnreadable,
        Stage::PveMdadmMissing,
        Stage::PveLookalikeBoot,
        Stage::PveClusterFsDown,
        Stage::PveBoot4kn,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Stage::Blank => "blank",
            Stage::Prepared => "prepared",
            Stage::ArrayActive => "array_active",
            Stage::Formatted => "formatted",
            Stage::Mounted => "mounted",
            Stage::VaultOnline => "vault_online",
            Stage::Raid50Active => "raid50_active",
            Stage::Raid50LegFailed => "raid50_leg_failed",
            Stage::MirrorsOnline => "mirrors_online",
            Stage::MdadmMissing => "mdadm_missing",
            Stage::ZfsToolsMissing => "zfs_tools_missing",
            Stage::ZfsModuleMissing => "zfs_module_missing",
            Stage::PveLvmBoot => "pve_lvm_boot",
            Stage::PveRpoolBoot => "pve_rpool_boot",
            Stage::PveRpoolMirrorDegraded => "pve_rpool_mirror_degraded",
            Stage::PveStorageRegistered => "pve_storage_registered",
            Stage::PvePassthrough => "pve_passthrough",
            Stage::PveConfigUnreadable => "pve_config_unreadable",
            Stage::PveMdadmMissing => "pve_mdadm_missing",
            Stage::PveLookalikeBoot => "pve_lookalike_boot",
            Stage::PveClusterFsDown => "pve_cluster_fs_down",
            Stage::PveBoot4kn => "pve_boot_4kn",
        }
    }

    pub fn from_name(name: &str) -> Option<Stage> {
        Stage::ALL.into_iter().find(|s| s.name() == name)
    }

    pub fn is_proxmox(self) -> bool {
        self.name().starts_with("pve_")
    }

    /// The generation each stage reports. `prepared` is 42 by definition.
    fn generation(self) -> u64 {
        match self {
            Stage::Blank | Stage::MdadmMissing | Stage::ZfsToolsMissing | Stage::ZfsModuleMissing => 41,
            Stage::Prepared => 42,
            Stage::ArrayActive => 43,
            Stage::Formatted => 44,
            Stage::Mounted => 45,
            Stage::VaultOnline => 46,
            Stage::Raid50Active | Stage::MirrorsOnline => 50,
            Stage::Raid50LegFailed => 51,
            _ => 60,
        }
    }

    pub fn inventory(self) -> Inventory {
        let mut inventory = match self {
            Stage::Blank => blank(),
            Stage::Prepared => run(Stage::Blank, |host| {
                let disks = nvme_ids(host.inventory());
                must(host, &Intent::RaidPartitions { disks });
            }),
            Stage::ArrayActive => run(Stage::Prepared, |host| {
                let members = raid_parts(host.inventory(), "nvme");
                must(host, &Intent::MdCreate { spec: MdArraySpec::flat("cache", MdLevel::Raid0, &members) });
            }),
            Stage::Formatted => run(Stage::ArrayActive, |host| {
                let array = DeviceRef::Array(host.inventory().array_named("cache").expect("cache exists").uuid.clone());
                must(host, &Intent::FsFormat { target: FormatTarget::Existing(array), label: "hotcache".into() });
            }),
            Stage::Mounted => run(Stage::Formatted, |host| {
                let array = DeviceRef::Array(host.inventory().array_named("cache").expect("cache exists").uuid.clone());
                must(host, &Intent::FsMount { device: array, mountpoint: "/srv/cache".into() });
            }),
            Stage::VaultOnline => run(Stage::Mounted, |host| {
                let spec = PoolSpec::compose("vault", LayoutKey::ZfsRaidz(Parity::Two), &hdd_ids(host.inventory()), 12)
                    .expect("eight disks make a RAIDZ2");
                let dataset = Some(("models".to_owned(), "/vault/models".to_owned()));
                must(
                    host,
                    &Intent::ZpoolCreate { spec, dataset, purpose: PoolPurpose::ThisHostOnly, allow_mixed: false },
                );
            }),
            Stage::Raid50Active => run(Stage::Blank, |host| {
                let disks: Vec<DiskId> = hdd_ids(host.inventory()).into_iter().take(6).collect();
                must(host, &Intent::RaidPartitions { disks });
                let members: Vec<DeviceRef> = raid_parts(host.inventory(), "sd");
                let spec = MdArraySpec::compose("fifty", LayoutKey::MdNested(NestedKind::Raid50), &members)
                    .expect("six members make a RAID 50");
                must(host, &Intent::MdCreate { spec });
            }),
            Stage::Raid50LegFailed => {
                // The first leg loses two members and is FAILED. The outer
                // array still says clean, as the kernel does: E-10.
                let mut inventory = Stage::Raid50Active.inventory();
                let leg = inventory.arrays.iter_mut().find(|a| a.name == "fifty-l0").expect("leg exists");
                leg.slots[0].state = MemberState::Faulty;
                leg.slots[1].state = MemberState::Faulty;
                leg.state = dockhand_core::inventory::ArrayState::Failed;
                inventory
            }
            Stage::MirrorsOnline => run(Stage::Blank, |host| {
                let spec = PoolSpec::compose("tank", LayoutKey::ZfsMirrors, &hdd_ids(host.inventory()), 12)
                    .expect("eight disks make four mirrors");
                let dataset = Some(("data".to_owned(), "/tank/data".to_owned()));
                must(
                    host,
                    &Intent::ZpoolCreate { spec, dataset, purpose: PoolPurpose::ThisHostOnly, allow_mixed: false },
                );
            }),
            Stage::MdadmMissing => {
                let mut inventory = blank();
                set_provider(
                    &mut inventory,
                    ProviderStatus {
                        provider: Provider::Mdadm,
                        state: ProviderState::ToolMissing { module: ModuleState::Loaded },
                        // As captured in fixtures/apt/ubuntu-24.04-unprivileged.log.
                        remedy: Some(parts::install_remedy("mdadm", "4.3-1ubuntu2.1", "noble-updates", 13, &[])),
                    },
                );
                inventory
            }
            Stage::ZfsToolsMissing => {
                let mut inventory = blank();
                set_provider(
                    &mut inventory,
                    ProviderStatus {
                        provider: Provider::Zfs,
                        state: ProviderState::ToolMissing { module: ModuleState::OnDiskNotLoaded },
                        remedy: Some(parts::install_remedy(
                            "zfsutils-linux",
                            "2.2.2-0ubuntu9.4",
                            "noble-updates",
                            4,
                            &[],
                        )),
                    },
                );
                inventory
            }
            Stage::ZfsModuleMissing => {
                // Tools present, no module for the running kernel. "Try
                // modprobe zfs" is wrong here: E-16.
                let mut inventory = blank();
                inventory.host.kernel_release = "7.0.0-56-generic".to_owned();
                inventory.host.elevation = Elevation::AlreadyRoot;
                let package = "linux-main-modules-zfs-7.0.0-56-generic";
                set_provider(
                    &mut inventory,
                    ProviderStatus {
                        provider: Provider::Zfs,
                        state: ProviderState::ModuleAbsent { kernel: "7.0.0-56-generic".to_owned() },
                        remedy: Some(parts::install_remedy(
                            package,
                            "7.0.0-56.56",
                            "noble-updates",
                            1,
                            &["modprobe zfs will not help until the module is installed"],
                        )),
                    },
                );
                inventory
            }
            other => pve_stages::inventory(other),
        };
        inventory.generation = Generation(self.generation());
        inventory
    }
}

/// Plans and applies one intent on the way to a later stage.
pub(super) fn must(host: &mut SimHost, intent: &Intent) {
    let plan = match Planner::plan(host.inventory(), intent) {
        dockhand_core::plan::PlanOutcome::Ready(plan) => plan,
        other => panic!("fixture stage could not plan {intent:?}: {other:?}"),
    };
    let execution = host.apply(&plan);
    assert!(execution.verified(), "fixture stage step failed: {execution:?}");
}

fn run(from: Stage, build: impl FnOnce(&mut SimHost)) -> Inventory {
    let mut host = SimHost::at(from);
    build(&mut host);
    host.inventory().clone()
}

fn set_provider(inventory: &mut Inventory, status: ProviderStatus) {
    inventory.providers.retain(|p| p.provider != status.provider);
    inventory.providers.push(status);
}

pub(super) fn nvme_ids(inventory: &Inventory) -> Vec<DiskId> {
    inventory.disks.iter().filter(|d| d.transport == Transport::Nvme && d.is_blank()).map(|d| d.id.clone()).collect()
}

pub(super) fn hdd_ids(inventory: &Inventory) -> Vec<DiskId> {
    inventory.disks.iter().filter(|d| d.transport == Transport::Sata).map(|d| d.id.clone()).collect()
}

/// Free Linux RAID partitions on disks whose kernel name starts with `prefix`.
fn raid_parts(inventory: &Inventory, prefix: &str) -> Vec<DeviceRef> {
    inventory
        .disks
        .iter()
        .filter(|d| d.kname.starts_with(prefix))
        .flat_map(|d| &d.partitions)
        .filter(|p| p.part_type == PartType::LinuxRaid && p.signature.is_none())
        .map(|p| DeviceRef::Part(p.id.clone()))
        .collect()
}

/// The three cache drives. `first` is the kernel index of the first one.
pub(super) fn cache_nvmes(first: usize) -> Vec<Disk> {
    ["a", "b", "c"]
        .iter()
        .enumerate()
        .map(|(i, letter)| {
            let serial = format!("LAB-NV-{}", letter.to_uppercase());
            let kname = format!("nvme{}n1", first + i);
            let mut disk =
                parts::disk(&format!("disk-{letter}"), &kname, "LabNVMe 2TB", &serial, Transport::Nvme, NVME_BYTES);
            disk.pci_address = Some(format!("0000:0{}:00.0", 2 + i));
            disk
        })
        .collect()
}

/// Eight synthetic HDDs, sdb to sdi.
pub(super) fn hdds() -> Vec<Disk> {
    (0..8u8)
        .map(|i| {
            let letter = (b'b' + i) as char;
            let serial = format!("LAB-HDD-{}", i + 1);
            parts::disk(
                &format!("disk-hdd{}", i + 1),
                &format!("sd{letter}"),
                "LabHDD 8TB",
                &serial,
                Transport::Sata,
                HDD_BYTES,
            )
        })
        .collect()
}

pub(super) fn ubuntu_providers() -> Vec<ProviderStatus> {
    vec![parts::ready(Provider::Mdadm, "4.3", None), parts::ready(Provider::Zfs, "2.2.2", Some("2.2.2"))]
}

pub(super) fn base(host: dockhand_core::host::Host, disks: Vec<Disk>, providers: Vec<ProviderStatus>) -> Inventory {
    Inventory {
        generation: Generation(0),
        host,
        disks,
        arrays: Vec::new(),
        pools: Vec::new(),
        volume_groups: Vec::new(),
        mounts: Vec::new(),
        swaps: Vec::new(),
        providers,
        pve: PveView::NotProxmox,
        protected_pools: vec!["vault".to_owned()],
        mount_root: "/srv".to_owned(),
        incomplete: Vec::new(),
    }
}

/// Three blank NVMe drives, one USB boot disk, eight blank HDDs, on Ubuntu
/// 24.04 as an ordinary user with sudo installed. The USB disk is sample data
/// and never a rule for finding the boot disk (DH-21).
fn blank() -> Inventory {
    let mut usb = parts::disk("disk-usb", "sda", "LabUSB 512G", "LAB-USB", Transport::Usb, USB_BYTES);
    let efi = parts::add_partition(
        &mut usb,
        1024 * 2048,
        PartType::Efi,
        Some(parts::signature(SigKind::Vfat, "A1B2-C3D4", None)),
    );
    let root_sectors = usb.geometry.usable().expect("valid").last_lba - 1024 * 2048 - 4096;
    let root = parts::add_partition(
        &mut usb,
        root_sectors,
        PartType::LinuxFilesystem,
        Some(parts::signature(SigKind::Ext4, "0a1b2c3d-1111-4222-8333-444455556666", Some("root"))),
    );
    let mut disks = cache_nvmes(0);
    disks.push(usb);
    disks.extend(hdds());
    let host = parts::host(
        "gpu-3090",
        Product::Ubuntu(parts::version("24.04.5")),
        KernelOrigin::Ubuntu,
        "6.8.0-163-generic",
        Elevation::SudoPresent,
    );
    let mut inventory = base(host, disks, ubuntu_providers());
    inventory.mounts.push(parts::mount(BlockSource::Device(DeviceRef::Part(root)), "/", "ext4"));
    inventory.mounts.push(parts::mount(BlockSource::Device(DeviceRef::Part(efi)), "/boot/efi", "vfat"));
    inventory
}
