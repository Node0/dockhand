//! T-64: guest names, descriptions, credentials, and keys never cross the
//! root reader's socket or reach MCP. The parsers are where they are dropped,
//! so this feeds them the configuration that `lab/test-capture-proxmox.sh`
//! plants (every secret there is spelled SECRET...), unfiltered, and looks for
//! any trace in what comes out: the Debug form and the serde form.
use dockhand_core::pve::{GuestKind, PveView};
use dockhand_proxmox::{ClusterFs, FileRead, GuestFile, NodeName, ProductEvidence, PveEvidence};
use std::collections::BTreeSet;

const STORAGE: &str = "dir: local\n\tpath /var/lib/vz\n\tcontent iso,backup\n\nzfspool: tank-guests\n\tpool tank/guests\n\
    \tcontent images,rootdir\n\tmountpoint /tank/guests\n\ncifs: nas\n\tserver 10.9.8.7\n\tshare SECRETSHARE\n\
    \tusername SECRETUSER\n\tpassword SECRETPASS\n\tdomain SECRETDOMAIN\n\tfingerprint SECRETPRINT\n";
const VM: &str = "#SECRETNOTE\nname: SECRETNAME\ndescription: SECRETDESC\ncipassword: SECRETPW\nciuser: SECRETCIUSER\n\
    sshkeys: SECRETKEY\nnet0: virtio=AA:BB:CC:11:22:33,bridge=vmbr0\nsearchdomain: SECRETDOMAIN\ntags: SECRETTAG\n\
    scsi0: tank-guests:vm-102-disk-0,size=64M,serial=SECRETSER\nscsi1: /dev/disk/by-id/virtio-LAB-12,size=320M\n\
    hostpci0: 0000:01:00,pcie=1\nhostpci1: mapping=nvme-pass\nSECRETBARE\n[SECRETSNAP]\nname: SECRETOLDNAME\n\
    scsi0: tank-guests:vm-102-disk-0\n";
const CT: &str = "arch: amd64\nhostname: SECRETCT\n#SECRETCTNOTE\nrootfs: tank-guests:subvol-101-disk-0,size=64M\n\
    mp0: /tank/guests/data,mp=/SECRETMOUNT\nnet0: name=eth0,hwaddr=AA:BB:CC:11:22:44,ip=10.9.8.6/24\n\
    lxc.environment: TOKEN=SECRETENV\n";
const MAPPING: &str = "nvme-pass\n\tdescription SECRETDESC\n\tmap id=144d:a80a,node=SECRETNODE,path=0000:01:00.0\n";

fn evidence() -> PveEvidence {
    let guest = |vmid, kind, text: &str| GuestFile { vmid, kind, read: FileRead::Text(text.to_owned()) };
    PveEvidence {
        product: ProductEvidence::ProxmoxVe,
        cluster_fs: ClusterFs::Mounted,
        node: NodeName::Known("SECRETNODE".to_owned()),
        storage_cfg: FileRead::Text(STORAGE.to_owned()),
        pci_mappings: FileRead::Text(MAPPING.to_owned()),
        guests: vec![guest(102, GuestKind::Vm, VM), guest(101, GuestKind::Container, CT)],
        boot_uuids: FileRead::Text("ABCD-1234\n".to_owned()),
        running: BTreeSet::from([102]),
    }
}

fn assert_clean(view: &PveView) {
    let debug = format!("{view:?}");
    let wire = serde_json::to_string(view).unwrap();
    for needle in ["SECRET", "10.9.8", "AA:BB", "vmbr0", "eth0", "amd64", "serial", "bridge"] {
        assert!(!debug.contains(needle), "{needle} in Debug output: {debug}");
        assert!(!wire.contains(needle), "{needle} in serde output: {wire}");
    }
}

#[test]
fn t64_planted_secrets_do_not_survive_parsing() {
    let view = evidence().decide();
    let PveView::Read(config) = &view else { panic!("expected a read, got {view:?}") };
    // The parse did real work, so an empty result cannot pass this test.
    assert_eq!(config.storages.len(), 3);
    assert_eq!(config.guests.len(), 2);
    assert_eq!(config.guests[1].pci_addresses, ["0000:01:00", "0000:01:00.0"]);
    assert_eq!(config.guests[1].volumes.len(), 1);
    assert_eq!(config.guests[0].bind_mounts, ["/tank/guests/data"]);
    assert_clean(&view);
}

/// A parse error also crosses the socket. It must name the place, not quote
/// the line.
#[test]
fn t64_a_parse_error_does_not_quote_the_file() {
    for (broken, at) in [
        (VM.replace("scsi0: tank-guests:vm-102-disk-0,", "scsi0: SECRETVALUE,"), "qemu-server/102.conf line 10"),
        (VM.replace("mapping=nvme-pass", "mapping=SECRETMAPPING"), "qemu-server/102.conf line 13"),
    ] {
        let mut evidence = evidence();
        evidence.guests[0].read = FileRead::Text(broken);
        let view = evidence.decide();
        assert!(format!("{view:?}").contains(at), "{view:?}");
        assert_clean(&view);
    }
    let mut evidence = evidence();
    evidence.storage_cfg = FileRead::Text(format!("{STORAGE}SECRETGARBAGE\n"));
    let view = evidence.decide();
    assert!(matches!(view, PveView::Unreadable(_)));
    assert_clean(&view);
}
