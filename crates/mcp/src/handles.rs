//! Opaque IDs for MCP. Full serials and host paths stay out of MCP: a live
//! identity is built from a WWN and serial, so it is hashed before it leaves.
use dockhand_core::ids::{DeviceRef, DiskId, PoolGuid};
use dockhand_core::inventory::Inventory;

pub struct Handles;

fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

impl Handles {
    /// Short synthetic identities pass through, so fixture IDs such as
    /// `part-a` stay readable. Anything else is hashed.
    fn opaque(prefix: &str, raw: &str) -> String {
        let simple = raw.len() <= 24 && raw.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if simple { raw.to_owned() } else { format!("{prefix}-{:012x}", fnv(raw) & 0xffff_ffff_ffff) }
    }

    pub fn device(device: &DeviceRef) -> String {
        match device {
            DeviceRef::Disk(id) => Self::opaque("disk", &id.0),
            DeviceRef::Part(id) => Self::opaque("part", &id.0),
            DeviceRef::Array(uuid) => format!("md-{}", uuid.as_hex()),
        }
    }

    /// GUIDs travel as strings: many JSON clients round large integers (T-43).
    pub fn pool(guid: PoolGuid) -> String {
        guid.0.to_string()
    }

    /// Every device the inventory can name, with its handle.
    fn devices(inventory: &Inventory) -> Vec<DeviceRef> {
        let mut out = Vec::new();
        for disk in &inventory.disks {
            out.push(DeviceRef::Disk(disk.id.clone()));
            out.extend(disk.partitions.iter().map(|p| DeviceRef::Part(p.id.clone())));
        }
        out.extend(inventory.arrays.iter().map(|a| DeviceRef::Array(a.uuid.clone())));
        out
    }

    /// Only inventory identities are accepted. A path or a kernel name is not one.
    pub fn resolve(inventory: &Inventory, handle: &str) -> Option<DeviceRef> {
        Self::devices(inventory).into_iter().find(|d| Self::device(d) == handle)
    }

    pub fn resolve_disk(inventory: &Inventory, handle: &str) -> Option<DiskId> {
        match Self::resolve(inventory, handle)? {
            DeviceRef::Disk(id) => Some(id),
            _ => None,
        }
    }

    pub fn resolve_pool(inventory: &Inventory, handle: &str) -> Option<PoolGuid> {
        let guid = PoolGuid(handle.parse().ok()?);
        inventory.pool(guid).map(|p| p.guid)
    }
}
