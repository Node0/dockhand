//! MD state from sysfs, the path that works without root (E-14). The caller
//! reads the files and passes their contents. Nothing here opens a file.
use super::error::{MdError, MdOutput};
use super::level::{MdLevelName, bare_name, raid10_from_sysfs};
use super::{MemberName, MemberResolver};
use dockhand_core::ids::ArrayUuid;
use dockhand_core::inventory::{ArrayState, MdArray, MdSlot, MemberState};

const OUT: MdOutput = MdOutput::Sysfs;

/// One `rdN` link in `/sys/block/mdN/md/`: slot N holds this member.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SysfsRdLink {
    /// The link's name, such as `rd0`.
    pub name: String,
    /// The directory it points to, such as `dev-vdb`.
    pub target: String,
}

/// The contents of one `dev-*/state` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SysfsMemberState {
    /// The member directory, such as `dev-vdb`.
    pub dir: String,
    /// Comma-separated words, such as `in_sync` or `faulty,write_mostly`.
    pub state: String,
}

/// File contents from `/sys/block/<kname>/`, as read. Trailing newlines are fine.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SysfsMd {
    /// The kernel node, such as `md127`.
    pub kname: String,
    /// `md/uuid`, punctuated with dashes, unlike mdadm's colons (E-14).
    pub uuid: String,
    /// `md/level`
    pub level: String,
    /// `md/raid_disks`
    pub raid_disks: String,
    /// `md/chunk_size`, in bytes. `0` for levels that do not stripe.
    pub chunk_size: String,
    /// `md/layout`, a number. Needed for RAID 10 only.
    pub layout: Option<String>,
    /// `md/array_state`
    pub array_state: String,
    /// `md/sync_action`. The file is absent for levels without redundancy.
    pub sync_action: Option<String>,
    /// `md/degraded`. The file is absent for levels without redundancy.
    pub degraded: Option<String>,
    /// `md/metadata_version`
    pub metadata_version: String,
    /// `size`, one level up from `md/`, in 512-byte units whatever the
    /// logical block size is (spec section 9).
    pub size_sectors: String,
    /// `MD_NAME` from the udev database, when udev has one. sysfs has no name.
    pub md_name: Option<String>,
    pub rd_links: Vec<SysfsRdLink>,
    pub member_states: Vec<SysfsMemberState>,
}

impl SysfsMd {
    fn number<T: std::str::FromStr>(field: &'static str, text: &str) -> Result<T, MdError> {
        text.trim().parse().map_err(|_| MdError::unrecognized(OUT, 0, format!("{field} = {text:?}")))
    }

    fn state_of(&self, dir: &str) -> Option<&str> {
        self.member_states.iter().find(|m| m.dir == dir).map(|m| m.state.trim())
    }

    /// The inventory array. One entry per slot, in slot order, then the
    /// spares. A faulty member that holds no slot is left out, because its
    /// empty slot is already counted as missing.
    pub fn to_array(&self, resolver: &dyn MemberResolver) -> Result<MdArray, MdError> {
        let bad = |field: &str, text: &str| MdError::unrecognized(OUT, 0, format!("{field} = {text:?}"));
        let uuid = ArrayUuid::parse(self.uuid.trim()).ok_or_else(|| bad("uuid", &self.uuid))?;
        let level_name = MdLevelName::parse(self.level.trim()).ok_or_else(|| bad("level", &self.level))?;
        let layout = match (level_name, &self.layout) {
            (MdLevelName::Raid10, Some(text)) => {
                Some(raid10_from_sysfs(Self::number("layout", text)?).ok_or_else(|| bad("layout", text))?)
            }
            _ => None,
        };
        let level = level_name.with_layout(layout).ok_or_else(|| MdError::missing(OUT, "layout"))?;
        let raid_disks: u32 = Self::number("raid_disks", &self.raid_disks)?;
        let chunk: u64 = Self::number("chunk_size", &self.chunk_size)?;
        let sectors: u64 = Self::number("size", &self.size_sectors)?;
        let size_bytes = sectors.checked_mul(512).ok_or_else(|| bad("size", &self.size_sectors))?;
        let degraded: u32 = self.degraded.as_deref().map(|d| Self::number("degraded", d)).transpose()?.unwrap_or(0);

        let resolve = |dir: &str| resolver.resolve(MemberName::Kernel(dir.strip_prefix("dev-").unwrap_or(dir)));
        let mut slots = Vec::new();
        for slot in 0..raid_disks {
            let link =
                self.rd_links.iter().find(|l| l.name.strip_prefix("rd").and_then(|n| n.parse().ok()) == Some(slot));
            let filled = link.map(|link| (link, self.state_of(&link.target).unwrap_or("")));
            slots.push(match filled {
                Some((link, state)) => {
                    let has = |word: &str| state.split(',').any(|w| w.trim() == word);
                    let state = if has("faulty") {
                        MemberState::Faulty
                    } else if has("in_sync") {
                        MemberState::InSync
                    } else {
                        // In a slot and not yet in sync: the kernel calls it
                        // `spare` while it is being rebuilt.
                        MemberState::Rebuilding
                    };
                    MdSlot { slot, device: resolve(&link.target), state }
                }
                None => MdSlot { slot, device: None, state: MemberState::Missing },
            });
        }
        let in_slot = |dir: &str| self.rd_links.iter().any(|l| l.target == dir);
        let is_spare = |m: &&SysfsMemberState| !in_slot(&m.dir) && m.state.split(',').any(|w| w.trim() == "spare");
        for (slot, spare) in (raid_disks..).zip(self.member_states.iter().filter(is_spare)) {
            slots.push(MdSlot { slot, device: resolve(&spare.dir), state: MemberState::Spare });
        }

        let state = match self.array_state.trim() {
            "clear" | "inactive" => ArrayState::Inactive,
            "broken" => ArrayState::Failed,
            // More slots lost than the level certainly survives.
            _ if degraded > level.tolerated_slots(raid_disks) => ArrayState::Failed,
            _ if degraded > 0 => ArrayState::Degraded,
            "readonly" | "read-auto" => ArrayState::ReadOnly,
            "clean" => ArrayState::Clean,
            "active" | "active-idle" | "write-pending" => ArrayState::Active,
            other => return Err(bad("array_state", other)),
        };
        let name = self.md_name.as_deref().map(|n| bare_name(n.trim()).to_owned()).filter(|n| !n.is_empty());
        Ok(MdArray {
            uuid,
            name: name.unwrap_or_else(|| self.kname.clone()),
            kname: self.kname.clone(),
            level,
            metadata: self.metadata_version.trim().to_owned(),
            chunk_bytes: (chunk != 0).then_some(chunk),
            slots,
            state,
            size_bytes,
            // Probing the array's own content is the inventory's job.
            signature: None,
            sync_action: self.sync_action.as_deref().map(|a| a.trim().to_owned()),
        })
    }
}
