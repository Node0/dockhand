//! `zpool status -P`, line format. Topology comes from the indentation here,
//! never from `zpool list -v -H`, which drops the tree (E-20, spec section 9).
use super::error::{ToolReport, ZfsError, ZfsOutput};
use super::words::{require_state, vdev_kind};
use dockhand_core::ids::PoolGuid;
use dockhand_core::inventory::{LeafState, PoolLeaf, PoolVdev, VdevClass, VdevKind};

const OUT: ZfsOutput = ZfsOutput::ZpoolStatus;

/// One pool as `zpool status` describes it. The same value comes out of the
/// line adapter on 2.1.5, 2.2.2, and 2.4.1 and out of the JSON adapter: T-40.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PoolStatus {
    pub name: String,
    /// Only the JSON form carries the GUID. The line form needs `zpool get`.
    pub guid: Option<PoolGuid>,
    pub state: LeafState,
    /// The `status:` paragraph, joined to one line.
    pub status: Option<String>,
    /// The `scan:` paragraph, joined to one line. The line form only.
    pub scan: Option<String>,
    /// Top-level vdevs in printed order: data first, then each class.
    pub vdevs: Vec<PoolVdev>,
    /// The `errors:` paragraph. The line form only.
    pub errors: Option<String>,
}

impl PoolStatus {
    /// Parses the output of `zpool status [-P] [pool...]`, any number of pools.
    pub fn parse_lines(text: &str) -> Result<Vec<PoolStatus>, ZfsError> {
        if let Some(report) = ToolReport::detect(text) {
            return Err(ZfsError::Tool(report));
        }
        let mut pools: Vec<Draft> = Vec::new();
        let mut place = Place::Header;
        for (index, line) in text.lines().enumerate() {
            let number = index + 1;
            let blank = line.trim().is_empty();
            if let Place::Table { rows_seen } = place {
                let draft = pools.last_mut().ok_or_else(|| ZfsError::unrecognized(OUT, number, "table before pool"))?;
                match (blank, rows_seen) {
                    (true, false) => {}
                    (true, true) => place = Place::Header,
                    (false, _) if !rows_seen && Row::is_heading(line) => {}
                    (false, _) => {
                        draft.rows.push(Row::parse(line, number)?);
                        place = Place::Table { rows_seen: true };
                    }
                }
                continue;
            }
            if blank {
                continue;
            }
            match (Field::split(line), pools.last_mut()) {
                (Some(("pool", value)), _) => pools.push(Draft::new(value, number)),
                (Some(("config", _)), Some(draft)) if draft.field != Some(Field::Errors) => {
                    draft.field = None;
                    place = Place::Table { rows_seen: false };
                }
                // After `errors:` the tool may list file names, which can
                // contain a colon. Only `pool:` ends that paragraph.
                (_, Some(draft)) if draft.field == Some(Field::Errors) => draft.append(line),
                (Some((key, value)), Some(draft)) => draft.start(Field::named(key), value),
                (None, Some(draft)) if line.starts_with(['\t', ' ']) && draft.field.is_some() => draft.append(line),
                _ => return Err(ZfsError::unrecognized(OUT, number, format!("unexpected line {line:?}"))),
            }
        }
        if pools.is_empty() {
            return Err(ZfsError::unrecognized(OUT, 1, "no `pool:` line"));
        }
        pools.into_iter().map(Draft::finish).collect()
    }

    pub fn leaves(&self) -> impl Iterator<Item = &PoolLeaf> {
        self.vdevs.iter().flat_map(|v| v.leaves.iter())
    }
}

#[derive(Clone, Copy)]
enum Place {
    Header,
    Table { rows_seen: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    State,
    Status,
    Scan,
    Errors,
    /// `action:`, `see:`, `remove:`, `expand:`, and whatever a later release adds.
    Ignored,
}

impl Field {
    /// Splits `  scan: text` into key and value. Keys are lowercase words
    /// indented with spaces only. A tab starts a continuation line.
    fn split(line: &str) -> Option<(&str, &str)> {
        let (key, value) = line.trim_start_matches(' ').split_once(':')?;
        let is_key = !key.is_empty() && key.bytes().all(|b| b.is_ascii_lowercase());
        (is_key && (value.is_empty() || value.starts_with(' '))).then_some((key, value.trim()))
    }

    fn named(key: &str) -> Field {
        match key {
            "state" => Field::State,
            "status" => Field::Status,
            "scan" => Field::Scan,
            "errors" => Field::Errors,
            _ => Field::Ignored,
        }
    }
}

struct Draft {
    name: String,
    line: usize,
    state: Option<String>,
    status: Option<String>,
    scan: Option<String>,
    errors: Option<String>,
    field: Option<Field>,
    rows: Vec<Row>,
}

impl Draft {
    fn new(name: &str, line: usize) -> Self {
        let name = name.to_owned();
        Self { name, line, state: None, status: None, scan: None, errors: None, field: None, rows: Vec::new() }
    }

    fn slot(&mut self, field: Field) -> Option<&mut Option<String>> {
        match field {
            Field::State => Some(&mut self.state),
            Field::Status => Some(&mut self.status),
            Field::Scan => Some(&mut self.scan),
            Field::Errors => Some(&mut self.errors),
            Field::Ignored => None,
        }
    }

    fn start(&mut self, field: Field, value: &str) {
        self.field = Some(field);
        if let Some(slot) = self.slot(field) {
            *slot = Some(value.to_owned());
        }
    }

    fn append(&mut self, line: &str) {
        if let Some(Some(text)) = self.field.and_then(|field| self.slot(field)) {
            text.push(' ');
            text.push_str(line.trim());
        }
    }

    fn finish(self) -> Result<PoolStatus, ZfsError> {
        let state_text = self.state.ok_or_else(|| ZfsError::unrecognized(OUT, self.line, "pool without `state:`"))?;
        let state = require_state(&state_text, OUT, self.line)?;
        let mut rows = self.rows.iter().peekable();
        // The first row is the pool itself. A pool that cannot be opened may
        // print no table at all, and then there is no topology to report.
        if let Some(root) = rows.next()
            && (root.depth != 0 || root.name != self.name)
        {
            return Err(ZfsError::unrecognized(OUT, root.line, "first row is not the pool"));
        }
        let mut vdevs: Vec<PoolVdev> = Vec::new();
        let mut class = VdevClass::Data;
        while let Some(row) = rows.next() {
            match (row.depth, row.state) {
                (0, None) => class = row.class_heading()?,
                (1, Some(state)) => {
                    let mut leaves = Vec::new();
                    let mut has_children = false;
                    while let Some(child) = rows.next_if(|r| r.depth >= 2) {
                        has_children = true;
                        // A row followed by a deeper row is a group such as
                        // `replacing-0`. Only its disks are leaves.
                        if rows.peek().is_none_or(|next| next.depth <= child.depth) {
                            leaves.push(child.leaf()?);
                        }
                    }
                    let kind = match vdev_kind(&row.name, class) {
                        VdevKind::Disk if has_children => VdevKind::Other(row.name.clone()),
                        kind => kind,
                    };
                    if kind == VdevKind::Disk {
                        leaves.push(row.leaf()?);
                    }
                    vdevs.push(PoolVdev { class, kind, name: row.name.clone(), state, leaves });
                }
                _ => return Err(ZfsError::unrecognized(OUT, row.line, format!("misplaced row {:?}", row.name))),
            }
        }
        Ok(PoolStatus {
            name: self.name,
            guid: None,
            state,
            status: self.status,
            scan: self.scan,
            vdevs,
            errors: self.errors,
        })
    }
}

/// One line of the config table.
struct Row {
    line: usize,
    /// Two spaces of indentation per level, after the leading tab.
    depth: usize,
    name: String,
    /// Absent on a class heading such as `logs`.
    state: Option<LeafState>,
}

impl Row {
    fn is_heading(line: &str) -> bool {
        let mut words = line.split_whitespace();
        words.next() == Some("NAME") && words.next() == Some("STATE")
    }

    fn parse(line: &str, number: usize) -> Result<Row, ZfsError> {
        let body = line.strip_prefix('\t').unwrap_or(line);
        let indent = body.len() - body.trim_start_matches(' ').len();
        if indent % 2 != 0 {
            return Err(ZfsError::unrecognized(OUT, number, format!("odd indentation of {indent}")));
        }
        let mut words = body.split_whitespace();
        let name = words.next().ok_or_else(|| ZfsError::unrecognized(OUT, number, "row without a name"))?;
        let state = words.next().map(|word| require_state(word, OUT, number)).transpose()?;
        Ok(Row { line: number, depth: indent / 2, name: name.to_owned(), state })
    }

    fn class_heading(&self) -> Result<VdevClass, ZfsError> {
        Ok(match self.name.as_str() {
            "special" => VdevClass::Special,
            "dedup" => VdevClass::Dedup,
            "logs" => VdevClass::Log,
            "cache" => VdevClass::Cache,
            "spares" => VdevClass::Spare,
            other => return Err(ZfsError::unrecognized(OUT, self.line, format!("unknown class heading {other:?}"))),
        })
    }

    fn leaf(&self) -> Result<PoolLeaf, ZfsError> {
        let state = self.state.ok_or_else(|| ZfsError::unrecognized(OUT, self.line, "leaf without a state"))?;
        // Resolving the path to an inventory device happens elsewhere.
        Ok(PoolLeaf { path: self.name.clone(), device: None, state })
    }
}
