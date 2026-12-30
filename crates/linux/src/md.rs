//! MD arrays as sysfs shows them to an ordinary user (E-14). The values stay
//! raw strings here: the MD provider turns them into `MdArray`.
use crate::root::SysRoot;
use crate::sysfs::BlockNode;
use crate::udev::{DevNum, UdevRecord};
use dockhand_core::ids::ArrayUuid;
use dockhand_core::inventory::Signature;

/// The attributes of /sys/block/mdN/md, exactly as read. `None` is "absent".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MdRaw {
    pub uuid: Option<String>,
    pub level: Option<String>,
    pub raid_disks: Option<String>,
    pub chunk_size: Option<String>,
    pub array_state: Option<String>,
    pub sync_action: Option<String>,
    pub degraded: Option<String>,
    pub metadata_version: Option<String>,
}

/// One member device of an array.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdMemberRaw {
    pub kname: String,
    /// `None` for a spare or a faulty device that holds no slot.
    pub slot: Option<u32>,
    /// The kernel's state words, such as `in_sync` or `faulty,write_error`.
    pub state: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdNode {
    /// The kernel node, such as `md127`. Arrays are found by UUID, because the
    /// /dev/md name can be absent after a successful create: E-4.
    pub kname: String,
    pub dev: DevNum,
    /// Bare hexadecimal. sysfs and mdadm punctuate it differently: E-14.
    pub uuid: Option<ArrayUuid>,
    /// `MD_NAME` from udev, such as `host:cache`.
    pub name: Option<String>,
    pub raw: MdRaw,
    /// Members holding a slot first, in slot order, then the others.
    pub members: Vec<MdMemberRaw>,
    pub size_bytes: u64,
    /// What udev last recorded on the array itself, such as its filesystem.
    pub signature: Option<Signature>,
}

impl MdNode {
    /// Reads one array. What cannot be read is recorded in `unresolved`.
    pub fn read(root: &dyn SysRoot, node: &BlockNode, udev: Option<&UdevRecord>, unresolved: &mut Vec<String>) -> Self {
        let md = format!("{}/md", node.sys_path);
        let mut attribute = |name: &str| match root.read_optional(&format!("{md}/{name}")) {
            Ok(value) => value,
            Err(error) => {
                unresolved.push(format!("{}: {error}", node.kname));
                None
            }
        };
        let raw = MdRaw {
            uuid: attribute("uuid"),
            level: attribute("level"),
            raid_disks: attribute("raid_disks"),
            chunk_size: attribute("chunk_size"),
            array_state: attribute("array_state"),
            sync_action: attribute("sync_action"),
            degraded: attribute("degraded"),
            metadata_version: attribute("metadata_version"),
        };
        let property = |key: &str| udev.and_then(|u| u.property(key)).map(str::to_owned);
        // udev's copy stands in when sysfs has none. Both name the same array.
        let uuid_text = raw.uuid.clone().or_else(|| property("MD_UUID"));
        let uuid = uuid_text.as_deref().and_then(ArrayUuid::parse);
        if uuid.is_none() {
            unresolved.push(format!("{}: no readable array UUID", node.kname));
        }
        let entries = root.read_dir(&md).unwrap_or_default();
        let mut members: Vec<MdMemberRaw> = Vec::new();
        // rdN links name the device in slot N. They are the kernel's own slot table.
        for entry in &entries {
            let Some(slot) = entry.strip_prefix("rd").and_then(|n| n.parse::<u32>().ok()) else { continue };
            let target = root.read_link(&format!("{md}/{entry}")).unwrap_or_default();
            match target.rsplit('/').next().and_then(|last| last.strip_prefix("dev-")) {
                Some(kname) => members.push(MdMemberRaw { kname: kname.to_owned(), slot: Some(slot), state: None }),
                None => unresolved.push(format!("{}: slot {slot} link could not be followed", node.kname)),
            }
        }
        // dev-* directories also cover spares and faulty devices outside any slot.
        for entry in &entries {
            let Some(kname) = entry.strip_prefix("dev-") else { continue };
            let state = root.read_optional(&format!("{md}/{entry}/state")).ok().flatten();
            match members.iter_mut().find(|m| m.kname == kname) {
                Some(member) => member.state = state,
                None => {
                    let slot = root.read_optional(&format!("{md}/{entry}/slot")).ok().flatten();
                    let slot = slot.and_then(|s| s.parse().ok());
                    members.push(MdMemberRaw { kname: kname.to_owned(), slot, state });
                }
            }
        }
        if entries.is_empty() {
            unresolved.push(format!("{}: md attributes are not readable", node.kname));
            members.extend(node.slaves.iter().map(|s| MdMemberRaw { kname: s.clone(), slot: None, state: None }));
        }
        members.sort_by_key(|m| (m.slot.is_none(), m.slot, m.kname.clone()));
        Self {
            kname: node.kname.clone(),
            dev: node.dev,
            uuid,
            name: property("MD_NAME"),
            raw,
            members,
            size_bytes: node.size_bytes,
            signature: udev.and_then(UdevRecord::signature),
        }
    }

    pub fn raid_disks(&self) -> Option<u32> {
        self.raw.raid_disks.as_deref()?.parse().ok()
    }

    /// sysfs reports the chunk in bytes, and 0 for levels without one.
    pub fn chunk_bytes(&self) -> Option<u64> {
        self.raw.chunk_size.as_deref()?.parse().ok().filter(|bytes| *bytes > 0)
    }

    /// The number of missing members. Meaningless for the outer layer of a
    /// nested array: E-10.
    pub fn degraded(&self) -> Option<u32> {
        self.raw.degraded.as_deref()?.parse().ok()
    }
}
