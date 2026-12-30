//! `/etc/pve/storage.cfg`: section headers `type: name` followed by indented
//! `key value` lines. The layout is as written by the stand-in capture and as
//! read in pve-storage; it has not been observed on Proxmox VE.
use crate::{NodeName, ParseReason, PveParseError, printable, valid_name};
use dockhand_core::pve::{PveStorage, PveStorageKind};

const FILE: &str = "storage.cfg";

/// The parser for the storage registration file.
pub struct StorageCfg;

/// One section while its lines are still arriving. Only the keys Dockhand
/// needs have a slot. Everything else, including `server`, `share`,
/// `username`, and `password`, is dropped as it is read and never stored
/// (T-64).
struct Pending {
    line: usize,
    kind: String,
    name: String,
    pool: Option<String>,
    path: Option<String>,
    vgname: Option<String>,
    content: Option<Vec<String>>,
    enabled: Option<bool>,
    nodes: Option<Vec<String>>,
}

impl StorageCfg {
    /// The registrations that apply to `node`. An entry restricted to other
    /// nodes is not a local consumer and is left out.
    pub fn parse(text: &str, node: &NodeName) -> Result<Vec<PveStorage>, PveParseError> {
        let mut out = Vec::new();
        let mut pending: Option<Pending> = None;
        for (index, raw) in text.lines().enumerate() {
            let line = index + 1;
            let err = |reason| PveParseError::new(FILE, line, reason);
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            if raw.starts_with([' ', '\t']) {
                let section = pending.as_mut().ok_or_else(|| err(ParseReason::PropertyOutsideSection))?;
                let (key, value) = match trimmed.split_once(char::is_whitespace) {
                    Some((key, value)) => (key, value.trim()),
                    None => (trimmed, ""),
                };
                section.set(key, value).map_err(err)?;
                continue;
            }
            let (kind, name) = trimmed.split_once(':').ok_or_else(|| err(ParseReason::UnrecognizedLine))?;
            let name = name.trim();
            if !valid_name(kind) || !valid_name(name) {
                return Err(err(ParseReason::InvalidName));
            }
            if let Some(done) = pending.replace(Pending::new(line, kind, name)) {
                out.extend(done.finish(node)?);
            }
        }
        if let Some(done) = pending {
            out.extend(done.finish(node)?);
        }
        Ok(out)
    }

    /// Proxmox supplies this entry itself when the file has no `local`
    /// section: S-16. The source fixes the path; the content list is not
    /// recorded in S-16, so it is left empty rather than guessed.
    pub fn builtin_local() -> PveStorage {
        PveStorage {
            name: "local".to_owned(),
            kind: PveStorageKind::Dir { path: "/var/lib/vz".to_owned() },
            enabled: true,
            content: Vec::new(),
        }
    }
}

impl Pending {
    fn new(line: usize, kind: &str, name: &str) -> Self {
        Self {
            line,
            kind: kind.to_owned(),
            name: name.to_owned(),
            pool: None,
            path: None,
            vgname: None,
            content: None,
            enabled: None,
            nodes: None,
        }
    }

    fn set(&mut self, key: &str, value: &str) -> Result<(), ParseReason> {
        fn put<T>(slot: &mut Option<T>, value: T) -> Result<(), ParseReason> {
            match slot.replace(value) {
                Some(_) => Err(ParseReason::DuplicateKey),
                None => Ok(()),
            }
        }
        fn text(value: &str) -> Result<String, ParseReason> {
            if value.is_empty() {
                return Err(ParseReason::InvalidValue);
            }
            if !printable(value) {
                return Err(ParseReason::ControlCharacter);
            }
            Ok(value.to_owned())
        }
        fn list(value: &str) -> Result<Vec<String>, ParseReason> {
            value.split(',').map(|item| text(item.trim())).collect()
        }
        match key {
            "pool" => put(&mut self.pool, text(value)?),
            "path" => put(&mut self.path, text(value)?),
            "vgname" => put(&mut self.vgname, text(value)?),
            "content" => put(&mut self.content, list(value)?),
            "nodes" => put(&mut self.nodes, list(value)?),
            // Proxmox skips disabled storage (S-6), so a wrong "disabled"
            // would lift a block. Only an explicit true value disables.
            "disable" => put(
                &mut self.enabled,
                match value {
                    "1" | "yes" | "true" | "on" => false,
                    "0" | "no" | "false" | "off" => true,
                    _ => return Err(ParseReason::InvalidValue),
                },
            ),
            _ => Ok(()),
        }
    }

    fn finish(self, node: &NodeName) -> Result<Option<PveStorage>, PveParseError> {
        let missing = || PveParseError::new(FILE, self.line, ParseReason::MissingKey);
        let kind = match self.kind.as_str() {
            "zfspool" => PveStorageKind::ZfsPool { dataset: self.pool.ok_or_else(missing)? },
            "dir" => PveStorageKind::Dir { path: self.path.ok_or_else(missing)? },
            "lvm" => PveStorageKind::Lvm { vg: self.vgname.ok_or_else(missing)? },
            "lvmthin" => PveStorageKind::LvmThin { vg: self.vgname.ok_or_else(missing)? },
            _ => PveStorageKind::Other { kind: self.kind },
        };
        if let Some(nodes) = &self.nodes
            && !nodes.iter().any(|candidate| node.matches(candidate))
        {
            return Ok(None);
        }
        Ok(Some(PveStorage {
            name: self.name,
            kind,
            enabled: self.enabled.unwrap_or(true),
            content: self.content.unwrap_or_default(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node() -> NodeName {
        NodeName::Known("pve1".to_owned())
    }

    #[test]
    fn kinds_keys_and_disable() {
        let text = "dir: local\n\tpath /var/lib/vz\n\tcontent iso, backup\n\n# note\nzfspool: tank-guests\n\tpool tank/guests\n\tdisable 1\n\
                    lvm: slow\n\tvgname vg0\nlvmthin: fast\n\tvgname pve\n\tthinpool data\n\tdisable 0\npbs: backup\n\tdatastore x\n";
        let got = StorageCfg::parse(text, &node()).unwrap();
        assert_eq!(got.len(), 5);
        assert_eq!(got[0].kind, PveStorageKind::Dir { path: "/var/lib/vz".into() });
        assert_eq!(got[0].content, ["iso", "backup"]);
        assert_eq!(got[1].kind, PveStorageKind::ZfsPool { dataset: "tank/guests".into() });
        assert!(!got[1].enabled);
        assert_eq!(got[2].kind, PveStorageKind::Lvm { vg: "vg0".into() });
        assert_eq!(got[3].kind, PveStorageKind::LvmThin { vg: "pve".into() });
        assert!(got[3].enabled);
        assert_eq!(got[4].kind, PveStorageKind::Other { kind: "pbs".into() });
    }

    #[test]
    fn nodes_restriction_decides_whether_the_entry_is_local() {
        let text = "zfspool: here\n\tpool a\n\tnodes pve2,pve1\nzfspool: there\n\tpool b\n\tnodes pve2\n";
        let names = |node: &NodeName| -> Vec<String> {
            StorageCfg::parse(text, node).unwrap().into_iter().map(|s| s.name).collect()
        };
        assert_eq!(names(&node()), ["here"]);
        // A masked node name cannot rule anything out, so both stay.
        assert_eq!(names(&NodeName::Masked), ["here", "there"]);
    }

    #[test]
    fn malformed_input_is_a_typed_error_without_file_text() {
        let cases = [
            ("\tpool tank\n", 1, ParseReason::PropertyOutsideSection),
            ("zfspool: tank\n", 1, ParseReason::MissingKey),
            ("dir: a\n\tpath /a\nSECRETLINE\n", 3, ParseReason::UnrecognizedLine),
            ("dir: bad name\n", 1, ParseReason::InvalidName),
            ("dir: a\n\tpath /a\n\tpath /b\n", 3, ParseReason::DuplicateKey),
            ("dir: a\n\tpath /a\n\tdisable SECRETMAYBE\n", 3, ParseReason::InvalidValue),
            ("dir: a\n\tpath /a\x1b[2J\n", 2, ParseReason::ControlCharacter),
        ];
        for (text, line, reason) in cases {
            let error = StorageCfg::parse(text, &node()).unwrap_err();
            assert_eq!((error.line, error.reason), (line, reason), "{text:?}");
            assert!(!error.to_string().contains("SECRET"));
        }
    }
}
