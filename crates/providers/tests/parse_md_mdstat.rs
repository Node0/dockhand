//! `/proc/mdstat` against the lab captures.
mod parse_support;

use dockhand_core::layout::{Raid10Kind, Raid10Layout};
use dockhand_providers::md::{
    MdActivity, MdError, MdLevelName, Mdstat, MdstatAccess, MdstatFlag, SlotMark, SyncKind, SyncProgress, SyncStage,
};
use parse_support::{FixtureLog, GA_22, GA_24, GA_26};

const MDSTAT: &str = "cat /proc/mdstat";

#[test]
fn every_captured_mdstat_parses() {
    let logs =
        [GA_22, GA_24, GA_26, "ubuntu-22.04-ga/raid60.log", "ubuntu-24.04-ga/raid60.log", parse_support::RERUN_24];
    let mut seen = 0;
    for log in logs {
        for captured in FixtureLog::open(log).all(MDSTAT) {
            let mdstat = Mdstat::parse(&captured.output).unwrap_or_else(|e| panic!("{log}: {e}\n{}", captured.output));
            for array in &mdstat.arrays {
                assert!(array.kname.starts_with("md"), "{log}");
                assert!(!array.members.is_empty() && array.blocks.is_some(), "{log}: {array:?}");
                if array.activity == MdActivity::Active {
                    let level = array.level.expect("an active array has a level");
                    assert!(mdstat.personalities.iter().any(|p| MdLevelName::parse(p) == Some(level)), "{log}");
                }
            }
            seen += 1;
        }
    }
    assert!(seen > 30, "only {seen} captures found");
}

#[test]
fn no_arrays_and_no_personalities() {
    let mdstat = Mdstat::parse(&FixtureLog::open(GA_22).first(MDSTAT).output).unwrap();
    assert_eq!(mdstat, Mdstat { personalities: Vec::new(), arrays: Vec::new() });
    // Readable as an ordinary user: E-14.
    let command = "setpriv --reuid=65534 --regid=65534 --clear-groups cat /proc/mdstat";
    let unprivileged = Mdstat::parse(&FixtureLog::open(GA_22).first(command).output).unwrap();
    assert_eq!(unprivileged.personalities, ["raid1", "raid0", "raid6", "raid5", "raid4", "linear", "raid10"]);
    assert!(unprivileged.arrays.is_empty());
}

#[test]
fn raid1_with_resync_progress() {
    let mdstat = Mdstat::parse(&FixtureLog::open(GA_22).nth(MDSTAT, 1).output).unwrap();
    assert_eq!(mdstat.personalities, ["raid1"]);
    let array = &mdstat.arrays[0];
    assert_eq!(
        (array.kname.as_str(), array.activity, array.access),
        ("md127", MdActivity::Active, MdstatAccess::ReadWrite)
    );
    assert_eq!(array.level, Some(MdLevelName::Raid1));
    assert_eq!(
        array.members.iter().map(|m| (m.kname.as_str(), m.number)).collect::<Vec<_>>(),
        [("vdc", 1), ("vdb", 0)]
    );
    assert_eq!((array.blocks, array.metadata.as_deref(), array.chunk_bytes), (Some(326_656), Some("1.2"), None));
    assert_eq!((array.raid_disks, array.working_disks), (Some(2), Some(2)));
    assert_eq!(array.slot_map, [SlotMark::Up, SlotMark::Up]);
    let stage = SyncStage::Running { permille: 449, done_blocks: 147_328, total_blocks: 326_656 };
    assert_eq!(array.sync, Some(SyncProgress { kind: SyncKind::Resync, stage }));
}

#[test]
fn nested_raid50_shows_legs_as_members_with_chunks() {
    let mdstat = Mdstat::parse(&FixtureLog::open(parse_support::RERUN_24).first(MDSTAT).output).unwrap();
    assert_eq!(mdstat.arrays.iter().map(|a| a.kname.as_str()).collect::<Vec<_>>(), ["md125", "md126", "md127"]);
    let outer = mdstat.array("md125").unwrap();
    assert_eq!(outer.level, Some(MdLevelName::Raid0));
    assert_eq!(outer.members.iter().map(|m| m.kname.as_str()).collect::<Vec<_>>(), ["md126", "md127"]);
    // One full data stripe of a leg: 64 KiB x 2 data members (composite rule 4).
    assert_eq!(outer.chunk_bytes, Some(128 * 1024));
    // RAID 0 prints no [n/m] and no [UU].
    assert_eq!((outer.raid_disks, outer.slot_map.len(), outer.sync), (None, 0, None));
    let leg = mdstat.array("md127").unwrap();
    assert_eq!((leg.level, leg.chunk_bytes, leg.raid_disks), (Some(MdLevelName::Raid5), Some(64 * 1024), Some(3)));
    // The bracket is the device number, not the slot: vdd is number 3 in slot 2.
    assert_eq!(
        leg.members.iter().map(|m| (m.kname.as_str(), m.number)).collect::<Vec<_>>(),
        [("vdd", 3), ("vdc", 1), ("vdb", 0)]
    );
}

#[test]
fn faulty_members_and_the_slot_map() {
    // 22.04, where two members of one RAID 5 leg could be failed (E-18).
    let log = FixtureLog::open(GA_22);
    let captured = log.first("cat /proc/mdstat; dd if=/dev/md/fifty of=/dev/null bs=1M count=50 iflag=direct");
    assert_eq!(captured.exit, 1, "reads from the outer array fail");
    let mdstat = Mdstat::parse(&captured.output).expect("dd output after the last line is not mdstat's");
    let leg = mdstat.array("md127").unwrap();
    let faulty: Vec<&str> =
        leg.members.iter().filter(|m| m.has(MdstatFlag::Faulty)).map(|m| m.kname.as_str()).collect();
    assert_eq!(faulty, ["vdb", "vdc"]);
    assert_eq!((leg.raid_disks, leg.working_disks), (Some(3), Some(1)));
    assert_eq!(leg.slot_map, [SlotMark::Down, SlotMark::Down, SlotMark::Up]);
    // The outer array shows nothing wrong: E-10.
    let outer = mdstat.array("md126").unwrap();
    assert!(outer.members.iter().all(|m| m.flags.is_empty()));
}

#[test]
fn inactive_array_has_no_level_and_a_spare_member() {
    // 26.04: a stale superblock inside a leg, picked up as an inactive array (E-9).
    let log = FixtureLog::open(GA_26);
    let mdstat = log
        .all(MDSTAT)
        .iter()
        .map(|c| Mdstat::parse(&c.output).unwrap())
        .find(|m| m.arrays.iter().any(|a| a.activity == MdActivity::Inactive));
    let mdstat = mdstat.expect("a capture with an inactive array");
    let inactive = mdstat.array("md125").unwrap();
    assert_eq!((inactive.activity, inactive.level, inactive.blocks), (MdActivity::Inactive, None, Some(652_288)));
    assert_eq!(inactive.members.len(), 1);
    assert_eq!((inactive.members[0].kname.as_str(), inactive.members[0].number), ("md126", 1));
    assert_eq!(inactive.members[0].flags, [MdstatFlag::Spare]);
    assert_eq!(inactive.metadata.as_deref(), Some("1.2"));
    let resyncing = mdstat.array("md127").unwrap();
    assert!(matches!(
        resyncing.sync,
        Some(SyncProgress { kind: SyncKind::Resync, stage: SyncStage::Running { permille: 665, .. } })
    ));
}

#[test]
fn output_before_the_first_line_is_skipped() {
    // The reshape printed an mdadm message into this capture.
    let captured = FixtureLog::open(GA_22).all(MDSTAT).into_iter().find(|c| c.output.starts_with("mdadm: ")).unwrap();
    let mdstat = Mdstat::parse(&captured.output).unwrap();
    assert_eq!(mdstat.arrays[0].level, Some(MdLevelName::Raid0));
    assert_eq!(mdstat.arrays[0].members.len(), 4);
    assert_eq!(mdstat.arrays[0].chunk_bytes, Some(512 * 1024));
}

#[test]
fn forms_the_lab_did_not_capture() {
    // From the kernel's md.c: RAID 10 copies, read-only markers, and waiting syncs.
    let text = "Personalities : [raid10] [raid1]\n\
        md1 : active raid10 sdd[3] sdc[2] sdb[1](W) sda[0]\n      1046528 blocks super 1.2 512K chunks 2 far-copies [4/4] [UUUU]\n      \tresync=DELAYED\n\n\
        md0 : active (auto-read-only) raid1 sdf[1] sde[0]\n      523264 blocks super 1.2 [2/2] [UU]\n      \tresync=PENDING\n\n\
        unused devices: <none>\n";
    let mdstat = Mdstat::parse(text).unwrap();
    let ten = mdstat.array("md1").unwrap();
    assert_eq!(ten.raid10_layout, Some(Raid10Layout { kind: Raid10Kind::Far, copies: 2 }));
    assert_eq!(ten.chunk_bytes, Some(512 * 1024));
    assert!(ten.members[2].has(MdstatFlag::WriteMostly));
    assert_eq!(ten.sync, Some(SyncProgress { kind: SyncKind::Resync, stage: SyncStage::Delayed }));
    let one = mdstat.array("md0").unwrap();
    assert_eq!(one.access, MdstatAccess::AutoReadOnly);
    assert_eq!(one.sync, Some(SyncProgress { kind: SyncKind::Resync, stage: SyncStage::Pending }));
}

#[test]
fn malformed_text_is_an_error_not_a_panic() {
    assert!(matches!(Mdstat::parse(""), Err(MdError::Unrecognized { .. })));
    assert!(matches!(Mdstat::parse("hello\n"), Err(MdError::Unrecognized { .. })));
    let bad_member = "Personalities : [raid1]\nmd0 : active raid1 sda sdb[0]\n";
    assert!(matches!(Mdstat::parse(bad_member), Err(MdError::Unrecognized { line: 2, .. })));
    let bad_level = "Personalities : [raid1]\nmd0 : active wobbly sdb[0]\n";
    assert!(matches!(Mdstat::parse(bad_level), Err(MdError::Unrecognized { line: 2, .. })));
    let text = FixtureLog::open(GA_22).nth(MDSTAT, 1).output;
    for cut in 0..text.len() {
        let _ = Mdstat::parse(&text[..cut]);
        let _ = Mdstat::parse(&text[cut..]);
    }
}
