//! Building blocks for the synthetic fixtures. Figures, names, serials, and
//! node assignments are synthetic. Fixture IDs never map to real devices.
use dockhand_core::geometry::{DiskGeometry, Extent, MIB};
use dockhand_core::host::{Elevation, Host, KernelOrigin, Privilege, Product, Version};
use dockhand_core::ids::{DeviceRef, DiskId, PartId, PoolGuid};
use dockhand_core::inventory::{
    BlockSource, Dataset, DatasetKind, Disk, LeafState, Mount, PartType, Partition, PartitionTable, Pool, PoolLeaf,
    PoolVdev, ProviderStatus, SigKind, SigSource, Signature, Transport, VdevClass, VdevKind,
};
use dockhand_core::planner::partition_kname;
use dockhand_core::provider::{ProbeResult, Provider, ProviderState};
use dockhand_core::remedy::{Evidence, Grade, Remedy};

pub const NVME_BYTES: u64 = 2_000_398_934_016;
pub const PVE_BOOT_BYTES: u64 = 1_000_204_886_016;
pub const HDD_BYTES: u64 = 8_001_563_222_016;
pub const USB_BYTES: u64 = 512_110_190_592;

pub fn signature(kind: SigKind, uuid: &str, label: Option<&str>) -> Signature {
    Signature { kind, uuid: Some(uuid.to_owned()), label: label.map(str::to_owned), source: SigSource::ReportedByUdev }
}

/// A blank disk. `id` is the stable identity; `kname` is what the kernel
/// happens to call it today.
pub fn disk(id: &str, kname: &str, model: &str, serial: &str, transport: Transport, bytes: u64) -> Disk {
    let stable_path = match transport {
        Transport::Nvme => format!("/dev/disk/by-id/nvme-{}_{serial}", model.replace(' ', "_")),
        Transport::Usb => format!("/dev/disk/by-id/usb-{}_{serial}", model.replace(' ', "_")),
        _ => format!("/dev/disk/by-id/ata-{}_{serial}", model.replace(' ', "_")),
    };
    Disk {
        id: DiskId(id.to_owned()),
        kname: kname.to_owned(),
        model: model.to_owned(),
        serial: serial.to_owned(),
        wwn: Some(format!("eui.{:016x}", serial.bytes().fold(7u64, |h, b| h.wrapping_mul(131) + u64::from(b)))),
        transport,
        geometry: DiskGeometry { size_bytes: bytes, logical_sector: 512, physical_sector: 4096, alignment_offset: 0 },
        table: PartitionTable::None,
        partitions: Vec::new(),
        signature: None,
        pci_address: None,
        stable_path,
    }
}

/// The simulated identity of partition `number` on a disk: `disk-a` gives
/// `part-a`, and further partitions add their number.
pub fn part_id(disk: &DiskId, number: u32) -> PartId {
    let stem = disk.0.strip_prefix("disk-").unwrap_or(&disk.0);
    PartId(if number == 1 { format!("part-{stem}") } else { format!("part-{stem}-{number}") })
}

/// Appends a partition of `sectors` after the last one, aligned to 1 MiB.
pub fn add_partition(disk: &mut Disk, sectors: u64, part_type: PartType, sig: Option<Signature>) -> PartId {
    let number = disk.partitions.len() as u32 + 1;
    let align = MIB / u64::from(disk.geometry.logical_sector);
    let first_lba = disk.partitions.last().map_or(align, |p| (p.extent.last_lba + 1).div_ceil(align) * align);
    let id = part_id(&disk.id, number);
    disk.table = PartitionTable::Gpt;
    disk.partitions.push(Partition {
        id: id.clone(),
        kname: partition_kname(&disk.kname, number),
        number,
        extent: Extent { first_lba, last_lba: first_lba + sectors - 1 },
        part_type,
        part_uuid: Some(format!("{:08x}-0000-4000-8000-{:012x}", number, first_lba)),
        signature: sig,
    });
    id
}

pub fn host(name: &str, product: Product, kernel: KernelOrigin, release: &str, elevation: Elevation) -> Host {
    Host { name: name.to_owned(), product, kernel, kernel_release: release.to_owned(), elevation }
}

pub fn version(text: &str) -> Version {
    Version::parse(text).expect("fixture version parses")
}

pub fn ready(provider: Provider, tool: &str, module: Option<&str>) -> ProviderStatus {
    ProviderStatus {
        provider,
        state: ProviderState::Ready { tool: version(tool), module: module.map(version) },
        remedy: None,
    }
}

/// An install remedy as the apt adapter would grade it after a dry run. The
/// numbers for mdadm on 24.04 are those of `fixtures/apt/ubuntu-24.04-unprivileged.log`.
pub fn install_remedy(
    package: &str,
    pkg_version: &str,
    repository: &str,
    new_packages: u32,
    notices: &[&str],
) -> Remedy {
    Remedy::RunCommand {
        argv: vec!["apt".to_owned(), "install".to_owned(), package.to_owned()],
        privilege: Privilege::Root,
        grade: Grade::Simulated,
        evidence: Evidence {
            probes: vec![ProbeResult {
                probe: format!("apt-get -s install {package}"),
                exit_status: Some(0),
                summary: format!("{new_packages} newly installed, 0 to remove"),
            }],
            package: Some(package.to_owned()),
            version: Some(pkg_version.to_owned()),
            repository: Some(repository.to_owned()),
            new_packages,
            removed: Vec::new(),
            index_age_days: Some(0),
            notices: notices.iter().map(|n| (*n).to_owned()).collect(),
        },
    }
}

pub fn leaf(disk: &Disk, state: LeafState) -> PoolLeaf {
    PoolLeaf { path: disk.stable_path.clone(), device: Some(DeviceRef::Disk(disk.id.clone())), state }
}

pub fn vdev(kind: VdevKind, name: &str, leaves: Vec<PoolLeaf>) -> PoolVdev {
    let state =
        if leaves.iter().all(|l| l.state == LeafState::Online) { LeafState::Online } else { LeafState::Degraded };
    PoolVdev { class: VdevClass::Data, kind, name: name.to_owned(), state, leaves }
}

pub fn dataset(name: &str, kind: DatasetKind, mountpoint: Option<&str>, used: u64, available: u64) -> Dataset {
    Dataset {
        name: name.to_owned(),
        kind,
        mountpoint: mountpoint.map(str::to_owned),
        mounted: mountpoint.is_some(),
        used_bytes: used,
        available_bytes: available,
        open: false,
    }
}

pub fn pool(
    name: &str,
    guid: u64,
    vdevs: Vec<PoolVdev>,
    raw: u64,
    datasets: Vec<Dataset>,
    compat: Option<&str>,
) -> Pool {
    let state =
        if vdevs.iter().all(|v| v.state == LeafState::Online) { LeafState::Online } else { LeafState::Degraded };
    let allocated = datasets.first().map_or(0, |d| d.used_bytes);
    Pool {
        guid: PoolGuid(guid),
        name: name.to_owned(),
        state,
        vdevs,
        size_bytes: raw,
        allocated_bytes: allocated,
        free_bytes: raw.saturating_sub(allocated),
        compatibility: compat.map(str::to_owned),
        ashift: Some(12),
        scan: Some("scrub repaired 0B with 0 errors".to_owned()),
        datasets,
    }
}

pub fn mount(source: BlockSource, target: &str, fstype: &str) -> Mount {
    Mount { source, target: target.to_owned(), fstype: fstype.to_owned(), options: "rw,relatime".to_owned() }
}

/// Mounts for every mounted filesystem dataset of a pool.
pub fn dataset_mounts(pool: &Pool) -> Vec<Mount> {
    pool.datasets
        .iter()
        .filter(|d| d.mounted && d.kind == DatasetKind::Filesystem)
        .filter_map(|d| Some(mount(BlockSource::Dataset(d.name.clone()), d.mountpoint.as_deref()?, "zfs")))
        .collect()
}
