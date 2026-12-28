//! Deciding the `PveView` from what the root reader gathered, and the boot
//! partition list. The reader does the reading; the decision is pure, so the
//! rules of section 16 can be tested without a Proxmox host.
use crate::{GuestConfig, NodeName, ParseReason, PciMappings, PveParseError, StorageCfg};
use dockhand_core::pve::{GuestKind, PveConfig, PveUnreadable, PveView};
use std::collections::BTreeSet;

/// Whether the host is Proxmox VE, judged by the caller from the installed
/// `pve-manager` package (section 16, "Recognizing the host").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProductEvidence {
    ProxmoxVe,
    NotProxmoxVe,
}

/// Whether `/etc/pve` is the mounted cluster filesystem. When the service is
/// down the directory looks empty, and empty is not "nothing registered":
/// T-55.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClusterFs {
    Mounted,
    NotMounted,
}

impl ClusterFs {
    const MOUNT_POINT: &str = "/etc/pve";

    /// From the text of `/proc/self/mountinfo`. The cluster filesystem is a
    /// FUSE mount (pve-cluster's pmxcfs, S-5); its exact type string has not
    /// been observed, so `fuse` and `fuse.<anything>` both count. The last
    /// mount on the path is the visible one.
    pub fn from_mountinfo(text: &str) -> Self {
        let mut found = ClusterFs::NotMounted;
        for line in text.lines() {
            let Some((before, after)) = line.split_once(" - ") else { continue };
            if before.split(' ').nth(4) == Some(Self::MOUNT_POINT) {
                found = Self::from_fs_type(after.split(' ').next().unwrap_or(""));
            }
        }
        found
    }

    /// From a filesystem type name, such as the one `stat -f` prints in the
    /// capture.
    pub fn from_fs_type(fs_type: &str) -> Self {
        let fs_type = fs_type.trim();
        if fs_type == "fuse" || fs_type.starts_with("fuse.") || fs_type == "fuseblk" {
            ClusterFs::Mounted
        } else {
            ClusterFs::NotMounted
        }
    }
}

/// The outcome of reading one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileRead {
    Text(String),
    Absent,
    /// Only root and www-data can read /etc/pve: S-5.
    PermissionDenied,
}

/// One guest definition found on this node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuestFile {
    pub vmid: u32,
    pub kind: GuestKind,
    pub read: FileRead,
}

/// Everything the decision needs, gathered by the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PveEvidence {
    pub product: ProductEvidence,
    pub cluster_fs: ClusterFs,
    pub node: NodeName,
    /// `/etc/pve/storage.cfg`.
    pub storage_cfg: FileRead,
    /// `/etc/pve/mapping/pci.cfg`.
    pub pci_mappings: FileRead,
    pub guests: Vec<GuestFile>,
    /// `/etc/kernel/proxmox-boot-uuids`.
    pub boot_uuids: FileRead,
    /// Guest numbers found running. Run state is not in the configuration.
    pub running: BTreeSet<u32>,
}

impl PveEvidence {
    /// Doubt always resolves toward the stricter rule (section 16): anything
    /// short of a complete, parsed read is `Unreadable`, which blocks every
    /// write (DH-17).
    pub fn decide(&self) -> PveView {
        if self.product == ProductEvidence::NotProxmoxVe {
            return PveView::NotProxmox;
        }
        // Checked before the files: without the mount their absence means
        // nothing (T-55).
        if self.cluster_fs == ClusterFs::NotMounted {
            return PveView::Unreadable(PveUnreadable::ClusterFsNotMounted);
        }
        let files = [&self.storage_cfg, &self.pci_mappings, &self.boot_uuids];
        if files
            .into_iter()
            .chain(self.guests.iter().map(|guest| &guest.read))
            .any(|read| *read == FileRead::PermissionDenied)
        {
            return PveView::Unreadable(PveUnreadable::NeedsRoot);
        }
        match self.parse() {
            Ok(config) => PveView::Read(config),
            // The error names a file, a line, and a reason, never file text.
            Err(error) => PveView::Unreadable(PveUnreadable::ParseError(error.to_string())),
        }
    }

    fn parse(&self) -> Result<PveConfig, PveParseError> {
        let mut storages = match &self.storage_cfg {
            FileRead::Text(text) => StorageCfg::parse(text, &self.node)?,
            _ => Vec::new(),
        };
        // Mounted but no file, or no `local` section: Proxmox assumes its
        // built-in directory storage (S-16).
        if !storages.iter().any(|storage| storage.name == "local") {
            storages.insert(0, StorageCfg::builtin_local());
        }
        let mappings = match &self.pci_mappings {
            FileRead::Text(text) => PciMappings::parse(text, &self.node)?,
            _ => PciMappings::default(),
        };
        let mut guests = Vec::new();
        for file in &self.guests {
            let FileRead::Text(text) = &file.read else {
                // Listed, then gone. It may have moved to another node, but
                // that is a guess, and the next refresh will settle it.
                let label = GuestConfig::file_label(file.kind, file.vmid);
                return Err(PveParseError::new(&label, 0, ParseReason::FileVanished));
            };
            let config = match file.kind {
                GuestKind::Vm => GuestConfig::parse_vm(file.vmid, text, &mappings)?,
                GuestKind::Container => GuestConfig::parse_container(file.vmid, text)?,
            };
            guests.push(config.into_guest(&self.running));
        }
        guests.sort_by_key(|guest| guest.vmid);
        let boot_uuids = match &self.boot_uuids {
            FileRead::Text(text) => BootUuids::parse(text)?,
            // No list: the host does not use Proxmox's boot tool (S-12).
            _ => Vec::new(),
        };
        Ok(PveConfig { storages, guests, boot_uuids })
    }
}

/// `/etc/kernel/proxmox-boot-uuids`: one filesystem UUID per line. These
/// partitions are not kept mounted, so the list is the only way to protect
/// them: S-12.
pub struct BootUuids;

impl BootUuids {
    pub fn parse(text: &str) -> Result<Vec<String>, PveParseError> {
        let mut out = Vec::new();
        for (index, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            // FAT serials (`ABCD-1234`) and full UUIDs are hex and dashes.
            if !line.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
                return Err(PveParseError::new("proxmox-boot-uuids", index + 1, ParseReason::InvalidBootUuid));
            }
            if !out.iter().any(|known| known == line) {
                out.push(line.to_owned());
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dockhand_core::pve::PveStorageKind;

    fn evidence() -> PveEvidence {
        PveEvidence {
            product: ProductEvidence::ProxmoxVe,
            cluster_fs: ClusterFs::Mounted,
            node: NodeName::Known("pve1".into()),
            storage_cfg: FileRead::Text("zfspool: tank-guests\n\tpool tank/guests\n".into()),
            pci_mappings: FileRead::Absent,
            guests: vec![GuestFile {
                vmid: 102,
                kind: GuestKind::Vm,
                read: FileRead::Text("scsi0: tank-guests:vm-102-disk-0\n".into()),
            }],
            boot_uuids: FileRead::Text("ABCD-1234\n\n6f0e1c2a-0000-4000-8000-0123456789ab\nABCD-1234\n".into()),
            running: BTreeSet::from([102]),
        }
    }

    #[test]
    fn a_complete_read_yields_the_configuration() {
        let PveView::Read(config) = evidence().decide() else { panic!("expected a read") };
        let names: Vec<&str> = config.storages.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["local", "tank-guests"], "S-16: no local section, so the built-in one is added");
        assert!(config.guests[0].running);
        assert_eq!(config.boot_uuids, ["ABCD-1234", "6f0e1c2a-0000-4000-8000-0123456789ab"]);
    }

    #[test]
    fn not_proxmox_wins_over_everything() {
        let e = PveEvidence { product: ProductEvidence::NotProxmoxVe, cluster_fs: ClusterFs::NotMounted, ..evidence() };
        assert_eq!(e.decide(), PveView::NotProxmox);
    }

    /// T-55: an unmounted /etc/pve is unknown, even when it looks empty and
    /// even when stale files can be read from the directory underneath.
    #[test]
    fn t55_unmounted_cluster_fs_is_unknown_never_empty() {
        let unknown = PveView::Unreadable(PveUnreadable::ClusterFsNotMounted);
        let empty = PveEvidence {
            cluster_fs: ClusterFs::NotMounted,
            storage_cfg: FileRead::Absent,
            guests: vec![],
            ..evidence()
        };
        assert_eq!(empty.decide(), unknown);
        assert_eq!(PveEvidence { cluster_fs: ClusterFs::NotMounted, ..evidence() }.decide(), unknown);
    }

    #[test]
    fn mounted_without_a_storage_file_is_the_builtin_local_only() {
        let e = PveEvidence { storage_cfg: FileRead::Absent, guests: vec![], ..evidence() };
        let PveView::Read(config) = e.decide() else { panic!("expected a read") };
        assert_eq!(config.storages.len(), 1);
        assert_eq!(config.storages[0].name, "local");
        assert_eq!(config.storages[0].kind, PveStorageKind::Dir { path: "/var/lib/vz".into() });
    }

    #[test]
    fn permission_denied_anywhere_needs_root() {
        let needs_root = PveView::Unreadable(PveUnreadable::NeedsRoot);
        assert_eq!(PveEvidence { storage_cfg: FileRead::PermissionDenied, ..evidence() }.decide(), needs_root);
        let mut e = evidence();
        e.guests[0].read = FileRead::PermissionDenied;
        assert_eq!(e.decide(), needs_root);
    }

    #[test]
    fn parse_failures_and_vanished_files_are_unreadable_without_file_text() {
        let mut e = evidence();
        e.guests[0].read = FileRead::Text("name: SECRETNAME\nscsi0: SECRETJUNK\n".into());
        let PveView::Unreadable(PveUnreadable::ParseError(what)) = e.decide() else { panic!("expected a parse error") };
        assert_eq!(what, "qemu-server/102.conf line 2: InvalidValue");
        e.guests[0].read = FileRead::Absent;
        assert!(matches!(e.decide(), PveView::Unreadable(PveUnreadable::ParseError(_))));
        let bad_uuid = PveEvidence { boot_uuids: FileRead::Text("not a uuid\n".into()), ..evidence() };
        assert!(matches!(bad_uuid.decide(), PveView::Unreadable(PveUnreadable::ParseError(_))));
    }

    #[test]
    fn mountinfo_decides_the_cluster_filesystem() {
        let root = "29 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw\n";
        let fuse = "512 29 0:48 / /etc/pve rw,nosuid,nodev,relatime shared:280 - fuse /dev/fuse rw,user_id=0\n";
        let over = "600 512 0:50 / /etc/pve rw - tmpfs tmpfs rw\n";
        assert_eq!(ClusterFs::from_mountinfo(root), ClusterFs::NotMounted);
        assert_eq!(ClusterFs::from_mountinfo(&format!("{root}{fuse}")), ClusterFs::Mounted);
        assert_eq!(ClusterFs::from_mountinfo(&format!("{root}{fuse}{over}")), ClusterFs::NotMounted);
        assert_eq!(ClusterFs::from_mountinfo("garbage\n\n - \n"), ClusterFs::NotMounted);
        assert_eq!(ClusterFs::from_fs_type("ext2/ext3"), ClusterFs::NotMounted);
    }
}
