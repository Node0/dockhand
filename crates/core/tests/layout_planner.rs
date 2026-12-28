//! T-1 to T-4: the layout planner. T-5 lives beside the geometry code.
use dockhand_core::layout::{
    Family, LayoutKey, LayoutPicker, MdLevel, NestedKind, Parity, Raid10Kind, Raid10Layout, Verdict,
};

const DISK: u64 = 2_000_398_934_016;

fn facts(key: LayoutKey, n: usize) -> dockhand_core::layout::Facts {
    match LayoutPicker::row(key, &vec![DISK; n]).verdict {
        Verdict::Legal(facts) => facts,
        Verdict::Illegal { reason, .. } => panic!("{key:?} illegal for {n}: {reason}"),
    }
}

fn all_keys() -> Vec<LayoutKey> {
    LayoutPicker::MD_KEYS.into_iter().chain(LayoutPicker::ZFS_KEYS).collect()
}

/// (usable in disks, guaranteed, best case) for eight equal disks.
fn row8(key: LayoutKey) -> (f64, u32, u32) {
    let f = facts(key, 8);
    (f.usable_bytes as f64 / DISK as f64, f.guaranteed, f.best_case)
}

// T-1: appendix D reproduces exactly for eight equal disks.
#[test]
fn t1_appendix_d_reproduces_for_eight_equal_disks() {
    let raid10 = |kind| LayoutKey::Md(MdLevel::Raid10(Raid10Layout { kind, copies: 2 }));
    let exact: [(LayoutKey, (f64, u32, u32)); 16] = [
        (LayoutKey::Md(MdLevel::Raid0), (8.0, 0, 0)),
        (LayoutKey::ZfsStripe, (8.0, 0, 0)),
        (raid10(Raid10Kind::Near), (4.0, 1, 4)),
        (LayoutKey::MdNested(NestedKind::Raid1Plus0), (4.0, 1, 4)),
        (LayoutKey::ZfsMirrors, (4.0, 1, 4)),
        (raid10(Raid10Kind::Far), (4.0, 1, 4)),
        (raid10(Raid10Kind::Offset), (4.0, 1, 4)),
        (LayoutKey::Md(MdLevel::Raid5), (7.0, 1, 1)),
        (LayoutKey::ZfsRaidz(Parity::One), (7.0, 1, 1)),
        (LayoutKey::Md(MdLevel::Raid6), (6.0, 2, 2)),
        (LayoutKey::ZfsRaidz(Parity::Two), (6.0, 2, 2)),
        (LayoutKey::ZfsRaidz(Parity::Three), (5.0, 3, 3)),
        (LayoutKey::MdNested(NestedKind::Raid50), (6.0, 1, 2)),
        (LayoutKey::ZfsStripedRaidz(Parity::One), (6.0, 1, 2)),
        (LayoutKey::MdNested(NestedKind::Raid60), (4.0, 2, 4)),
        (LayoutKey::ZfsStripedRaidz(Parity::Two), (4.0, 2, 4)),
    ];
    for (key, expected) in exact {
        assert_eq!(row8(key), expected, "{key:?}");
    }
    assert_eq!(row8(LayoutKey::ZfsMirror), (1.0, 7, 7), "eight-way mirror");
    assert_eq!(row8(LayoutKey::Md(MdLevel::Raid1)), (1.0, 7, 7));
    // dRAID2, 4 data, 1 distributed spare: about 4.7.
    let (usable, guaranteed, best) = row8(LayoutKey::ZfsDraid(Parity::Two));
    assert!((usable - 14.0 / 3.0).abs() < 1e-9, "{usable}");
    assert_eq!((guaranteed, best), (2, 2));
    assert_eq!(facts(LayoutKey::ZfsDraid(Parity::Two), 8).grouping.as_deref(), Some("4 data, 1 distributed spare"));
    assert_eq!(facts(LayoutKey::MdNested(NestedKind::Raid50), 8).grouping.as_deref(), Some("2 x 4"));
}

#[test]
fn t1_planner_minimums_match_appendix_d() {
    let min = LayoutPicker::min_disks;
    assert_eq!(min(LayoutKey::Md(MdLevel::Raid0)), 2);
    assert_eq!(min(LayoutKey::ZfsMirror), 2);
    assert_eq!(min(LayoutKey::Md(MdLevel::Raid4)), 3);
    assert_eq!(min(LayoutKey::Md(MdLevel::Raid5)), 3);
    assert_eq!(min(LayoutKey::ZfsRaidz(Parity::One)), 3);
    assert_eq!(min(LayoutKey::Md(MdLevel::Raid6)), 4);
    assert_eq!(min(LayoutKey::ZfsRaidz(Parity::Two)), 4);
    assert_eq!(min(LayoutKey::ZfsRaidz(Parity::Three)), 5);
    assert_eq!(min(LayoutKey::MdNested(NestedKind::Raid50)), 6);
    assert_eq!(min(LayoutKey::MdNested(NestedKind::Raid60)), 8);
}

/// A small deterministic generator, so the property test needs no dependency.
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        self.0 >> 20
    }
}

// T-2: usable plus redundancy plus waste equals raw, and guaranteed survival
// never exceeds best case, for 2 to 24 disks of equal and unequal sizes.
#[test]
fn t2_space_accounts_for_every_byte_from_2_to_24_disks() {
    let mut rng = Lcg(42);
    let mut legal = 0;
    for n in 2..=24usize {
        for round in 0..20 {
            let sizes: Vec<u64> =
                (0..n).map(|_| if round == 0 { DISK } else { (1 + rng.next() % 20_000) * 512 * 2048 }).collect();
            let raw: u128 = sizes.iter().map(|&s| u128::from(s)).sum();
            for key in all_keys() {
                let Verdict::Legal(f) = LayoutPicker::row(key, &sizes).verdict else {
                    continue;
                };
                legal += 1;
                let sum = u128::from(f.usable_bytes) + u128::from(f.redundancy_bytes) + u128::from(f.waste_bytes);
                assert_eq!(sum, raw, "{key:?} n={n} sizes={sizes:?}");
                assert_eq!(u128::from(f.raw_bytes), raw);
                assert!(f.guaranteed <= f.best_case, "{key:?} n={n}");
                assert!(f.best_case < n as u32, "{key:?} n={n}: cannot survive losing every disk");
                assert!(f.usable_bytes > 0);
                // A layout that survives a failure must pay for it.
                if f.guaranteed > 0 {
                    assert!(f.redundancy_bytes > 0, "{key:?} n={n}");
                }
            }
        }
    }
    assert!(legal > 5_000, "the property ran over {legal} legal layouts");
}

// T-3: exhaustive failure enumeration for up to 12 disks agrees with the
// claimed guaranteed and best-case numbers.
#[test]
fn t3_exhaustive_enumeration_agrees_with_claims_up_to_12_disks() {
    let mut checked = 0;
    for n in 2..=12u32 {
        for key in all_keys() {
            let Some(shape) = LayoutPicker::shape(key, n) else {
                continue;
            };
            assert_eq!(shape.leaves(), n);
            assert_eq!(shape.claimed(), shape.enumerate(), "{key:?} across {n} disks");
            checked += 1;
        }
    }
    assert!(checked > 150, "enumerated {checked} layouts");
}

// T-4: every illegal layout gives a reason and a nearest legal alternative.
#[test]
fn t4_every_illegal_layout_gives_a_reason_and_an_alternative() {
    for n in 0..=24usize {
        for family in [Family::Md, Family::Zfs] {
            for row in LayoutPicker::compare(family, &vec![DISK; n]) {
                if let Verdict::Illegal { reason, nearest } = &row.verdict {
                    assert!(reason.contains(&row.label), "{reason}");
                    assert!(reason.contains(&format!("{n} checked")), "{reason}");
                    assert!(!nearest.is_empty(), "{:?} n={n}", row.key);
                    if n >= 2 {
                        assert!(nearest.contains("choose "), "{nearest}");
                    }
                }
            }
        }
    }
    let sixty = LayoutPicker::row(LayoutKey::MdNested(NestedKind::Raid60), &[DISK; 6]);
    let Verdict::Illegal { reason, nearest } = sixty.verdict else { panic!("RAID 60 on 6 disks") };
    assert_eq!(reason, "RAID 60 needs 8 disks, 6 checked");
    assert_eq!(nearest, "Check 2 more, or choose RAID 6 across 6 disks.");
    // Seven disks cannot split into equal RAID 5 legs.
    let fifty = LayoutPicker::row(LayoutKey::MdNested(NestedKind::Raid50), &[DISK; 7]);
    let Verdict::Illegal { reason, nearest } = fifty.verdict else { panic!("RAID 50 on 7 disks") };
    assert!(reason.contains("equal groups"), "{reason}");
    assert_eq!(nearest, "Check 1 more, or choose RAID 5 across 7 disks.");
}

#[test]
fn rows_stay_visible_whether_legal_or_not() {
    assert_eq!(LayoutPicker::compare(Family::Md, &[DISK; 3]).len(), LayoutPicker::MD_KEYS.len());
    assert_eq!(LayoutPicker::compare(Family::Zfs, &[]).len(), LayoutPicker::ZFS_KEYS.len());
}
