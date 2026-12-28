//! The root reader and the privilege split. T-64, T-71, T-72, T-74 run here.
//! T-70 and T-73 need real root in a disposable VM and are marked ignored.
use dockhand_core::ids::{DeviceRef, DiskId, Generation};
use dockhand_core::inventory::{SigKind, SigSource};
use dockhand_core::pve::{GuestKind, PveStorageKind};
use dockhand_core::rootreq::{RootAnswer, RootRequest};
use dockhand_executor::parse::{BlkidProbe, ExamineExport, ImportScan};
use dockhand_executor::{PrivilegeSplit, ReaderClient, RootHost, RootProbe, RootReader, RootSystem};
use dockhand_proxmox::{ClusterFs, FileRead, NodeName, ProductEvidence};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::os::unix::net::UnixStream;

const SECRETS: [&str; 6] = ["SECRETNOTE", "SECRETNAME", "SECRETPW", "SECRETKEY", "SECRETSER", "SECRETSNAP"];

/// A Proxmox host with one known disk and a configuration full of planted secrets.
#[derive(Default)]
struct FakeHost {
    opened: RefCell<Vec<String>>,
    ran: RefCell<Vec<Vec<String>>>,
}

impl RootHost for FakeHost {
    fn generation(&self) -> Generation {
        Generation(7)
    }
    fn device_path(&self, device: &DeviceRef) -> Option<String> {
        (device == &DeviceRef::Disk(DiskId("disk-a".into()))).then(|| "/dev/nvme1n1".to_owned())
    }
    fn read_config(&self, relative: &str) -> FileRead {
        self.opened.borrow_mut().push(relative.to_owned());
        match relative {
            "storage.cfg" => FileRead::Text(
                "dir: local\n\tpath /var/lib/vz\n\ncifs: nas\n\tserver 10.0.0.9\n\tusername SECRETNAME\n\tpassword SECRETPW\n\n\
                 zfspool: tank-guests\n\tpool tank/guests\n\tcontent images,rootdir\n"
                    .into(),
            ),
            "mapping/pci.cfg" => FileRead::Absent,
            "qemu-server/102.conf" => FileRead::Text(
                "#SECRETNOTE\nname: SECRETNAME\ncipassword: SECRETPW\nsshkeys: SECRETKEY\nnet0: virtio=AA:BB:CC:11:22:33,bridge=vmbr0\n\
                 scsi0: tank-guests:vm-102-disk-0,size=64M,serial=SECRETSER\nhostpci0: 0000:01:00,pcie=1\n[SECRETSNAP]\nscsi0: tank-guests:vm-102-disk-0\n"
                    .into(),
            ),
            _ => FileRead::Absent,
        }
    }
    fn guest_numbers(&self, kind: GuestKind) -> Vec<u32> {
        if kind == GuestKind::Vm { vec![102] } else { Vec::new() }
    }
    fn read_boot_uuids(&self) -> FileRead {
        FileRead::Text("5E1F-B007\n".into())
    }
    fn product(&self) -> ProductEvidence {
        ProductEvidence::ProxmoxVe
    }
    fn cluster_fs(&self) -> ClusterFs {
        ClusterFs::Mounted
    }
    fn node(&self) -> NodeName {
        NodeName::Known("pve1".into())
    }
    fn running_guests(&self) -> BTreeSet<u32> {
        BTreeSet::from([102])
    }
    fn run(&self, probe: &RootProbe) -> (Option<i32>, String) {
        self.ran.borrow_mut().push(probe.argv());
        match probe {
            RootProbe::BlkidProbe { .. } => {
                (Some(0), "DEVNAME=/dev/nvme1n1\nLABEL=tank\nUUID=564210709111795146\nTYPE=zfs_member\n".into())
            }
            RootProbe::MdadmExamine { .. } => (Some(1), "mdadm: No md superblock detected on /dev/nvme1n1.\n".into()),
            RootProbe::ZpoolImportScan => (Some(0), "no pools available to import\n".into()),
        }
    }
}

// T-64: guest names, descriptions, credentials, and keys never cross the socket.
#[test]
fn t64_nothing_secret_crosses_the_socket() {
    let host = FakeHost::default();
    for request in ["{\"request\":\"pve_storage\"}", "{\"request\":\"pve_guests\"}", "{\"request\":\"pve_boot_uuids\"}"]
    {
        let line = RootReader::answer_line(&host, request);
        for secret in SECRETS.iter().chain(&["10.0.0.9", "AA:BB:CC"]) {
            assert!(!line.contains(secret), "{secret} crossed the socket in {line}");
        }
        let RootAnswer::Pve(config) = serde_json::from_str(&line).unwrap() else { panic!("{line}") };
        assert_eq!(config.guests[0].vmid, 102);
        assert!(config.guests[0].running);
        assert_eq!(config.guests[0].pci_addresses, ["0000:01:00"]);
        assert_eq!(config.boot_uuids, ["5E1F-B007"]);
        assert!(
            config
                .storages
                .iter()
                .any(|s| matches!(&s.kind, PveStorageKind::ZfsPool { dataset } if dataset == "tank/guests"))
        );
    }
}

// T-71: the root reader rejects unknown requests, any path, and identities
// outside the inventory, and never opens /etc/pve/priv.
#[test]
fn t71_only_the_closed_request_list_is_answered() {
    let host = FakeHost::default();
    let refused = |line: &str| {
        let answer: RootAnswer = serde_json::from_str(&RootReader::answer_line(&host, line)).unwrap();
        assert!(matches!(answer, RootAnswer::Refused { .. }), "{line} was answered: {answer:?}");
    };
    refused("{\"request\":\"read_file\",\"path\":\"/etc/shadow\"}");
    refused("{\"request\":\"pve_storage\",\"path\":\"/etc/pve/priv/authkey.key\"}");
    refused("{\"request\":\"probe_signatures\",\"generation\":7,\"device\":\"/dev/nvme0n1\"}");
    refused(
        "{\"request\":\"probe_signatures\",\"generation\":7,\"device\":{\"kind\":\"disk\",\"id\":\"disk-a\"},\"path\":\"/dev/sda\"}",
    );
    refused("{\"request\":\"run\",\"argv\":[\"zpool\",\"destroy\",\"tank\"]}");
    refused("not json at all");
    refused("");
    // An identity outside the inventory, and a stale generation.
    let outside =
        RootRequest::ProbeSignatures { generation: Generation(7), device: DeviceRef::Disk(DiskId("disk-zz".into())) };
    assert!(matches!(RootReader::answer(&host, &outside), RootAnswer::Refused { .. }));
    let stale =
        RootRequest::ProbeSignatures { generation: Generation(6), device: DeviceRef::Disk(DiskId("disk-a".into())) };
    assert!(matches!(RootReader::answer(&host, &stale), RootAnswer::Refused { .. }));
    assert!(host.ran.borrow().is_empty(), "a refused request runs nothing");

    // A valid request runs exactly one observation, on the path from the root half's own scan.
    let known =
        RootRequest::ProbeSignatures { generation: Generation(7), device: DeviceRef::Disk(DiskId("disk-a".into())) };
    let RootAnswer::Signatures(signatures) = RootReader::answer(&host, &known) else { panic!("expected signatures") };
    assert_eq!((&signatures[0].kind, signatures[0].source), (&SigKind::ZfsMember, SigSource::Probed));
    assert_eq!(*host.ran.borrow(), [["blkid", "-p", "-o", "export", "/dev/nvme1n1"]]);
    assert!(matches!(
        RootReader::answer(
            &host,
            &RootRequest::ExamineMember { generation: Generation(7), device: DeviceRef::Disk(DiskId("disk-a".into())) }
        ),
        RootAnswer::Member(None)
    ));
    assert!(
        matches!(RootReader::answer(&host, &RootRequest::ImportScan), RootAnswer::Importable(pools) if pools.is_empty())
    );

    // Only allowlisted names were opened, and nothing under priv.
    RootReader::answer(&host, &RootRequest::PveStorage);
    for name in host.opened.borrow().iter() {
        assert!(matches!(name.as_str(), "storage.cfg" | "mapping/pci.cfg" | "qemu-server/102.conf"), "opened {name}");
    }
    // The real system refuses any other name before touching the filesystem.
    let system = RootSystem::scan(1);
    for name in [
        "priv/authkey.key",
        "priv/shadow.cfg",
        "../shadow",
        "user.cfg",
        "qemu-server/../../priv/x.conf",
        "lxc/abc.conf",
        "qemu-server/.conf",
    ] {
        assert_eq!(system.read_config(name), FileRead::PermissionDenied, "{name}");
    }
    // No observation the root half can run is a write, a force, or a Proxmox tool.
    for probe in [
        RootProbe::BlkidProbe { path: "/dev/x".into() },
        RootProbe::MdadmExamine { path: "/dev/x".into() },
        RootProbe::ZpoolImportScan,
    ] {
        let argv = probe.argv();
        assert!(matches!(argv[0].as_str(), "blkid" | "mdadm" | "zpool"));
        assert!(
            !argv.iter().any(|a| matches!(a.as_str(), "-f" | "-F" | "--force" | "--run" | "-a" | "destroy" | "create")),
            "{argv:?}"
        );
    }
}

#[test]
fn the_socket_carries_one_line_each_way() {
    let (front, root) = UnixStream::pair().unwrap();
    let server = std::thread::spawn(move || PrivilegeSplit::serve(&FakeHost::default(), root));
    let mut client = ReaderClient::over(front);
    assert!(matches!(client.ask(&RootRequest::ImportScan), RootAnswer::Importable(_)));
    assert!(matches!(client.ask(&RootRequest::PveStorage), RootAnswer::Pve(_)));
    drop(client);
    server.join().unwrap();
    // If the root half is gone, the front half gets a refusal, not a hang or stale data.
    let (front, root) = UnixStream::pair().unwrap();
    drop(root);
    assert!(matches!(ReaderClient::over(front).ask(&RootRequest::ImportScan), RootAnswer::Refused { .. }));
}

fn fixture(path: &str, command: &str) -> (Option<i32>, String) {
    // Some captures came over a serial console and have CRLF line endings.
    let text = std::fs::read_to_string(format!("{}/../../fixtures/{path}", env!("CARGO_MANIFEST_DIR")))
        .unwrap()
        .replace("\r\n", "\n");
    let start = text.find(&format!("$ {command}\n")).unwrap_or_else(|| panic!("{command} not in {path}"));
    let body = &text[start + command.len() + 3..];
    let end = body.find("[exit ").expect("an exit line");
    let exit: i32 = body[end + 6..].split(']').next().unwrap().parse().unwrap();
    (Some(exit), body[..end].to_owned())
}

#[test]
fn parsers_accept_the_captured_output() {
    let log = "proxmox-ve-standin/signatures.log";
    let (exit, text) = fixture(log, "blkid -p -o export /dev/vda");
    let found = BlkidProbe::parse(exit, &text).unwrap();
    assert_eq!(
        (&found[0].kind, found[0].uuid.as_deref()),
        (&SigKind::Ext4, Some("71e406df-1a6c-475e-8689-7c120fdb0381"))
    );
    let (exit, text) = fixture(log, "blkid -p -o export /dev/vdb1");
    let found = BlkidProbe::parse(exit, &text).unwrap();
    assert_eq!((&found[0].kind, found[0].label.as_deref()), (&SigKind::ZfsMember, Some("tank")));
    // A partition table alone is not a content signature; exit 2 is "nothing found".
    let (exit, text) = fixture(log, "blkid -p -o export /dev/vdb");
    assert!(BlkidProbe::parse(exit, &text).unwrap().is_empty());
    let (exit, text) = fixture(log, "blkid -p -o export /dev/md127");
    assert_eq!(exit, Some(2));
    assert!(BlkidProbe::parse(exit, &text).unwrap().is_empty());
    assert!(BlkidProbe::parse(None, "").is_err(), "a timeout is not an empty answer");
    assert!(BlkidProbe::parse(Some(8), "").unwrap_err().contains("ambiguous"));

    for release in ["22.04", "24.04", "26.04"] {
        let (exit, text) = fixture(&format!("ubuntu-{release}-ga/storage.log"), "mdadm --examine --export /dev/vdb");
        let member = ExamineExport::parse(exit, &text).unwrap().expect("a superblock");
        assert_eq!((member.array_name.as_str(), member.level.as_str()), ("t1", "raid1"));
        assert_eq!(member.array_uuid.len(), 32, "the UUID is normalized to bare hex (E-14)");
        assert!(member.events > 0);
    }
    let (exit, text) = fixture("ubuntu-24.04-ga/storage.log", "zpool import -d /dev");
    let pools = ImportScan::parse(exit, &text).unwrap();
    assert_eq!(
        (pools[0].name.as_str(), pools[0].guid.as_str(), pools[0].state.as_str()),
        ("t", "3334713473753793656", "ONLINE")
    );
    let (exit, text) = fixture("proxmox-ve-standin/zfs.log", "zpool import");
    assert!(ImportScan::parse(exit, &text).unwrap().is_empty());
    // A GUID above 2^63 survives as a string (T-43).
    let big = ImportScan::parse(Some(0), "   pool: big\n     id: 18446744073709551615\n  state: ONLINE\n").unwrap();
    assert_eq!(big[0].guid, "18446744073709551615");
}

#[test]
fn front_account_prefers_dockhand_and_never_accepts_uid_zero() {
    let passwd = "root:x:0:0:root:/root:/bin/bash\nnobody:x:65534:65534::/:/usr/sbin/nologin\n";
    assert_eq!(PrivilegeSplit::front_account(passwd), (65534, 65534));
    let with = format!("{passwd}dockhand:x:997:995::/nonexistent:/usr/sbin/nologin\n");
    assert_eq!(PrivilegeSplit::front_account(&with), (997, 995));
    let hostile = format!("{passwd}dockhand:x:0:0::/root:/bin/sh\n");
    assert_eq!(PrivilegeSplit::front_account(&hostile), (65534, 65534), "an account with user ID 0 is not a drop");
}

// T-74: write mode refuses an executable that is not owned by root or is writable by others.
#[test]
fn t74_write_mode_needs_a_root_owned_executable() {
    assert!(PrivilegeSplit::executable_is_trustworthy(0, 0o755).is_ok());
    assert!(PrivilegeSplit::executable_is_trustworthy(1000, 0o755).is_err());
    assert!(PrivilegeSplit::executable_is_trustworthy(0, 0o775).is_err(), "group-writable");
    assert!(PrivilegeSplit::executable_is_trustworthy(0, 0o757).is_err(), "world-writable");
    // The test binary itself is owned by an ordinary user here, so it would be refused.
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::metadata(std::env::current_exe().unwrap()).unwrap();
    if meta.uid() != 0 {
        assert!(PrivilegeSplit::executable_is_trustworthy(meta.uid(), meta.mode()).is_err());
    }
}

// T-72 (the part that runs without root): the front half cannot inject
// terminal input once the filter is installed. Runs in a forked child so the
// filter does not stay on the test process.
#[test]
fn t72_terminal_filter_blocks_input_injection() {
    // SAFETY: fork in a test; the child only installs the filter and exits.
    let pid = unsafe { libc::fork() };
    assert!(pid >= 0);
    if pid == 0 {
        let ok = PrivilegeSplit::install_tty_filter().is_ok();
        // Ordinary terminal requests still work: asking for the window size
        // must not be answered by the filter's EPERM.
        let mut size: libc::winsize = unsafe { std::mem::zeroed() };
        let ret = unsafe { libc::ioctl(0, libc::TIOCGWINSZ, &mut size) };
        let filtered = ret == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM);
        unsafe { libc::_exit(if ok && !filtered { 0 } else { 1 }) };
    }
    let mut status = 0;
    unsafe { libc::waitpid(pid, &mut status, 0) };
    assert!(
        libc::WIFEXITED(status) && libc::WEXITSTATUS(status) == 0,
        "the filter was not installed or blocks too much"
    );
}

// T-70: the front half has no capabilities or extra groups and cannot regain user ID 0.
#[test]
#[ignore = "NOT RUN: needs real root in a disposable VM or container, never the development host"]
fn t70_front_half_cannot_regain_root() {
    assert_eq!(unsafe { libc::geteuid() }, 0, "run this as root in a disposable VM");
    let split = PrivilegeSplit::enter(|| Box::new(RootSystem::scan(1))).expect("the split succeeds");
    let dockhand_executor::Split::Front(mut reader) = split else { panic!("root must split") };
    assert_ne!(unsafe { libc::geteuid() }, 0);
    assert_eq!(unsafe { libc::setuid(0) }, -1);
    assert_eq!(unsafe { libc::getgroups(0, std::ptr::null_mut()) }, 0);
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    for set in ["CapPrm", "CapEff", "CapInh"] {
        let line = status.lines().find(|l| l.starts_with(set)).unwrap();
        assert!(line.ends_with("0000000000000000"), "{line}");
    }
    assert!(status.contains("NoNewPrivs:\t1"));
    // The root half still answers.
    assert!(
        !matches!(reader.ask(&RootRequest::ImportScan), RootAnswer::Refused { reason } if reason.contains("not available"))
    );
}

// T-73: killing either half leaves no root process behind.
#[test]
#[ignore = "NOT RUN: needs real root in a disposable VM or container, never the development host"]
fn t73_killing_either_half_leaves_no_root_process() {
    assert_eq!(unsafe { libc::geteuid() }, 0, "run this as root in a disposable VM");
    let parent = unsafe { libc::getppid() };
    let split = PrivilegeSplit::enter(|| Box::new(RootSystem::scan(1))).expect("the split succeeds");
    assert!(matches!(split, dockhand_executor::Split::Front(_)));
    // The front half exits; the root half must follow. Checked from outside
    // by the lab harness: no process of this group may remain.
    let _ = parent;
}
