//! Turns a picked layout and ordered members into a typed spec. The planner
//! absorbs the geometry: leg names, slot order, and chunk math live here.
use super::picker::{LayoutKey, LayoutPicker, NestedKind};
use super::{Consistency, MdArraySpec, MdLevel, MdMetadata, MdNode, Parity, PoolSpec, Portability, Vdev};
use crate::ids::{DiskId, MemberId};

/// The sample chunk for a flat array. Editable and illustrative, not a benchmark.
pub const DEFAULT_CHUNK_BYTES: u64 = 512 * 1024;
/// The chunk for parity legs, as exercised in the lab (E-7, E-8).
pub const LEG_CHUNK_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ComposeError {
    /// The key belongs to the other family.
    WrongFamily,
    /// The member count does not fit; carries the picker's reason.
    Illegal(String),
}

impl MdArraySpec {
    /// A flat array with the default settings for its level.
    pub fn flat(name: &str, level: MdLevel, members: &[MemberId]) -> MdArraySpec {
        MdArraySpec {
            name: name.to_owned(),
            level,
            slots: members.iter().cloned().map(MdNode::Member).collect(),
            chunk_bytes: level.has_chunk().then_some(DEFAULT_CHUNK_BYTES),
            metadata: MdMetadata::V1_2,
            // State the choice for every redundant level: E-19, T-15.
            consistency: if level.has_redundancy() { Consistency::BitmapInternal } else { Consistency::NotApplicable },
            spares: Vec::new(),
        }
    }

    /// Builds the spec for a picker row from members in the order checked.
    pub fn compose(name: &str, key: LayoutKey, members: &[MemberId]) -> Result<MdArraySpec, ComposeError> {
        let n = members.len() as u32;
        if let crate::layout::Verdict::Illegal { reason, .. } = LayoutPicker::row(key, &vec![1; members.len()]).verdict
        {
            return Err(ComposeError::Illegal(reason));
        }
        let kind = match key {
            LayoutKey::Md(level) => return Ok(MdArraySpec::flat(name, level, members)),
            LayoutKey::MdNested(kind) => kind,
            _ => return Err(ComposeError::WrongFamily),
        };
        let groups = LayoutPicker::group_count(key, n).ok_or(ComposeError::Illegal(format!(
            "{} needs disks that split into equal groups, {n} checked",
            LayoutPicker::label(key)
        )))?;
        let width = (n / groups) as usize;
        let (leg_level, outer_level) = match kind {
            NestedKind::Raid1Plus0 => (MdLevel::Raid1, MdLevel::Raid0),
            NestedKind::Raid0Plus1 => (MdLevel::Raid0, MdLevel::Raid1),
            NestedKind::Raid50 => (MdLevel::Raid5, MdLevel::Raid0),
            NestedKind::Raid60 => (MdLevel::Raid6, MdLevel::Raid0),
        };
        let legs: Vec<MdArraySpec> = members
            .chunks(width)
            .enumerate()
            .map(|(index, chunk)| {
                let mut leg = MdArraySpec::flat(&format!("{name}-l{index}"), leg_level, chunk);
                if matches!(leg_level, MdLevel::Raid5 | MdLevel::Raid6) {
                    leg.chunk_bytes = Some(LEG_CHUNK_BYTES);
                }
                leg
            })
            .collect();
        // Rule 4: the outer chunk is one full data stripe of a leg.
        let outer_chunk = outer_level.has_chunk().then(|| legs[0].full_stripe_bytes().unwrap_or(DEFAULT_CHUNK_BYTES));
        Ok(MdArraySpec {
            name: name.to_owned(),
            level: outer_level,
            slots: legs.into_iter().map(|leg| MdNode::Array(Box::new(leg))).collect(),
            chunk_bytes: outer_chunk,
            metadata: MdMetadata::V1_2,
            consistency: if outer_level.has_redundancy() {
                Consistency::BitmapInternal
            } else {
                Consistency::NotApplicable
            },
            spares: Vec::new(),
        })
    }
}

impl PoolSpec {
    /// Builds the spec for a picker row from disks in the order checked.
    /// `ashift` comes from the largest physical sector among them.
    pub fn compose(name: &str, key: LayoutKey, disks: &[DiskId], ashift: u8) -> Result<PoolSpec, ComposeError> {
        let n = disks.len() as u32;
        if let crate::layout::Verdict::Illegal { reason, .. } = LayoutPicker::row(key, &vec![1; disks.len()]).verdict {
            return Err(ComposeError::Illegal(reason));
        }
        let split = |parity: Option<Parity>| -> Vec<Vdev> {
            let groups = LayoutPicker::group_count(key, n).unwrap_or(1);
            disks
                .chunks((n / groups) as usize)
                .map(|chunk| match parity {
                    Some(parity) => Vdev::Raidz { parity, disks: chunk.to_vec() },
                    None => Vdev::Mirror(chunk.to_vec()),
                })
                .collect()
        };
        let data = match key {
            LayoutKey::ZfsStripe => disks.iter().cloned().map(Vdev::Disk).collect(),
            LayoutKey::ZfsMirror => vec![Vdev::Mirror(disks.to_vec())],
            LayoutKey::ZfsMirrors => split(None),
            LayoutKey::ZfsRaidz(parity) => vec![Vdev::Raidz { parity, disks: disks.to_vec() }],
            LayoutKey::ZfsStripedRaidz(parity) => split(Some(parity)),
            LayoutKey::ZfsDraid(parity) => {
                let (data, spares) = LayoutPicker::draid_geometry(parity, n)
                    .ok_or_else(|| ComposeError::Illegal("too few disks for dRAID".to_owned()))?;
                vec![Vdev::Draid { parity, data, spares, disks: disks.to_vec() }]
            }
            LayoutKey::Md(_) | LayoutKey::MdNested(_) => return Err(ComposeError::WrongFamily),
        };
        Ok(PoolSpec {
            name: name.to_owned(),
            data,
            special: Vec::new(),
            dedup: Vec::new(),
            logs: Vec::new(),
            cache: Vec::new(),
            spares: Vec::new(),
            // Both LTS releases are in use, so this is the default answer: DH-11.
            portability: Portability::BothLtsReleases,
            ashift,
        })
    }
}
