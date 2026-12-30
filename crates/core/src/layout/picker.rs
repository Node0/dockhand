//! The layout picker: every layout for the checked disks, legal or not. This is
//! the screen that answers "can I do that here?" without a search engine.
use super::shape::{Shape, Survival};
use super::{MdLevel, Parity, Raid10Kind, Raid10Layout};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Family {
    Md,
    Zfs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NestedKind {
    /// A stripe of two-disk mirrors.
    Raid1Plus0,
    /// A mirror of two stripes.
    Raid0Plus1,
    Raid50,
    Raid60,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LayoutKey {
    Md(MdLevel),
    MdNested(NestedKind),
    ZfsStripe,
    ZfsMirror,
    ZfsMirrors,
    ZfsRaidz(Parity),
    ZfsStripedRaidz(Parity),
    ZfsDraid(Parity),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Facts {
    pub raw_bytes: u64,
    pub usable_bytes: u64,
    pub redundancy_bytes: u64,
    /// Space lost because members are unequal.
    pub waste_bytes: u64,
    pub guaranteed: u32,
    pub best_case: u32,
    /// How the disks are grouped, such as "2 x 4".
    pub grouping: Option<String>,
    pub rebuild: &'static str,
    pub growth: &'static str,
    pub note: Option<&'static str>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Legal(Facts),
    /// Illegal rows stay visible with the reason and the nearest legal choice: T-4.
    Illegal {
        reason: String,
        nearest: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LayoutRow {
    pub key: LayoutKey,
    pub label: String,
    pub verdict: Verdict,
}

/// What a layout needs from a disk count, before sizes are considered.
struct Grouping {
    shape: Shape,
    /// Disks' worth of usable space as a fraction: numerator over denominator of
    /// the smallest disk, times `counted` disks.
    usable_num: u64,
    usable_den: u64,
    /// True when unequal members waste space (everything but a plain stripe).
    equalizes: bool,
    grouping: Option<String>,
}

pub struct LayoutPicker;

const NEAR2: Raid10Layout = Raid10Layout { kind: Raid10Kind::Near, copies: 2 };
const FAR2: Raid10Layout = Raid10Layout { kind: Raid10Kind::Far, copies: 2 };
const OFFSET2: Raid10Layout = Raid10Layout { kind: Raid10Kind::Offset, copies: 2 };

impl LayoutPicker {
    pub const MD_KEYS: [LayoutKey; 13] = [
        LayoutKey::Md(MdLevel::Raid0),
        LayoutKey::Md(MdLevel::Raid1),
        LayoutKey::Md(MdLevel::Raid10(NEAR2)),
        LayoutKey::Md(MdLevel::Raid10(FAR2)),
        LayoutKey::Md(MdLevel::Raid10(OFFSET2)),
        LayoutKey::Md(MdLevel::Raid4),
        LayoutKey::Md(MdLevel::Raid5),
        LayoutKey::Md(MdLevel::Raid6),
        LayoutKey::MdNested(NestedKind::Raid1Plus0),
        LayoutKey::MdNested(NestedKind::Raid0Plus1),
        LayoutKey::MdNested(NestedKind::Raid50),
        LayoutKey::MdNested(NestedKind::Raid60),
        LayoutKey::Md(MdLevel::Linear),
    ];

    pub const ZFS_KEYS: [LayoutKey; 12] = [
        LayoutKey::ZfsStripe,
        LayoutKey::ZfsMirror,
        LayoutKey::ZfsMirrors,
        LayoutKey::ZfsRaidz(Parity::One),
        LayoutKey::ZfsRaidz(Parity::Two),
        LayoutKey::ZfsRaidz(Parity::Three),
        LayoutKey::ZfsStripedRaidz(Parity::One),
        LayoutKey::ZfsStripedRaidz(Parity::Two),
        LayoutKey::ZfsStripedRaidz(Parity::Three),
        LayoutKey::ZfsDraid(Parity::One),
        LayoutKey::ZfsDraid(Parity::Two),
        LayoutKey::ZfsDraid(Parity::Three),
    ];

    /// Every layout of one family for disks of these sizes, in bytes.
    pub fn compare(family: Family, sizes: &[u64]) -> Vec<LayoutRow> {
        let keys: &[LayoutKey] = match family {
            Family::Md => &Self::MD_KEYS,
            Family::Zfs => &Self::ZFS_KEYS,
        };
        keys.iter().map(|&key| Self::row(key, sizes)).collect()
    }

    pub fn row(key: LayoutKey, sizes: &[u64]) -> LayoutRow {
        let n = sizes.len() as u32;
        let verdict = match Self::grouping(key, n) {
            Ok(grouping) => Verdict::Legal(Self::facts(key, &grouping, sizes)),
            Err(reason) => Verdict::Illegal { reason, nearest: Self::nearest(key, n) },
        };
        LayoutRow { key, label: Self::label(key), verdict }
    }

    /// The survival shape of a layout across `n` disks, when it is legal.
    pub fn shape(key: LayoutKey, n: u32) -> Option<Shape> {
        Self::grouping(key, n).ok().map(|g| g.shape)
    }

    pub fn label(key: LayoutKey) -> String {
        match key {
            LayoutKey::Md(MdLevel::Raid10(l)) => {
                let kind = match l.kind {
                    Raid10Kind::Near => "near",
                    Raid10Kind::Far => "far",
                    Raid10Kind::Offset => "offset",
                };
                format!("RAID 10 {kind} {}", l.copies)
            }
            LayoutKey::Md(level) => level.display_name().to_owned(),
            LayoutKey::MdNested(NestedKind::Raid1Plus0) => "RAID 1+0".to_owned(),
            LayoutKey::MdNested(NestedKind::Raid0Plus1) => "RAID 0+1".to_owned(),
            LayoutKey::MdNested(NestedKind::Raid50) => "RAID 50".to_owned(),
            LayoutKey::MdNested(NestedKind::Raid60) => "RAID 60".to_owned(),
            LayoutKey::ZfsStripe => "Stripe".to_owned(),
            LayoutKey::ZfsMirror => "Mirror".to_owned(),
            LayoutKey::ZfsMirrors => "Stripe of mirrors".to_owned(),
            LayoutKey::ZfsRaidz(p) => format!("RAIDZ{}", p.count()),
            LayoutKey::ZfsStripedRaidz(p) => format!("Striped RAIDZ{}", p.count()),
            LayoutKey::ZfsDraid(p) => format!("dRAID{}", p.count()),
        }
    }

    /// The planner minimum. ZFS itself accepts one disk fewer for each RAIDZ
    /// level; the planner does not offer that, because a mirror with the same
    /// redundancy is the better choice (appendix D).
    pub fn min_disks(key: LayoutKey) -> u32 {
        match key {
            LayoutKey::Md(level) => level.min_slots(),
            LayoutKey::MdNested(NestedKind::Raid1Plus0 | NestedKind::Raid0Plus1) => 4,
            LayoutKey::MdNested(NestedKind::Raid50) => 6,
            LayoutKey::MdNested(NestedKind::Raid60) => 8,
            LayoutKey::ZfsStripe | LayoutKey::ZfsMirror => 2,
            LayoutKey::ZfsMirrors => 4,
            LayoutKey::ZfsRaidz(p) => p.count() + 2,
            LayoutKey::ZfsStripedRaidz(p) => 2 * (p.count() + 2),
            LayoutKey::ZfsDraid(p) => p.count() + 3,
        }
    }

    /// For layouts made of equal groups: how many groups `n` disks split into.
    /// Prefers two groups, then the fewest that divide evenly.
    pub fn group_count(key: LayoutKey, n: u32) -> Option<u32> {
        let per_group_min = match key {
            LayoutKey::MdNested(NestedKind::Raid50) => 3,
            LayoutKey::MdNested(NestedKind::Raid60) => 4,
            LayoutKey::ZfsStripedRaidz(p) => p.count() + 2,
            LayoutKey::MdNested(NestedKind::Raid1Plus0) | LayoutKey::ZfsMirrors => {
                return (n >= 4 && n % 2 == 0).then_some(n / 2);
            }
            LayoutKey::MdNested(NestedKind::Raid0Plus1) => {
                return (n >= 4 && n % 2 == 0).then_some(2);
            }
            _ => return None,
        };
        (2..=n / per_group_min).find(|groups| n.is_multiple_of(*groups))
    }

    /// Default dRAID geometry for `n` disks: (data, spares).
    pub fn draid_geometry(parity: Parity, n: u32) -> Option<(u8, u8)> {
        let spares = 1;
        let room = n.checked_sub(parity.count() + spares)?;
        let data = (n / 2).clamp(1, 8).min(room);
        (data >= 2).then_some((data as u8, spares as u8))
    }

    fn grouping(key: LayoutKey, n: u32) -> Result<Grouping, String> {
        let label = Self::label(key);
        let min = Self::min_disks(key);
        if n < min {
            return Err(format!("{label} needs {min} disks, {n} checked"));
        }
        let leaves = |count: u32| vec![Shape::Leaf; count as usize];
        let nn = u64::from(n);
        let whole = |shape, usable: u64, equalizes| Grouping {
            shape,
            usable_num: usable,
            usable_den: 1,
            equalizes,
            grouping: None,
        };
        let groups = |parity: u32, mirror: bool| -> Result<(u32, u32, Vec<Shape>), String> {
            let count = Self::group_count(key, n)
                .ok_or_else(|| format!("{label} needs disks that split into equal groups, {n} checked"))?;
            let width = n / count;
            let make = |_| {
                if mirror { Shape::Mirror(leaves(width)) } else { Shape::Parity { parity, children: leaves(width) } }
            };
            Ok((count, width, (0..count).map(make).collect()))
        };
        Ok(match key {
            LayoutKey::Md(MdLevel::Linear | MdLevel::Raid0) | LayoutKey::ZfsStripe => {
                whole(Shape::Stripe(leaves(n)), nn, false)
            }
            LayoutKey::Md(MdLevel::Raid1) | LayoutKey::ZfsMirror => whole(Shape::Mirror(leaves(n)), 1, true),
            LayoutKey::Md(MdLevel::Raid4 | MdLevel::Raid5) | LayoutKey::ZfsRaidz(Parity::One) => {
                whole(Shape::Parity { parity: 1, children: leaves(n) }, nn - 1, true)
            }
            LayoutKey::Md(MdLevel::Raid6) | LayoutKey::ZfsRaidz(Parity::Two) => {
                whole(Shape::Parity { parity: 2, children: leaves(n) }, nn - 2, true)
            }
            LayoutKey::ZfsRaidz(Parity::Three) => whole(Shape::Parity { parity: 3, children: leaves(n) }, nn - 3, true),
            LayoutKey::Md(MdLevel::Raid10(layout)) => Grouping {
                shape: Shape::raid10(n, layout),
                usable_num: nn,
                usable_den: u64::from(layout.copies),
                equalizes: true,
                grouping: None,
            },
            LayoutKey::MdNested(NestedKind::Raid1Plus0) | LayoutKey::ZfsMirrors => {
                let (count, width, legs) = groups(0, true)?;
                Grouping {
                    grouping: Some(format!("{count} x {width}")),
                    ..whole(Shape::Stripe(legs), u64::from(count), true)
                }
            }
            LayoutKey::MdNested(NestedKind::Raid0Plus1) => {
                let half = n / 2;
                if n % 2 != 0 {
                    return Err(format!("{label} needs an even number of disks, {n} checked"));
                }
                let legs = vec![Shape::Stripe(leaves(half)), Shape::Stripe(leaves(half))];
                Grouping { grouping: Some(format!("2 x {half}")), ..whole(Shape::Mirror(legs), u64::from(half), true) }
            }
            LayoutKey::MdNested(NestedKind::Raid50) | LayoutKey::ZfsStripedRaidz(Parity::One) => {
                let (count, width, legs) = groups(1, false)?;
                Grouping {
                    grouping: Some(format!("{count} x {width}")),
                    ..whole(Shape::Stripe(legs), u64::from(count * (width - 1)), true)
                }
            }
            LayoutKey::MdNested(NestedKind::Raid60) | LayoutKey::ZfsStripedRaidz(Parity::Two) => {
                let (count, width, legs) = groups(2, false)?;
                Grouping {
                    grouping: Some(format!("{count} x {width}")),
                    ..whole(Shape::Stripe(legs), u64::from(count * (width - 2)), true)
                }
            }
            LayoutKey::ZfsStripedRaidz(Parity::Three) => {
                let (count, width, legs) = groups(3, false)?;
                Grouping {
                    grouping: Some(format!("{count} x {width}")),
                    ..whole(Shape::Stripe(legs), u64::from(count * (width - 3)), true)
                }
            }
            LayoutKey::ZfsDraid(parity) => {
                let (data, spares) =
                    Self::draid_geometry(parity, n).ok_or_else(|| format!("{label} needs {min} disks, {n} checked"))?;
                let (data, spares) = (u64::from(data), u64::from(spares));
                Grouping {
                    shape: Shape::Parity { parity: parity.count(), children: leaves(n) },
                    usable_num: (nn - spares) * data,
                    usable_den: data + u64::from(parity.count()),
                    equalizes: true,
                    grouping: Some(format!("{data} data, {spares} distributed spare")),
                }
            }
        })
    }

    fn facts(key: LayoutKey, grouping: &Grouping, sizes: &[u64]) -> Facts {
        // Sizes are summed in u128 so that 24 disks of any real size cannot overflow.
        let raw: u128 = sizes.iter().map(|&s| u128::from(s)).sum();
        let smallest = u128::from(sizes.iter().copied().min().unwrap_or(0));
        let (usable, waste) = if grouping.equalizes {
            let usable = smallest * u128::from(grouping.usable_num) / u128::from(grouping.usable_den);
            (usable, raw - smallest * sizes.len() as u128)
        } else {
            (raw, 0)
        };
        let Survival { guaranteed, best_case } = grouping.shape.claimed();
        let clamp = |v: u128| u64::try_from(v).unwrap_or(u64::MAX);
        Facts {
            raw_bytes: clamp(raw),
            usable_bytes: clamp(usable),
            redundancy_bytes: clamp(raw - waste - usable),
            waste_bytes: clamp(waste),
            guaranteed,
            best_case,
            grouping: grouping.grouping.clone(),
            rebuild: Self::rebuild(key),
            growth: Self::growth(key),
            note: Self::note(key),
        }
    }

    fn rebuild(key: LayoutKey) -> &'static str {
        match key {
            LayoutKey::Md(MdLevel::Linear | MdLevel::Raid0) | LayoutKey::ZfsStripe => {
                "no rebuild: one failed disk loses everything"
            }
            LayoutKey::Md(MdLevel::Raid1 | MdLevel::Raid10(_))
            | LayoutKey::MdNested(NestedKind::Raid1Plus0)
            | LayoutKey::ZfsMirror
            | LayoutKey::ZfsMirrors => "copy from the surviving mirror side",
            LayoutKey::MdNested(NestedKind::Raid0Plus1) => {
                "re-create the failed stripe, then copy the whole other side"
            }
            LayoutKey::Md(_) | LayoutKey::ZfsRaidz(_) => "recompute from parity, reading every other disk",
            LayoutKey::MdNested(_) | LayoutKey::ZfsStripedRaidz(_) => {
                "recompute from parity, reading only the disks of that group"
            }
            LayoutKey::ZfsDraid(_) => "rebuild onto distributed spare space, then replace the disk",
        }
    }

    fn growth(key: LayoutKey) -> &'static str {
        match key {
            LayoutKey::Md(MdLevel::Linear) => "add a member",
            LayoutKey::Md(MdLevel::Raid10(_)) => "reshape onto more members (not lab-tested)",
            LayoutKey::Md(_) => "reshape onto more members",
            LayoutKey::MdNested(NestedKind::Raid0Plus1) => "cannot grow in place",
            LayoutKey::MdNested(_) => "add a leg",
            LayoutKey::ZfsStripe | LayoutKey::ZfsMirrors | LayoutKey::ZfsStripedRaidz(_) => "add a vdev",
            LayoutKey::ZfsMirror => "attach a disk for another copy, or add a mirror vdev",
            LayoutKey::ZfsRaidz(_) => "add a vdev; widening needs OpenZFS 2.3 and a non-portable pool",
            LayoutKey::ZfsDraid(_) => "add a vdev",
        }
    }

    fn note(key: LayoutKey) -> Option<&'static str> {
        match key {
            LayoutKey::ZfsDraid(_) => Some("best case holds before the spare is rebuilt"),
            LayoutKey::Md(MdLevel::Linear) => Some("needs the linear personality, absent from kernel 6.8 (E-3)"),
            _ => None,
        }
    }

    /// The nearest legal alternative for an illegal row: T-4.
    fn nearest(key: LayoutKey, n: u32) -> String {
        if n < 2 {
            return "Check at least 2 disks.".to_owned();
        }
        let fallbacks: &[LayoutKey] = match key {
            LayoutKey::MdNested(NestedKind::Raid60) => &[LayoutKey::Md(MdLevel::Raid6), LayoutKey::Md(MdLevel::Raid5)],
            LayoutKey::MdNested(NestedKind::Raid50) => &[LayoutKey::Md(MdLevel::Raid5)],
            LayoutKey::MdNested(_) => &[LayoutKey::Md(MdLevel::Raid10(NEAR2))],
            LayoutKey::Md(MdLevel::Raid6) => &[LayoutKey::Md(MdLevel::Raid5)],
            LayoutKey::Md(_) => &[],
            LayoutKey::ZfsStripedRaidz(p) | LayoutKey::ZfsDraid(p) => match p {
                Parity::Three => &[LayoutKey::ZfsRaidz(Parity::Three), LayoutKey::ZfsRaidz(Parity::Two)],
                Parity::Two => &[LayoutKey::ZfsRaidz(Parity::Two), LayoutKey::ZfsRaidz(Parity::One)],
                Parity::One => &[LayoutKey::ZfsRaidz(Parity::One)],
            },
            LayoutKey::ZfsRaidz(Parity::Three) => &[LayoutKey::ZfsRaidz(Parity::Two), LayoutKey::ZfsRaidz(Parity::One)],
            LayoutKey::ZfsRaidz(Parity::Two) => &[LayoutKey::ZfsRaidz(Parity::One)],
            _ => &[],
        };
        let last_resort = match key {
            LayoutKey::Md(_) | LayoutKey::MdNested(_) => LayoutKey::Md(MdLevel::Raid1),
            _ => LayoutKey::ZfsMirror,
        };
        let choice = fallbacks
            .iter()
            .copied()
            .chain([last_resort])
            .find(|&alt| Self::grouping(alt, n).is_ok())
            .unwrap_or(last_resort);
        let min = Self::min_disks(key);
        let across = format!("choose {} across {n} disks", Self::label(choice));
        if n < min {
            format!("Check {} more, or {across}.", min - n)
        } else {
            // Enough disks, but they do not split into equal groups.
            let more = (n + 1..=n + 4).find(|&m| Self::grouping(key, m).is_ok());
            match more {
                Some(m) => format!("Check {} more, or {across}.", m - n),
                None => format!("Or {across}."),
            }
        }
    }
}
