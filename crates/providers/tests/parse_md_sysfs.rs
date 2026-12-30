//! The unprivileged path (sysfs and udev, E-14) and finding arrays by UUID
//! (E-4, E-6), against the lab captures.
mod parse_support;

use dockhand_core::ids::{ArrayUuid, DeviceRef};
use dockhand_core::inventory::{ArrayState, MdArray, MemberState};
use dockhand_core::layout::{MdLevel, Raid10Kind, Raid10Layout};
use dockhand_providers::md::{
    ArrayLookup, MdDetail, MdError, MdExport, MdLevelName, Mdstat, PresentArray, SysfsMd, SysfsMemberState, SysfsRdLink,
};
use parse_support::{FixtureLog, GA_22, GA_26, LabResolver, RERUN_24};

const UNPRIVILEGED: &str = "setpriv --reuid=65534 --regid=65534 --clear-groups ";
const SYSFS: &str = "sh -c 'cd /sys/block/md127/md; for f in level raid_disks degraded array_state sync_action metadata_version chunk_size layout uuid consistency_policy component_size; do echo $f=$(cat $f 2>&1); done; for d in dev-*; do echo $d $(cat $d/state) slot=$(cat $d/slot); done'";
const UNPRIVILEGED_LOGS: [&str; 4] = [
    "ubuntu-22.04-ga/unprivileged.log",
    "ubuntu-24.04-ga/unprivileged.log",
    "ubuntu-22.04-hwe/unprivileged-and-zfs.log",
    "ubuntu-24.04-hwe/unprivileged-and-zfs.log",
];

/// Fills the input struct from the capture, which printed `file=contents`
/// for the attributes and `dev-vdb in_sync slot=0` for each member. An `rdN`
/// link is how sysfs itself says "slot N holds this member".
fn sysfs_from_capture(output: &str) -> SysfsMd {
    let mut sysfs = SysfsMd { kname: "md127".to_owned(), ..SysfsMd::default() };
    for line in output.lines() {
        if let Some((key, value)) = line.split_once('=').filter(|(key, _)| !key.contains(' ')) {
            let value = value.to_owned();
            match key {
                "uuid" => sysfs.uuid = value,
                "level" => sysfs.level = value,
                "raid_disks" => sysfs.raid_disks = value,
                "chunk_size" => sysfs.chunk_size = value,
                "layout" => sysfs.layout = Some(value),
                "array_state" => sysfs.array_state = value,
                "sync_action" => sysfs.sync_action = Some(value),
                "degraded" => sysfs.degraded = Some(value),
                "metadata_version" => sysfs.metadata_version = value,
                _ => {}
            }
        } else {
            let words: Vec<&str> = line.split_whitespace().collect();
            let [dir, state, slot] = words.as_slice() else { panic!("unexpected line {line:?}") };
            sysfs.member_states.push(SysfsMemberState { dir: (*dir).to_owned(), state: (*state).to_owned() });
            let slot = slot.strip_prefix("slot=").unwrap();
            if slot != "none" {
                sysfs.rd_links.push(SysfsRdLink { name: format!("rd{slot}"), target: (*dir).to_owned() });
            }
        }
    }
    sysfs
}

#[test]
fn unprivileged_sysfs_read_gives_the_whole_array() {
    for log in UNPRIVILEGED_LOGS {
        let log_file = FixtureLog::open(log);
        let mut sysfs = sysfs_from_capture(&log_file.first(&format!("{UNPRIVILEGED}{SYSFS}")).output);
        // The capture did not read `size`. lsblk in the same log reports
        // 334495744 bytes for md127, which is 653312 units of 512 bytes.
        sysfs.size_sectors = "653312\n".to_owned();
        let udev =
            MdExport::parse(&log_file.first(&format!("{UNPRIVILEGED}udevadm info -q property -n /dev/md127")).output)
                .unwrap_or_else(|e| panic!("{log}: {e}"));
        sysfs.md_name.clone_from(&udev.name);

        let array = sysfs.to_array(&LabResolver::disks_only()).unwrap_or_else(|e| panic!("{log}: {e}"));
        // sysfs writes dashes and udev writes colons for one UUID: E-14.
        assert!(sysfs.uuid.contains('-'), "{log}");
        assert_eq!(array.uuid, udev.uuid, "{log}");
        assert_eq!((udev.level, udev.raid_devices, udev.devname.as_deref()), (MdLevelName::Raid1, 2, Some("u")));
        assert!(udev.members.is_empty(), "udev's copy has no member list");

        assert_eq!((array.kname.as_str(), array.name.as_str(), array.metadata.as_str()), ("md127", "u", "1.2"));
        assert_eq!((array.level, array.chunk_bytes, array.state), (MdLevel::Raid1, None, ArrayState::Clean));
        assert_eq!((array.size_bytes, array.sync_action.as_deref()), (334_495_744, Some("idle")));
        let slots: Vec<_> = array.slots.iter().map(|s| (s.slot, s.device.clone(), s.state)).collect();
        assert_eq!(
            slots,
            [
                (0, Some(LabResolver::disk("vdb")), MemberState::InSync),
                (1, Some(LabResolver::disk("vdc")), MemberState::InSync)
            ],
            "{log}"
        );
    }
}

fn raid5_sysfs() -> SysfsMd {
    let member = |dir: &str, state: &str| SysfsMemberState { dir: dir.to_owned(), state: state.to_owned() };
    let link = |name: &str, target: &str| SysfsRdLink { name: name.to_owned(), target: target.to_owned() };
    SysfsMd {
        kname: "md126".to_owned(),
        uuid: "b6620594-b088-18d9-8db6-61f7814fec3a\n".to_owned(),
        level: "raid5\n".to_owned(),
        raid_disks: "3\n".to_owned(),
        chunk_size: "65536\n".to_owned(),
        layout: Some("2\n".to_owned()),
        array_state: "clean\n".to_owned(),
        sync_action: Some("idle\n".to_owned()),
        degraded: Some("0\n".to_owned()),
        metadata_version: "1.2\n".to_owned(),
        size_sectors: "1306624\n".to_owned(),
        md_name: None,
        rd_links: vec![link("rd0", "dev-vdb"), link("rd1", "dev-vdc"), link("rd2", "dev-vdd")],
        member_states: vec![member("dev-vdb", "in_sync"), member("dev-vdc", "in_sync"), member("dev-vdd", "in_sync")],
    }
}

#[test]
fn sysfs_states_the_lab_did_not_capture() {
    // Shapes from the kernel's md documentation, on the leg the lab built.
    let healthy = raid5_sysfs().to_array(&LabResolver::disks_only()).unwrap();
    assert_eq!(
        (healthy.state, healthy.chunk_bytes, healthy.size_bytes),
        (ArrayState::Clean, Some(65_536), 653_312 * 1024)
    );
    assert_eq!(healthy.name, "md126", "no udev name: the kernel node stands in");

    let mut degraded = raid5_sysfs();
    degraded.degraded = Some("1".to_owned());
    degraded.rd_links.remove(0);
    degraded.member_states[0].state = "faulty".to_owned();
    degraded.member_states.push(SysfsMemberState { dir: "dev-vde".to_owned(), state: "spare".to_owned() });
    let array = degraded.to_array(&LabResolver::disks_only()).unwrap();
    assert_eq!(array.state, ArrayState::Degraded);
    let slots: Vec<_> = array.slots.iter().map(|s| (s.slot, s.device.clone(), s.state)).collect();
    assert_eq!(
        slots,
        [
            (0, None, MemberState::Missing),
            (1, Some(LabResolver::disk("vdc")), MemberState::InSync),
            (2, Some(LabResolver::disk("vdd")), MemberState::InSync),
            (3, Some(LabResolver::disk("vde")), MemberState::Spare),
        ]
    );

    let mut rebuilding = raid5_sysfs();
    rebuilding.degraded = Some("1".to_owned());
    rebuilding.sync_action = Some("recover".to_owned());
    rebuilding.member_states[0].state = "spare".to_owned();
    let array = rebuilding.to_array(&LabResolver::disks_only()).unwrap();
    assert_eq!((array.slots[0].state, array.sync_action.as_deref()), (MemberState::Rebuilding, Some("recover")));

    let mut failed = raid5_sysfs();
    failed.degraded = Some("2".to_owned());
    assert_eq!(failed.to_array(&LabResolver::disks_only()).unwrap().state, ArrayState::Failed);

    let mut ten = raid5_sysfs();
    ten.level = "raid10".to_owned();
    for (layout, kind, copies) in
        [("258", Raid10Kind::Near, 2), ("513", Raid10Kind::Far, 2), ("66049", Raid10Kind::Offset, 2)]
    {
        ten.layout = Some(layout.to_owned());
        let level = ten.to_array(&LabResolver::disks_only()).unwrap().level;
        assert_eq!(level, MdLevel::Raid10(Raid10Layout { kind, copies }));
    }
    ten.layout = None;
    assert!(matches!(ten.to_array(&LabResolver::disks_only()), Err(MdError::Missing { field: "layout", .. })));

    // RAID 0 has neither `degraded` nor `sync_action`.
    let mut stripe = raid5_sysfs();
    (stripe.level, stripe.degraded, stripe.sync_action) = ("raid0".to_owned(), None, None);
    let array = stripe.to_array(&LabResolver::disks_only()).unwrap();
    assert_eq!((array.level, array.state, array.sync_action), (MdLevel::Raid0, ArrayState::Clean, None));
}

#[test]
fn bad_sysfs_values_are_errors() {
    let resolver = LabResolver::disks_only();
    for break_it in [
        (|s: &mut SysfsMd| s.uuid = "not-a-uuid".to_owned()) as fn(&mut SysfsMd),
        |s| s.level = "wobbly".to_owned(),
        |s| s.raid_disks = "three".to_owned(),
        |s| s.chunk_size = String::new(),
        |s| s.array_state = "wobbly".to_owned(),
        |s| s.size_sectors = "99999999999999999999".to_owned(),
        |s| s.size_sectors = u64::MAX.to_string(),
    ] {
        let mut sysfs = raid5_sysfs();
        break_it(&mut sysfs);
        assert!(matches!(sysfs.to_array(&resolver), Err(MdError::Unrecognized { .. })), "{sysfs:?}");
    }
    assert!(matches!(SysfsMd::default().to_array(&resolver), Err(MdError::Unrecognized { .. })));
}

/// The RAID 50 of one log, as the inventory would hold it after its
/// reassembly: both legs and the outer array, with kernel nodes from mdstat.
struct Raid50 {
    arrays: Vec<MdArray>,
    outer: ArrayUuid,
    legs: [ArrayUuid; 2],
    outer_kname_at_create: String,
}

fn raid50_after_reassembly(log: &str) -> Raid50 {
    let log = FixtureLog::open(log);
    let uuid_of = |command_start: &str| {
        let line = log.command_starting(command_start);
        let text = line.split("--uuid=").nth(1).unwrap().split(' ').next().unwrap().to_owned();
        ArrayUuid::parse(&text).unwrap()
    };
    let legs = [uuid_of("mdadm --assemble /dev/md/fifty-l0 "), uuid_of("mdadm --assemble /dev/md/fifty-l1 ")];
    let resolver =
        LabResolver { arrays: vec![("/dev/md/fifty-l0", legs[0].clone()), ("/dev/md/fifty-l1", legs[1].clone())] };

    // Kernel nodes come from mdstat: the outer array is the RAID 0.
    let mdstats: Vec<Mdstat> = log.all("cat /proc/mdstat").iter().map(|c| Mdstat::parse(&c.output).unwrap()).collect();
    let nested: Vec<&Mdstat> = mdstats
        .iter()
        .filter(|m| m.arrays.len() == 3 && m.arrays.iter().any(|a| a.level == Some(MdLevelName::Raid0)))
        .collect();
    let outer_kname = |m: &Mdstat| m.arrays.iter().find(|a| a.level == Some(MdLevelName::Raid0)).unwrap().kname.clone();
    let (at_create, after) = (nested[0], nested[1]);

    let outer_detail = MdDetail::parse(&log.first("mdadm --detail --test /dev/md/fifty").output).unwrap();
    let leg_detail = MdDetail::parse(&log.first("mdadm --detail --test /dev/md/fifty-l0").output).unwrap();
    assert_eq!(leg_detail.uuid, legs[0]);
    let outer = outer_detail.uuid.clone();
    // The member rows give major 9 and the minor, which is the kernel node.
    let leg_kname = after.arrays.iter().find(|a| a.members.iter().any(|m| m.kname == "vdb")).unwrap().kname.clone();
    let arrays =
        vec![leg_detail.to_array(&leg_kname, &resolver), outer_detail.to_array(&outer_kname(after), &resolver)];
    Raid50 { arrays, outer, legs, outer_kname_at_create: outer_kname(at_create) }
}

#[test]
fn t10_outer_array_is_found_by_uuid_without_its_name_link() {
    for log in [GA_22, RERUN_24, GA_26] {
        let raid50 = raid50_after_reassembly(log);
        let lookup = ArrayLookup::new(&raid50.arrays);
        let outer = lookup.by_uuid(&raid50.outer).expect("found by UUID");
        assert_eq!(outer.level, MdLevel::Raid0);
        // The kernel renumbered the outer array when it was reassembled, so a
        // remembered node would be wrong, and the UUID still finds it: E-4.
        assert_eq!((raid50.outer_kname_at_create.as_str(), outer.kname.as_str()), ("md125", "md126"), "{log}");
        assert!(lookup.by_uuid(&ArrayUuid::parse("00000000:00000000:00000000:00000000").unwrap()).is_none());
    }

    // An array whose /dev/md link never appeared has no name anywhere an
    // ordinary user can read. sysfs still gives its UUID and node.
    let mut nameless = raid5_sysfs();
    nameless.md_name = None;
    let arrays = [nameless.to_array(&LabResolver::disks_only()).unwrap()];
    let uuid = ArrayUuid::parse("b6620594:b08818d9:8db661f7:814fec3a").unwrap();
    assert_eq!(ArrayLookup::new(&arrays).by_uuid(&uuid).map(|a| a.kname.as_str()), Some("md126"));
}

#[test]
fn t12_array_assembled_by_udev_is_accepted_only_when_uuid_and_members_match() {
    for log in [GA_22, RERUN_24, GA_26] {
        let raid50 = raid50_after_reassembly(log);
        // What the explicit assemble said once udev had already done it: E-6.
        let fixture = FixtureLog::open(log);
        let assembles = fixture.all(fixture.command_starting("mdadm --assemble /dev/md/fifty "));
        assert_eq!(assembles.len(), 2, "{log}");
        assert_eq!(assembles[1].exit, 2);
        assert!(assembles[1].output.contains("/dev/md/fifty-l0 is busy - skipping"));

        let lookup = ArrayLookup::new(&raid50.arrays);
        let legs: Vec<DeviceRef> = raid50.legs.iter().cloned().map(DeviceRef::Array).collect();
        assert_eq!(lookup.present(&raid50.outer, &legs), PresentArray::Accepted, "{log}");
        let reversed: Vec<DeviceRef> = legs.iter().rev().cloned().collect();
        assert_eq!(lookup.present(&raid50.outer, &reversed), PresentArray::Accepted, "member order is not compared");

        // Right UUID, wrong members.
        let stranger = LabResolver::disk("vdz");
        let wrong = lookup.present(&raid50.outer, &[legs[0].clone(), stranger.clone()]);
        assert_eq!(wrong, PresentArray::WrongMembers { missing: vec![stranger], unexpected: vec![legs[1].clone()] });
        let too_few = lookup.present(&raid50.outer, &legs[..1]);
        assert_eq!(too_few, PresentArray::WrongMembers { missing: Vec::new(), unexpected: vec![legs[1].clone()] });

        // Right members, wrong UUID: some other array holds the legs.
        let other = ArrayUuid::parse("00000000:00000000:00000000:00000000").unwrap();
        assert_eq!(lookup.present(&other, &legs), PresentArray::HeldByOther { uuid: raid50.outer.clone() });

        // Nothing there at all: the first assemble attempt, before the legs existed.
        assert_eq!(assembles[0].exit, 2);
        assert_eq!(ArrayLookup::new(&[]).present(&raid50.outer, &legs), PresentArray::Absent);
    }
}
