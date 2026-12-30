//! The filesystem root every reader goes through. Readers take it as an
//! explicit parameter, so the same code runs against `/`, against a captured
//! fixture, and against a synthetic tree a test builds (spec section 9).
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fmt;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// Why a read did not produce content. The cases stay apart because they mean
/// different things to the user: "needs root" is not "missing" (E-14).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadError {
    Missing { path: String },
    PermissionDenied { path: String },
    Malformed { path: String, reason: String },
    Io { path: String, message: String },
}

impl ReadError {
    pub fn malformed(path: &str, reason: impl Into<String>) -> Self {
        ReadError::Malformed { path: path.to_owned(), reason: reason.into() }
    }

    pub fn is_missing(&self) -> bool {
        matches!(self, ReadError::Missing { .. })
    }

    fn from_io(path: &str, error: &std::io::Error) -> Self {
        let path = path.to_owned();
        match error.kind() {
            ErrorKind::NotFound => ReadError::Missing { path },
            ErrorKind::PermissionDenied => ReadError::PermissionDenied { path },
            _ => ReadError::Io { path, message: error.to_string() },
        }
    }
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReadError::Missing { path } => write!(f, "{path}: missing"),
            ReadError::PermissionDenied { path } => write!(f, "{path}: needs root"),
            ReadError::Malformed { path, reason } => write!(f, "{path}: malformed ({reason})"),
            ReadError::Io { path, message } => write!(f, "{path}: {message}"),
        }
    }
}

impl std::error::Error for ReadError {}

/// Read-only access to a tree laid out like a Linux root. Paths are absolute
/// and use `/`. There is no write method on purpose.
pub trait SysRoot {
    /// File content, following symlinks. Invalid UTF-8 is replaced, never an error.
    fn read_to_string(&self, path: &str) -> Result<String, ReadError>;
    /// Entry names of a directory, sorted.
    fn read_dir(&self, path: &str) -> Result<Vec<String>, ReadError>;
    /// The target of the symlink at `path`, as stored.
    fn read_link(&self, path: &str) -> Result<String, ReadError>;
    /// The path with every symlink resolved, relative to this root.
    fn canonicalize(&self, path: &str) -> Result<String, ReadError>;
    fn exists(&self, path: &str) -> bool;

    /// A sysfs attribute: one value with its trailing newline removed.
    fn read_trimmed(&self, path: &str) -> Result<String, ReadError> {
        self.read_to_string(path).map(|text| text.trim().to_owned())
    }

    /// An attribute that may legitimately be absent. Any other failure is kept.
    fn read_optional(&self, path: &str) -> Result<Option<String>, ReadError> {
        match self.read_trimmed(path) {
            Ok(text) => Ok(Some(text)),
            Err(error) if error.is_missing() => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn read_u64(&self, path: &str) -> Result<u64, ReadError> {
        let text = self.read_trimmed(path)?;
        text.parse().map_err(|_| ReadError::malformed(path, format!("not a number: {text:?}")))
    }
}

/// The real filesystem, rooted at `/` or at a directory holding a copy of one.
#[derive(Debug, Clone)]
pub struct HostRoot {
    prefix: PathBuf,
}

impl HostRoot {
    pub fn system() -> Self {
        Self { prefix: PathBuf::from("/") }
    }

    pub fn at(directory: impl Into<PathBuf>) -> Self {
        Self { prefix: directory.into() }
    }

    fn real(&self, path: &str) -> PathBuf {
        self.prefix.join(path.trim_start_matches('/'))
    }
}

impl SysRoot for HostRoot {
    fn read_to_string(&self, path: &str) -> Result<String, ReadError> {
        let bytes = std::fs::read(self.real(path)).map_err(|e| ReadError::from_io(path, &e))?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    fn read_dir(&self, path: &str) -> Result<Vec<String>, ReadError> {
        let entries = std::fs::read_dir(self.real(path)).map_err(|e| ReadError::from_io(path, &e))?;
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| ReadError::from_io(path, &e))?;
            names.push(entry.file_name().to_string_lossy().into_owned());
        }
        names.sort();
        Ok(names)
    }

    fn read_link(&self, path: &str) -> Result<String, ReadError> {
        let target = std::fs::read_link(self.real(path)).map_err(|e| ReadError::from_io(path, &e))?;
        Ok(target.to_string_lossy().into_owned())
    }

    fn canonicalize(&self, path: &str) -> Result<String, ReadError> {
        let real = std::fs::canonicalize(self.real(path)).map_err(|e| ReadError::from_io(path, &e))?;
        let prefix = std::fs::canonicalize(&self.prefix).map_err(|e| ReadError::from_io("/", &e))?;
        let inside = real.strip_prefix(&prefix).unwrap_or(&real);
        Ok(format!("/{}", Path::new(inside).to_string_lossy().trim_start_matches('/')))
    }

    fn exists(&self, path: &str) -> bool {
        self.real(path).exists()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Entry {
    File(String),
    Link(String),
    /// Present, but unreadable without root.
    Denied,
}

/// A tree held in memory, for tests and for captured fixtures. Directories are
/// implied by the paths below them.
#[derive(Debug, Clone, Default)]
pub struct MemoryRoot {
    entries: BTreeMap<String, Entry>,
}

/// Deeper than any real sysfs chain. Past it the tree has a loop.
const MAX_LINK_HOPS: usize = 40;

impl MemoryRoot {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn file(&mut self, path: &str, content: &str) -> &mut Self {
        self.insert(path, Entry::File(content.to_owned()))
    }

    /// A symlink. A relative target is resolved from the link's own directory.
    pub fn link(&mut self, path: &str, target: &str) -> &mut Self {
        self.insert(path, Entry::Link(target.to_owned()))
    }

    /// A file that answers "permission denied", as root-only files do.
    pub fn deny(&mut self, path: &str) -> &mut Self {
        self.insert(path, Entry::Denied)
    }

    /// As on a real filesystem, a path that passes through a symlink creates
    /// the entry in the directory the link points to.
    fn insert(&mut self, path: &str, entry: Entry) -> &mut Self {
        let real = self.resolve(path, false).unwrap_or_else(|_| path.to_owned());
        self.entries.insert(real, entry);
        self
    }

    /// Removes one entry, or everything below a directory.
    pub fn remove(&mut self, path: &str) -> &mut Self {
        let below = format!("{path}/");
        self.entries.retain(|key, _| key != path && !key.starts_with(&below));
        self
    }

    fn is_dir(&self, path: &str) -> bool {
        let below = format!("{}/", path.trim_end_matches('/'));
        self.entries.range(below.clone()..).next().is_some_and(|(key, _)| key.starts_with(&below))
    }

    /// Follows links in every component, and in the last one when asked.
    fn resolve(&self, path: &str, follow_last: bool) -> Result<String, ReadError> {
        let mut pending: VecDeque<String> = path.split('/').map(str::to_owned).collect();
        let mut done: Vec<String> = Vec::new();
        let mut hops = 0;
        while let Some(part) = pending.pop_front() {
            match part.as_str() {
                "" | "." => continue,
                ".." => {
                    done.pop();
                    continue;
                }
                _ => done.push(part),
            }
            let here = format!("/{}", done.join("/"));
            let Some(Entry::Link(target)) = self.entries.get(&here) else { continue };
            if pending.is_empty() && !follow_last {
                continue;
            }
            hops += 1;
            if hops > MAX_LINK_HOPS {
                return Err(ReadError::Io { path: path.to_owned(), message: "symlink loop".to_owned() });
            }
            done.pop();
            if target.starts_with('/') {
                done.clear();
            }
            for part in target.split('/').rev() {
                pending.push_front(part.to_owned());
            }
        }
        Ok(format!("/{}", done.join("/")))
    }

    fn missing(path: &str) -> ReadError {
        ReadError::Missing { path: path.to_owned() }
    }
}

impl SysRoot for MemoryRoot {
    fn read_to_string(&self, path: &str) -> Result<String, ReadError> {
        let real = self.resolve(path, true)?;
        match self.entries.get(&real) {
            Some(Entry::File(content)) => Ok(content.clone()),
            Some(Entry::Denied) => Err(ReadError::PermissionDenied { path: path.to_owned() }),
            Some(Entry::Link(_)) => Err(Self::missing(path)),
            None if self.is_dir(&real) => {
                Err(ReadError::Io { path: path.to_owned(), message: "is a directory".to_owned() })
            }
            None => Err(Self::missing(path)),
        }
    }

    fn read_dir(&self, path: &str) -> Result<Vec<String>, ReadError> {
        let real = self.resolve(path, true)?;
        if matches!(self.entries.get(&real), Some(Entry::Denied)) {
            return Err(ReadError::PermissionDenied { path: path.to_owned() });
        }
        let below = format!("{}/", real.trim_end_matches('/'));
        let names: BTreeSet<String> = self
            .entries
            .range(below.clone()..)
            .take_while(|(key, _)| key.starts_with(&below))
            .filter_map(|(key, _)| key[below.len()..].split('/').next().map(str::to_owned))
            .collect();
        if names.is_empty() {
            return Err(Self::missing(path));
        }
        Ok(names.into_iter().collect())
    }

    fn read_link(&self, path: &str) -> Result<String, ReadError> {
        let real = self.resolve(path, false)?;
        match self.entries.get(&real) {
            Some(Entry::Link(target)) => Ok(target.clone()),
            Some(_) => Err(ReadError::Io { path: path.to_owned(), message: "not a symlink".to_owned() }),
            None if self.is_dir(&real) => {
                Err(ReadError::Io { path: path.to_owned(), message: "not a symlink".to_owned() })
            }
            None => Err(Self::missing(path)),
        }
    }

    fn canonicalize(&self, path: &str) -> Result<String, ReadError> {
        let real = self.resolve(path, true)?;
        if self.entries.contains_key(&real) || self.is_dir(&real) { Ok(real) } else { Err(Self::missing(path)) }
    }

    fn exists(&self, path: &str) -> bool {
        self.canonicalize(path).is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_root_follows_relative_and_absolute_links() {
        let mut root = MemoryRoot::new();
        root.file("/sys/devices/pci0/host/block/sda/size", "100\n")
            .link("/sys/block/sda", "../devices/pci0/host/block/sda")
            .link("/sys/devices/pci0/host/block/sda/device", "../../../host")
            .link("/abs", "/sys/block/sda");
        assert_eq!(root.read_u64("/sys/block/sda/size"), Ok(100));
        assert_eq!(root.read_u64("/abs/size"), Ok(100));
        assert_eq!(root.canonicalize("/sys/block/sda/device").unwrap(), "/sys/devices/pci0/host");
        assert_eq!(root.read_link("/sys/block/sda").unwrap(), "../devices/pci0/host/block/sda");
        assert_eq!(root.read_dir("/sys/block").unwrap(), vec!["sda"]);
        assert_eq!(root.read_dir("/sys/block/sda").unwrap(), vec!["device", "size"]);
        assert!(root.exists("/sys/block/sda/device"));
        assert!(!root.exists("/sys/block/sdb"));
    }

    #[test]
    fn outcomes_stay_distinct() {
        let mut root = MemoryRoot::new();
        root.deny("/etc/secret").file("/sys/x", "abc\n").link("/loop", "/loop");
        assert!(matches!(root.read_to_string("/etc/secret"), Err(ReadError::PermissionDenied { .. })));
        assert!(matches!(root.read_to_string("/etc/none"), Err(ReadError::Missing { .. })));
        assert!(matches!(root.read_u64("/sys/x"), Err(ReadError::Malformed { .. })));
        assert!(matches!(root.read_to_string("/loop"), Err(ReadError::Io { .. })));
        assert_eq!(root.read_optional("/etc/none"), Ok(None));
        assert!(root.read_optional("/etc/secret").is_err());
    }

    #[test]
    fn host_root_reads_a_directory_copy() {
        let dir = std::env::temp_dir().join(format!("dockhand-linux-root-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("proc/sys/kernel")).unwrap();
        std::fs::write(dir.join("proc/sys/kernel/osrelease"), "6.8.0\n").unwrap();
        let root = HostRoot::at(&dir);
        assert_eq!(root.read_trimmed("/proc/sys/kernel/osrelease").unwrap(), "6.8.0");
        assert_eq!(root.read_dir("/proc/sys").unwrap(), vec!["kernel"]);
        assert_eq!(root.canonicalize("/proc/sys/kernel").unwrap(), "/proc/sys/kernel");
        assert!(root.read_to_string("/proc/none").unwrap_err().is_missing());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
