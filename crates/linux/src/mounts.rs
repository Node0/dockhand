//! /proc/self/mountinfo and /proc/swaps.
use crate::root::{ReadError, SysRoot};
use crate::udev::DevNum;

/// One line of mountinfo, unescaped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountRecord {
    pub dev: DevNum,
    /// The path inside the filesystem that is mounted, `/` for the whole of it.
    pub root: String,
    pub target: String,
    pub options: String,
    pub fstype: String,
    pub source: String,
    pub super_options: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MountTable {
    pub records: Vec<MountRecord>,
    /// Lines that did not parse. Any entry means the mount view is incomplete.
    pub malformed: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwapKind {
    Partition,
    File,
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwapRecord {
    pub path: String,
    pub kind: SwapKind,
    pub size_kib: u64,
    pub used_kib: u64,
    pub priority: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SwapTable {
    pub records: Vec<SwapRecord>,
    pub malformed: Vec<String>,
}

/// The kernel writes space, tab, newline, and backslash as `\ooo` in both files.
fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let octal =
            bytes.get(i + 1..i + 4).filter(|d| bytes[i] == b'\\' && d.iter().all(|b| (b'0'..=b'7').contains(b)));
        match octal.and_then(|d| u8::try_from(d.iter().fold(0u32, |n, b| n * 8 + u32::from(b - b'0'))).ok()) {
            Some(byte) => {
                out.push(byte);
                i += 4;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl MountTable {
    pub fn read(root: &dyn SysRoot) -> Result<Self, ReadError> {
        root.read_to_string("/proc/self/mountinfo").map(|text| Self::parse(&text))
    }

    pub fn parse(text: &str) -> Self {
        let mut table = Self::default();
        for line in text.lines().filter(|l| !l.trim().is_empty()) {
            match Self::parse_line(line) {
                Some(record) => table.records.push(record),
                None => table.malformed.push(line.to_owned()),
            }
        }
        table
    }

    /// `id parent major:minor root target options [tags...] - fstype source super`.
    /// The number of optional tags varies, so the ` - ` separator is the anchor.
    fn parse_line(line: &str) -> Option<MountRecord> {
        let (before, after) = line.split_once(" - ")?;
        let mut left = before.split(' ');
        let (_id, _parent) = (left.next()?, left.next()?);
        let dev = DevNum::parse(left.next()?)?;
        let (root, target, options) = (left.next()?, left.next()?, left.next()?);
        let mut right = after.split(' ');
        let (fstype, source) = (right.next()?, right.next()?);
        Some(MountRecord {
            dev,
            root: unescape(root),
            target: unescape(target),
            options: options.to_owned(),
            fstype: fstype.to_owned(),
            source: unescape(source),
            super_options: right.next().unwrap_or("").to_owned(),
        })
    }

    /// The mount a path lives on: the longest target that contains it. Later
    /// lines win, because a later mount covers an earlier one.
    pub fn containing(&self, path: &str) -> Option<&MountRecord> {
        let contains = |target: &str| {
            target == "/" || path == target || path.strip_prefix(target).is_some_and(|rest| rest.starts_with('/'))
        };
        self.records.iter().rev().filter(|r| contains(&r.target)).max_by_key(|r| r.target.len())
    }
}

impl SwapTable {
    pub fn read(root: &dyn SysRoot) -> Result<Self, ReadError> {
        root.read_to_string("/proc/swaps").map(|text| Self::parse(&text))
    }

    /// `Filename Type Size Used Priority`, padded with spaces and tabs.
    pub fn parse(text: &str) -> Self {
        let mut table = Self::default();
        for line in text.lines().skip(1).filter(|l| !l.trim().is_empty()) {
            match Self::parse_line(line) {
                Some(record) => table.records.push(record),
                None => table.malformed.push(line.to_owned()),
            }
        }
        table
    }

    fn parse_line(line: &str) -> Option<SwapRecord> {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [path, kind, size, used, priority] = fields.as_slice() else { return None };
        let kind = match *kind {
            "partition" => SwapKind::Partition,
            "file" => SwapKind::File,
            other => SwapKind::Other(other.to_owned()),
        };
        Some(SwapRecord {
            path: unescape(path),
            kind,
            size_kib: size.parse().ok()?,
            used_kib: used.parse().ok()?,
            priority: priority.parse().ok()?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mountinfo_handles_escapes_optional_tags_and_bad_lines() {
        let text = "31 1 8:2 / / rw,relatime shared:1 - xfs /dev/sda2 rw,attr2\n\
            60 31 259:5 / /srv/my\\040cache\\134x rw shared:2 master:3 - ext4 /dev/md127 rw\n\
            61 31 0:40 / /tank rw - zfs tank/with\\040space rw,xattr\n\
            garbage line\n\
            62 31 x:y / /bad rw - ext4 /dev/sdz rw\n";
        let table = MountTable::parse(text);
        assert_eq!(table.records.len(), 3);
        assert_eq!(table.malformed.len(), 2);
        assert_eq!(table.records[1].target, "/srv/my cache\\x");
        assert_eq!(table.records[1].dev, DevNum { major: 259, minor: 5 });
        assert_eq!((table.records[1].fstype.as_str(), table.records[1].source.as_str()), ("ext4", "/dev/md127"));
        assert_eq!(table.records[2].source, "tank/with space");
        assert_eq!(table.records[0].super_options, "rw,attr2");
        assert_eq!(table.containing("/srv/my cache\\x/file").unwrap().source, "/dev/md127");
        assert_eq!(table.containing("/srv/other").unwrap().source, "/dev/sda2");
        assert_eq!(table.containing("/tankard").unwrap().target, "/");
    }

    #[test]
    fn swaps_parse_partitions_files_and_escaped_paths() {
        let text = "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n\
            /swap.img                               file\t\t8388604\t\t0\t\t-2\n\
            /dev/nvme0n1p3                          partition\t4194300\t\t12\t\t5\n\
            /mnt/my\\040swap                         file\t\t1024\t\t0\t\t-3\n\
            broken\n";
        let table = SwapTable::parse(text);
        assert_eq!(table.records.len(), 3);
        assert_eq!(table.malformed, vec!["broken"]);
        assert_eq!((table.records[0].kind.clone(), table.records[0].priority), (SwapKind::File, -2));
        assert_eq!((table.records[1].path.as_str(), table.records[1].used_kib), ("/dev/nvme0n1p3", 12));
        assert_eq!(table.records[2].path, "/mnt/my swap");
        assert!(SwapTable::parse("Filename Type Size Used Priority\n").records.is_empty());
    }
}
