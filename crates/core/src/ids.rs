//! Typed identities. A request names an inventory identity, never a path.
use serde::{Deserialize, Serialize};
use std::fmt;

/// Inventory generation. Every plan and approval is bound to one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Generation(pub u64);

/// A whole physical disk, as the inventory knows it. Opaque: never a kernel name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct DiskId(pub String);

/// One partition of a disk.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PartId(pub String);

/// An MD array UUID as bare lowercase hexadecimal. sysfs and mdadm punctuate
/// the same UUID differently, so it is normalized on the way in: E-14.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct ArrayUuid(String);

impl ArrayUuid {
    /// Accepts `3bb187c5:...`, `3bb187c5-...`, or bare hex. Rejects anything else.
    pub fn parse(text: &str) -> Option<Self> {
        let hex: String = text.chars().filter(|c| !matches!(c, ':' | '-')).map(|c| c.to_ascii_lowercase()).collect();
        (hex.len() == 32 && hex.chars().all(|c| c.is_ascii_hexdigit())).then_some(Self(hex))
    }

    pub fn as_hex(&self) -> &str {
        &self.0
    }

    /// The first eight digits, for narration and plan hints.
    pub fn short(&self) -> &str {
        &self.0[..8]
    }
}

/// A ZFS pool GUID. The full unsigned 64-bit range is in use: T-43.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PoolGuid(pub u64);

// Many JSON clients round large integers, so a GUID travels as a string: T-43.
impl Serialize for PoolGuid {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0.to_string())
    }
}

impl<'de> Deserialize<'de> for PoolGuid {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let text = String::deserialize(d)?;
        text.parse().map(PoolGuid).map_err(serde::de::Error::custom)
    }
}

impl fmt::Display for PoolGuid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Any block device the inventory can name as a target or a member.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum DeviceRef {
    Disk(DiskId),
    Part(PartId),
    Array(ArrayUuid),
}

/// An MD member: the device that fills one slot.
pub type MemberId = DeviceRef;

/// Anything a remedy or diagnostic can point at.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum StableId {
    Device(DeviceRef),
    Pool(PoolGuid),
    Dataset(String),
    PveStorage(String),
    PveGuest(u32),
}

impl fmt::Display for DiskId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Display for PartId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn array_uuid_normalizes_both_punctuations() {
        let sysfs = ArrayUuid::parse("3bb187c5-1a2b-3c4d-5e6f-708192a3b4c5").unwrap();
        let mdadm = ArrayUuid::parse("3BB187C5:1A2B3C4D:5E6F7081:92A3B4C5").unwrap();
        assert_eq!(sysfs, mdadm);
        assert_eq!(sysfs.short(), "3bb187c5");
        assert!(ArrayUuid::parse("not-a-uuid").is_none());
    }
}
