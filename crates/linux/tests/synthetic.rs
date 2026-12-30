//! Inventory over synthetic trees: geometry, transports, partitions, MD,
//! identity, mounts, swaps, LVM, and the ways a view can be incomplete.
mod common;
use common::{NVME0, NVME1, SATA, Tree, USB};
use dockhand_core::geometry::Extent;
use dockhand_core::ids::{ArrayUuid, DeviceRef};
use dockhand_core::inventory::{BlockSource, PartType, PartitionTable, SigKind, SigSource, Transport};
use dockhand_linux::{
    AmbiguityReason, BlockInventory, DiskIdentity, IdentityBasis, MemoryRoot, StablePathKind, UdevSource,
};

const WWN_A: &str = "0x5000c500a1b2c3d4";
const EUI: &str = "eui.0025385b21404321";

/// A 512e SATA disk with an EFI partition and a RAID member partition.
fn sata_disk(tree: &mut Tree, kname: &str, dev_major_minor: (u32, u32), device_dir: &str, serial: &str, wwn: &str) {
    let (major, minor) = dev_major_minor;
    let dir = tree.disk(kname, &format!("{major}:{minor}"), device_dir, 7_814_037_168, 512, 4096);
    tree.root.file(&format!("{device_dir}/model"), "ST4000VN008-2DR1\n");
    let by_id = format!("disk/by-id/wwn-{wwn}");
    let ata = format!("disk/by-id/ata-ST4000VN008-2DR1_{serial}");
    let common = [
        "ID_BUS=ata".to_owned(),
        format!("ID_SERIAL_SHORT={serial}"),
        format!("ID_WWN={wwn}"),
        "ID_PATH=pci-0000:00:1f.2-ata-1".to_owned(),
        "ID_PART_TABLE_TYPE=gpt".to_owned(),
    ];
    let common: Vec<&str> = common.iter().map(String::as_str).collect();
    tree.udev(&format!("{major}:{minor}"), &[&by_id, &ata], &common);
    tree.partition(&dir, &format!("{kname}1"), &format!("{major}:{}", minor + 1), 1, 2048, 1_048_576);
    tree.partition(&dir, &format!("{kname}2"), &format!("{major}:{}", minor + 2), 2, 1_050_624, 7_812_984_832);
    let mut efi = common.clone();
    efi.extend(["ID_FS_TYPE=vfat", "ID_FS_UUID=ABCD-1234", "ID_PART_ENTRY_TYPE=c12a7328-f81f-11d2-ba4b-00a0c93ec93b"]);
    efi.extend(["ID_PART_ENTRY_NUMBER=1", "ID_PART_ENTRY_UUID=11111111-2222-4333-8444-555555555555"]);
    tree.udev(&format!("{major}:{}", minor + 1), &[&format!("{by_id}-part1")], &efi);
    let mut raid = common.clone();
    raid.extend(["ID_FS_TYPE=linux_raid_member", "ID_FS_UUID=3bb187c5-1a2b-3c4d-5e6f-708192a3b4c5"]);
    raid.extend(["ID_FS_LABEL=lab:cache", "ID_PART_ENTRY_TYPE=a19d880f-05fc-4d3b-a006-743f0f84911e"]);
    tree.udev(&format!("{major}:{}", minor + 2), &[&format!("{by_id}-part2")], &raid);
}

/// A blank NVMe namespace. `logical` 4096 makes it 4Kn.
fn nvme_disk(
    tree: &mut Tree,
    kname: &str,
    dev: &str,
    controller: &str,
    serial: &str,
    wwid: &str,
    logical: u32,
) -> String {
    let dir = tree.disk(kname, dev, controller, 3_907_029_168, logical, 4096);
    tree.root
        .file(&format!("{controller}/model"), "ACME Fast 2TB                           \n")
        .file(&format!("{controller}/serial"), &format!("{serial}      \n"))
        .file(&format!("{dir}/wwid"), &format!("{wwid}\n"));
    let links = [format!("disk/by-id/nvme-ACME_Fast_2TB_{serial}"), format!("disk/by-id/nvme-{wwid}")];
    let links: Vec<&str> = links.iter().map(String::as_str).collect();
    tree.udev(dev, &links, &[&format!("ID_SERIAL=ACME_Fast_2TB_{serial}"), "ID_MODEL=ACME_Fast_2TB"]);
    dir
}

fn read(root: &MemoryRoot) -> BlockInventory {
    BlockInventory::read(root, UdevSource::DataFiles).expect("a readable /sys/block")
}

#[test]
fn sata_512e_disk_with_partitions() {
    let mut tree = Tree::new();
    sata_disk(&mut tree, "sda", (8, 0), SATA, "ZDH1ABCD", WWN_A);
    tree.root
        .file("/sys/block/loop0/size", "0\n")
        .file("/sys/block/sr0/size", "0\n")
        .file("/sys/block/zram0/size", "0\n");
    let inventory = read(&tree.root);
    assert_eq!(inventory.unresolved, Vec::<String>::new());
    assert_eq!(inventory.disks.len(), 1, "loop, sr, and zram are not disks");
    let entry = &inventory.disks[0];
    let disk = &entry.disk;
    // sysfs counts 512-byte units: 7814037168 * 512.
    assert_eq!(disk.geometry.size_bytes, 4_000_787_030_016);
    assert_eq!((disk.geometry.logical_sector, disk.geometry.physical_sector), (512, 4096));
    assert_eq!((disk.transport, disk.table), (Transport::Sata, PartitionTable::Gpt));
    assert_eq!(disk.pci_address.as_deref(), Some("0000:00:1f.2"));
    assert_eq!((disk.model.as_str(), disk.serial.as_str()), ("ST4000VN008-2DR1", "ZDH1ABCD"));
    assert_eq!(disk.wwn.as_deref(), Some(WWN_A));
    assert_eq!(disk.stable_path, format!("/dev/disk/by-id/wwn-{WWN_A}"));
    assert_eq!(entry.stable_path_kind, StablePathKind::ById);
    assert!(matches!(entry.identity, DiskIdentity::Stable { basis: IdentityBasis::WwnAndSerial, .. }));
    assert!(!disk.is_blank());

    assert_eq!(disk.partitions.len(), 2);
    let (efi, raid) = (&disk.partitions[0], &disk.partitions[1]);
    assert_eq!((efi.number, efi.part_type.clone()), (1, PartType::Efi));
    assert_eq!(efi.extent, Extent { first_lba: 2048, last_lba: 1_050_623 });
    assert_eq!(efi.part_uuid.as_deref(), Some("11111111-2222-4333-8444-555555555555"));
    let signature = efi.signature.as_ref().unwrap();
    assert_eq!((signature.kind.clone(), signature.source), (SigKind::Vfat, SigSource::ReportedByUdev));
    assert_eq!(raid.part_type, PartType::LinuxRaid);
    assert_eq!(raid.signature.as_ref().unwrap().kind, SigKind::LinuxRaidMember);
    assert_eq!(raid.signature.as_ref().unwrap().label.as_deref(), Some("lab:cache"));
    assert_eq!(raid.extent.last_lba, 7_814_035_455);
    assert_eq!(inventory.device_ref("sda2"), Some(DeviceRef::Part(raid.id.clone())));
    assert_eq!(inventory.device_numbers["sda2"].to_string(), "8:2");
}

#[test]
fn nvme_4kn_sizes_are_normalized_apart_from_the_sector_size() {
    let mut tree = Tree::new();
    let dir = nvme_disk(&mut tree, "nvme0n1", "259:0", NVME0, "S4EWNX0R", EUI, 4096);
    tree.partition(&dir, "nvme0n1p1", "259:1", 1, 2048, 2_097_152);
    tree.udev("259:1", &[], &["ID_PART_ENTRY_TYPE=0fc63daf-8483-4772-8e79-3d69d8477de4", "ID_FS_TYPE=ext4"]);
    tree.udev(
        "259:0",
        &[&format!("disk/by-id/nvme-{EUI}"), "disk/by-id/nvme-ACME_Fast_2TB_S4EWNX0R"],
        &["ID_PART_TABLE_TYPE=gpt", "ID_SERIAL=ACME_Fast_2TB_S4EWNX0R"],
    );
    let inventory = read(&tree.root);
    assert_eq!(inventory.unresolved, Vec::<String>::new());
    let disk = &inventory.disks[0].disk;
    assert_eq!(disk.geometry.size_bytes, 3_907_029_168 * 512);
    assert_eq!((disk.geometry.logical_sector, disk.geometry.physical_sector), (4096, 4096));
    assert_eq!(disk.geometry.total_sectors().unwrap(), 488_378_646);
    // start 2048 and size 2097152 are 512-byte units: 1 MiB and 1 GiB.
    assert_eq!(disk.partitions[0].extent, Extent { first_lba: 256, last_lba: 256 + 262_144 - 1 });
    assert_eq!(disk.partitions[0].part_type, PartType::LinuxFilesystem);
    assert_eq!(disk.partitions[0].signature.as_ref().unwrap().kind, SigKind::Ext4);
    assert_eq!(
        (disk.transport, disk.model.as_str(), disk.serial.as_str()),
        (Transport::Nvme, "ACME Fast 2TB", "S4EWNX0R")
    );
    assert_eq!(disk.wwn.as_deref(), Some(EUI));
    assert_eq!(disk.pci_address.as_deref(), Some("0000:c3:00.0"));
    assert_eq!(disk.stable_path, format!("/dev/disk/by-id/nvme-{EUI}"));
}

#[test]
fn usb_disk_is_usb_even_though_it_speaks_scsi_and_blank_means_blank() {
    let mut tree = Tree::new();
    tree.disk("sdb", "8:16", USB, 1_000_000, 512, 512);
    tree.udev(
        "8:16",
        &["disk/by-id/usb-Stick_0001-0:0"],
        &["ID_BUS=scsi", "ID_USB_DRIVER=uas", "ID_SERIAL_SHORT=0001"],
    );
    nvme_disk(&mut tree, "nvme0n1", "259:0", NVME0, "S4EWNX0R", EUI, 512);
    let inventory = read(&tree.root);
    let usb = &inventory.disk("sdb").unwrap().disk;
    assert_eq!(usb.transport, Transport::Usb);
    assert_eq!(usb.pci_address.as_deref(), Some("0000:03:00.3"), "the controller nearest the device");
    assert_eq!(usb.stable_path, "/dev/disk/by-id/usb-Stick_0001-0:0");
    assert!(usb.is_blank());
    assert!(inventory.disk("nvme0n1").unwrap().disk.is_blank());
    assert_eq!(inventory.disk("nvme0n1").unwrap().disk.table, PartitionTable::None);
}

#[test]
fn renumbered_kernel_name_keeps_the_same_identity() {
    let build = |kname: &str, dev: (u32, u32), other: &str, other_dev: (u32, u32)| {
        let mut tree = Tree::new();
        sata_disk(&mut tree, kname, dev, SATA, "ZDH1ABCD", WWN_A);
        let other_dir = SATA.replace("ata1", "ata2");
        sata_disk(&mut tree, other, other_dev, &other_dir, "ZDH9WXYZ", "0x5000c500ffffffff");
        read(&tree.root)
    };
    let before = build("sda", (8, 0), "sdb", (8, 16));
    let after = build("sdb", (8, 16), "sda", (8, 0));
    let (old, new) = (&before.disk("sda").unwrap().disk, &after.disk("sdb").unwrap().disk);
    assert_eq!(old.id, new.id);
    assert_eq!(old.stable_path, new.stable_path);
    assert_eq!(old.partitions[1].id, new.partitions[1].id);
    assert_ne!(old.partitions[1].kname, new.partitions[1].kname);
    assert_ne!(before.disk("sdb").unwrap().disk.id, old.id);
    for entry in before.disks.iter().chain(&after.disks) {
        assert!(!entry.disk.id.0.contains("sd"), "an identity never holds a kernel name: {}", entry.disk.id);
    }
    // The same holds for NVMe, where renumbering is routine (DH-21).
    let nvme = |kname: &str, controller: &str| {
        let mut tree = Tree::new();
        nvme_disk(&mut tree, kname, "259:0", controller, "S4EWNX0R", EUI, 512);
        read(&tree.root).disks[0].disk.id.clone()
    };
    assert_eq!(nvme("nvme0n1", NVME0), nvme("nvme1n1", NVME1));
}

#[test]
fn ambiguous_identities_are_explicit_and_never_collide() {
    let mut tree = Tree::new();
    // No WWN, no serial, no by-id link.
    tree.disk("vda", "253:0", "/sys/devices/pci0000:00/0000:00:04.0/virtio0", 2_000_000, 512, 512);
    tree.udev("253:0", &["disk/by-path/pci-0000:00:04.0"], &["ID_PATH=pci-0000:00:04.0"]);
    // Two bridges reporting one WWN and serial.
    for (kname, dev, port) in [("sdc", "8:32", "ata3"), ("sdd", "8:48", "ata4")] {
        tree.disk(
            kname,
            dev,
            &SATA.replace("ata1", port).replace("1f.2", if port == "ata3" { "1f.2" } else { "1f.5" }),
            100,
            512,
            512,
        );
        tree.udev(dev, &["disk/by-id/wwn-0x1"], &["ID_WWN=0x1", "ID_SERIAL_SHORT=SAME"]);
    }
    let inventory = read(&tree.root);
    let vda = inventory.disk("vda").unwrap();
    assert!(matches!(vda.identity, DiskIdentity::Ambiguous { reason: AmbiguityReason::NoWwnOrSerial, .. }));
    assert_eq!(vda.stable_path_kind, StablePathKind::KernelNameOnly);
    assert_eq!(vda.disk.stable_path, "/dev/vda");
    assert_eq!(vda.disk.transport, Transport::Virtio);
    assert!(!vda.disk.id.0.contains("vda"));
    let (c, d) = (inventory.disk("sdc").unwrap(), inventory.disk("sdd").unwrap());
    for entry in [c, d] {
        assert!(matches!(
            entry.identity,
            DiskIdentity::Ambiguous { reason: AmbiguityReason::SharedWithAnotherDisk, .. }
        ));
        assert_eq!(entry.identity.id(), &entry.disk.id);
    }
    assert_ne!(c.disk.id, d.disk.id);
}

/// Two SATA disks whose second partitions form md127, mounted at a path with a space.
fn md_tree() -> Tree {
    let mut tree = Tree::new();
    sata_disk(&mut tree, "sda", (8, 0), SATA, "ZDH1ABCD", WWN_A);
    sata_disk(&mut tree, "sdb", (8, 16), &SATA.replace("ata1", "ata2"), "ZDH9WXYZ", "0x5000c500ffffffff");
    nvme_disk(&mut tree, "nvme0n1", "259:0", NVME0, "S4EWNX0R", EUI, 512);
    let md = tree.virtual_node("md127", "9:127", 7_812_982_784);
    tree.holds("md127", "sda2");
    tree.holds("md127", "sdb2");
    tree.holds("md127", "nvme0n1");
    for (name, value) in [
        ("uuid", "3bb187c5-1a2b-3c4d-5e6f-708192a3b4c5"),
        ("level", "raid1"),
        ("raid_disks", "2"),
        ("chunk_size", "0"),
        ("array_state", "clean"),
        ("sync_action", "idle"),
        ("degraded", "0"),
        ("metadata_version", "1.2"),
    ] {
        tree.root.file(&format!("{md}/md/{name}"), &format!("{value}\n"));
    }
    for (member, slot, state) in [("sdb2", "1", "in_sync"), ("sda2", "0", "in_sync"), ("nvme0n1", "none", "spare")] {
        tree.root
            .file(&format!("{md}/md/dev-{member}/state"), &format!("{state}\n"))
            .file(&format!("{md}/md/dev-{member}/slot"), &format!("{slot}\n"));
        if slot != "none" {
            tree.root.link(&format!("{md}/md/rd{slot}"), &format!("dev-{member}"));
        }
    }
    tree.udev(
        "9:127",
        &["md/cache"],
        &["MD_UUID=3bb187c5:1a2b3c4d:5e6f7081:92a3b4c5", "MD_NAME=lab:cache", "ID_FS_TYPE=xfs"],
    );
    tree
}

#[test]
fn md_node_exposes_raw_values_members_by_slot_and_edges_both_ways() {
    let tree = md_tree();
    let inventory = read(&tree.root);
    assert_eq!(inventory.unresolved, Vec::<String>::new());
    assert_eq!(inventory.disks.len(), 3, "an md node is not a disk");
    let md = &inventory.md_nodes[0];
    assert_eq!(md.kname, "md127");
    // sysfs writes dashes, udev and mdadm write colons: one array (E-14).
    assert_eq!(md.uuid, ArrayUuid::parse("3BB187C5:1A2B3C4D:5E6F7081:92A3B4C5"));
    assert_eq!(md.raw.uuid.as_deref(), Some("3bb187c5-1a2b-3c4d-5e6f-708192a3b4c5"));
    assert_eq!((md.raw.level.as_deref(), md.raw.array_state.as_deref()), (Some("raid1"), Some("clean")));
    assert_eq!((md.raw.sync_action.as_deref(), md.raw.metadata_version.as_deref()), (Some("idle"), Some("1.2")));
    assert_eq!((md.raid_disks(), md.chunk_bytes(), md.degraded()), (Some(2), None, Some(0)));
    assert_eq!(md.name.as_deref(), Some("lab:cache"));
    assert_eq!(md.size_bytes, 7_812_982_784 * 512);
    let members: Vec<_> = md.members.iter().map(|m| (m.kname.as_str(), m.slot, m.state.as_deref())).collect();
    assert_eq!(
        members,
        vec![("sda2", Some(0), Some("in_sync")), ("sdb2", Some(1), Some("in_sync")), ("nvme0n1", None, Some("spare"))]
    );

    assert_eq!(inventory.node("sda2").unwrap().holders, vec!["md127"]);
    assert_eq!(inventory.node("md127").unwrap().slaves, vec!["nvme0n1", "sda2", "sdb2"]);
    assert_eq!(inventory.device_ref("md127"), Some(DeviceRef::Array(md.uuid.clone().unwrap())));
    assert!(matches!(inventory.device_ref("nvme0n1"), Some(DeviceRef::Disk(_))));
}

#[test]
fn mounts_and_swaps_resolve_to_inventory_devices() {
    let mut tree = md_tree();
    let lv = tree.virtual_node("dm-0", "252:0", 1000);
    tree.root.file(&format!("{lv}/dm/name"), "my--vg-root--lv\n").file(&format!("{lv}/dm/uuid"), "LVM-abcDEF\n");
    let crypt = tree.virtual_node("dm-1", "252:1", 1000);
    tree.root.file(&format!("{crypt}/dm/name"), "secret\n").file(&format!("{crypt}/dm/uuid"), "CRYPT-LUKS2-00\n");
    tree.holds("dm-0", "sda1");
    tree.virtual_node("zd0", "230:0", 1000);
    tree.udev("230:0", &["zvol/tank/vm-100-disk-0"], &[]);
    tree.udev("252:0", &[], &[]);
    tree.udev("252:1", &[], &[]);
    tree.root
        .file(
            "/proc/self/mountinfo",
            "31 1 252:0 / / rw,relatime shared:1 - ext4 /dev/mapper/my--vg-root--lv rw\n\
             46 31 8:1 / /boot/efi rw - vfat /dev/sda1 rw\n\
             60 31 9:127 / /srv/my\\040cache rw shared:9 master:2 - xfs /dev/md127 rw\n\
             61 31 0:40 / /tank rw - zfs tank rw\n\
             62 31 0:41 / /proc rw - proc proc rw\n\
             63 31 252:1 / /vault rw - ext4 /dev/mapper/secret rw\n\
             64 31 7:3 / /snap/x ro - squashfs /dev/loop3 ro\n\
             65 31 0:50 / /b rw - btrfs /dev/sdb1 rw\n\
             66 31 230:0 / /z rw - ext4 /dev/zd0 rw\n",
        )
        .file(
            "/proc/swaps",
            "Filename Type Size Used Priority\n/dev/sdb1 partition 100 0 -2\n\
             /srv/my\\040cache/swap.img file 100 0 -3\n/swap.img file 100 0 -4\n/dev/zram0 partition 5 0 100\n",
        );
    let inventory = read(&tree.root);
    assert_eq!(inventory.unresolved, Vec::<String>::new());
    let source = |target: &str| inventory.mounts.iter().find(|m| m.target == target).unwrap().source.clone();
    let part = |kname: &str| BlockSource::Device(inventory.device_ref(kname).unwrap());
    assert_eq!(source("/"), BlockSource::LogicalVolume { vg: "my-vg".into() });
    assert_eq!(source("/boot/efi"), part("sda1"));
    assert_eq!(
        source("/srv/my cache"),
        BlockSource::Device(DeviceRef::Array(inventory.md_nodes[0].uuid.clone().unwrap()))
    );
    assert_eq!(source("/tank"), BlockSource::Dataset("tank".into()));
    assert_eq!(source("/proc"), BlockSource::Unknown("proc".into()));
    assert_eq!(source("/vault"), BlockSource::Unknown("dm-1 (secret)".into()), "an unknown holder stays visible");
    assert_eq!(source("/snap/x"), BlockSource::Unknown("/dev/loop3".into()));
    assert_eq!(source("/b"), part("sdb1"), "an anonymous device number falls back to the source path");
    assert_eq!(source("/z"), BlockSource::Dataset("tank/vm-100-disk-0".into()));
    assert_eq!(inventory.mounts.len(), 9);
    assert_eq!(inventory.mounts[1].options, "rw");

    // A swap file is on the device of the filesystem that holds it.
    let array = source("/srv/my cache");
    let root_lv = BlockSource::LogicalVolume { vg: "my-vg".into() };
    assert_eq!(inventory.swaps, vec![part("sdb1"), array, root_lv, BlockSource::Unknown("/dev/zram0".into())]);

    assert_eq!(inventory.volume_groups.len(), 1);
    assert_eq!(inventory.volume_groups[0].name, "my-vg");
    assert_eq!(inventory.volume_groups[0].physical_volumes, vec![inventory.device_ref("sda1").unwrap()]);
}

#[test]
fn an_incomplete_view_is_recorded_and_never_guessed() {
    let mut tree = Tree::new();
    sata_disk(&mut tree, "sda", (8, 0), SATA, "ZDH1ABCD", WWN_A);
    // No udev record at all: the disk must not look blank.
    let bare = SATA.replace("ata1", "ata2");
    tree.disk("sdb", "8:16", &bare, 1000, 512, 512);
    // A one-sided holder edge, and a holder that does not exist.
    tree.root.file("/sys/class/block/sda1/holders/md0", "").file("/sys/class/block/sda2/holders/sdb", "");
    // Malformed and unreadable attributes drop the node, with a reason.
    let bad = tree.disk("sdc", "8:32", &SATA.replace("ata1", "ata3"), 1000, 512, 512);
    tree.root.file(&format!("{bad}/size"), "lots\n");
    let denied = tree.disk("sdd", "8:48", &SATA.replace("ata1", "ata4"), 1000, 512, 512);
    tree.root.deny(&format!("{denied}/queue/logical_block_size"));
    tree.root.link("/sys/class/block/sdz", "/sys/devices/nowhere/sdz");
    tree.root.remove("/proc/self/mountinfo").deny("/proc/swaps");

    let inventory = read(&tree.root);
    let sdb = &inventory.disk("sdb").unwrap().disk;
    assert_eq!(sdb.table, PartitionTable::Unknown);
    assert!(!sdb.is_blank(), "no udev record is not evidence of a blank disk");
    assert!(inventory.disk("sdc").is_none() && inventory.disk("sdd").is_none());
    let has = |needle: &str| inventory.unresolved.iter().any(|line| line.contains(needle));
    assert!(has("sdb: no udev record"), "{:#?}", inventory.unresolved);
    assert!(has("sda1: holder md0 is not a known block device"));
    assert!(has("sda2: holder sdb does not list it as a slave"));
    assert!(has("sdc: /sys/block/sdc/size: malformed"));
    assert!(has("sdd: /sys/block/sdd/queue/logical_block_size: needs root"));
    assert!(has("sdz: listed in /sys/class/block but not reached"));
    assert!(has("mounts: /proc/self/mountinfo: missing"));
    assert!(has("swaps: /proc/swaps: needs root"));
    assert!(!inventory.summary().is_empty());

    assert!(BlockInventory::read(&MemoryRoot::new(), UdevSource::DataFiles).unwrap_err().is_missing());
}
