//! Datasets from `zfs list -H -p`. Usable space lives here, not in the pool
//! size, which counts parity (spec section 9).
use super::error::{ToolReport, ZfsError, ZfsOutput};
use super::words::optional_u64;
use dockhand_core::inventory::{Dataset, DatasetKind};

const OUT: ZfsOutput = ZfsOutput::ZfsList;

/// A column of `zfs list -H -p`. The caller states which it asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatasetColumn {
    Name,
    Kind,
    Used,
    Available,
    Mountpoint,
    Mounted,
    Ignored,
}

impl DatasetColumn {
    /// The columns of `zfs list` when no `-o` is given: name, used, avail,
    /// refer, mountpoint.
    pub const DEFAULT_LIST: [DatasetColumn; 5] = [
        DatasetColumn::Name,
        DatasetColumn::Used,
        DatasetColumn::Available,
        DatasetColumn::Ignored,
        DatasetColumn::Mountpoint,
    ];

    /// Maps a property name as given to `-o`, long or short.
    pub fn from_property(name: &str) -> DatasetColumn {
        match name {
            "name" => DatasetColumn::Name,
            "type" => DatasetColumn::Kind,
            "used" => DatasetColumn::Used,
            "available" | "avail" => DatasetColumn::Available,
            "mountpoint" => DatasetColumn::Mountpoint,
            "mounted" => DatasetColumn::Mounted,
            _ => DatasetColumn::Ignored,
        }
    }
}

/// Datasets of any number of pools, in printed order. Bookmarks are left
/// out: the inventory has no place for them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DatasetList {
    pub datasets: Vec<Dataset>,
}

/// One row before it becomes a `Dataset`. Shared with the JSON adapter.
#[derive(Default)]
pub(super) struct DatasetDraft {
    pub name: String,
    pub kind: Option<String>,
    pub used: Option<u64>,
    pub available: Option<u64>,
    pub mountpoint: Option<String>,
    pub mounted: Option<String>,
}

impl DatasetList {
    /// Parses `zfs list -H -p [-t ...] [-o ...]`.
    pub fn parse_lines(text: &str, columns: &[DatasetColumn]) -> Result<DatasetList, ZfsError> {
        if let Some(report) = ToolReport::detect(text) {
            return Err(ZfsError::Tool(report));
        }
        let mut list = DatasetList::default();
        for (index, line) in text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
            let number = index + 1;
            let fields: Vec<&str> = line.split('\t').collect();
            if fields.len() != columns.len() {
                let detail = format!("{} tab-separated fields where {} were asked for", fields.len(), columns.len());
                return Err(ZfsError::unrecognized(OUT, number, detail));
            }
            let mut draft = DatasetDraft::default();
            for (column, field) in columns.iter().zip(fields) {
                match column {
                    DatasetColumn::Name => draft.name = field.to_owned(),
                    DatasetColumn::Kind => draft.kind = Some(field.to_owned()),
                    DatasetColumn::Used => draft.used = optional_u64(field, OUT, number)?,
                    DatasetColumn::Available => draft.available = optional_u64(field, OUT, number)?,
                    DatasetColumn::Mountpoint => draft.mountpoint = Some(field.to_owned()),
                    DatasetColumn::Mounted => draft.mounted = Some(field.to_owned()),
                    DatasetColumn::Ignored => {}
                }
            }
            list.datasets.extend(draft.finish(OUT, number)?);
        }
        Ok(list)
    }

    /// The datasets of one pool: the root dataset and everything under it.
    pub fn of_pool(&self, pool: &str) -> Vec<Dataset> {
        let belongs =
            |name: &str| name.strip_prefix(pool).is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '@']));
        self.datasets.iter().filter(|d| belongs(&d.name)).cloned().collect()
    }
}

impl DatasetDraft {
    /// `Ok(None)` for a bookmark.
    pub(super) fn finish(self, out: ZfsOutput, line: usize) -> Result<Option<Dataset>, ZfsError> {
        if self.name.is_empty() {
            return Err(ZfsError::unrecognized(out, line, "row without a dataset name"));
        }
        let kind = match self.kind.as_deref().map(str::to_ascii_lowercase).as_deref() {
            Some("filesystem") => DatasetKind::Filesystem,
            Some("volume") => DatasetKind::Volume,
            Some("snapshot") => DatasetKind::Snapshot,
            Some("bookmark") => return Ok(None),
            Some(other) => return Err(ZfsError::unrecognized(out, line, format!("unknown dataset type {other:?}"))),
            // Without a type column the name and mountpoint decide. A volume
            // prints `-` for its mountpoint, a filesystem never does.
            None if self.name.contains('#') => return Ok(None),
            None if self.name.contains('@') => DatasetKind::Snapshot,
            None if self.mountpoint.as_deref() == Some("-") => DatasetKind::Volume,
            None => DatasetKind::Filesystem,
        };
        // `legacy` means fstab decides, so there is no path to show either.
        let mountpoint = self.mountpoint.filter(|m| m.starts_with('/') && kind == DatasetKind::Filesystem);
        Ok(Some(Dataset {
            name: self.name,
            kind,
            mountpoint,
            mounted: self.mounted.as_deref() == Some("yes"),
            // A snapshot prints `-` for available space.
            used_bytes: self.used.unwrap_or(0),
            available_bytes: self.available.unwrap_or(0),
            // Whether something holds a volume open is not in this output: E-25.
            open: false,
        }))
    }
}
