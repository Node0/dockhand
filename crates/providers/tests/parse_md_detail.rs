//! `mdadm --detail`, `--detail --export`, and the `--detail --test` exit
//! status against the lab captures.
mod parse_support;

use dockhand_core::ids::ArrayUuid;
use dockhand_core::inventory::{ArrayState, MemberState};
use dockhand_core::layout::{MdLevel, Raid10Kind, Raid10Layout};
use dockhand_providers::md::{
    DetailFields, DetailMemberState, DetailTestExit, ExportRole, MdDetail, MdError, MdExport, MdLevelName, MdToolReport,
};
use parse_support::{FixtureLog, GA_22, GA_24, GA_26, LabResolver, RERUN_24};

const TEST_OUTER: &str = "mdadm --detail --test /dev/md/fifty";
const TEST_LEG: &str = "mdadm --detail --test /dev/md/fifty-l0";

#[test]
fn full_detail_of_a_raid1() {
    let detail = MdDetail::parse(&FixtureLog::open(GA_22).first("mdadm --detail /dev/md/t1").output).unwrap();
    assert_eq!(detail.device.as_deref(), Some("/dev/md/t1"));
    assert_eq!(detail.uuid.as_hex(), "386c60b89fc5b2c698f455151e779d11");
    assert_eq!(detail.name.as_deref(), Some("t1"), "`any:t1` without its host part");
    assert_eq!((detail.metadata.as_str(), detail.level, detail.chunk_bytes), ("1.2", MdLevel::Raid1, None));
    assert_eq!(detail.consistency_policy.as_deref(), Some("bitmap"));
    assert_eq!((detail.array_size_bytes, detail.raid_devices), (326_656 * 1024, 2));
    assert_eq!((detail.state, detail.state_text.as_str()), (ArrayState::Clean, "clean"));
    let rows: Vec<_> = detail.members.iter().map(|m| (m.number, m.slot, m.state, m.device.as_deref())).collect();
    assert_eq!(
        rows,
        [
            (Some(0), Some(0), DetailMemberState::InSync, Some("/dev/vdb")),
            (Some(1), Some(1), DetailMemberState::InSync, Some("/dev/vdc")),
        ]
    );

    let array = detail.to_array("md127", &LabResolver::disks_only());
    assert_eq!((array.kname.as_str(), array.name.as_str(), array.size_bytes), ("md127", "t1", 334_495_744));
    assert_eq!(array.sync_action.as_deref(), Some("idle"));
    let slots: Vec<_> = array.slots.iter().map(|s| (s.slot, s.device.clone(), s.state)).collect();
    assert_eq!(
        slots,
        [
            (0, Some(LabResolver::disk("vdb")), MemberState::InSync),
            (1, Some(LabResolver::disk("vdc")), MemberState::InSync)
        ]
    );
}

#[test]
fn degraded_raid1_on_every_release() {
    for log in [GA_22, GA_24, GA_26] {
        let captured = FixtureLog::open(log).first("mdadm --detail --test /dev/md/t1");
        assert_eq!(DetailTestExit::from_status(captured.exit), DetailTestExit::Degraded, "{log}");
        let detail = MdDetail::parse(&captured.output).unwrap();
        assert_eq!((detail.state, detail.state_text.as_str()), (ArrayState::Degraded, "clean, degraded"), "{log}");
        let rows: Vec<_> = detail.members.iter().map(|m| (m.number, m.slot, m.state, m.device.as_deref())).collect();
        assert_eq!(
            rows,
            [
                (Some(0), Some(0), DetailMemberState::InSync, Some("/dev/vdb")),
                (None, Some(1), DetailMemberState::Removed, None),
                (Some(1), None, DetailMemberState::Faulty, Some("/dev/vdc")),
            ],
            "{log}"
        );
        // One slot lost, counted once: the faulty disk holds no slot.
        let array = detail.to_array("md127", &LabResolver::disks_only());
        let slots: Vec<_> = array.slots.iter().map(|s| (s.slot, s.device.is_some(), s.state)).collect();
        assert_eq!(slots, [(0, true, MemberState::InSync), (1, false, MemberState::Missing)], "{log}");
    }
}

#[test]
fn raid10_layouts_from_cut_down_output() {
    let command = "mdadm --detail /dev/md/t10 | grep -E 'Level|Layout|Array Size|Chunk'";
    let expected = [
        (Raid10Kind::Near, 2, 814_080),
        (Raid10Kind::Far, 2, 814_080),
        (Raid10Kind::Offset, 2, 814_080),
        (Raid10Kind::Near, 3, 542_720),
    ];
    for log in [GA_22, GA_24, GA_26] {
        let captures = FixtureLog::open(log).all(command);
        assert_eq!(captures.len(), 4, "{log}");
        for (captured, (kind, copies, kib)) in captures.iter().zip(expected) {
            let fields = DetailFields::parse(&captured.output).unwrap();
            assert_eq!(fields.level(), Ok(MdLevel::Raid10(Raid10Layout { kind, copies })), "{log}");
            assert_eq!(fields.chunk_bytes(), Ok(Some(512 * 1024)));
            assert_eq!(fields.array_size_bytes(), Ok(Some(kib * 1024)));
            // Enough for these questions, not enough for a whole array.
            assert!(matches!(MdDetail::from_fields(fields), Err(MdError::Missing { field: "UUID", .. })));
        }
    }
}

#[test]
fn journal_and_rebuilding_members() {
    for log in [GA_22, RERUN_24, GA_26] {
        let log = FixtureLog::open(log);
        let policy =
            DetailFields::parse(&log.first("mdadm --detail /dev/md/t5 | grep -i -E 'consist|layout'").output).unwrap();
        assert_eq!(policy.consistency_policy(), Some("ppl"));
        let tail = DetailFields::parse(&log.first("mdadm --detail /dev/md/t5 | tail -14").output).unwrap();
        assert_eq!(tail.consistency_policy(), Some("journal"));
        assert!(tail.get("Name").unwrap().starts_with("gpu-lab:t5"));
        let states: Vec<_> = tail.members.iter().map(|m| (m.slot, m.state)).collect();
        assert_eq!(states.len(), 4);
        assert_eq!(states[3], (None, DetailMemberState::Journal));
        assert!(states[..3].iter().all(|(slot, state)| slot.is_some() && *state != DetailMemberState::Journal));
    }
    let tail = FixtureLog::open(GA_22).first("mdadm --detail /dev/md/t5 | tail -14").output;
    let fields = DetailFields::parse(&tail).unwrap();
    assert_eq!(fields.get("Rebuild Status"), Some("15% complete"));
    assert_eq!(fields.members[1].state, DetailMemberState::Rebuilding);
    assert_eq!(fields.members[1].device.as_deref(), Some("/dev/vdc"));
}

/// T-11, parse side. Composite health itself is `Inventory::array_health`.
/// This shows why it cannot be read from the outer array: E-10.
#[test]
fn t11_outer_says_clean_while_a_leg_says_degraded_then_failed() {
    // 22.04 is where the leg could be failed outright (E-18).
    let log = FixtureLog::open(GA_22);
    let (leg_degraded, leg_failed) = (log.nth(TEST_LEG, 0), log.nth(TEST_LEG, 1));
    let (outer_first, outer_last) = (log.nth(TEST_OUTER, 0), log.nth(TEST_OUTER, 1));

    let leg = MdDetail::parse(&leg_degraded.output).unwrap();
    assert_eq!(
        (leg.state, DetailTestExit::from_status(leg_degraded.exit)),
        (ArrayState::Degraded, DetailTestExit::Degraded)
    );
    let leg = MdDetail::parse(&leg_failed.output).unwrap();
    assert_eq!((leg.state, leg.state_text.as_str()), (ArrayState::Failed, "clean, FAILED"));
    assert_eq!(DetailTestExit::from_status(leg_failed.exit), DetailTestExit::Failed);
    let leg_array = leg.to_array("md127", &LabResolver::disks_only());
    let lost = leg_array.slots.iter().filter(|s| s.state != MemberState::InSync).count();
    assert_eq!((leg_array.slots.len(), lost), (3, 2), "two of three RAID 5 slots are gone");
    assert_eq!(leg_array.slots[1].state, MemberState::Faulty, "vdc is faulty and still in its slot");

    // Before and after the leg failed, the outer RAID 0 reports the same thing.
    for outer in [outer_first, outer_last] {
        assert_eq!(DetailTestExit::from_status(outer.exit), DetailTestExit::Healthy);
        let detail = MdDetail::parse(&outer.output).unwrap();
        assert_eq!(
            (detail.level, detail.state, detail.state_text.as_str()),
            (MdLevel::Raid0, ArrayState::Clean, "clean")
        );
        assert!(detail.members.iter().all(|m| m.state == DetailMemberState::InSync));
        assert_eq!(detail.members[0].device.as_deref(), Some("/dev/md/fifty-l0"));
    }

    // 24.04 and 26.04 refuse the second failure, so the leg stays degraded
    // there, and the outer array is just as silent about it.
    for log in [RERUN_24, GA_26] {
        let log = FixtureLog::open(log);
        for n in 0..2 {
            let leg = log.nth(TEST_LEG, n);
            assert_eq!(MdDetail::parse(&leg.output).unwrap().state, ArrayState::Degraded);
            assert_eq!(DetailTestExit::from_status(leg.exit), DetailTestExit::Degraded);
            let outer = log.nth(TEST_OUTER, n);
            assert_eq!(MdDetail::parse(&outer.output).unwrap().state, ArrayState::Clean);
            assert_eq!(DetailTestExit::from_status(outer.exit), DetailTestExit::Healthy);
        }
    }
}

#[test]
fn test_exit_statuses() {
    assert_eq!(DetailTestExit::from_status(0), DetailTestExit::Healthy);
    assert_eq!(DetailTestExit::from_status(1), DetailTestExit::Degraded);
    assert_eq!(DetailTestExit::from_status(2), DetailTestExit::Failed);
    assert_eq!(DetailTestExit::from_status(4), DetailTestExit::CannotRead);
    assert_eq!(DetailTestExit::from_status(3), DetailTestExit::Unexpected(3));
    assert_eq!(DetailTestExit::from_status(-1), DetailTestExit::Unexpected(-1));
    // The E-4 capture: the arrays were up, the name links were not.
    let captured = FixtureLog::open(GA_24).first(TEST_OUTER);
    assert_eq!(DetailTestExit::from_status(captured.exit), DetailTestExit::CannotRead);
    let parsed = MdDetail::parse(&captured.output);
    assert!(matches!(parsed, Err(MdError::Tool(MdToolReport::CannotOpen(_)))), "{parsed:?}");
}

#[test]
fn needs_root_is_a_tool_report_not_a_format_error() {
    // E-14: installed and working, but not for an ordinary user.
    for log in ["ubuntu-22.04-ga/unprivileged.log", "ubuntu-24.04-ga/unprivileged.log"] {
        let log = FixtureLog::open(log);
        let plain = log.first("setpriv --reuid=65534 --regid=65534 --clear-groups mdadm --detail /dev/md127");
        assert_eq!(plain.exit, 1);
        assert_eq!(MdDetail::parse(&plain.output), Err(MdError::Tool(MdToolReport::NeedsRoot)));
        let export = log.first("setpriv --reuid=65534 --regid=65534 --clear-groups mdadm --detail --export /dev/md127");
        assert_eq!(MdExport::parse(&export.output), Err(MdError::Tool(MdToolReport::NeedsRoot)));
    }
    assert!(matches!(MdDetail::parse("hello\n"), Err(MdError::Unrecognized { line: 1, .. })));
    assert!(matches!(MdDetail::parse(""), Err(MdError::Missing { field: "UUID", .. })));
    assert!(matches!(MdExport::parse("hello\n"), Err(MdError::Unrecognized { line: 1, .. })));
    let other = MdDetail::parse("mdadm: something new\n");
    assert_eq!(other, Err(MdError::Tool(MdToolReport::Other("something new".to_owned()))));
}

#[test]
fn export_of_plain_and_nested_arrays() {
    let log = FixtureLog::open(GA_22);
    let t1 = MdExport::parse(&log.first("mdadm --detail --export /dev/md/t1").output).unwrap();
    assert_eq!((t1.level, t1.raid_devices, t1.metadata.as_deref()), (MdLevelName::Raid1, 2, Some("1.2")));
    assert_eq!((t1.devname.as_deref(), t1.name.as_deref()), (Some("t1"), Some("t1")));
    // The same UUID as the plain form printed, after normalizing: E-14.
    assert_eq!(t1.uuid, MdDetail::parse(&log.first("mdadm --detail /dev/md/t1").output).unwrap().uuid);
    // mdadm lists vdc before vdb. Slot order is restored.
    assert_eq!(
        t1.members.iter().map(|m| (m.role, m.device.as_str())).collect::<Vec<_>>(),
        [(ExportRole::Slot(0), "/dev/vdb"), (ExportRole::Slot(1), "/dev/vdc")]
    );

    for (log, command, uuid) in [
        (GA_22, "mdadm --detail --export /dev/md/fifty", "36c757c7:7796f32e:d638f6f6:ef6f6001"),
        (RERUN_24, "mdadm --detail --export /dev/md/fifty", "58f9ef9e:70d6e242:8f94d472:1be452fa"),
        ("ubuntu-24.04-ga/raid60.log", "mdadm --detail --export /dev/md/sixty", "60bb08b6:06b13801:06021049:3d34549b"),
    ] {
        let export = MdExport::parse(&FixtureLog::open(log).first(command).output).unwrap();
        assert_eq!(Some(export.uuid.clone()), ArrayUuid::parse(uuid));
        assert_eq!((export.level, export.raid_devices), (MdLevelName::Raid0, 2));
        let stem = command.rsplit('/').next().unwrap();
        assert_eq!(export.slot(0).unwrap().device, format!("/dev/md/{stem}-l0"));
        assert_eq!(export.slot(1).unwrap().device, format!("/dev/md/{stem}-l1"));
        assert!(export.slot(2).is_none());
    }
}

#[test]
fn truncated_detail_never_panics() {
    let text = FixtureLog::open(GA_22).nth(TEST_LEG, 1).output;
    for cut in 0..text.len() {
        let _ = MdDetail::parse(&text[..cut]);
        let _ = MdDetail::parse(&text[cut..]);
        let _ = MdExport::parse(&text[cut..]);
    }
    let bad_row = text
        .replace("       1     252       32        1      faulty", "       x     252       32        1      faulty");
    assert!(matches!(MdDetail::parse(&bad_row), Err(MdError::Unrecognized { .. })));
    let bad_uuid = text.replace("b6620594:b08818d9", "b6620594:zzzzzzzz");
    assert!(matches!(MdDetail::parse(&bad_uuid), Err(MdError::Unrecognized { .. })));
}
