//! Proxmox VE consumers. Registered storage, guests, and passed-through
//! devices join the inventory graph and block writes like any other consumer:
//! DH-18. Guest names, descriptions, and credentials have no field here, so
//! they cannot cross the root reader's socket or reach MCP: T-64.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PveUnreadable {
    /// Only root and www-data can read /etc/pve: S-5.
    NeedsRoot,
    /// /etc/pve exists but the cluster filesystem is not mounted. This is
    /// "unknown", never "no storage registered": T-55.
    ClusterFsNotMounted,
    ParseError(String),
}

impl PveUnreadable {
    pub fn explain(&self) -> String {
        match self {
            PveUnreadable::NeedsRoot => "Only root can read the Proxmox configuration under /etc/pve.".to_owned(),
            PveUnreadable::ClusterFsNotMounted => {
                "/etc/pve is not the mounted Proxmox cluster filesystem, so registrations are unknown.".to_owned()
            }
            PveUnreadable::ParseError(what) => format!("The Proxmox configuration could not be parsed: {what}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PveView {
    NotProxmox,
    /// Inventory and guidance still work. Every write is blocked: DH-17.
    Unreadable(PveUnreadable),
    Read(PveConfig),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PveConfig {
    pub storages: Vec<PveStorage>,
    pub guests: Vec<PveGuest>,
    /// Filesystem UUIDs from /etc/kernel/proxmox-boot-uuids. These partitions
    /// are not normally mounted, so a search of mounts would miss them: S-12.
    pub boot_uuids: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PveStorageKind {
    /// Uses its dataset and everything below it.
    ZfsPool {
        dataset: String,
    },
    /// Uses the dataset or filesystem that holds its path.
    Dir {
        path: String,
    },
    Lvm {
        vg: String,
    },
    LvmThin {
        vg: String,
    },
    /// Shown as an unknown local consumer when it resolves to a local device.
    Other {
        kind: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PveStorage {
    pub name: String,
    pub kind: PveStorageKind,
    /// Proxmox skips disabled storage: S-6.
    pub enabled: bool,
    pub content: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuestKind {
    Vm,
    Container,
}

impl GuestKind {
    pub fn label(self) -> &'static str {
        match self {
            GuestKind::Vm => "VM",
            GuestKind::Container => "CT",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuestVolume {
    pub storage: String,
    /// Such as `vm-102-disk-0` or `subvol-101-disk-0`.
    pub volume: String,
}

/// One guest on this node. A stopped guest is still a consumer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PveGuest {
    pub vmid: u32,
    pub kind: GuestKind,
    pub running: bool,
    pub volumes: Vec<GuestVolume>,
    /// Disks passed to a VM by path, and devices given to a container.
    pub device_paths: Vec<String>,
    /// PCI addresses passed to a VM, directly or through a named mapping.
    /// While the VM is stopped the drive behind one can look blank: S-14.
    pub pci_addresses: Vec<String>,
    /// Host paths mounted into a container.
    pub bind_mounts: Vec<String>,
}

impl PveGuest {
    /// `VM 102` or `CT 101`. Guest numbers only, never names.
    pub fn label(&self) -> String {
        format!("{} {}", self.kind.label(), self.vmid)
    }
}

impl PveStorage {
    /// The exact line Dockhand displays and never runs: DH-19.
    pub fn registration_argv(name: &str, dataset: &str) -> Vec<String> {
        // Proxmox reads the mountpoint from the dataset (S-10), so the line
        // does not repeat it.
        ["pvesm", "add", "zfspool", name, "--pool", dataset, "--content", "images,rootdir"].map(str::to_owned).to_vec()
    }

    pub fn disable_argv(&self) -> Vec<String> {
        ["pvesm", "set", &self.name, "--disable", "1"].map(str::to_owned).to_vec()
    }

    pub fn enable_argv(&self) -> Vec<String> {
        ["pvesm", "set", &self.name, "--disable", "0"].map(str::to_owned).to_vec()
    }

    pub fn remove_argv(&self) -> Vec<String> {
        ["pvesm", "remove", &self.name].map(str::to_owned).to_vec()
    }

    /// Whether this storage is backed by `dataset` or something below or above
    /// it in the same pool tree.
    pub fn uses_dataset(&self, dataset: &str) -> bool {
        match &self.kind {
            PveStorageKind::ZfsPool { dataset: mine } => {
                mine == dataset || mine.starts_with(&format!("{dataset}/")) || dataset.starts_with(&format!("{mine}/"))
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_line_names_the_child_dataset() {
        let line = PveStorage::registration_argv("tank-guests", "tank/guests").join(" ");
        assert_eq!(line, "pvesm add zfspool tank-guests --pool tank/guests --content images,rootdir");
    }

    #[test]
    fn storage_uses_its_dataset_and_everything_around_it() {
        let s = PveStorage {
            name: "tank-guests".into(),
            kind: PveStorageKind::ZfsPool { dataset: "tank/guests".into() },
            enabled: true,
            content: vec![],
        };
        assert!(s.uses_dataset("tank"));
        assert!(s.uses_dataset("tank/guests/vm-102-disk-0"));
        assert!(!s.uses_dataset("tank2"));
        assert!(!s.uses_dataset("tank/guestsx"));
    }
}
