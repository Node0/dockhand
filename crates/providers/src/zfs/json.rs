//! The JSON adapter for OpenZFS 2.3 and later: `zpool status -j`,
//! `zpool list -j`, and `zfs list -j`, each with `--json-int`. It yields the
//! same types as the line adapter. Both LTS releases refuse `-j` (E-20).
//!
//! Observed in the 26.04 captures: data vdevs under the root vdev. The keys
//! for the other classes (`special`, `dedup`, `logs`, `l2cache`, `spares`)
//! were read in OpenZFS source and not yet captured.
use super::dataset::{DatasetDraft, DatasetList};
use super::error::{ToolReport, ZfsError, ZfsOutput};
use super::facts::{PoolColumn, PoolFacts};
use super::status::PoolStatus;
use super::words::{require_state, vdev_kind};
use dockhand_core::ids::PoolGuid;
use dockhand_core::inventory::{PoolLeaf, PoolVdev, VdevClass, VdevKind};
use serde::Deserialize;
use serde::de::{DeserializeOwned, MapAccess, Visitor};
use std::fmt;
use std::marker::PhantomData;

const OUT: ZfsOutput = ZfsOutput::Json;

/// A JSON object in document order. serde_json's own map sorts its keys,
/// which would put `mirror-10` before `mirror-2` and reorder disks.
struct Ordered<T>(Vec<(String, T)>);

impl<T> Default for Ordered<T> {
    fn default() -> Self {
        Ordered(Vec::new())
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Ordered<T> {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct InOrder<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for InOrder<T> {
            type Value = Ordered<T>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut entries = Vec::new();
                while let Some(entry) = map.next_entry()? {
                    entries.push(entry);
                }
                Ok(Ordered(entries))
            }
        }
        deserializer.deserialize_map(InOrder(PhantomData))
    }
}

/// A number under `--json-int`, a string without it. GUIDs above 2^63 must
/// not pass through a float on the way: T-43.
#[derive(Deserialize)]
#[serde(untagged)]
enum Scalar {
    Number(u64),
    Text(String),
}

impl Scalar {
    fn into_text(self) -> String {
        match self {
            Scalar::Number(n) => n.to_string(),
            Scalar::Text(t) => t,
        }
    }

    fn guid(self, line: usize) -> Result<PoolGuid, ZfsError> {
        let text = self.into_text();
        text.parse().map(PoolGuid).map_err(|_| ZfsError::unrecognized(OUT, line, format!("pool_guid {text:?}")))
    }
}

#[derive(Deserialize)]
struct Property {
    value: Scalar,
}

#[derive(Deserialize)]
struct Document<T> {
    #[serde(default = "Ordered::default", bound(deserialize = "T: Deserialize<'de>"))]
    pools: Ordered<T>,
}

#[derive(Deserialize)]
struct DatasetDocument {
    #[serde(default)]
    datasets: Ordered<JsonDataset>,
}

#[derive(Deserialize)]
struct JsonStatusPool {
    name: String,
    state: String,
    pool_guid: Option<Scalar>,
    status: Option<String>,
    #[serde(default)]
    vdevs: Ordered<JsonVdev>,
    #[serde(default)]
    dedup: Ordered<JsonVdev>,
    #[serde(default)]
    special: Ordered<JsonVdev>,
    #[serde(default)]
    logs: Ordered<JsonVdev>,
    #[serde(default)]
    l2cache: Ordered<JsonVdev>,
    #[serde(default)]
    spares: Ordered<JsonVdev>,
}

#[derive(Deserialize)]
struct JsonVdev {
    name: String,
    #[serde(default)]
    vdev_type: String,
    path: Option<String>,
    class: Option<String>,
    state: String,
    #[serde(default)]
    vdevs: Ordered<JsonVdev>,
}

#[derive(Deserialize)]
struct JsonListPool {
    name: String,
    state: Option<String>,
    pool_guid: Option<Scalar>,
    #[serde(default)]
    properties: Ordered<Property>,
}

#[derive(Deserialize)]
struct JsonDataset {
    name: String,
    #[serde(rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    properties: Ordered<Property>,
}

fn document<T: DeserializeOwned>(text: &str) -> Result<T, ZfsError> {
    if let Some(report) = ToolReport::detect(text) {
        return Err(ZfsError::Tool(report));
    }
    serde_json::from_str(text).map_err(|e| ZfsError::unrecognized(OUT, e.line(), e.to_string()))
}

impl JsonVdev {
    /// The name the line format would print under `-P`: the path for a disk.
    fn shown_name(&self) -> &str {
        match (self.is_disk(), &self.path) {
            (true, Some(path)) => path,
            _ => &self.name,
        }
    }

    fn is_disk(&self) -> bool {
        matches!(self.vdev_type.as_str(), "disk" | "file" | "")
    }

    fn leaf(&self) -> Result<PoolLeaf, ZfsError> {
        Ok(PoolLeaf { path: self.shown_name().to_owned(), device: None, state: require_state(&self.state, OUT, 0)? })
    }

    fn collect_leaves(&self, leaves: &mut Vec<PoolLeaf>) -> Result<(), ZfsError> {
        for (_, child) in &self.vdevs.0 {
            if child.vdevs.0.is_empty() {
                leaves.push(child.leaf()?);
            } else {
                child.collect_leaves(leaves)?;
            }
        }
        Ok(())
    }

    fn class(&self) -> Result<VdevClass, ZfsError> {
        Ok(match self.class.as_deref() {
            None | Some("normal") => VdevClass::Data,
            Some("special") => VdevClass::Special,
            Some("dedup") => VdevClass::Dedup,
            Some("log" | "logs") => VdevClass::Log,
            Some(other) => return Err(ZfsError::unrecognized(OUT, 1, format!("unknown vdev class {other:?}"))),
        })
    }

    fn top_level(&self, class: VdevClass) -> Result<PoolVdev, ZfsError> {
        let mut leaves = Vec::new();
        self.collect_leaves(&mut leaves)?;
        let kind = match (class, self.vdev_type.as_str()) {
            (VdevClass::Cache | VdevClass::Spare, _) => VdevKind::Disk,
            (_, "mirror" | "raidz" | "draid") => match vdev_kind(&self.name, class) {
                VdevKind::Disk => VdevKind::Other(self.vdev_type.clone()),
                kind => kind,
            },
            _ if self.is_disk() && leaves.is_empty() => VdevKind::Disk,
            (_, other) => VdevKind::Other(other.to_owned()),
        };
        if kind == VdevKind::Disk {
            leaves.push(self.leaf()?);
        }
        let state = require_state(&self.state, OUT, 0)?;
        Ok(PoolVdev { class, kind, name: self.shown_name().to_owned(), state, leaves })
    }
}

impl PoolStatus {
    /// Parses `zpool status -j --json-int [-P]`.
    pub fn parse_json(text: &str) -> Result<Vec<PoolStatus>, ZfsError> {
        let document: Document<JsonStatusPool> = document(text)?;
        let mut pools = Vec::new();
        for (_, pool) in document.pools.0 {
            let mut vdevs = Vec::new();
            // The single entry under `vdevs` is the root vdev, named after the pool.
            for (_, root) in &pool.vdevs.0 {
                for (_, child) in &root.vdevs.0 {
                    vdevs.push(child.top_level(child.class()?)?);
                }
            }
            // The order the line format prints the classes in.
            let classes = [
                (&pool.dedup, VdevClass::Dedup),
                (&pool.special, VdevClass::Special),
                (&pool.logs, VdevClass::Log),
                (&pool.l2cache, VdevClass::Cache),
                (&pool.spares, VdevClass::Spare),
            ];
            for (group, class) in classes {
                for (_, child) in &group.0 {
                    let vdev = child.top_level(class)?;
                    // Not captured yet: guard against a release that lists a
                    // class vdev both under the root and under its own key.
                    if !vdevs.iter().any(|v: &PoolVdev| v.name == vdev.name) {
                        vdevs.push(vdev);
                    }
                }
            }
            // Data vdevs come first in the line format, whatever the root order.
            vdevs.sort_by_key(|v| v.class != VdevClass::Data);
            pools.push(PoolStatus {
                state: require_state(&pool.state, OUT, 0)?,
                guid: pool.pool_guid.map(|g| g.guid(0)).transpose()?,
                name: pool.name,
                status: pool.status,
                // The JSON form has structured scan statistics, not the line.
                scan: None,
                vdevs,
                errors: None,
            });
        }
        Ok(pools)
    }
}

impl PoolFacts {
    /// Parses `zpool list -j --json-int`, with or without `-v`.
    pub fn parse_list_json(text: &str) -> Result<Vec<PoolFacts>, ZfsError> {
        let document: Document<JsonListPool> = document(text)?;
        let mut pools = Vec::new();
        for (_, pool) in document.pools.0 {
            let mut facts = PoolFacts::named(&pool.name);
            facts.guid = pool.pool_guid.map(|g| g.guid(0)).transpose()?;
            if let Some(state) = &pool.state {
                facts.health = Some(require_state(state, OUT, 0)?);
            }
            for (property, value) in pool.properties.0 {
                facts.set(PoolColumn::from_property(&property), &value.value.into_text(), OUT, 0)?;
            }
            pools.push(facts);
        }
        Ok(pools)
    }
}

impl DatasetList {
    /// Parses `zfs list -j --json-int`.
    pub fn parse_json(text: &str) -> Result<DatasetList, ZfsError> {
        let document: DatasetDocument = document(text)?;
        let mut list = DatasetList::default();
        for (_, dataset) in document.datasets.0 {
            let mut draft = DatasetDraft { name: dataset.name, kind: dataset.kind, ..DatasetDraft::default() };
            for (property, value) in dataset.properties.0 {
                let text = value.value.into_text();
                let number = || text.parse::<u64>().ok();
                match property.as_str() {
                    "used" => draft.used = number(),
                    "available" => draft.available = number(),
                    "mountpoint" => draft.mountpoint = Some(text),
                    "mounted" => draft.mounted = Some(text),
                    _ => {}
                }
            }
            list.datasets.extend(draft.finish(OUT, 0)?);
        }
        Ok(list)
    }
}
