//! Host identity facts other crates build `Host` from (spec section 6).
use crate::root::{ReadError, SysRoot};
use std::collections::BTreeMap;

/// The fields of os-release that diagnosis uses, plus everything else as read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OsRelease {
    pub id: Option<String>,
    pub id_like: Vec<String>,
    pub version_id: Option<String>,
    pub version_codename: Option<String>,
    pub name: Option<String>,
    pub pretty_name: Option<String>,
    pub fields: BTreeMap<String, String>,
}

impl OsRelease {
    /// /etc/os-release, then /usr/lib/os-release, as os-release(5) orders them.
    pub fn read(root: &dyn SysRoot) -> Result<Self, ReadError> {
        match root.read_to_string("/etc/os-release") {
            Err(error) if error.is_missing() => root.read_to_string("/usr/lib/os-release").map(|t| Self::parse(&t)),
            other => other.map(|text| Self::parse(&text)),
        }
    }

    /// Shell-style `KEY=value` lines. Quotes are removed and backslash
    /// escapes inside them are resolved. Lines that are not assignments are skipped.
    pub fn parse(text: &str) -> Self {
        let mut fields = BTreeMap::new();
        for line in text.lines().map(str::trim).filter(|l| !l.starts_with('#')) {
            let Some((key, value)) = line.split_once('=') else { continue };
            let value = value.trim();
            let quoted = ['"', '\''].iter().find_map(|q| value.strip_prefix(*q)?.strip_suffix(*q));
            let mut plain = String::new();
            let mut chars = quoted.unwrap_or(value).chars();
            while let Some(c) = chars.next() {
                plain.push(if c == '\\' { chars.next().unwrap_or('\\') } else { c });
            }
            fields.insert(key.trim().to_owned(), plain);
        }
        let get = |key: &str| fields.get(key).filter(|v| !v.is_empty()).cloned();
        Self {
            id: get("ID"),
            id_like: get("ID_LIKE").map(|v| v.split_whitespace().map(str::to_owned).collect()).unwrap_or_default(),
            version_id: get("VERSION_ID"),
            version_codename: get("VERSION_CODENAME"),
            name: get("NAME"),
            pretty_name: get("PRETTY_NAME"),
            fields,
        }
    }
}

/// Whether the kernel's MD driver is present, from /proc/mdstat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MdPersonalities {
    /// The personalities line names at least one level, such as `raid1`.
    Listed(Vec<String>),
    /// md_mod is loaded but no RAID level module is.
    NoneListed,
    /// /proc/mdstat does not exist: md_mod is not loaded.
    MdstatAbsent,
}

impl MdPersonalities {
    pub fn parse(mdstat: &str) -> Self {
        let line = mdstat.lines().find_map(|l| l.strip_prefix("Personalities :")).unwrap_or("");
        let names: Vec<String> =
            line.split_whitespace().map(|w| w.trim_matches(|c| c == '[' || c == ']').to_owned()).collect();
        if names.is_empty() { MdPersonalities::NoneListed } else { MdPersonalities::Listed(names) }
    }

    pub fn read(root: &dyn SysRoot) -> Result<Self, ReadError> {
        match root.read_to_string("/proc/mdstat") {
            Ok(text) => Ok(Self::parse(&text)),
            Err(error) if error.is_missing() => Ok(MdPersonalities::MdstatAbsent),
            Err(error) => Err(error),
        }
    }
}

/// What this process can learn about the host and itself without privileges.
/// Each field keeps its own outcome, so "unreadable" is never shown as "absent".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostFacts {
    pub os_release: Result<OsRelease, ReadError>,
    pub kernel_release: Result<String, ReadError>,
    pub hostname: Result<String, ReadError>,
    pub effective_uid: Result<u32, ReadError>,
    pub md_personalities: Result<MdPersonalities, ReadError>,
}

impl HostFacts {
    pub fn read(root: &dyn SysRoot) -> Self {
        Self {
            os_release: OsRelease::read(root),
            kernel_release: root.read_trimmed("/proc/sys/kernel/osrelease"),
            hostname: root.read_trimmed("/proc/sys/kernel/hostname"),
            effective_uid: Self::effective_uid(root),
            md_personalities: MdPersonalities::read(root),
        }
    }

    /// The `Uid:` line of /proc/self/status lists real, effective, saved, and
    /// filesystem IDs. Reading it needs no system call binding.
    fn effective_uid(root: &dyn SysRoot) -> Result<u32, ReadError> {
        let path = "/proc/self/status";
        let text = root.read_to_string(path)?;
        let line = text.lines().find_map(|l| l.strip_prefix("Uid:"));
        let effective = line.and_then(|l| l.split_whitespace().nth(1)).and_then(|uid| uid.parse().ok());
        effective.ok_or_else(|| ReadError::malformed(path, "no Uid line"))
    }

    pub fn is_root(&self) -> bool {
        self.effective_uid == Ok(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::root::MemoryRoot;

    #[test]
    fn os_release_falls_back_and_unquotes() {
        let mut root = MemoryRoot::new();
        root.file(
            "/usr/lib/os-release",
            "# comment\nNAME=\"Debian GNU/Linux\"\nID=debian\nVERSION_ID='13'\nnot a line\n",
        );
        let os = OsRelease::read(&root).unwrap();
        assert_eq!((os.id.as_deref(), os.version_id.as_deref()), (Some("debian"), Some("13")));
        assert_eq!(os.name.as_deref(), Some("Debian GNU/Linux"));
        root.file("/etc/os-release", "ID=ubuntu\nID_LIKE=\"debian other\"\nPRETTY_NAME=\"A \\\"B\\\"\"\n");
        let os = OsRelease::read(&root).unwrap();
        assert_eq!(os.id.as_deref(), Some("ubuntu"));
        assert_eq!(os.id_like, vec!["debian", "other"]);
        assert_eq!(os.pretty_name.as_deref(), Some("A \"B\""));
        root.deny("/etc/os-release");
        assert!(matches!(OsRelease::read(&root), Err(ReadError::PermissionDenied { .. })));
    }

    #[test]
    fn host_facts_keep_each_outcome() {
        let mut root = MemoryRoot::new();
        root.file("/proc/sys/kernel/osrelease", "6.8.0-163-generic\n")
            .file("/proc/sys/kernel/hostname", "lab\n")
            .file("/proc/self/status", "Name:\tx\nUid:\t1001\t0\t1001\t1001\nGid:\t5\t5\t5\t5\n")
            .file("/proc/mdstat", "Personalities : [raid0] [raid1] \nunused devices: <none>\n");
        let facts = HostFacts::read(&root);
        assert_eq!(facts.kernel_release.as_deref(), Ok("6.8.0-163-generic"));
        assert_eq!(facts.hostname.as_deref(), Ok("lab"));
        assert!(facts.is_root(), "the effective ID is the second number");
        assert_eq!(facts.md_personalities, Ok(MdPersonalities::Listed(vec!["raid0".into(), "raid1".into()])));
        assert!(facts.os_release.as_ref().unwrap_err().is_missing());
        assert_eq!(MdPersonalities::parse("Personalities : \nunused devices: <none>\n"), MdPersonalities::NoneListed);
        root.remove("/proc/mdstat");
        assert_eq!(MdPersonalities::read(&root), Ok(MdPersonalities::MdstatAbsent));
    }
}
