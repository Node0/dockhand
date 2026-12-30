//! Readers against captured hosts in `fixtures/`.
mod common;
use common::{Tree, capture_root, fixture, sections};
use dockhand_core::ids::ArrayUuid;
use dockhand_core::inventory::{BlockSource, PartType, PartitionTable, SigKind, SigSource, Transport};
use dockhand_linux::{
    BlockInventory, DevNum, HostFacts, MdPersonalities, StablePathKind, UdevAgreement, UdevRecord, UdevSource,
};

const STANDIN: &str = "proxmox-ve-standin";

#[test]
fn standin_capture_yields_disks_partitions_and_signatures() {
    let root = capture_root(STANDIN);
    let inventory = BlockInventory::read(&root, UdevSource::DataFiles).unwrap();
    println!("{}", inventory.summary());
    // The capture's sysfs walk timed out after vdf (`[exit 124]`), so vdg to
    // vdm have no attributes. They must be reported, not invented.
    let knames: Vec<&str> = inventory.disks.iter().map(|e| e.disk.kname.as_str()).collect();
    assert_eq!(knames, vec!["vda", "vdb", "vdc", "vdd", "vde", "vdf"]);
    for missing in ["vdg", "vdh", "vdi", "vdj", "vdk", "vdl", "vdm"] {
        let reported =
            inventory.unresolved.iter().any(|u| u.starts_with(&format!("{missing}: ")) && u.contains("size: missing"));
        assert!(reported, "{missing} must be unresolved: {:#?}", inventory.unresolved);
    }

    let vda = inventory.disk("vda").unwrap();
    assert_eq!(vda.disk.geometry.size_bytes, 8_388_608 * 512);
    assert_eq!((vda.disk.transport, vda.disk.table), (Transport::Virtio, PartitionTable::None));
    assert_eq!(vda.disk.pci_address.as_deref(), Some("0000:00:04.0"));
    assert_eq!(vda.disk.stable_path, "/dev/disk/by-id/virtio-SERIAL-02");
    assert_eq!(vda.stable_path_kind, StablePathKind::ById);
    assert!(!vda.identity.is_ambiguous());
    let signature = vda.disk.signature.as_ref().expect("a filesystem on the whole disk");
    assert_eq!((signature.kind.clone(), signature.source), (SigKind::Ext4, SigSource::ReportedByUdev));
    assert!(!vda.disk.is_blank());

    // ZFS partitioned vdb itself: a data partition and the reserved partition 9.
    let vdb = &inventory.disk("vdb").unwrap().disk;
    assert_eq!(vdb.table, PartitionTable::Gpt);
    assert_eq!(vdb.partitions.iter().map(|p| p.number).collect::<Vec<_>>(), vec![1, 9]);
    let data = &vdb.partitions[0];
    assert_eq!((data.extent.first_lba, data.extent.sectors()), (2048, 634_880));
    assert_eq!(data.part_type, PartType::Zfs);
    assert_eq!(data.part_uuid.as_deref(), Some("e3487bac-893d-ae40-bf79-8070c4583e73"));
    let signature = data.signature.as_ref().unwrap();
    assert_eq!((signature.kind.clone(), signature.label.as_deref()), (SigKind::ZfsMember, Some("tank")));
    assert_eq!(vdb.partitions[1].part_type, PartType::Other("6a945a3b-1dd2-11b2-99a6-080020736631".into()));
    assert_eq!(data.id.0, format!("{}-part1", vdb.id));

    let ids: std::collections::BTreeSet<_> = inventory.disks.iter().map(|e| e.disk.id.clone()).collect();
    assert_eq!(ids.len(), inventory.disks.len(), "identities are distinct");
}

#[test]
fn standin_capture_md_zvol_and_mounts() {
    let root = capture_root(STANDIN);
    let inventory = BlockInventory::read(&root, UdevSource::DataFiles).unwrap();
    // md attributes were not captured, so the UUID comes from udev and the
    // members from `slaves`, with the gap recorded.
    let md = &inventory.md_nodes[0];
    assert_eq!(md.kname, "md127");
    assert_eq!(md.uuid, ArrayUuid::parse("836b9080:64ad86f7:2aba7ba0:3699dbbb"));
    assert_eq!(md.name.as_deref(), Some("HOST:scratch"));
    assert_eq!(md.members.iter().map(|m| m.kname.as_str()).collect::<Vec<_>>(), vec!["vdh", "vdi"]);
    assert_eq!(md.size_bytes, 653_312 * 512);
    assert!(inventory.unresolved.iter().any(|u| u == "md127: md attributes are not readable"));
    assert!(inventory.unresolved.iter().any(|u| u == "md127: slave vdh is not a known block device"));

    // The zvol's sysfs attributes are past the truncation, so it is unresolved too.
    assert!(inventory.unresolved.iter().any(|u| u.starts_with("zd0: ")));
    assert!(!inventory.block_sources.contains_key("zd0"));
    let source = |target: &str| inventory.mounts.iter().find(|m| m.target == target).unwrap().source.clone();
    assert_eq!(source("/"), BlockSource::Device(inventory.device_ref("vda").unwrap()));
    assert_eq!(source("/hot"), BlockSource::Dataset("hot".into()));
    assert_eq!(source("/tank/guests/subvol-101-disk-0"), BlockSource::Dataset("tank/guests/subvol-101-disk-0".into()));
    assert!(inventory.swaps.is_empty());
    assert_eq!(inventory.device_numbers["vdb9"], DevNum { major: 253, minor: 25 });

    let facts = HostFacts::read(&root);
    let os = facts.os_release.unwrap();
    assert_eq!((os.id.as_deref(), os.version_id.as_deref()), (Some("ubuntu"), Some("26.04")));
    assert_eq!(os.id_like, vec!["debian"]);
    assert_eq!(facts.kernel_release.as_deref(), Ok("7.0.0-56-generic"));
    assert_eq!(facts.md_personalities, Ok(MdPersonalities::MdstatAbsent), "the capture root holds no /proc/mdstat");
}

/// T-75 on a captured host: both halves were recorded by the same script run.
#[test]
fn t75_captured_data_files_agree_with_captured_udevadm() {
    let data = sections(&fixture(&format!("{STANDIN}/udev-data.log")));
    let properties = sections(&fixture(&format!("{STANDIN}/udev-properties.log")));
    assert_eq!(data.len(), 25);
    assert_eq!(properties.len(), data.len());
    for (command, body) in &properties {
        let udevadm = UdevRecord::parse_udevadm(body);
        let number = format!("{}:{}", udevadm.properties["MAJOR"], udevadm.properties["MINOR"]);
        let file = data.iter().find(|(c, _)| c.ends_with(&format!("/b{number}"))).expect("a data file for each device");
        let agreement = UdevRecord::parse_data_file(&file.1).compare(&udevadm);
        assert_eq!(agreement, UdevAgreement::Agrees, "{command}");
    }
}

/// MD sysfs values as an ordinary user read them on Ubuntu 24.04 (E-14).
#[test]
fn ubuntu_2404_md_sysfs_capture_parses() {
    let log = sections(&fixture("ubuntu-24.04-ga/unprivileged.log"));
    let (_, sysfs) = log.iter().find(|(c, _)| c.contains("cd /sys/block/md127/md")).expect("the md sysfs section");
    let (_, udev) = log.iter().find(|(c, _)| c.contains("udevadm info -q property -n /dev/md127")).unwrap();
    let mut tree = Tree::new();
    let md = tree.virtual_node("md127", "9:127", 653_312);
    for name in ["vdb", "vdc"] {
        tree.virtual_node(name, if name == "vdb" { "253:16" } else { "253:32" }, 655_360);
        tree.holds("md127", name);
    }
    for line in sysfs.lines() {
        if let [device, state, slot] = line.split_whitespace().collect::<Vec<_>>().as_slice() {
            let slot = slot.strip_prefix("slot=").unwrap();
            tree.root.file(&format!("{md}/md/{device}/state"), state).file(&format!("{md}/md/{device}/slot"), slot);
            tree.root.link(&format!("{md}/md/rd{slot}"), device);
        } else if let Some((name, value)) = line.split_once('=') {
            tree.root.file(&format!("{md}/md/{name}"), &format!("{value}\n"));
        }
    }
    let record = UdevRecord::parse_udevadm(udev);
    let data_file: String = record.properties.iter().map(|(k, v)| format!("E:{k}={v}\n")).collect();
    tree.root.file("/run/udev/data/b9:127", &data_file);
    let inventory = BlockInventory::read(&tree.root, UdevSource::DataFiles).unwrap();
    let node = &inventory.md_nodes[0];
    // sysfs: c610eaf7-81cf-78ed-acc6-515c37b4d7d4. udev: c610eaf7:81cf78ed:acc6515c:37b4d7d4.
    assert_eq!(node.raw.uuid.as_deref(), Some("c610eaf7-81cf-78ed-acc6-515c37b4d7d4"));
    assert_eq!(node.uuid, ArrayUuid::parse(&record.properties["MD_UUID"]));
    assert_eq!((node.raw.level.as_deref(), node.raid_disks(), node.degraded()), (Some("raid1"), Some(2), Some(0)));
    assert_eq!((node.raw.array_state.as_deref(), node.raw.sync_action.as_deref()), (Some("clean"), Some("idle")));
    assert_eq!((node.raw.metadata_version.as_deref(), node.chunk_bytes()), (Some("1.2"), None));
    assert_eq!(node.name.as_deref(), Some("gpu-lab:u"));
    let members: Vec<_> = node.members.iter().map(|m| (m.kname.as_str(), m.slot, m.state.as_deref())).collect();
    assert_eq!(members, vec![("vdb", Some(0), Some("in_sync")), ("vdc", Some(1), Some("in_sync"))]);
}
