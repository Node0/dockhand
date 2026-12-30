//! The JSON adapter (OpenZFS 2.3 and later) against the 26.04 captures, and
//! its refusal on both LTS releases (E-20).
mod parse_support;

use dockhand_core::ids::PoolGuid;
use dockhand_core::inventory::{DatasetKind, LeafState, VdevKind};
use dockhand_providers::zfs::{
    DatasetColumn, DatasetList, GetColumns, PoolColumn, PoolFacts, PoolStatus, ToolReport, ZfsError,
};
use parse_support::{FixtureLog, GA_22, GA_24, GA_26, STANDIN_ZFS};

const STATUS_JSON: &str = "zpool status -j --json-int t";
const LIST_JSON: &str = "zpool list -j --json-int -v t";
const LIST_TYPED: &str = "-t filesystem,volume -o name,type,used,available,referenced,mountpoint,canmount,mounted,compression,recordsize,volsize,volblocksize,refquota,origin,encryption,keystatus";

#[test]
fn json_and_line_adapters_agree_on_status() {
    let log = FixtureLog::open(STANDIN_ZFS);
    let from_lines = PoolStatus::parse_lines(&log.first("zpool status -P").output).unwrap();
    let mut from_json = PoolStatus::parse_json(&log.first("zpool status -j --json-int -P").output).unwrap();
    assert_eq!(from_json.len(), 2);
    assert_eq!(from_json[0].guid, Some(PoolGuid(18_012_260_429_627_962_736)));
    assert_eq!(from_json[1].guid, Some(PoolGuid(564_210_709_111_795_146)));
    // Each form has something the other lacks: the GUID, and the errors line.
    for (json, lines) in from_json.iter_mut().zip(&from_lines) {
        json.guid = None;
        json.errors.clone_from(&lines.errors);
    }
    assert_eq!(from_json, from_lines);
}

#[test]
fn json_and_line_adapters_agree_on_numbers_and_datasets() {
    let log = FixtureLog::open(STANDIN_ZFS);
    let get = "zpool get -H -p size,allocated,free,capacity,health,guid,ashift,altroot,cachefile,bootfs,compatibility,autotrim,autoexpand,readonly";
    let from_lines = PoolFacts::parse_get(&log.first(get).output, GetColumns::NamePropertyValueSource).unwrap();
    let mut from_json = PoolFacts::parse_list_json(&log.first("zpool list -j --json-int -v").output).unwrap();
    // `zpool list` does not print ashift or compatibility in either form.
    for (json, lines) in from_json.iter_mut().zip(&from_lines) {
        assert_eq!((json.ashift, &json.compatibility), (None, &None));
        json.ashift = lines.ashift;
        json.compatibility.clone_from(&lines.compatibility);
    }
    assert_eq!(from_json, from_lines);

    let columns: Vec<DatasetColumn> =
        LIST_TYPED.split("-o ").nth(1).unwrap().split(',').map(DatasetColumn::from_property).collect();
    let lines = DatasetList::parse_lines(&log.first(&format!("zfs list -H -p {LIST_TYPED}")).output, &columns).unwrap();
    let json = DatasetList::parse_json(&log.first(&format!("zfs list -j --json-int {LIST_TYPED}")).output).unwrap();
    assert_eq!(json, lines);
    assert_eq!(json.datasets.len(), 5);
    assert_eq!(json.datasets[4].kind, DatasetKind::Volume);
}

#[test]
fn json_status_of_the_26_04_pool() {
    let log = FixtureLog::open(GA_26);
    let pools = PoolStatus::parse_json(&log.first(STATUS_JSON).output).unwrap();
    assert_eq!(pools.len(), 1);
    let pool = &pools[0];
    assert_eq!((pool.name.as_str(), pool.state), ("t", LeafState::Online));
    // Without -P the JSON still carries the path, so the leaves match `status -P`.
    let shape: Vec<(&str, &VdevKind, Vec<&str>)> = pool
        .vdevs
        .iter()
        .map(|v| (v.name.as_str(), &v.kind, v.leaves.iter().map(|l| l.path.as_str()).collect()))
        .collect();
    assert_eq!(
        shape,
        [
            ("mirror-0", &VdevKind::Mirror, vec!["/dev/vdb1", "/dev/vdc1"]),
            ("mirror-1", &VdevKind::Mirror, vec!["/dev/vdd1", "/dev/vde1"]),
        ]
    );

    let facts = PoolFacts::parse_list_json(&log.first(LIST_JSON).output).unwrap();
    assert_eq!(
        (facts[0].size_bytes, facts[0].allocated_bytes, facts[0].free_bytes),
        (Some(603_979_776), Some(487_424), Some(603_492_352))
    );
    let datasets = DatasetList::parse_json(&log.first("zfs list -j --json-int").output).unwrap();
    assert_eq!(datasets.datasets[0].name, "t");
    assert_eq!(
        (datasets.datasets[0].kind, datasets.datasets[0].mountpoint.as_deref()),
        (DatasetKind::Filesystem, None)
    );
    assert_eq!((datasets.datasets[0].used_bytes, datasets.datasets[0].available_bytes), (405_504, 469_356_544));

    // The JSON forms alone are enough to assemble the inventory pool.
    let assembled = pools[0].clone().into_pool(&facts, &datasets).unwrap();
    assert_eq!(assembled.guid, PoolGuid(13_247_265_441_066_763_893));
    assert_eq!(assembled.datasets.len(), 1);
}

#[test]
fn t43_guid_above_2_pow_63_survives_the_json_adapter() {
    let log = FixtureLog::open(GA_26);
    let expected = PoolGuid(13_247_265_441_066_763_893);
    assert!(expected.0 > 1 << 63);
    let status = PoolStatus::parse_json(&log.first(STATUS_JSON).output).unwrap();
    assert_eq!(status[0].guid, Some(expected));
    let facts = PoolFacts::parse_list_json(&log.first(LIST_JSON).output).unwrap();
    assert_eq!(facts[0].guid, Some(expected));

    // Without --json-int the tool prints numbers as strings.
    let quoted = log
        .first(STATUS_JSON)
        .output
        .replace("\"pool_guid\":13247265441066763893", "\"pool_guid\":\"18446744073709551615\"");
    assert_eq!(PoolStatus::parse_json(&quoted).unwrap()[0].guid, Some(PoolGuid(u64::MAX)));
    // A float cannot hold a GUID and is refused, not rounded.
    let float = log
        .first(STATUS_JSON)
        .output
        .replace("\"pool_guid\":13247265441066763893", "\"pool_guid\":1.3247265441066764e19");
    assert!(matches!(PoolStatus::parse_json(&float), Err(ZfsError::Unrecognized { .. })));
}

#[test]
fn vdev_order_follows_the_document_not_the_alphabet() {
    let text = FixtureLog::open(GA_26).first(STATUS_JSON).output;
    let renamed = text.replace("mirror-0", "mirror-10").replace("\"vdb\"", "\"vdz\"").replace("/dev/vdb1", "/dev/vdz1");
    let pool = &PoolStatus::parse_json(&renamed).unwrap()[0];
    assert_eq!(pool.vdevs.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(), ["mirror-10", "mirror-1"]);
    assert_eq!(pool.vdevs[0].leaves.iter().map(|l| l.path.as_str()).collect::<Vec<_>>(), ["/dev/vdz1", "/dev/vdc1"]);
}

#[test]
fn json_is_refused_on_both_lts_releases() {
    for log in [GA_22, GA_24] {
        let log = FixtureLog::open(log);
        let status = log.first(STATUS_JSON);
        assert_eq!(status.exit, 2);
        assert_eq!(PoolStatus::parse_json(&status.output), Err(ZfsError::Tool(ToolReport::JsonUnsupported)));
        let list = log.first(LIST_JSON);
        assert_eq!(list.exit, 2);
        assert_eq!(PoolFacts::parse_list_json(&list.output), Err(ZfsError::Tool(ToolReport::JsonUnsupported)));
        let datasets = log.first("zfs list -j --json-int");
        assert_eq!(datasets.exit, 2);
        assert_eq!(DatasetList::parse_json(&datasets.output), Err(ZfsError::Tool(ToolReport::JsonUnsupported)));
    }
}

#[test]
fn broken_json_is_an_error_not_a_panic() {
    let text = FixtureLog::open(STANDIN_ZFS).first("zpool status -j --json-int -P").output;
    for cut in (0..text.len()).step_by(7).filter(|c| text.is_char_boundary(*c)) {
        let _ = PoolStatus::parse_json(&text[..cut]);
        let _ = PoolFacts::parse_list_json(&text[..cut]);
        let _ = DatasetList::parse_json(&text[cut..]);
    }
    assert!(matches!(PoolStatus::parse_json("{\"pools\":[]}"), Err(ZfsError::Unrecognized { .. })));
    let unknown_state = text.replace("\"state\":\"ONLINE\"", "\"state\":\"WOBBLY\"");
    assert!(matches!(PoolStatus::parse_json(&unknown_state), Err(ZfsError::Unrecognized { .. })));
    // The line parser given JSON, and the reverse, both say "unrecognized".
    assert!(matches!(PoolStatus::parse_lines(&text), Err(ZfsError::Unrecognized { .. })));
    assert!(matches!(PoolFacts::parse_list(&text, &PoolColumn::DEFAULT_LIST), Err(ZfsError::Unrecognized { .. })));
}
