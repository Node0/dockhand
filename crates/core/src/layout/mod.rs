//! A layout is a small typed tree, not a level number: spec section 5.
mod compose;
mod picker;
mod shape;

pub use compose::{ComposeError, DEFAULT_CHUNK_BYTES, LEG_CHUNK_BYTES};
pub use picker::{Facts, Family, LayoutKey, LayoutPicker, LayoutRow, NestedKind, Verdict};
pub use shape::{Shape, Survival};

use crate::ids::{DiskId, MemberId};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MdNode {
    Member(MemberId),
    /// An inner array, called a leg. Exactly two layers: DH-4.
    Array(Box<MdArraySpec>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Raid10Kind {
    Near,
    Far,
    Offset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Raid10Layout {
    pub kind: Raid10Kind,
    pub copies: u8,
}

impl Raid10Layout {
    /// The mdadm `--layout` value, such as `n2`.
    pub fn mdadm_value(self) -> String {
        let letter = match self.kind {
            Raid10Kind::Near => 'n',
            Raid10Kind::Far => 'f',
            Raid10Kind::Offset => 'o',
        };
        format!("{letter}{}", self.copies)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MdLevel {
    Linear,
    Raid0,
    Raid1,
    Raid4,
    Raid5,
    Raid6,
    Raid10(Raid10Layout),
}

impl MdLevel {
    /// The mdadm `--level` value.
    pub fn mdadm_value(self) -> &'static str {
        match self {
            MdLevel::Linear => "linear",
            MdLevel::Raid0 => "0",
            MdLevel::Raid1 => "1",
            MdLevel::Raid4 => "4",
            MdLevel::Raid5 => "5",
            MdLevel::Raid6 => "6",
            MdLevel::Raid10(_) => "10",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            MdLevel::Linear => "linear",
            MdLevel::Raid0 => "RAID 0",
            MdLevel::Raid1 => "RAID 1",
            MdLevel::Raid4 => "RAID 4",
            MdLevel::Raid5 => "RAID 5",
            MdLevel::Raid6 => "RAID 6",
            MdLevel::Raid10(_) => "RAID 10",
        }
    }

    pub fn has_redundancy(self) -> bool {
        !matches!(self, MdLevel::Linear | MdLevel::Raid0)
    }

    /// Levels that stripe, and so take a chunk size.
    pub fn has_chunk(self) -> bool {
        !matches!(self, MdLevel::Linear | MdLevel::Raid1)
    }

    /// Slots that hold data in one stripe, for chunk and stride math.
    pub fn data_slots(self, slots: u32) -> u32 {
        match self {
            MdLevel::Linear | MdLevel::Raid0 => slots,
            MdLevel::Raid1 => 1,
            MdLevel::Raid4 | MdLevel::Raid5 => slots.saturating_sub(1),
            MdLevel::Raid6 => slots.saturating_sub(2),
            MdLevel::Raid10(layout) => slots / u32::from(layout.copies.max(1)),
        }
    }

    pub fn min_slots(self) -> u32 {
        match self {
            MdLevel::Linear | MdLevel::Raid0 | MdLevel::Raid1 | MdLevel::Raid10(_) => 2,
            MdLevel::Raid4 | MdLevel::Raid5 => 3,
            MdLevel::Raid6 => 4,
        }
    }
}

/// Only 1.2 and 1.0 are ever created. 0.90 and 1.1 are recognized only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MdMetadata {
    #[serde(rename = "1.2")]
    V1_2,
    #[serde(rename = "1.0")]
    V1_0,
}

impl MdMetadata {
    pub fn mdadm_value(self) -> &'static str {
        match self {
            MdMetadata::V1_2 => "1.2",
            MdMetadata::V1_0 => "1.0",
        }
    }
}

/// Every level with redundancy states its consistency choice, because
/// defaults and prompts differ between mdadm versions: E-19, T-15.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Consistency {
    /// RAID 0 and linear have nothing to keep consistent.
    NotApplicable,
    BitmapInternal,
    BitmapNone,
    /// RAID 5 only. Excludes a bitmap.
    PartialParityLog,
    /// RAID 4, 5, and 6. Excludes a bitmap.
    Journal(MemberId),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MdArraySpec {
    pub name: String,
    pub level: MdLevel,
    /// In slot order. Slot order is what the user reviewed.
    pub slots: Vec<MdNode>,
    /// `None` for levels that do not stripe.
    pub chunk_bytes: Option<u64>,
    pub metadata: MdMetadata,
    pub consistency: Consistency,
    pub spares: Vec<MemberId>,
}

impl MdArraySpec {
    /// The legs, when this is a nested array.
    pub fn legs(&self) -> Vec<&MdArraySpec> {
        self.slots
            .iter()
            .filter_map(|node| match node {
                MdNode::Array(leg) => Some(leg.as_ref()),
                MdNode::Member(_) => None,
            })
            .collect()
    }

    pub fn is_nested(&self) -> bool {
        self.slots.iter().any(|node| matches!(node, MdNode::Array(_)))
    }

    /// Every leaf member, in slot order, legs flattened.
    pub fn leaf_members(&self) -> Vec<&MemberId> {
        let mut out = Vec::new();
        for node in &self.slots {
            match node {
                MdNode::Member(member) => out.push(member),
                MdNode::Array(leg) => out.extend(leg.leaf_members()),
            }
        }
        out
    }

    /// One full data stripe in bytes: chunk x data slots.
    pub fn full_stripe_bytes(&self) -> Option<u64> {
        let chunk = self.chunk_bytes?;
        Some(chunk * u64::from(self.level.data_slots(self.slots.len() as u32)))
    }

    /// The survival shape of this array, for the planner and the health rule.
    pub fn shape(&self) -> Shape {
        let children: Vec<Shape> = self
            .slots
            .iter()
            .map(|node| match node {
                MdNode::Member(_) => Shape::Leaf,
                MdNode::Array(leg) => leg.shape(),
            })
            .collect();
        let slots = children.len() as u32;
        match self.level {
            MdLevel::Linear | MdLevel::Raid0 => Shape::Stripe(children),
            MdLevel::Raid1 => Shape::Mirror(children),
            MdLevel::Raid4 | MdLevel::Raid5 => Shape::Parity { parity: 1, children },
            MdLevel::Raid6 => Shape::Parity { parity: 2, children },
            MdLevel::Raid10(layout) => Shape::raid10(slots, layout),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Parity {
    One,
    Two,
    Three,
}

impl Parity {
    pub fn count(self) -> u32 {
        self as u32 + 1
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Vdev {
    Disk(DiskId),
    Mirror(Vec<DiskId>),
    Raidz { parity: Parity, disks: Vec<DiskId> },
    Draid { parity: Parity, data: u8, spares: u8, disks: Vec<DiskId> },
}

impl Vdev {
    pub fn disks(&self) -> Vec<&DiskId> {
        match self {
            Vdev::Disk(disk) => vec![disk],
            Vdev::Mirror(disks) | Vdev::Raidz { disks, .. } | Vdev::Draid { disks, .. } => disks.iter().collect(),
        }
    }

    /// Failures this vdev always survives.
    pub fn redundancy(&self) -> u32 {
        match self {
            Vdev::Disk(_) => 0,
            Vdev::Mirror(disks) => disks.len().saturating_sub(1) as u32,
            Vdev::Raidz { parity, .. } | Vdev::Draid { parity, .. } => parity.count(),
        }
    }

    pub fn shape(&self) -> Shape {
        let leaves = |n: usize| vec![Shape::Leaf; n];
        match self {
            Vdev::Disk(_) => Shape::Leaf,
            Vdev::Mirror(disks) => Shape::Mirror(leaves(disks.len())),
            Vdev::Raidz { parity, disks } | Vdev::Draid { parity, disks, .. } => {
                Shape::Parity { parity: parity.count(), children: leaves(disks.len()) }
            }
        }
    }

    /// Type, width, and parity: what the uniformity rule compares (E-11).
    pub fn uniformity_key(&self) -> (u8, usize, u32) {
        match self {
            Vdev::Disk(_) => (0, 1, 0),
            Vdev::Mirror(disks) => (1, disks.len(), 0),
            Vdev::Raidz { parity, disks } => (2, disks.len(), parity.count()),
            Vdev::Draid { parity, disks, .. } => (3, disks.len(), parity.count()),
        }
    }

    /// The word zpool uses for this vdev type, or `None` for a plain disk.
    pub fn zpool_keyword(&self) -> Option<String> {
        match self {
            Vdev::Disk(_) => None,
            Vdev::Mirror(_) => Some("mirror".to_owned()),
            Vdev::Raidz { parity, .. } => Some(format!("raidz{}", parity.count())),
            Vdev::Draid { parity, data, spares, disks } => {
                Some(format!("draid{}:{data}d:{}c:{spares}s", parity.count(), disks.len()))
            }
        }
    }
}

/// Which hosts must be able to open this pool: DH-11.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Portability {
    /// `compatibility=openzfs-2.1-linux`: 22.04 and 24.04 can both import it (E-15).
    BothLtsReleases,
    ThisHostsNewestFeatures,
}

impl Portability {
    /// The compatibility property value, when one is set.
    pub fn compatibility(self) -> Option<&'static str> {
        match self {
            Portability::BothLtsReleases => Some("openzfs-2.1-linux"),
            Portability::ThisHostsNewestFeatures => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PoolSpec {
    pub name: String,
    /// Two or more entries means striped.
    pub data: Vec<Vdev>,
    pub special: Vec<Vdev>,
    pub dedup: Vec<Vdev>,
    pub logs: Vec<Vdev>,
    pub cache: Vec<DiskId>,
    pub spares: Vec<DiskId>,
    pub portability: Portability,
    /// Proposed from the largest physical sector among the disks.
    pub ashift: u8,
}

impl PoolSpec {
    pub fn all_disks(&self) -> Vec<&DiskId> {
        let vdevs = self.data.iter().chain(&self.special).chain(&self.dedup).chain(&self.logs);
        let mut out: Vec<&DiskId> = vdevs.flat_map(Vdev::disks).collect();
        out.extend(self.cache.iter().chain(&self.spares));
        out
    }

    /// The data vdevs' survival shape. Support vdevs are checked separately.
    pub fn shape(&self) -> Shape {
        Shape::Stripe(self.data.iter().map(Vdev::shape).collect())
    }

    pub fn has_raidz(&self) -> bool {
        self.data.iter().any(|v| matches!(v, Vdev::Raidz { .. }))
    }
}
