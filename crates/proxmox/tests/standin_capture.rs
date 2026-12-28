//! T-65: every parser accepts the files produced by the capture script.
//!
//! The only capture available is `fixtures/proxmox-ve-standin/`: Ubuntu 26.04
//! with an invented `/etc/pve` and a fake `pveversion`. Passing here shows the
//! parsers agree with the capture script. It shows nothing about Proxmox VE,
//! and no S-n fact is confirmed by it. Run this again against
//! `fixtures/proxmox-ve-9.3/` when that capture exists.
use dockhand_core::pve::{GuestKind, GuestVolume, PveStorageKind, PveUnreadable, PveView};
use dockhand_proxmox::{
    BootUuids, CaptureLog, ClusterFs, ConfigCapture, FileRead, GuestConfig, NodeName, PciMappings, ProductEvidence,
    PveEvidence, StorageCfg,
};
use std::collections::BTreeSet;
use std::path::PathBuf;

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/proxmox-ve-standin")
}

fn fixture(name: &str) -> String {
    std::fs::read_to_string(fixture_dir().join(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn evidence() -> PveEvidence {
    let identity = CaptureLog::parse("identity.log", &fixture("identity.log")).unwrap();
    let proxmox = CaptureLog::parse("proxmox.log", &fixture("proxmox.log")).unwrap();
    let config = ConfigCapture::parse(&fixture("proxmox-config.log")).unwrap();
    PveEvidence::from_capture(&identity, &proxmox, Some(&config))
}

#[test]
fn t65_every_command_log_in_the_capture_parses() {
    let mut seen = 0;
    for entry in std::fs::read_dir(fixture_dir()).unwrap() {
        let name = entry.unwrap().file_name().into_string().unwrap();
        if name == "proxmox-config.log" || name == "SELF-CHECK.txt" {
            continue;
        }
        let log = CaptureLog::parse(&name, &fixture(&name)).unwrap_or_else(|e| panic!("{e}"));
        assert!(!log.commands.is_empty(), "{name} holds no command block");
        assert!(log.notes.is_empty(), "{name} has text outside its blocks: {:?}", log.notes);
        seen += 1;
    }
    assert!(seen >= 14, "expected the whole capture, found {seen} logs");
    // SELF-CHECK.txt is prose, not a command log.
    let check = CaptureLog::parse("SELF-CHECK.txt", &fixture("SELF-CHECK.txt")).unwrap();
    assert_eq!((check.commands.len(), check.notes.len()), (0, 1));
}

#[test]
fn t65_each_parser_accepts_its_section() {
    let config = ConfigCapture::parse(&fixture("proxmox-config.log")).unwrap();
    let node = NodeName::Masked;

    let storages = StorageCfg::parse(config.storage_cfg.as_deref().unwrap(), &node).unwrap();
    let names: Vec<&str> = storages.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["local", "tank-guests", "nas"]);
    assert_eq!(storages[0].kind, PveStorageKind::Dir { path: "/var/lib/vz".into() });
    assert_eq!(storages[0].content, ["iso", "backup"]);
    assert_eq!(storages[1].kind, PveStorageKind::ZfsPool { dataset: "tank/guests".into() });
    assert_eq!(storages[1].content, ["images", "rootdir"]);
    assert_eq!(storages[2].kind, PveStorageKind::Other { kind: "cifs".into() });
    assert!(storages.iter().all(|s| s.enabled));

    let mappings = PciMappings::parse(config.pci_mappings.as_deref().unwrap(), &node).unwrap();
    assert_eq!(mappings.resolve("nvme-pass").unwrap(), ["0000:01:00.0"]);

    let text = |vmid: u32| match &config.guests.iter().find(|g| g.vmid == vmid).unwrap().read {
        FileRead::Text(text) => text.clone(),
        other => panic!("{other:?}"),
    };
    let disk = GuestVolume { storage: "tank-guests".into(), volume: "vm-102-disk-0".into() };
    let vm = GuestConfig::parse_vm(102, &text(102), &mappings).unwrap();
    assert_eq!(vm.current.volumes, std::slice::from_ref(&disk));
    assert_eq!(vm.current.device_paths, ["/dev/disk/by-id/virtio-SERIAL-14"]);
    assert_eq!(vm.current.pci_addresses, ["0000:01:00"]);
    // The snapshot section is kept apart, and merging it adds no duplicate.
    assert_eq!(vm.snapshots.volumes, std::slice::from_ref(&disk));
    assert!(vm.snapshots.device_paths.is_empty() && vm.snapshots.pci_addresses.is_empty());
    assert_eq!(vm.into_guest(&BTreeSet::new()).volumes, [disk]);

    let ct = GuestConfig::parse_container(101, &text(101)).unwrap().into_guest(&BTreeSet::new());
    assert_eq!(ct.kind, GuestKind::Container);
    assert_eq!(ct.volumes, [GuestVolume { storage: "tank-guests".into(), volume: "subvol-101-disk-0".into() }]);
    assert_eq!(ct.bind_mounts, ["/tank/guests/data"]);
    assert!(ct.device_paths.is_empty() && ct.pci_addresses.is_empty());

    let identity = CaptureLog::parse("identity.log", &fixture("identity.log")).unwrap();
    let uuids = &identity.find("proxmox-boot-uuids").unwrap().output;
    assert_eq!(BootUuids::parse(uuids).unwrap(), ["ABCD-1234"]);
}

/// The stand-in's own evidence says what it is: `pveversion` answers, but
/// `/etc/pve` is ext2/ext3, not the cluster filesystem. That is T-55's case,
/// so its registrations are unknown.
#[test]
fn the_stand_in_is_not_a_mounted_proxmox_host() {
    let evidence = evidence();
    assert_eq!(evidence.product, ProductEvidence::ProxmoxVe);
    assert_eq!(evidence.cluster_fs, ClusterFs::NotMounted);
    assert!(evidence.running.is_empty());
    assert_eq!(evidence.decide(), PveView::Unreadable(PveUnreadable::ClusterFsNotMounted));
}

/// With the mount check overridden, the decision assembles the whole view.
/// The override exists only to exercise the parsers end to end.
#[test]
fn t65_the_decision_assembles_the_captured_configuration() {
    let evidence = PveEvidence { cluster_fs: ClusterFs::Mounted, running: BTreeSet::from([102]), ..evidence() };
    let PveView::Read(config) = evidence.decide() else { panic!("expected a read") };
    assert_eq!(config.storages.len(), 3);
    assert_eq!(config.boot_uuids, ["ABCD-1234"]);
    let labels: Vec<String> = config.guests.iter().map(|g| format!("{} {}", g.label(), g.running)).collect();
    assert_eq!(labels, ["CT 101 false", "VM 102 true"]);
    assert!(config.storages[1].uses_dataset("tank"));
}
