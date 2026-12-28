//! Stable identity. A disk is named by what it is (WWN or namespace ID, and
//! serial), never by its kernel name, which changes when the kernel renumbers
//! drives (DH-21, execution contract step 1).
use crate::sysfs::BlockNode;
use crate::udev::UdevRecord;
use dockhand_core::ids::{DiskId, PartId};
use dockhand_core::inventory::Transport;

/// What an identity was built from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdentityBasis {
    WwnAndSerial,
    WwnOnly,
    SerialOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmbiguityReason {
    /// The device reports neither a WWN, a namespace ID, nor a serial.
    NoWwnOrSerial,
    /// Another disk on this host produced the same identity.
    SharedWithAnotherDisk,
}

/// A disk's identity, with ambiguity explicit. A caller must refuse to write
/// to an `Ambiguous` disk: nothing proves it is the same disk next time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiskIdentity {
    Stable { id: DiskId, basis: IdentityBasis },
    Ambiguous { id: DiskId, reason: AmbiguityReason },
}

impl DiskIdentity {
    /// Builds the identity from a WWN (or NVMe namespace ID) and a serial.
    /// `topology` is the hardware path, used only to tell ambiguous disks
    /// apart within one inventory.
    pub fn build(wwn: Option<&str>, serial: Option<&str>, topology: &str) -> Self {
        let clean = |text: &str| text.split_whitespace().collect::<Vec<_>>().join("_");
        let wwn = wwn.map(clean).filter(|w| !w.is_empty());
        let serial = serial.map(clean).filter(|s| !s.is_empty());
        match (wwn, serial) {
            (Some(wwn), Some(serial)) => {
                DiskIdentity::Stable { id: DiskId(format!("{wwn}+{serial}")), basis: IdentityBasis::WwnAndSerial }
            }
            (Some(wwn), None) => DiskIdentity::Stable { id: DiskId(wwn), basis: IdentityBasis::WwnOnly },
            (None, Some(serial)) => {
                DiskIdentity::Stable { id: DiskId(format!("serial.{serial}")), basis: IdentityBasis::SerialOnly }
            }
            (None, None) => DiskIdentity::Ambiguous {
                id: DiskId(format!("ambiguous.{topology}")),
                reason: AmbiguityReason::NoWwnOrSerial,
            },
        }
    }

    pub fn id(&self) -> &DiskId {
        match self {
            DiskIdentity::Stable { id, .. } | DiskIdentity::Ambiguous { id, .. } => id,
        }
    }

    pub fn is_ambiguous(&self) -> bool {
        matches!(self, DiskIdentity::Ambiguous { .. })
    }

    /// The same identity, downgraded because another disk shares it.
    pub fn shared(&self) -> Self {
        DiskIdentity::Ambiguous { id: self.id().clone(), reason: AmbiguityReason::SharedWithAnotherDisk }
    }

    /// A partition is its disk plus its number, matching the `-partN` suffix
    /// of the stable path.
    pub fn partition(&self, number: u32) -> PartId {
        PartId(format!("{}-part{number}", self.id()))
    }
}

/// Whether the path shown in plans is stable across reboots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StablePathKind {
    ById,
    /// udev offered no by-id link, so only `/dev/<kname>` exists. Not stable.
    KernelNameOnly,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StablePath {
    pub path: String,
    pub kind: StablePathKind,
}

impl StablePath {
    /// Chooses among udev's by-id links: world-wide names first, then the
    /// names built from model and serial, in a fixed order so the choice does
    /// not depend on udev's link order.
    pub fn choose(udev: &UdevRecord, kname: &str) -> Self {
        // udev 255 adds the namespace number to ID_SERIAL and udev 249 does
        // not. `nvme-<ID_SERIAL>` exists on both and names one namespace.
        let nvme_serial = udev.property("ID_SERIAL").map(|serial| format!("nvme-{serial}"));
        let rank = |link: &str| -> u8 {
            match link {
                l if l.starts_with("nvme-eui.") => 0,
                l if l.starts_with("wwn-") => 1,
                l if Some(l) == nvme_serial.as_deref() => 2,
                l if l.starts_with("nvme-") && !l.starts_with("nvme-nvme.") => 3,
                l if l.starts_with("nvme-") => 4,
                l if l.starts_with("ata-") => 5,
                l if l.starts_with("scsi-") => 6,
                l if l.starts_with("usb-") => 7,
                l if l.starts_with("virtio-") => 8,
                _ => 9,
            }
        };
        match udev.by_id_links().min_by_key(|link| (rank(link), link.len(), *link)) {
            Some(link) => Self { path: format!("/dev/disk/by-id/{link}"), kind: StablePathKind::ById },
            None => Self { path: format!("/dev/{kname}"), kind: StablePathKind::KernelNameOnly },
        }
    }
}

/// The identifying facts of one whole disk, gathered from sysfs and udev.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskFacts {
    pub model: String,
    pub serial: String,
    pub wwn: Option<String>,
    pub transport: Transport,
    pub pci_address: Option<String>,
    pub identity: DiskIdentity,
    pub stable_path: StablePath,
}

impl DiskFacts {
    /// `device_path` is the resolved `device` link of the disk, when it has one.
    pub fn gather(
        root: &dyn crate::root::SysRoot,
        node: &BlockNode,
        udev: &UdevRecord,
        device_path: Option<&str>,
    ) -> Self {
        let owned = |text: &str| text.to_owned();
        // sysfs has the model as the device reports it. udev's copy is mangled.
        let model = node
            .attribute(root, "device/model")
            .or_else(|| udev.property("ID_MODEL").map(|m| m.replace('_', " ")))
            .unwrap_or_default();
        // The kernel's own answer first, so that the identity does not change
        // with the udev version. SCSI disks have no serial in sysfs.
        let serial = node
            .attribute(root, "device/serial")
            .or_else(|| node.attribute(root, "serial"))
            .or_else(|| udev.property("ID_SERIAL_SHORT").map(owned))
            .or_else(|| udev.property("ID_SCSI_SERIAL").map(owned))
            .or_else(|| udev.property("ID_SERIAL").map(owned));
        // `wwid` on the disk is the NVMe namespace ID (EUI, NGUID, or UUID).
        // On SCSI it sits on the device and may be only a vendor string.
        let wwn = node
            .attribute(root, "wwid")
            .or_else(|| udev.property("ID_WWN").map(owned))
            .or_else(|| node.attribute(root, "device/wwid").filter(|w| w.starts_with("naa.") || w.starts_with("eui.")));
        let topology = device_path.unwrap_or("unknown");
        Self {
            identity: DiskIdentity::build(wwn.as_deref(), serial.as_deref(), topology),
            transport: Self::transport(&node.kname, udev, topology),
            pci_address: device_path.and_then(BlockNode::pci_address),
            stable_path: StablePath::choose(udev, &node.kname),
            model,
            serial: serial.unwrap_or_default(),
            wwn,
        }
    }

    /// Transport from the bus udev names and the subsystem chain in the
    /// hardware path. USB is checked before SCSI, because a USB bridge
    /// presents itself as a SCSI disk.
    fn transport(kname: &str, udev: &UdevRecord, device_path: &str) -> Transport {
        let bus = udev.property("ID_BUS").unwrap_or("");
        let id_path = udev.property("ID_PATH").unwrap_or("");
        let on_path = |prefix: &str| {
            device_path.split('/').any(|part| {
                part.strip_prefix(prefix).is_some_and(|rest| rest.chars().next().is_some_and(|c| c.is_ascii_digit()))
            })
        };
        if kname.starts_with("nvme") || on_path("nvme") {
            Transport::Nvme
        } else if bus == "usb" || udev.property("ID_USB_DRIVER").is_some() || on_path("usb") {
            Transport::Usb
        } else if on_path("virtio") || kname.starts_with("vd") {
            Transport::Virtio
        } else if id_path.contains("-sas-") || on_path("port-") || on_path("end_device-") {
            Transport::Sas
        } else if bus == "ata" || id_path.contains("-ata-") || on_path("ata") {
            Transport::Sata
        } else {
            Transport::Other
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn links(names: &[&str], serial: &str) -> UdevRecord {
        let mut text: String = names.iter().map(|n| format!("S:disk/by-id/{n}\n")).collect();
        text.push_str(&format!("E:ID_SERIAL={serial}\nS:disk/by-path/pci-0000:00:1f.2-ata-1\n"));
        UdevRecord::parse_data_file(&text)
    }

    #[test]
    fn stable_path_prefers_world_wide_names_then_model_and_serial() {
        let nvme = links(&["nvme-ACME_S1", "nvme-ACME_S1_1", "nvme-nvme.1e4b-aa-bb-00000001"], "ACME_S1_1");
        assert_eq!(StablePath::choose(&nvme, "nvme0n1").path, "/dev/disk/by-id/nvme-ACME_S1_1");
        let eui = links(&["nvme-ACME_S1", "nvme-eui.0025385b21404321"], "ACME_S1");
        assert_eq!(StablePath::choose(&eui, "nvme0n1").path, "/dev/disk/by-id/nvme-eui.0025385b21404321");
        let sata = links(&["scsi-35000c500a1b2c3d4", "ata-ST4000_Z1", "wwn-0x5000c500a1b2c3d4"], "ST4000_Z1");
        assert_eq!(StablePath::choose(&sata, "sda").path, "/dev/disk/by-id/wwn-0x5000c500a1b2c3d4");
        let old = links(&["scsi-SATA_ST4000_Z1", "ata-ST4000_Z1", "usb-X_1-0:0"], "ST4000_Z1");
        assert_eq!(StablePath::choose(&old, "sda").path, "/dev/disk/by-id/ata-ST4000_Z1");
        let none = StablePath::choose(&links(&[], "x"), "sdq");
        assert_eq!((none.path.as_str(), none.kind), ("/dev/sdq", StablePathKind::KernelNameOnly));
    }

    #[test]
    fn identity_grades_and_ambiguity_are_explicit() {
        let both = DiskIdentity::build(Some("0x5000c500a1b2c3d4"), Some("Z1 AB"), "/sys/devices/x");
        assert_eq!(both.id(), &DiskId("0x5000c500a1b2c3d4+Z1_AB".into()));
        assert!(!both.is_ambiguous());
        assert_eq!(both.partition(2), PartId("0x5000c500a1b2c3d4+Z1_AB-part2".into()));
        let serial = DiskIdentity::build(None, Some("VB1234"), "/sys/devices/x");
        assert!(matches!(serial, DiskIdentity::Stable { basis: IdentityBasis::SerialOnly, .. }));
        let neither = DiskIdentity::build(Some("  "), None, "/sys/devices/pci0000:00/0000:00:04.0/virtio0");
        assert!(matches!(neither, DiskIdentity::Ambiguous { reason: AmbiguityReason::NoWwnOrSerial, .. }));
        assert!(!neither.id().0.contains("vda"));
        assert!(both.shared().is_ambiguous());
    }
}
