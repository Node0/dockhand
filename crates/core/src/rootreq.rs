//! The root reader's closed request list: spec section 9. A request names an
//! inventory identity, never a path. Answers are parsed, typed, and stripped
//! of credentials before they cross the socket.
use crate::ids::{DeviceRef, Generation};
use crate::inventory::Signature;
use crate::pve::{PveConfig, PveUnreadable};
use serde::{Deserialize, Serialize};

/// Bumped whenever a request or answer changes shape.
pub const ROOT_PROTOCOL_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "request", rename_all = "snake_case", deny_unknown_fields)]
pub enum RootRequest {
    /// Read the Proxmox storage registrations.
    PveStorage,
    /// Read which guests use which storage and devices.
    PveGuests,
    /// Read the boot partition list.
    PveBootUuids,
    /// Probe one inventory device for signatures.
    ProbeSignatures { generation: Generation, device: DeviceRef },
    /// Examine one MD member.
    ExamineMember { generation: Generation, device: DeviceRef },
    /// Scan for importable pools.
    ImportScan,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MemberSuperblock {
    pub array_uuid: String,
    pub array_name: String,
    pub level: String,
    pub events: u64,
    pub slot: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportablePool {
    pub name: String,
    /// As a string: GUIDs use the full unsigned 64-bit range (T-43).
    pub guid: String,
    pub state: String,
    /// The host that last used the pool, when the label says.
    pub last_host: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "answer", content = "data", rename_all = "snake_case")]
pub enum RootAnswer {
    Pve(PveConfig),
    PveUnreadable(PveUnreadable),
    Signatures(Vec<Signature>),
    Member(Option<MemberSuperblock>),
    Importable(Vec<ImportablePool>),
    /// Unknown requests, any path, and identities outside the inventory: T-71.
    Refused {
        reason: String,
    },
}
