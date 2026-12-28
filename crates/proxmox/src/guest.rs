//! Guest definitions: `qemu-server/<vmid>.conf` and `lxc/<vmid>.conf`. Lines
//! are `key: value`; a `[name]` header starts a snapshot (or pending) section.
//! Read in qemu-server and pve-container (S-14), not observed on Proxmox VE.
//!
//! Only storage references are kept. `name`, `hostname`, `description`,
//! comment lines, `cipassword`, `sshkeys`, `net*`, section names, disk
//! options such as `serial=`, and every unrecognized key are dropped as they
//! are read, so they cannot cross the root reader's socket (T-64).
use crate::{ParseReason, PciMappings, PveParseError, printable, valid_name};
use dockhand_core::pve::{GuestKind, GuestVolume, PveGuest};
use std::collections::BTreeSet;

/// What one part of a guest file refers to on the host.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuestRefs {
    pub volumes: Vec<GuestVolume>,
    pub device_paths: Vec<String>,
    pub pci_addresses: Vec<String>,
    pub bind_mounts: Vec<String>,
}

/// One parsed guest file.
///
/// `current` is the configuration before the first `[...]` header, which is
/// what the guest runs with. `snapshots` gathers every later section. A
/// snapshot can be the only thing that still names a volume, and destroy is
/// blocked while any guest configuration refers to the pool (section 16,
/// rule 4, T-56), so those references must not be lost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GuestConfig {
    pub vmid: u32,
    pub kind: GuestKind,
    pub current: GuestRefs,
    pub snapshots: GuestRefs,
}

impl GuestConfig {
    /// A VM definition. `mappings` must already be narrowed to this node.
    pub fn parse_vm(vmid: u32, text: &str, mappings: &PciMappings) -> Result<Self, PveParseError> {
        Self::parse(vmid, GuestKind::Vm, text, mappings)
    }

    /// A container definition.
    pub fn parse_container(vmid: u32, text: &str) -> Result<Self, PveParseError> {
        Self::parse(vmid, GuestKind::Container, text, &PciMappings::default())
    }

    /// The file's path below `/etc/pve`, used to label errors.
    pub fn file_label(kind: GuestKind, vmid: u32) -> String {
        match kind {
            GuestKind::Vm => format!("qemu-server/{vmid}.conf"),
            GuestKind::Container => format!("lxc/{vmid}.conf"),
        }
    }

    /// The consumer entry for the inventory graph. `running` is the set of
    /// guest numbers the caller found running; it is not in the file.
    ///
    /// Core's `PveGuest` has one volume list, so volumes named only by a
    /// snapshot are appended to it, deduplicated. That is the stricter
    /// reading for every rule that consults the list. Devices, PCI addresses
    /// and bind mounts come from the current configuration only: a snapshot's
    /// old passthrough entry holds no data of the guest's on that device.
    pub fn into_guest(self, running: &BTreeSet<u32>) -> PveGuest {
        let mut volumes = self.current.volumes;
        for volume in self.snapshots.volumes {
            if !volumes.contains(&volume) {
                volumes.push(volume);
            }
        }
        PveGuest {
            vmid: self.vmid,
            kind: self.kind,
            running: running.contains(&self.vmid),
            volumes,
            device_paths: self.current.device_paths,
            pci_addresses: self.current.pci_addresses,
            bind_mounts: self.current.bind_mounts,
        }
    }

    fn parse(vmid: u32, kind: GuestKind, text: &str, mappings: &PciMappings) -> Result<Self, PveParseError> {
        let file = Self::file_label(kind, vmid);
        let mut config = Self { vmid, kind, current: GuestRefs::default(), snapshots: GuestRefs::default() };
        let mut section = Section::Current;
        for (index, raw) in text.lines().enumerate() {
            let line = raw.trim();
            if line.starts_with('[') {
                section = Section::Snapshot;
                continue;
            }
            // Comment lines hold the guest's notes: T-64.
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once(':') else { continue };
            let refs = match section {
                Section::Current => &mut config.current,
                Section::Snapshot => &mut config.snapshots,
            };
            let (key, value) = (key.trim(), value.trim());
            let result = match kind {
                GuestKind::Vm => refs.vm_line(key, value, mappings, section),
                GuestKind::Container => refs.container_line(key, value),
            };
            result.map_err(|reason| PveParseError::new(&file, index + 1, reason))?;
        }
        Ok(config)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    Current,
    Snapshot,
}

/// `scsi0` is `("scsi", Some(0))`; `scsihw` is `("scsihw", None)`.
fn split_index(key: &str) -> (&str, Option<u32>) {
    let base = key.trim_end_matches(|c: char| c.is_ascii_digit());
    (base, key[base.len()..].parse().ok())
}

/// The first comma-separated field, without its optional `name=` prefix.
/// Everything after the first comma is options, which are not kept.
fn first_field<'a>(value: &'a str, prefix: &str) -> &'a str {
    let field = value.split(',').next().unwrap_or("").trim();
    field.strip_prefix(prefix).unwrap_or(field)
}

fn push_unique<T: PartialEq>(list: &mut Vec<T>, item: T) {
    if !list.contains(&item) {
        list.push(item);
    }
}

impl GuestRefs {
    fn vm_line(&mut self, key: &str, value: &str, mappings: &PciMappings, section: Section) -> Result<(), ParseReason> {
        match split_index(key) {
            ("scsi" | "virtio" | "sata" | "ide" | "unused", Some(_)) | ("efidisk" | "tpmstate", Some(0)) => {
                match first_field(value, "file=") {
                    // An empty or host optical drive holds no storage.
                    "none" | "cdrom" => Ok(()),
                    // A disk passed by path belongs to the VM even when the
                    // host sees nothing on it: section 16, T-57.
                    path if path.starts_with("/dev/") => self.device(path),
                    // Some other host file. Dockhand cannot place it, and
                    // ignoring a consumer is the unsafe direction.
                    path if path.starts_with('/') => Err(ParseReason::InvalidValue),
                    volume => self.volume(volume),
                }
            }
            ("hostpci", Some(_)) => {
                let fields: Vec<&str> = value.split(',').map(str::trim).collect();
                if let Some(name) = fields.iter().find_map(|field| field.strip_prefix("mapping=")) {
                    return match (mappings.resolve(name), section) {
                        (Some(addresses), _) => {
                            addresses.iter().for_each(|address| push_unique(&mut self.pci_addresses, address.clone()));
                            Ok(())
                        }
                        // A snapshot may name a mapping that was since
                        // removed. The running configuration may not.
                        (None, Section::Snapshot) => Ok(()),
                        (None, Section::Current) => Err(ParseReason::UnknownPciMapping),
                    };
                }
                let host = fields.first().map_or("", |field| field.strip_prefix("host=").unwrap_or(field));
                for address in PciMappings::addresses(host)? {
                    push_unique(&mut self.pci_addresses, address);
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn container_line(&mut self, key: &str, value: &str) -> Result<(), ParseReason> {
        match split_index(key) {
            ("rootfs", None) | ("mp", Some(_)) => match first_field(value, "volume=") {
                // Entries that begin with /dev/ are devices, other absolute
                // paths are bind mounts: S-14.
                path if path.starts_with("/dev/") => self.device(path),
                path if path.starts_with('/') => {
                    if !printable(path) {
                        return Err(ParseReason::ControlCharacter);
                    }
                    push_unique(&mut self.bind_mounts, path.to_owned());
                    Ok(())
                }
                volume => self.volume(volume),
            },
            ("dev", Some(_)) => match first_field(value, "path=") {
                path if path.starts_with("/dev/") => self.device(path),
                _ => Err(ParseReason::InvalidValue),
            },
            _ => Ok(()),
        }
    }

    fn device(&mut self, path: &str) -> Result<(), ParseReason> {
        if !printable(path) {
            return Err(ParseReason::ControlCharacter);
        }
        push_unique(&mut self.device_paths, path.to_owned());
        Ok(())
    }

    /// `storage:volume`, such as `tank-guests:vm-102-disk-0`.
    fn volume(&mut self, value: &str) -> Result<(), ParseReason> {
        let (storage, volume) = value.split_once(':').ok_or(ParseReason::InvalidValue)?;
        if !valid_name(storage) || volume.is_empty() {
            return Err(ParseReason::InvalidValue);
        }
        if !printable(volume) {
            return Err(ParseReason::ControlCharacter);
        }
        push_unique(&mut self.volumes, GuestVolume { storage: storage.to_owned(), volume: volume.to_owned() });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NodeName;

    fn volume(storage: &str, volume: &str) -> GuestVolume {
        GuestVolume { storage: storage.into(), volume: volume.into() }
    }

    fn mappings() -> PciMappings {
        PciMappings::parse("nvme-pass\n\tmap node=pve1,path=0000:01:00.0\n", &NodeName::Known("pve1".into())).unwrap()
    }

    #[test]
    fn vm_disk_keys_and_forms() {
        let text = "boot: order=scsi0\nscsihw: virtio-scsi-single\nscsi0: file=fast:vm-7-disk-0,size=8G\n\
                    virtio1: fast:vm-7-disk-1\nsata0: local:iso/install.iso,media=cdrom\nide2: none,media=cdrom\n\
                    efidisk0: fast:vm-7-disk-2,efitype=4m\ntpmstate0: fast:vm-7-disk-3\nunused0: slow:vm-7-disk-9\n\
                    scsi0: fast:vm-7-disk-0\n";
        let got = GuestConfig::parse_vm(7, text, &PciMappings::default()).unwrap();
        let names: Vec<&str> = got.current.volumes.iter().map(|v| v.volume.as_str()).collect();
        assert_eq!(
            names,
            ["vm-7-disk-0", "vm-7-disk-1", "iso/install.iso", "vm-7-disk-2", "vm-7-disk-3", "vm-7-disk-9"]
        );
        assert_eq!(got.current.volumes[5].storage, "slow");
        assert!(got.current.device_paths.is_empty() && got.snapshots == GuestRefs::default());
    }

    /// T-57 at parser level: by path, by address, and by named mapping, and
    /// the entries do not depend on whether the VM is running.
    #[test]
    fn t57_passthrough_is_a_consumer_running_or_stopped() {
        let text = "scsi1: /dev/disk/by-id/nvme-EXAMPLE_1,size=1T\nhostpci0: 0000:02:00,pcie=1\n\
                    hostpci1: mapping=nvme-pass,pcie=1\nhostpci2: host=03:00.0;03:00.1\n";
        let config = GuestConfig::parse_vm(102, text, &mappings()).unwrap();
        let stopped = config.clone().into_guest(&BTreeSet::new());
        let running = config.into_guest(&BTreeSet::from([102]));
        assert!(!stopped.running && running.running);
        for guest in [&stopped, &running] {
            assert_eq!(guest.device_paths, ["/dev/disk/by-id/nvme-EXAMPLE_1"]);
            assert_eq!(guest.pci_addresses, ["0000:02:00", "0000:01:00.0", "0000:03:00.0", "0000:03:00.1"]);
        }
    }

    #[test]
    fn container_volumes_devices_and_bind_mounts() {
        let text = "rootfs: volume=tank-guests:subvol-101-disk-0,size=8G\nmp0: /tank/guests/data,mp=/data\n\
                    mp1: /dev/sdz1,mp=/raw\nmp2: tank-guests:subvol-101-disk-1,mp=/more\ndev0: /dev/ttyUSB0,gid=5\n\
                    dev1: path=/dev/nvme9n1\n";
        let got = GuestConfig::parse_container(101, text).unwrap().into_guest(&BTreeSet::new());
        assert_eq!(
            got.volumes,
            [volume("tank-guests", "subvol-101-disk-0"), volume("tank-guests", "subvol-101-disk-1")]
        );
        assert_eq!(got.bind_mounts, ["/tank/guests/data"]);
        assert_eq!(got.device_paths, ["/dev/sdz1", "/dev/ttyUSB0", "/dev/nvme9n1"]);
        assert_eq!(got.label(), "CT 101");
    }

    #[test]
    fn snapshot_sections_are_not_current_but_their_volumes_still_count() {
        let text = "scsi0: tank:vm-9-disk-0\n[before-upgrade]\nscsi0: tank:vm-9-disk-0\nscsi1: old:vm-9-disk-1\n\
                    scsi2: /dev/sdq\nhostpci0: mapping=long-gone\n[PENDING]\nscsi3: tank:vm-9-disk-3\n";
        let config = GuestConfig::parse_vm(9, text, &PciMappings::default()).unwrap();
        assert_eq!(config.current.volumes, [volume("tank", "vm-9-disk-0")]);
        assert_eq!(config.snapshots.device_paths, ["/dev/sdq"]);
        let guest = config.into_guest(&BTreeSet::new());
        assert_eq!(
            guest.volumes,
            [volume("tank", "vm-9-disk-0"), volume("old", "vm-9-disk-1"), volume("tank", "vm-9-disk-3")]
        );
        assert!(guest.device_paths.is_empty() && guest.pci_addresses.is_empty());
    }

    #[test]
    fn malformed_values_are_typed_errors_without_file_text() {
        let vm = |text| GuestConfig::parse_vm(5, text, &PciMappings::default()).unwrap_err();
        assert_eq!(vm("scsi0: SECRETJUNK\n").reason, ParseReason::InvalidValue);
        assert_eq!(vm("scsi0: /srv/SECRET.img\n").reason, ParseReason::InvalidValue);
        assert_eq!(vm("\nhostpci0: SECRETADDR\n").line, 2);
        assert_eq!(vm("hostpci0: mapping=SECRETMAP\n").reason, ParseReason::UnknownPciMapping);
        assert_eq!(vm("scsi0: a:b\x07\n").reason, ParseReason::ControlCharacter);
        assert_eq!(vm("scsi0: a:b\x07\n").file, "qemu-server/5.conf");
        assert!(!vm("scsi0: SECRETJUNK\n").to_string().contains("SECRET"));
        let ct = GuestConfig::parse_container(6, "dev0: SECRETPATH\n").unwrap_err();
        assert_eq!((ct.file.as_str(), ct.reason), ("lxc/6.conf", ParseReason::InvalidValue));
    }
}
