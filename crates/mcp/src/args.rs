//! Tool inputs. Closed objects, bounded arrays, and enum variants: an
//! unknown property or option is refused by the schema.
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InventoryListArgs {
    /// Only devices of this kind.
    pub kind: Option<DeviceKind>,
    /// The `next_cursor` of an earlier answer.
    pub cursor: Option<u32>,
    /// At most 50.
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Disk,
    Partition,
    Array,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InspectArgs {
    pub generation: u64,
    /// An opaque ID from inventory_list.
    pub id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GenerationArgs {
    pub generation: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CatalogArgs {
    /// partition, filesystem, mdadm, or zfs.
    pub manager: Option<String>,
    /// observe, reversible, one_way, destructive, or salvage.
    pub hazard: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayoutArgs {
    pub generation: u64,
    /// Opaque disk or partition IDs, at most 24.
    #[schemars(length(max = 24))]
    pub disk_ids: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LevelArg {
    Linear,
    Raid0,
    Raid1,
    Raid4,
    Raid5,
    Raid6,
    Raid10,
    Raid1Plus0,
    Raid0Plus1,
    Raid50,
    Raid60,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PoolLayoutArg {
    Stripe,
    Mirror,
    Mirrors,
    Raidz1,
    Raidz2,
    Raidz3,
    StripedRaidz1,
    StripedRaidz2,
    StripedRaidz3,
    Draid1,
    Draid2,
    Draid3,
}

/// A tagged intent with IDs and typed settings. No free-form arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum IntentArg {
    RaidPartitions {
        #[schemars(length(max = 24))]
        disks: Vec<String>,
    },
    MdCreate {
        name: String,
        level: LevelArg,
        #[schemars(length(max = 24))]
        members: Vec<String>,
        chunk_bytes: Option<u64>,
        /// Only "1.2" and "1.0" are ever created.
        metadata: Option<String>,
    },
    FsFormat {
        target: String,
        label: String,
    },
    FsMount {
        device: String,
        mountpoint: String,
    },
    ZpoolCreate {
        name: String,
        layout: PoolLayoutArg,
        #[schemars(length(max = 24))]
        disks: Vec<String>,
        /// Create this child dataset and mount it at /<pool>/<dataset>.
        dataset: Option<String>,
        /// True when the pool is for Proxmox guest disks.
        guest_disks: Option<bool>,
    },
    ZpoolExport {
        /// The pool GUID, as a string.
        pool: String,
    },
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlanArgs {
    pub generation: u64,
    pub intent: IntentArg,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OperationArgs {
    pub operation_id: String,
}
