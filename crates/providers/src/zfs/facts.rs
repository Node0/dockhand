//! Numbers and properties of a pool, from `zpool list -H -p` and
//! `zpool get -H -p`. Topology is not read here: E-20.
use super::error::{ToolReport, ZfsError, ZfsOutput};
use super::words::{optional_u64, require_state};
use dockhand_core::ids::PoolGuid;
use dockhand_core::inventory::LeafState;

/// A column of `zpool list -H -p`, or a property of `zpool get`. The caller
/// states which columns it asked for, because `-H` prints no header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PoolColumn {
    Name,
    Size,
    Allocated,
    Free,
    Health,
    Guid,
    Ashift,
    Compatibility,
    /// Requested or printed by default, and not used.
    Ignored,
}

impl PoolColumn {
    /// The columns of `zpool list` when no `-o` is given: name, size, alloc,
    /// free, ckpoint, expandsz, frag, cap, dedup, health, altroot.
    pub const DEFAULT_LIST: [PoolColumn; 11] = [
        PoolColumn::Name,
        PoolColumn::Size,
        PoolColumn::Allocated,
        PoolColumn::Free,
        PoolColumn::Ignored,
        PoolColumn::Ignored,
        PoolColumn::Ignored,
        PoolColumn::Ignored,
        PoolColumn::Ignored,
        PoolColumn::Health,
        PoolColumn::Ignored,
    ];

    /// Maps a property name as given to `-o`, long or short.
    pub fn from_property(name: &str) -> PoolColumn {
        match name {
            "name" => PoolColumn::Name,
            "size" => PoolColumn::Size,
            "allocated" | "alloc" => PoolColumn::Allocated,
            "free" => PoolColumn::Free,
            "health" => PoolColumn::Health,
            "guid" => PoolColumn::Guid,
            "ashift" => PoolColumn::Ashift,
            "compatibility" => PoolColumn::Compatibility,
            _ => PoolColumn::Ignored,
        }
    }
}

/// The shape of `zpool get -H` output, which depends on its `-o` option.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GetColumns<'a> {
    /// The default: name, property, value, source.
    NamePropertyValueSource,
    /// `-o property,value` for one named pool.
    PropertyValue { pool: &'a str },
}

/// What is known about one pool besides its topology. A field is `None`
/// when the parsed output did not carry it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolFacts {
    pub name: String,
    /// Parsed as u64. GUIDs use the whole unsigned range: T-43.
    pub guid: Option<PoolGuid>,
    /// Raw bytes including parity. Usable space comes from `zfs list`.
    pub size_bytes: Option<u64>,
    pub allocated_bytes: Option<u64>,
    pub free_bytes: Option<u64>,
    pub health: Option<LeafState>,
    /// `None` also when the property is 0, which means "detect per device".
    pub ashift: Option<u8>,
    /// `None` also when the property is `off` (DH-11, E-15).
    pub compatibility: Option<String>,
}

impl PoolFacts {
    pub fn named(name: &str) -> Self {
        Self {
            name: name.to_owned(),
            guid: None,
            size_bytes: None,
            allocated_bytes: None,
            free_bytes: None,
            health: None,
            ashift: None,
            compatibility: None,
        }
    }

    /// Parses `zpool list -H -p [-o ...]`, one pool per line. Output of
    /// `-v` is refused: its rows cannot be told apart reliably (E-20).
    pub fn parse_list(text: &str, columns: &[PoolColumn]) -> Result<Vec<PoolFacts>, ZfsError> {
        const OUT: ZfsOutput = ZfsOutput::ZpoolList;
        if let Some(report) = ToolReport::detect(text) {
            return Err(ZfsError::Tool(report));
        }
        let mut pools = Vec::new();
        for (index, line) in text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
            let number = index + 1;
            let fields: Vec<&str> = line.split('\t').collect();
            if fields.len() != columns.len() {
                let detail = format!("{} tab-separated fields where {} were asked for", fields.len(), columns.len());
                return Err(ZfsError::unrecognized(OUT, number, detail));
            }
            let mut facts = PoolFacts::named("");
            for (column, field) in columns.iter().zip(fields) {
                facts.set(*column, field, OUT, number)?;
            }
            if facts.name.is_empty() {
                return Err(ZfsError::unrecognized(OUT, number, "row without a pool name"));
            }
            pools.push(facts);
        }
        Ok(pools)
    }

    /// Parses `zpool get -H -p`. Properties this type does not hold are skipped.
    pub fn parse_get(text: &str, columns: GetColumns<'_>) -> Result<Vec<PoolFacts>, ZfsError> {
        const OUT: ZfsOutput = ZfsOutput::ZpoolGet;
        if let Some(report) = ToolReport::detect(text) {
            return Err(ZfsError::Tool(report));
        }
        let mut pools: Vec<PoolFacts> = Vec::new();
        for (index, line) in text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
            let number = index + 1;
            let fields: Vec<&str> = line.split('\t').collect();
            let (pool, property, value) = match (columns, fields.as_slice()) {
                (GetColumns::NamePropertyValueSource, [pool, property, value, _source]) => (*pool, *property, *value),
                (GetColumns::PropertyValue { pool }, [property, value]) => (pool, *property, *value),
                _ => return Err(ZfsError::unrecognized(OUT, number, format!("{} fields", fields.len()))),
            };
            if pool.is_empty() {
                return Err(ZfsError::unrecognized(OUT, number, "row without a pool name"));
            }
            let at = pools.iter().position(|p| p.name == pool).unwrap_or_else(|| {
                pools.push(PoolFacts::named(pool));
                pools.len() - 1
            });
            pools[at].set(PoolColumn::from_property(property), value, OUT, number)?;
        }
        Ok(pools)
    }

    /// Fills every field this value lacks from another reading of the same pool.
    pub fn merge(&mut self, other: &PoolFacts) {
        self.guid = self.guid.or(other.guid);
        self.size_bytes = self.size_bytes.or(other.size_bytes);
        self.allocated_bytes = self.allocated_bytes.or(other.allocated_bytes);
        self.free_bytes = self.free_bytes.or(other.free_bytes);
        self.health = self.health.or(other.health);
        self.ashift = self.ashift.or(other.ashift);
        if self.compatibility.is_none() {
            self.compatibility.clone_from(&other.compatibility);
        }
    }

    pub(super) fn set(&mut self, column: PoolColumn, field: &str, out: ZfsOutput, line: usize) -> Result<(), ZfsError> {
        match column {
            PoolColumn::Name => self.name = field.to_owned(),
            PoolColumn::Size => self.size_bytes = optional_u64(field, out, line)?,
            PoolColumn::Allocated => self.allocated_bytes = optional_u64(field, out, line)?,
            PoolColumn::Free => self.free_bytes = optional_u64(field, out, line)?,
            PoolColumn::Health => self.health = Some(require_state(field, out, line)?),
            PoolColumn::Guid => self.guid = optional_u64(field, out, line)?.map(PoolGuid),
            PoolColumn::Ashift => {
                let ashift = optional_u64(field, out, line)?.filter(|a| *a != 0);
                self.ashift = ashift
                    .map(|a| u8::try_from(a).map_err(|_| ZfsError::unrecognized(out, line, format!("ashift {a}"))))
                    .transpose()?;
            }
            PoolColumn::Compatibility => {
                self.compatibility = (!matches!(field, "off" | "-" | "")).then(|| field.to_owned());
            }
            PoolColumn::Ignored => {}
        }
        Ok(())
    }
}
