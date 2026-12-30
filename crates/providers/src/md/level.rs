//! Level and layout words, which sysfs, mdstat, and mdadm all spell alike.
use dockhand_core::layout::{MdLevel, Raid10Kind, Raid10Layout};

/// A RAID level as the kernel names it, before the RAID 10 layout is known.
/// `mdadm --detail --export` gives the level and never the layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MdLevelName {
    Linear,
    Raid0,
    Raid1,
    Raid4,
    Raid5,
    Raid6,
    Raid10,
}

impl MdLevelName {
    /// `None` for a level Dockhand does not model, such as `multipath`.
    pub fn parse(word: &str) -> Option<MdLevelName> {
        Some(match word {
            "linear" => MdLevelName::Linear,
            "raid0" => MdLevelName::Raid0,
            "raid1" => MdLevelName::Raid1,
            "raid4" => MdLevelName::Raid4,
            "raid5" => MdLevelName::Raid5,
            "raid6" => MdLevelName::Raid6,
            "raid10" => MdLevelName::Raid10,
            _ => return None,
        })
    }

    /// The full level. `None` only for RAID 10 without a layout.
    pub fn with_layout(self, layout: Option<Raid10Layout>) -> Option<MdLevel> {
        Some(match self {
            MdLevelName::Linear => MdLevel::Linear,
            MdLevelName::Raid0 => MdLevel::Raid0,
            MdLevelName::Raid1 => MdLevel::Raid1,
            MdLevelName::Raid4 => MdLevel::Raid4,
            MdLevelName::Raid5 => MdLevel::Raid5,
            MdLevelName::Raid6 => MdLevel::Raid6,
            MdLevelName::Raid10 => MdLevel::Raid10(layout?),
        })
    }
}

/// A layout the core type can hold has copies in one dimension only. mdadm
/// can print `near=2, far=2`, and that is refused here, not guessed at.
fn single(near: u32, far: u32, far_kind: Raid10Kind) -> Option<Raid10Layout> {
    let (kind, copies) = match (near, far) {
        (n, 0 | 1) if n >= 1 => (Raid10Kind::Near, n),
        (0 | 1, f) => (far_kind, f),
        _ => return None,
    };
    Some(Raid10Layout { kind, copies: u8::try_from(copies).ok()? })
}

/// The `Layout :` value of `mdadm --detail` for RAID 10: `near=2`, `far=2`, `offset=2`.
pub(super) fn raid10_from_detail(text: &str) -> Option<Raid10Layout> {
    let (mut near, mut far, mut far_kind) = (1, 1, Raid10Kind::Far);
    for part in text.split(',') {
        let (key, copies) = part.trim().split_once('=')?;
        let copies: u32 = copies.trim().parse().ok()?;
        match key.trim() {
            "near" => near = copies,
            "far" => far = copies,
            "offset" => (far, far_kind) = (copies, Raid10Kind::Offset),
            _ => return None,
        }
    }
    single(near, far, far_kind)
}

/// The sysfs `layout` number for RAID 10: near copies in the low byte, far
/// copies in the next, and bit 16 set for the offset variant.
pub(super) fn raid10_from_sysfs(layout: u32) -> Option<Raid10Layout> {
    let far_kind = if layout & 0x1_0000 != 0 { Raid10Kind::Offset } else { Raid10Kind::Far };
    single(layout & 0xff, (layout >> 8) & 0xff, far_kind)
}

/// The mdstat form: `2 near-copies`, `2 far-copies`, `2 offset-copies`.
pub(super) fn raid10_from_mdstat(copies: &str, word: &str) -> Option<Raid10Layout> {
    let kind = match word.trim_end_matches(',') {
        "near-copies" => Raid10Kind::Near,
        "far-copies" => Raid10Kind::Far,
        "offset-copies" => Raid10Kind::Offset,
        _ => return None,
    };
    Some(Raid10Layout { kind, copies: copies.parse().ok()? })
}

/// The array name without its host: `gpu-lab:fifty` and `any:t1` both carry
/// a prefix that is not part of the name the user chose.
pub(super) fn bare_name(md_name: &str) -> &str {
    md_name.rsplit_once(':').map_or(md_name, |(_, name)| name)
}
