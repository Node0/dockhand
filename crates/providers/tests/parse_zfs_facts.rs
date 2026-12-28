//! `zpool list`, `zpool get`, `zfs list`, and `zfs version` line adapters,
//! and the assembly of an inventory pool, against the lab captures.
mod parse_support;

use dockhand_core::ids::PoolGuid;
use dockhand_core::inventory::{DatasetKind, LeafState, VdevKind};
use dockhand_providers::zfs::{
    DatasetColumn, DatasetList, GetColumns, PoolColumn, PoolFacts, PoolStatus, ToolReport, ZfsError, ZfsVersions,
};
use parse_support::{FixtureLog, GA_22, GA_24, GA_26, STANDIN_ZFS};

const GET_ALL: &str = "zpool get -H -p size,allocated,free,capacity,health,guid,ashift,altroot,cachefile,bootfs,compatibility,autotrim,autoexpand,readonly";
const LIST_TYPED: &str = "zfs list -H -p -t filesystem,volume -o name,type,used,available,referenced,mountpoint,canmount,mounted,compression,recordsize,volsize,volblocksize,refquota,origin,encryption,keystatus";

fn typed_columns() -> Vec<DatasetColumn> {
    let names = LIST_TYPED.split("-o ").nth(1).unwrap();
    names.split(',').map(DatasetColumn::from_property).collect()
}

#[test]
fn zpool_list_default_columns() {
    let log = FixtureLog::open(STANDIN_ZFS);
    let pools = PoolFacts::parse_list(&log.first("zpool list -H -p").output, &PoolColumn::DEFAULT_LIST).unwrap();
    assert_eq!(pools.len(), 2);
    assert_eq!(pools[0].name, "hot");
    // Raw bytes: three 288 MiB stripes. Parity would be counted here too.
    assert_eq!(pools[0].size_bytes, Some(905_969_664));
    assert_eq!(pools[0].allocated_bytes, Some(417_792));
    assert_eq!(pools[0].free_bytes, Some(905_551_872));
    assert_eq!(pools[0].health, Some(LeafState::Online));
    assert_eq!(pools[0].guid, None);
    assert_eq!((pools[1].name.as_str(), pools[1].size_bytes), ("tank", Some(301_989_888)));
}

#[test]
fn zpool_list_named_columns_on_every_release() {
    let command = "zpool list -H -p -o name,size,alloc,free,health t";
    let columns: Vec<PoolColumn> = "name,size,alloc,free,health".split(',').map(PoolColumn::from_property).collect();
    for log in [GA_22, GA_24, GA_26] {
        for captured in FixtureLog::open(log).all(command) {
            let pools = PoolFacts::parse_list(&captured.output, &columns).unwrap();
            assert_eq!(pools.len(), 1);
            // Eight 288 MiB disks, whatever the layout: raw size counts parity.
            assert_eq!(pools[0].size_bytes, Some(2_415_919_104), "{log}");
            assert_eq!(pools[0].health, Some(LeafState::Online));
            let (allocated, free) = (pools[0].allocated_bytes.unwrap(), pools[0].free_bytes.unwrap());
            assert_eq!(allocated + free, 2_415_919_104);
        }
    }
}

#[test]
fn zpool_list_verbose_is_refused_not_misread() {
    // E-20: the rows of -v cannot be attributed, so they are not accepted.
    let log = FixtureLog::open(GA_22);
    let verbose = log.nth("zpool list -v -H -p t", 2).output;
    assert!(verbose.contains("special "), "the capture with space-padded class rows");
    let parsed = PoolFacts::parse_list(&verbose, &PoolColumn::DEFAULT_LIST);
    assert!(matches!(parsed, Err(ZfsError::Unrecognized { line: 2, .. })), "{parsed:?}");
    let wrong_columns = PoolFacts::parse_list("t\t1\t2\n", &PoolColumn::DEFAULT_LIST);
    assert!(matches!(wrong_columns, Err(ZfsError::Unrecognized { line: 1, .. })));
    let not_a_number = PoolFacts::parse_list("t\tbig\n", &[PoolColumn::Name, PoolColumn::Size]);
    assert!(matches!(not_a_number, Err(ZfsError::Unrecognized { .. })));
}

#[test]
fn no_pools_is_reported_by_the_tool() {
    let captured = FixtureLog::open(GA_22).first("setpriv --reuid=65534 --regid=65534 --clear-groups zpool list");
    assert_eq!(captured.exit, 0, "an empty answer, with exit 0");
    let parsed = PoolFacts::parse_list(&captured.output, &PoolColumn::DEFAULT_LIST);
    assert_eq!(parsed, Err(ZfsError::Tool(ToolReport::NoPools)));
    let unloaded = FixtureLog::open(GA_22).first("zpool list");
    assert_eq!(unloaded.exit, 1);
    let parsed = PoolFacts::parse_list(&unloaded.output, &PoolColumn::DEFAULT_LIST);
    assert_eq!(parsed, Err(ZfsError::Tool(ToolReport::ModulesNotLoaded)));
}

#[test]
fn zpool_get_with_four_columns() {
    let pools =
        PoolFacts::parse_get(&FixtureLog::open(STANDIN_ZFS).first(GET_ALL).output, GetColumns::NamePropertyValueSource)
            .unwrap();
    assert_eq!(pools.len(), 2);
    let (hot, tank) = (&pools[0], &pools[1]);
    assert_eq!((hot.name.as_str(), hot.guid), ("hot", Some(PoolGuid(18_012_260_429_627_962_736))));
    assert_eq!(
        (hot.size_bytes, hot.allocated_bytes, hot.free_bytes),
        (Some(905_969_664), Some(417_792), Some(905_551_872))
    );
    assert_eq!((hot.ashift, hot.health), (Some(12), Some(LeafState::Online)));
    // `off` is "not set".
    assert_eq!(hot.compatibility, None);
    assert_eq!(tank.guid, Some(PoolGuid(564_210_709_111_795_146)));
    assert_eq!(tank.compatibility.as_deref(), Some("openzfs-2.1-linux"));
}

#[test]
fn zpool_get_with_property_and_value_only() {
    let command = "zpool get -H -p -o property,value ashift,guid,health,capacity,fragmentation t";
    let guids = [(GA_22, 7_372_479_043_006_950_499_u64), (GA_26, 10_424_842_234_189_001_852)];
    for (log, guid) in guids {
        let output = FixtureLog::open(log).first(command).output;
        let pools = PoolFacts::parse_get(&output, GetColumns::PropertyValue { pool: "t" }).unwrap();
        assert_eq!(pools.len(), 1);
        assert_eq!((pools[0].name.as_str(), pools[0].guid, pools[0].ashift), ("t", Some(PoolGuid(guid)), Some(12)));
        let wrong_shape = PoolFacts::parse_get(&output, GetColumns::NamePropertyValueSource);
        assert!(matches!(wrong_shape, Err(ZfsError::Unrecognized { line: 1, .. })));
    }
    // Without -p, as Proxmox calls it. The feature property is skipped.
    let log = FixtureLog::open("zfs-2.4-proxmox-commands/ubuntu-26.04.log");
    let output = log.first("zpool get -H -o property,value feature@raidz_expansion,compatibility exp").output;
    let pools = PoolFacts::parse_get(&output, GetColumns::PropertyValue { pool: "exp" }).unwrap();
    assert_eq!(pools[0].compatibility.as_deref(), Some("openzfs-2.1-linux"));
}

#[test]
fn t43_guid_above_2_pow_63_survives_parse_and_serde() {
    // Captured as an ordinary user on 24.04 HWE (E-14), and above 2^63.
    let log = FixtureLog::open("ubuntu-24.04-hwe/unprivileged-and-zfs.log");
    let command = "setpriv --reuid=65534 --regid=65534 --clear-groups zpool get -H -p -o property,value guid,health t";
    let pools = PoolFacts::parse_get(&log.first(command).output, GetColumns::PropertyValue { pool: "t" }).unwrap();
    let guid = pools[0].guid.unwrap();
    assert_eq!(guid, PoolGuid(16_639_097_898_910_786_599));
    assert!(guid.0 > 1 << 63);

    // The top of the range, through the same parser.
    let top = PoolFacts::parse_get("guid\t18446744073709551615\n", GetColumns::PropertyValue { pool: "t" }).unwrap();
    assert_eq!(top[0].guid, Some(PoolGuid(u64::MAX)));
    let over = PoolFacts::parse_get("guid\t18446744073709551616\n", GetColumns::PropertyValue { pool: "t" });
    assert!(matches!(over, Err(ZfsError::Unrecognized { .. })), "one past the range is not a GUID");

    // Over MCP it is a string, because JSON clients round large integers.
    for guid in [guid, PoolGuid(u64::MAX)] {
        let json = serde_json::to_string(&guid).unwrap();
        assert_eq!(json, format!("\"{}\"", guid.0));
        assert_eq!(serde_json::from_str::<PoolGuid>(&json).unwrap(), guid);
    }
}

#[test]
fn zfs_list_all_types_without_a_type_column() {
    let command = "zfs list -H -p -t all -o name,used,avail,refer,mountpoint";
    for log in [GA_22, GA_24, GA_26] {
        let list = DatasetList::parse_lines(&FixtureLog::open(log).first(command).output, &DatasetColumn::DEFAULT_LIST)
            .unwrap();
        let rows: Vec<(&str, DatasetKind, Option<&str>)> =
            list.datasets.iter().map(|d| (d.name.as_str(), d.kind, d.mountpoint.as_deref())).collect();
        // The bookmark `t/clone#a` is left out.
        assert_eq!(
            rows,
            [
                ("t", DatasetKind::Filesystem, None),
                ("t@a", DatasetKind::Snapshot, None),
                ("t/clone", DatasetKind::Filesystem, None),
                ("t/clone@a", DatasetKind::Snapshot, None),
                ("t/data", DatasetKind::Filesystem, Some("/mnt/t")),
            ],
            "{log}"
        );
        assert_eq!(list.datasets[1].available_bytes, 0, "a snapshot prints `-`");
        assert!(list.datasets[0].used_bytes > 0 && list.datasets[0].available_bytes > 0);
    }
}

#[test]
fn zfs_list_usable_space_differs_from_raw_pool_size() {
    // Three layouts of the same eight disks: raw size is equal (see above),
    // usable space is not. The two never share a column (spec section 9).
    let log = FixtureLog::open(GA_24);
    let columns = [DatasetColumn::Name, DatasetColumn::Used, DatasetColumn::Available];
    let available: Vec<u64> = log
        .all("zfs list -H -p -o name,used,avail t")
        .iter()
        .map(|c| DatasetList::parse_lines(&c.output, &columns).unwrap().datasets[0].available_bytes)
        .collect();
    assert_eq!(available.len(), 3);
    assert!(available[0] > available[1] && available[1] > available[2], "{available:?}");
    assert!(available.iter().all(|a| *a < 2_415_919_104));
}

#[test]
fn zfs_list_with_type_and_mounted_columns() {
    let log = FixtureLog::open(STANDIN_ZFS);
    let list = DatasetList::parse_lines(&log.first(LIST_TYPED).output, &typed_columns()).unwrap();
    let rows: Vec<(&str, DatasetKind, Option<&str>, bool)> =
        list.datasets.iter().map(|d| (d.name.as_str(), d.kind, d.mountpoint.as_deref(), d.mounted)).collect();
    assert_eq!(
        rows,
        [
            ("hot", DatasetKind::Filesystem, Some("/hot"), true),
            ("tank", DatasetKind::Filesystem, None, false),
            ("tank/guests", DatasetKind::Filesystem, Some("/tank/guests"), true),
            ("tank/guests/subvol-101-disk-0", DatasetKind::Filesystem, Some("/tank/guests/subvol-101-disk-0"), true),
            ("tank/guests/vm-102-disk-0", DatasetKind::Volume, None, false),
        ]
    );
    assert_eq!((list.datasets[4].used_bytes, list.datasets[4].available_bytes), (57_344, 167_075_840));
    assert_eq!(list.of_pool("tank").len(), 4);
    assert_eq!(list.of_pool("hot").len(), 1);
    assert!(list.of_pool("tan").is_empty(), "a name prefix is not a pool");

    // An ordinary user, three columns, and a volume recognized by its `-` mountpoint.
    let command =
        "setpriv --reuid=65534 --regid=65534 --clear-groups --no-new-privs zfs list -H -p -o name,mountpoint,mounted";
    let columns = [DatasetColumn::Name, DatasetColumn::Mountpoint, DatasetColumn::Mounted];
    let unprivileged = DatasetList::parse_lines(&log.first(command).output, &columns).unwrap();
    let kinds: Vec<(DatasetKind, bool)> = unprivileged.datasets.iter().map(|d| (d.kind, d.mounted)).collect();
    assert_eq!(kinds, rows.iter().map(|r| (r.1, r.3)).collect::<Vec<_>>());
}

#[test]
fn zfs_and_module_versions_on_every_release() {
    let expected =
        [(GA_22, (2, 1), "2.1.5-1ubuntu6~22.04.7"), (GA_24, (2, 2), ""), (GA_26, (2, 4), "2.4.1-1ubuntu5.1")];
    for (log, major_minor, text) in expected {
        let log = FixtureLog::open(log);
        let captures = log.all("zfs version");
        let versions = ZfsVersions::parse(&captures.last().unwrap().output).unwrap();
        assert_eq!(versions.tools.major_minor(), major_minor);
        assert_eq!(versions.module.major_minor(), major_minor);
        if !text.is_empty() {
            assert_eq!((versions.tools.text.as_str(), versions.module.text.as_str()), (text, text));
        }
        // RAIDZ expansion needs 2.3 in both halves: E-12.
        assert_eq!(versions.both_at_least(2, 3), major_minor >= (2, 3));
    }
    let unloaded = FixtureLog::open(GA_22).first("zfs version");
    assert_eq!(unloaded.exit, 1);
    assert_eq!(ZfsVersions::parse(&unloaded.output), Err(ZfsError::Tool(ToolReport::ModulesNotLoaded)));
    assert!(
        matches!(ZfsVersions::parse("zfs-2.2.2-0ubuntu9\n"), Err(ZfsError::Unrecognized { .. })),
        "module line missing"
    );
    assert!(matches!(ZfsVersions::parse("zfs-kmod-x\nzfs-2.2\n"), Err(ZfsError::Unrecognized { line: 1, .. })));
}

#[test]
fn pool_is_assembled_from_status_get_and_datasets() {
    let log = FixtureLog::open(STANDIN_ZFS);
    let statuses = PoolStatus::parse_lines(&log.first("zpool status -P").output).unwrap();
    let list = PoolFacts::parse_list(&log.first("zpool list -H -p").output, &PoolColumn::DEFAULT_LIST).unwrap();
    let got = PoolFacts::parse_get(&log.first(GET_ALL).output, GetColumns::NamePropertyValueSource).unwrap();
    let datasets = DatasetList::parse_lines(&log.first(LIST_TYPED).output, &typed_columns()).unwrap();

    // `zpool list` alone has no GUID, and a pool without one is refused.
    let without_guid = statuses[1].clone().into_pool(&list, &datasets);
    assert_eq!(without_guid, Err(ZfsError::MissingFact { pool: "tank".to_owned(), fact: "guid" }));

    let facts: Vec<PoolFacts> = list.into_iter().chain(got).collect();
    let tank = statuses[1].clone().into_pool(&facts, &datasets).unwrap();
    assert_eq!(
        (tank.name.as_str(), tank.guid, tank.state),
        ("tank", PoolGuid(564_210_709_111_795_146), LeafState::Online)
    );
    assert_eq!((tank.size_bytes, tank.allocated_bytes, tank.free_bytes), (301_989_888, 696_320, 301_293_568));
    assert_eq!((tank.ashift, tank.compatibility.as_deref()), (Some(12), Some("openzfs-2.1-linux")));
    assert_eq!(tank.vdevs.len(), 1);
    assert_eq!(tank.vdevs[0].kind, VdevKind::Mirror);
    assert_eq!(tank.leaves().count(), 2);
    assert!(tank.leaves().all(|l| l.device.is_none() && l.path.starts_with("/dev/disk/by-id/")));
    assert_eq!(tank.datasets.len(), 4);
    assert!(!tank.has_open_volume(), "whether a volume is open is decided elsewhere: E-25");

    let hot = statuses[0].clone().into_pool(&facts, &datasets).unwrap();
    assert_eq!(
        (hot.guid, hot.compatibility.as_deref(), hot.datasets.len()),
        (PoolGuid(18_012_260_429_627_962_736), None, 1)
    );
    assert_eq!(hot.leaves().map(|l| l.path.as_str()).collect::<Vec<_>>(), ["/dev/vdd1", "/dev/vde1", "/dev/vdf1"]);
}
