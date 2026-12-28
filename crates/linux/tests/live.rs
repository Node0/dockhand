//! Live, read-only, unprivileged tests. The first group runs on any Linux
//! host. The second asserts the hardware of the development host and reports
//! itself as not applicable anywhere else.
use dockhand_core::ids::DeviceRef;
use dockhand_core::inventory::{BlockSource, PartType, SigKind, SigSource, Transport};
use dockhand_linux::{BlockInventory, HostFacts, HostRoot, StablePathKind, UdevCheck, UdevSource, UdevVerdict};
use std::collections::BTreeSet;

fn live() -> BlockInventory {
    BlockInventory::read(&HostRoot::system(), UdevSource::DataFiles).expect("the inventory reads without privileges")
}

/// The development host: Ubuntu 24.04 with a USB system disk and three NVMe drives.
fn is_development_host() -> bool {
    let present = |kname: &str| std::path::Path::new(&format!("/sys/block/{kname}/size")).exists();
    let release = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let matches =
        ["sda", "nvme0n1", "nvme1n1", "nvme2n1"].into_iter().all(present) && release.contains("VERSION_ID=\"24.04\"");
    if !matches {
        println!("not applicable: this is not the development host");
    }
    matches
}

#[test]
fn live_inventory_reads_unprivileged_and_resolves_the_root_mount() {
    let facts = HostFacts::read(&HostRoot::system());
    let inventory = live();
    println!(
        "host: {:?} kernel {:?} uid {:?} md {:?}",
        facts.os_release.as_ref().map(|o| o.pretty_name.clone()),
        facts.kernel_release,
        facts.effective_uid,
        facts.md_personalities
    );
    println!("{}", inventory.summary());
    assert!(facts.kernel_release.is_ok() && facts.hostname.is_ok() && facts.effective_uid.is_ok());
    let root = inventory.mounts.iter().find(|m| m.target == "/").expect("a root mount");
    assert!(!matches!(root.source, BlockSource::Unknown(_)), "the root mount resolves: {:?}", root.source);
    let ids: BTreeSet<_> = inventory.disks.iter().map(|e| &e.disk.id).collect();
    assert_eq!(ids.len(), inventory.disks.len(), "disk identities are distinct");
    for entry in &inventory.disks {
        assert!(!entry.disk.id.0.contains(&entry.disk.kname), "{} holds its kernel name", entry.disk.id);
        assert!(entry.disk.geometry.total_sectors().is_ok(), "{} has a consistent geometry", entry.disk.kname);
    }
}

/// T-75: the data file reader agrees with udevadm for every block device.
#[test]
fn t75_live_udev_reader_agrees_with_udevadm() {
    let check = UdevCheck::run(&HostRoot::system()).expect("a readable /sys/block");
    for (kname, verdict) in &check.verdicts {
        println!("T-75 {kname}: {verdict:?}");
        if let UdevVerdict::UdevadmFailed(dockhand_linux::UdevadmError::NotInstalled) = verdict {
            println!("not run: udevadm is not installed on this host");
            return;
        }
    }
    assert!(!check.verdicts.is_empty());
    assert!(check.all_agree());
    assert_eq!(check.source(), UdevSource::DataFiles);
}

#[test]
fn development_host_has_exactly_its_four_disks() {
    if !is_development_host() {
        return;
    }
    let inventory = live();
    assert_eq!(inventory.unresolved, Vec::<String>::new());
    let knames: BTreeSet<&str> = inventory.disks.iter().map(|e| e.disk.kname.as_str()).collect();
    assert_eq!(knames, BTreeSet::from(["nvme0n1", "nvme1n1", "nvme2n1", "sda"]));

    let sda = &inventory.disk("sda").unwrap().disk;
    assert_eq!(sda.transport, Transport::Usb);
    assert_eq!(sda.partitions.len(), 2);
    let (efi, root) = (&sda.partitions[0], &sda.partitions[1]);
    assert_eq!(efi.part_type, PartType::Efi);
    let signatures: Vec<_> = [efi, root].iter().map(|p| p.signature.clone().expect("a signature")).collect();
    assert_eq!((signatures[0].kind.clone(), signatures[1].kind.clone()), (SigKind::Vfat, SigKind::Xfs));
    assert!(signatures.iter().all(|s| s.source == SigSource::ReportedByUdev), "an ordinary user cannot probe: E-14");
    assert!(sda.stable_path.starts_with("/dev/disk/by-id/wwn-"));

    let mount = inventory.mounts.iter().find(|m| m.target == "/").unwrap();
    assert_eq!(mount.source, BlockSource::Device(DeviceRef::Part(root.id.clone())));
    let boot = inventory.mounts.iter().find(|m| m.target == "/boot/efi").unwrap();
    assert_eq!(boot.source, BlockSource::Device(DeviceRef::Part(efi.id.clone())));
    // The swap file lives on the root filesystem, so active swap leads to sda too.
    assert!(inventory.swaps.iter().all(|s| *s == mount.source), "{:?}", inventory.swaps);
}

#[test]
fn development_host_nvme_disks_have_distinct_stable_identities() {
    if !is_development_host() {
        return;
    }
    let inventory = live();
    let nvme: Vec<_> = inventory.disks.iter().filter(|e| e.disk.kname.starts_with("nvme")).collect();
    assert_eq!(nvme.len(), 3);
    assert_eq!(nvme.iter().map(|e| &e.disk.id).collect::<BTreeSet<_>>().len(), 3);
    assert_eq!(nvme.iter().map(|e| &e.disk.stable_path).collect::<BTreeSet<_>>().len(), 3);
    for entry in nvme {
        let disk = &entry.disk;
        assert_eq!(disk.transport, Transport::Nvme);
        assert!(!entry.identity.is_ambiguous());
        assert_eq!(entry.stable_path_kind, StablePathKind::ById);
        assert!(disk.stable_path.starts_with("/dev/disk/by-id/nvme-"), "{}", disk.stable_path);
        assert!(std::path::Path::new(&disk.stable_path).exists(), "{} exists", disk.stable_path);
        assert!(disk.pci_address.is_some() && disk.wwn.is_some() && !disk.serial.is_empty());
        assert_eq!(disk.geometry.size_bytes % 512, 0);
        assert!(disk.geometry.size_bytes > 1_900_000_000_000);
    }
}

/// True while the lab drives are untouched. Once a lab run builds an array or
/// a pool on them this fails, and that is the correct report, not a defect.
#[test]
fn development_host_nvme_disks_report_blank() {
    if !is_development_host() {
        return;
    }
    let inventory = live();
    for entry in inventory.disks.iter().filter(|e| e.disk.kname.starts_with("nvme")) {
        assert!(entry.disk.is_blank(), "{} is not blank: {:?}", entry.disk.kname, entry.disk);
        assert!(inventory.node(&entry.disk.kname).unwrap().holders.is_empty());
    }
}
