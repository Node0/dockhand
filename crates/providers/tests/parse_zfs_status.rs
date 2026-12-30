//! `zpool status` line adapter against the lab captures.
mod parse_support;

use dockhand_core::inventory::{LeafState, PoolVdev, VdevClass, VdevKind};
use dockhand_providers::zfs::{PoolStatus, ToolReport, ZfsError};
use parse_support::{FixtureLog, GA_22, GA_24, GA_26};

fn one_pool(text: &str) -> PoolStatus {
    let mut pools = PoolStatus::parse_lines(text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    assert_eq!(pools.len(), 1);
    pools.remove(0)
}

/// Device names differ between hosts and so are replaced by their order of
/// first appearance. Group names such as `mirror-0` are part of the topology.
fn normalized(mut vdevs: Vec<PoolVdev>) -> Vec<PoolVdev> {
    let mut seen: Vec<String> = Vec::new();
    for vdev in &mut vdevs {
        let disk_name = vdev.kind == VdevKind::Disk;
        for leaf in &mut vdev.leaves {
            let at = seen.iter().position(|p| *p == leaf.path).unwrap_or_else(|| {
                seen.push(leaf.path.clone());
                seen.len() - 1
            });
            leaf.path = format!("leaf-{at}");
        }
        if disk_name {
            vdev.name.clone_from(&vdev.leaves[0].path);
        }
    }
    vdevs
}

/// The three GA logs ran one script, so the Nth `zpool status` of each is
/// the same pool on 2.1.5, 2.2.2, and 2.4.1.
#[test]
fn t40_topology_is_identical_on_2_1_5_and_2_2_2_and_2_4_1() {
    let logs = [GA_22, GA_24, GA_26].map(FixtureLog::open);
    let cases = [
        ("zpool status -P t", 0, "four mirrors"),
        ("zpool status -P t", 1, "mirrors with special, logs, cache, spares"),
        ("zpool status t", 0, "two raidz1"),
        ("zpool status t", 1, "two raidz2"),
        ("zpool status t", 2, "draid"),
        ("zpool status -x t", 0, "degraded mirror"),
        ("zpool status t", 3, "after replace"),
        ("zpool status t", 4, "after device removal"),
    ];
    for (command, n, what) in cases {
        let parsed = logs.each_ref().map(|log| one_pool(&log.nth(command, n).output));
        let [on_22, on_24, on_26] = parsed.map(|pool| (pool.name, pool.state, normalized(pool.vdevs)));
        assert!(!on_22.2.is_empty(), "{what}: no vdevs parsed");
        assert_eq!(on_22, on_24, "{what}: 2.1.5 against 2.2.2");
        assert_eq!(on_24, on_26, "{what}: 2.2.2 against 2.4.1");
    }
}

#[test]
fn stripe_of_mirrors_keeps_which_disk_is_in_which_mirror() {
    let pool = one_pool(&FixtureLog::open(GA_24).nth("zpool status -P t", 0).output);
    assert_eq!((pool.name.as_str(), pool.state), ("t", LeafState::Online));
    assert_eq!(pool.scan, None);
    assert_eq!(pool.errors.as_deref(), Some("No known data errors"));
    let shape: Vec<(&str, Vec<&str>)> =
        pool.vdevs.iter().map(|v| (v.name.as_str(), v.leaves.iter().map(|l| l.path.as_str()).collect())).collect();
    assert_eq!(
        shape,
        [
            ("mirror-0", vec!["/dev/vdb1", "/dev/vdc1"]),
            ("mirror-1", vec!["/dev/vdd1", "/dev/vde1"]),
            ("mirror-2", vec!["/dev/vdf1", "/dev/vdg1"]),
            ("mirror-3", vec!["/dev/vdh1", "/dev/vdi1"]),
        ]
    );
    assert!(pool.vdevs.iter().all(|v| v.kind == VdevKind::Mirror && v.class == VdevClass::Data));
    // The device behind a path is resolved elsewhere.
    assert!(pool.leaves().all(|l| l.device.is_none() && l.state == LeafState::Online));
}

#[test]
fn every_class_is_read_from_its_heading() {
    for log in [GA_22, GA_24, GA_26] {
        let pool = one_pool(&FixtureLog::open(log).nth("zpool status -P t", 1).output);
        let rows: Vec<(VdevClass, &VdevKind, &str, LeafState, usize)> =
            pool.vdevs.iter().map(|v| (v.class, &v.kind, v.name.as_str(), v.state, v.leaves.len())).collect();
        assert_eq!(
            rows,
            [
                (VdevClass::Data, &VdevKind::Mirror, "mirror-0", LeafState::Online, 2),
                (VdevClass::Data, &VdevKind::Mirror, "mirror-1", LeafState::Online, 2),
                (VdevClass::Special, &VdevKind::Mirror, "mirror-3", LeafState::Online, 2),
                (VdevClass::Log, &VdevKind::Mirror, "mirror-2", LeafState::Online, 2),
                (VdevClass::Cache, &VdevKind::Disk, "/dev/vdj1", LeafState::Online, 1),
                (VdevClass::Spare, &VdevKind::Disk, "/dev/vdk1", LeafState::Avail, 1),
            ],
            "{log}"
        );
        assert_eq!(pool.vdevs[5].leaves[0].state, LeafState::Avail);
    }
}

#[test]
fn raidz_and_draid_carry_their_parity() {
    let log = FixtureLog::open(GA_22);
    let raidz1 = one_pool(&log.nth("zpool status t", 0).output);
    assert_eq!(
        raidz1.vdevs.iter().map(|v| (&v.kind, v.leaves.len())).collect::<Vec<_>>(),
        [(&VdevKind::Raidz(1), 3); 2]
    );
    let raidz2 = one_pool(&log.nth("zpool status t", 1).output);
    assert_eq!(
        raidz2.vdevs.iter().map(|v| (&v.kind, v.leaves.len())).collect::<Vec<_>>(),
        [(&VdevKind::Raidz(2), 4); 2]
    );
    let draid = one_pool(&log.nth("zpool status t", 2).output);
    assert_eq!(draid.vdevs[0].kind, VdevKind::Draid(2));
    assert_eq!(draid.vdevs[0].name, "draid2:4d:8c:1s-0");
    assert_eq!(draid.vdevs[0].leaves.len(), 8);
    // The distributed spare is a leaf of the spare class, not a dRAID group.
    let spare = &draid.vdevs[1];
    assert_eq!((spare.class, &spare.kind, spare.name.as_str()), (VdevClass::Spare, &VdevKind::Disk, "draid2-0-0"));
    assert_eq!(spare.leaves[0].state, LeafState::Avail);
}

#[test]
fn degraded_pool_keeps_status_scan_and_leaf_states() {
    for log in [GA_22, GA_24, GA_26] {
        let pool = one_pool(&FixtureLog::open(log).first("zpool status -x t").output);
        assert_eq!(pool.state, LeafState::Degraded);
        assert_eq!(pool.vdevs[0].state, LeafState::Degraded);
        assert_eq!(pool.vdevs[0].leaves[0].state, LeafState::Offline);
        assert_eq!(pool.vdevs[0].leaves[1].state, LeafState::Online);
        assert_eq!(pool.vdevs[1].state, LeafState::Online);
        let status = pool.status.expect("status paragraph");
        assert!(status.starts_with("One or more devices has been taken offline"), "{status}");
        assert!(status.ends_with("degraded state."), "continuation lines are joined: {status}");
        assert!(pool.scan.expect("scan line").starts_with("resilvered "));
    }
}

#[test]
fn scan_does_not_swallow_the_remove_paragraph() {
    let pool = one_pool(&FixtureLog::open(GA_22).nth("zpool status t", 4).output);
    assert_eq!(pool.scan.as_deref(), Some("scrub repaired 0B in 00:00:01 with 0 errors on Sun Dec 27 13:28:40 2026"));
    assert_eq!(pool.vdevs.len(), 1);
}

#[test]
fn several_pools_in_one_output() {
    let log = FixtureLog::open(parse_support::STANDIN_ZFS);
    let pools = PoolStatus::parse_lines(&log.first("zpool status -P").output).unwrap();
    assert_eq!(pools.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["hot", "tank"]);
    // A three-disk stripe: three top-level disks, each its own leaf (DH-21 cache).
    assert_eq!(pools[0].vdevs.len(), 3);
    assert!(
        pools[0].vdevs.iter().all(|v| v.kind == VdevKind::Disk && v.leaves.len() == 1 && v.name == v.leaves[0].path)
    );
    assert_eq!(pools[1].vdevs[0].leaves[1].path, "/dev/disk/by-id/virtio-SERIAL-04-part1");
    // An ordinary user gets the same answer: E-14.
    let unprivileged = "setpriv --reuid=65534 --regid=65534 --clear-groups --no-new-privs zpool status -P";
    assert_eq!(PoolStatus::parse_lines(&log.first(unprivileged).output).unwrap(), pools);
}

#[test]
fn tool_messages_are_not_format_errors() {
    // Before `modprobe zfs`. On 24.04 the module was already usable, so the
    // same command printed an empty answer with exit 0.
    let expected = [
        (GA_22, 1, ToolReport::ModulesNotLoaded),
        (GA_24, 0, ToolReport::NoPools),
        (GA_26, 1, ToolReport::ModulesNotLoaded),
    ];
    for (log, exit, report) in expected {
        let captured = FixtureLog::open(log).first("zpool status");
        assert_eq!(captured.exit, exit, "{log}");
        assert_eq!(PoolStatus::parse_lines(&captured.output), Err(ZfsError::Tool(report)), "{log}");
    }
    assert_eq!(PoolStatus::parse_lines("no pools available\n"), Err(ZfsError::Tool(ToolReport::NoPools)));
    assert_eq!(PoolStatus::parse_lines("all pools are healthy\n"), Err(ZfsError::Tool(ToolReport::AllHealthy)));
    let missing = PoolStatus::parse_lines("cannot open 'nope': no such pool\n");
    assert!(matches!(missing, Err(ZfsError::Tool(ToolReport::NoSuchObject(_)))), "{missing:?}");
    assert!(matches!(PoolStatus::parse_lines("hello\n"), Err(ZfsError::Unrecognized { line: 1, .. })));
    assert!(matches!(PoolStatus::parse_lines(""), Err(ZfsError::Unrecognized { .. })));
}

#[test]
fn nested_groups_contribute_only_their_disks() {
    // Not captured in the lab: the shape `zpool replace` prints while it runs.
    let text = "  pool: t\n state: DEGRADED\nconfig:\n\n\tNAME             STATE     READ WRITE CKSUM\n\tt                DEGRADED     0     0     0\n\t  mirror-0       DEGRADED     0     0     0\n\t    replacing-0  DEGRADED     0     0     0\n\t      vdb        FAULTED      0     0     0  too many errors\n\t      vdg        ONLINE       0     0     0  (resilvering)\n\t    vdc          ONLINE       0     0     0\n\nerrors: No known data errors\n";
    let pool = one_pool(text);
    let leaves: Vec<(&str, LeafState)> = pool.vdevs[0].leaves.iter().map(|l| (l.path.as_str(), l.state)).collect();
    assert_eq!(leaves, [("vdb", LeafState::Faulted), ("vdg", LeafState::Online), ("vdc", LeafState::Online)]);
}

/// Output is untrusted: cutting a real capture anywhere must give a value
/// or an error, never a panic.
#[test]
fn truncated_and_mangled_output_never_panics() {
    let log = FixtureLog::open(GA_22);
    let text = log.nth("zpool status -P t", 1).output;
    for cut in 0..text.len() {
        if text.is_char_boundary(cut) {
            let _ = PoolStatus::parse_lines(&text[..cut]);
            let _ = PoolStatus::parse_lines(&text[cut..]);
        }
    }
    let odd = text.replace("\t  mirror-1", "\t   mirror-1");
    assert!(matches!(PoolStatus::parse_lines(&odd), Err(ZfsError::Unrecognized { .. })));
    let unknown_state = text.replace("AVAIL", "WOBBLY");
    assert!(matches!(PoolStatus::parse_lines(&unknown_state), Err(ZfsError::Unrecognized { .. })));
}
