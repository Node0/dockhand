//! udev's database, read without libudev so the build can stay static
//! (DH-23). The data file format is udev's own and not a stable interface, so
//! every record can be compared with `udevadm info` (T-75), and a caller that
//! sees a difference uses udevadm instead.
use crate::root::{ReadError, SysRoot};
use dockhand_core::inventory::{PartType, PartitionTable, SigKind, SigSource, Signature};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io::Read;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// A block device number, as sysfs `dev` and mountinfo print it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DevNum {
    pub major: u32,
    pub minor: u32,
}

impl DevNum {
    pub fn parse(text: &str) -> Option<Self> {
        let (major, minor) = text.trim().split_once(':')?;
        Some(Self { major: major.parse().ok()?, minor: minor.parse().ok()? })
    }
}

impl fmt::Display for DevNum {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.major, self.minor)
    }
}

/// Where udev records come from. `Udevadm` is the fallback after a T-75 mismatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UdevSource {
    DataFiles,
    Udevadm,
}

/// One difference between the data file and udevadm, for the T-75 report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UdevDifference {
    OnlyInDataFile { key: String, value: String },
    OnlyInUdevadm { key: String, value: String },
    ValueDiffers { key: String, data_file: String, udevadm: String },
    LinkOnlyInDataFile(String),
    LinkOnlyInUdevadm(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UdevAgreement {
    Agrees,
    Differs(Vec<UdevDifference>),
}

impl UdevAgreement {
    pub fn agrees(&self) -> bool {
        matches!(self, UdevAgreement::Agrees)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UdevadmError {
    NotInstalled,
    /// The device name holds characters no kernel name has, so it never reaches argv.
    BadName(String),
    TimedOut,
    Failed {
        status: Option<i32>,
        stderr: String,
    },
    Io(String),
}

impl fmt::Display for UdevadmError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            UdevadmError::NotInstalled => f.write_str("udevadm is not installed"),
            UdevadmError::BadName(name) => write!(f, "not a kernel device name: {name:?}"),
            UdevadmError::TimedOut => f.write_str("udevadm did not answer in time"),
            UdevadmError::Failed { status, stderr } => write!(f, "udevadm failed ({status:?}): {}", stderr.trim()),
            UdevadmError::Io(message) => write!(f, "udevadm: {message}"),
        }
    }
}

impl std::error::Error for UdevadmError {}

/// What udev recorded for one device: its properties and its /dev links.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UdevRecord {
    pub properties: BTreeMap<String, String>,
    /// Relative to /dev, such as `disk/by-id/wwn-0x5000`.
    pub links: BTreeSet<String>,
}

/// udevadm takes these from the kernel uevent and from the device node, not
/// from the database, so the data file never holds them. DEVLINKS and
/// USEC_INITIALIZED are in the file as `S:` and `I:` lines instead.
const KERNEL_UEVENT_KEYS: [&str; 14] = [
    "DEVPATH",
    "DEVNAME",
    "DEVTYPE",
    "MAJOR",
    "MINOR",
    "SUBSYSTEM",
    "DEVLINKS",
    "TAGS",
    "CURRENT_TAGS",
    "USEC_INITIALIZED",
    "DISKSEQ",
    "PARTN",
    "PARTNAME",
    "PARTUUID",
];

const UDEVADM_PATHS: [&str; 4] = ["/usr/bin/udevadm", "/bin/udevadm", "/usr/sbin/udevadm", "/sbin/udevadm"];
const UDEVADM_TIMEOUT: Duration = Duration::from_secs(10);

impl UdevRecord {
    /// Parses `/run/udev/data/b<major>:<minor>`: `E:` lines are properties and
    /// `S:` lines are links. Other line kinds (I, L, G, Q, V) are not needed.
    pub fn parse_data_file(text: &str) -> Self {
        let mut record = Self::default();
        for line in text.lines() {
            if let Some(link) = line.strip_prefix("S:") {
                record.links.insert(link.to_owned());
            } else if let Some((key, value)) = line.strip_prefix("E:").and_then(|p| p.split_once('=')) {
                record.properties.insert(key.to_owned(), value.to_owned());
            }
        }
        record
    }

    /// Parses the output of `udevadm info --query=property`.
    pub fn parse_udevadm(text: &str) -> Self {
        let mut record = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            if key == "DEVLINKS" {
                let links = value.split_whitespace().map(|l| l.strip_prefix("/dev/").unwrap_or(l).to_owned());
                record.links.extend(links);
            }
            record.properties.insert(key.to_owned(), value.to_owned());
        }
        record
    }

    /// Reads the record of one block device from udev's data directory.
    pub fn read(root: &dyn SysRoot, dev: DevNum) -> Result<Self, ReadError> {
        root.read_to_string(&format!("/run/udev/data/b{dev}")).map(|text| Self::parse_data_file(&text))
    }

    /// The fallback: asks udevadm. A fixed path, a bare environment, closed
    /// stdin, and a deadline, as for every external tool (spec section 9).
    pub fn run_udevadm(kname: &str) -> Result<Self, UdevadmError> {
        if kname.is_empty()
            || kname.starts_with('-')
            || !kname.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '!'))
        {
            return Err(UdevadmError::BadName(kname.to_owned()));
        }
        let program =
            UDEVADM_PATHS.iter().find(|p| std::path::Path::new(p).is_file()).ok_or(UdevadmError::NotInstalled)?;
        // sysfs spells a slash in a device name as '!'.
        let node = format!("/dev/{}", kname.replace('!', "/"));
        let mut child = Command::new(program)
            .args(["info", "--query=property", "--name", &node])
            .env_clear()
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| UdevadmError::Io(e.to_string()))?;
        let deadline = Instant::now() + UDEVADM_TIMEOUT;
        // A property list is a few kilobytes, well inside the pipe buffer, so
        // waiting before reading cannot stall a healthy udevadm.
        let status = loop {
            match child.try_wait().map_err(|e| UdevadmError::Io(e.to_string()))? {
                Some(status) => break status,
                None if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(UdevadmError::TimedOut);
                }
                None => std::thread::sleep(Duration::from_millis(5)),
            }
        };
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        if let Some(mut pipe) = child.stdout.take() {
            pipe.read_to_end(&mut stdout).map_err(|e| UdevadmError::Io(e.to_string()))?;
        }
        if let Some(mut pipe) = child.stderr.take() {
            pipe.read_to_end(&mut stderr).map_err(|e| UdevadmError::Io(e.to_string()))?;
        }
        if !status.success() {
            let stderr = String::from_utf8_lossy(&stderr).into_owned();
            return Err(UdevadmError::Failed { status: status.code(), stderr });
        }
        Ok(Self::parse_udevadm(&String::from_utf8_lossy(&stdout)))
    }

    /// T-75 for one device: `self` is the data file, `udevadm` is the tool's
    /// answer. Kernel-uevent properties are set aside. Links are compared too,
    /// because the stable path is chosen from them.
    pub fn compare(&self, udevadm: &UdevRecord) -> UdevAgreement {
        let kept = |record: &UdevRecord| -> BTreeMap<String, String> {
            let keep = |(key, _): &(&String, &String)| !KERNEL_UEVENT_KEYS.contains(&key.as_str());
            record.properties.iter().filter(keep).map(|(k, v)| (k.clone(), v.clone())).collect()
        };
        let (ours, theirs) = (kept(self), kept(udevadm));
        let mut differences = Vec::new();
        for (key, value) in &ours {
            match theirs.get(key) {
                None => differences.push(UdevDifference::OnlyInDataFile { key: key.clone(), value: value.clone() }),
                Some(other) if other != value => differences.push(UdevDifference::ValueDiffers {
                    key: key.clone(),
                    data_file: value.clone(),
                    udevadm: other.clone(),
                }),
                Some(_) => {}
            }
        }
        for (key, value) in &theirs {
            if !ours.contains_key(key) {
                differences.push(UdevDifference::OnlyInUdevadm { key: key.clone(), value: value.clone() });
            }
        }
        differences.extend(self.links.difference(&udevadm.links).cloned().map(UdevDifference::LinkOnlyInDataFile));
        differences.extend(udevadm.links.difference(&self.links).cloned().map(UdevDifference::LinkOnlyInUdevadm));
        if differences.is_empty() { UdevAgreement::Agrees } else { UdevAgreement::Differs(differences) }
    }

    pub fn property(&self, key: &str) -> Option<&str> {
        self.properties.get(key).map(String::as_str).filter(|value| !value.is_empty())
    }

    /// The signature udev last recorded. An ordinary user cannot probe, so it
    /// is labelled as reported, never as probed: E-14.
    pub fn signature(&self) -> Option<Signature> {
        let kind = match self.property("ID_FS_TYPE")? {
            "ext4" => SigKind::Ext4,
            "xfs" => SigKind::Xfs,
            "vfat" => SigKind::Vfat,
            "swap" => SigKind::Swap,
            "linux_raid_member" => SigKind::LinuxRaidMember,
            "zfs_member" => SigKind::ZfsMember,
            "LVM2_member" => SigKind::LvmPv,
            other => SigKind::Other(other.to_owned()),
        };
        Some(Signature {
            kind,
            uuid: self.property("ID_FS_UUID").map(str::to_owned),
            label: self.property("ID_FS_LABEL").map(str::to_owned),
            source: SigSource::ReportedByUdev,
        })
    }

    pub fn partition_table(&self) -> PartitionTable {
        match self.property("ID_PART_TABLE_TYPE") {
            None => PartitionTable::None,
            Some("gpt") => PartitionTable::Gpt,
            Some("dos") => PartitionTable::Mbr,
            Some(_) => PartitionTable::Unknown,
        }
    }

    /// The partition type from `ID_PART_ENTRY_TYPE`: a GUID on GPT, `0x..` on MBR.
    pub fn part_type(&self) -> PartType {
        let raw = self.property("ID_PART_ENTRY_TYPE").unwrap_or("");
        match raw.to_ascii_uppercase().as_str() {
            "A19D880F-05FC-4D3B-A006-743F0F84911E" | "0XFD" => PartType::LinuxRaid,
            "C12A7328-F81F-11D2-BA4B-00A0C93EC93B" | "0XEF" => PartType::Efi,
            "21686148-6449-6E6F-744E-656564454649" => PartType::BiosBoot,
            "0FC63DAF-8483-4772-8E79-3D69D8477DE4" | "0X83" => PartType::LinuxFilesystem,
            "E6D6D379-F507-44C2-A23C-238F2A3DF928" | "0X8E" => PartType::LinuxLvm,
            "6A898CC3-1DD2-11B2-99A6-080020736631" => PartType::Zfs,
            _ => PartType::Other(raw.to_owned()),
        }
    }

    pub fn part_uuid(&self) -> Option<String> {
        self.property("ID_PART_ENTRY_UUID").map(str::to_owned)
    }

    pub fn part_number(&self) -> Option<u32> {
        self.property("ID_PART_ENTRY_NUMBER")?.parse().ok()
    }

    /// Link names under /dev/disk/by-id, without the directory.
    pub fn by_id_links(&self) -> impl Iterator<Item = &str> {
        self.links.iter().filter_map(|link| link.strip_prefix("disk/by-id/"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DATA: &str = "S:disk/by-id/wwn-0x5000c500a1b2c3d4-part1\nS:disk/by-partuuid/03ba\nI:10163153\n\
        E:ID_FS_UUID=ABCD-1234\nE:ID_FS_TYPE=vfat\nE:ID_PART_TABLE_TYPE=gpt\n\
        E:ID_PART_ENTRY_TYPE=c12a7328-f81f-11d2-ba4b-00a0c93ec93b\nE:ID_PART_ENTRY_NUMBER=1\n\
        E:ID_PART_ENTRY_UUID=03ba\nE:ID_MODEL_ENC=A\\x20B=C\nG:systemd\nV:1\n";
    const UDEVADM: &str = "DEVPATH=/devices/x/sda/sda1\nDEVNAME=/dev/sda1\nDEVTYPE=partition\nPARTN=1\n\
        MAJOR=8\nMINOR=1\nSUBSYSTEM=block\nUSEC_INITIALIZED=10163153\nID_FS_UUID=ABCD-1234\nID_FS_TYPE=vfat\n\
        ID_PART_TABLE_TYPE=gpt\nID_PART_ENTRY_TYPE=c12a7328-f81f-11d2-ba4b-00a0c93ec93b\nID_PART_ENTRY_NUMBER=1\n\
        ID_PART_ENTRY_UUID=03ba\nID_MODEL_ENC=A\\x20B=C\n\
        DEVLINKS=/dev/disk/by-partuuid/03ba /dev/disk/by-id/wwn-0x5000c500a1b2c3d4-part1\nTAGS=:systemd:\n";

    #[test]
    fn data_file_yields_properties_links_and_typed_values() {
        let record = UdevRecord::parse_data_file(DATA);
        assert_eq!(record.property("ID_MODEL_ENC"), Some("A\\x20B=C"), "only the first '=' separates");
        assert_eq!(record.by_id_links().collect::<Vec<_>>(), vec!["wwn-0x5000c500a1b2c3d4-part1"]);
        let signature = record.signature().unwrap();
        assert_eq!((signature.kind, signature.source), (SigKind::Vfat, SigSource::ReportedByUdev));
        assert_eq!(signature.uuid.as_deref(), Some("ABCD-1234"));
        assert_eq!(record.partition_table(), PartitionTable::Gpt);
        assert_eq!(record.part_type(), PartType::Efi);
        assert_eq!((record.part_number(), record.part_uuid().as_deref()), (Some(1), Some("03ba")));
    }

    #[test]
    fn t75_agreement_sets_kernel_properties_aside_and_reports_real_differences() {
        let data = UdevRecord::parse_data_file(DATA);
        assert_eq!(data.compare(&UdevRecord::parse_udevadm(UDEVADM)), UdevAgreement::Agrees);

        let changed = UDEVADM.replace("ID_FS_TYPE=vfat", "ID_FS_TYPE=xfs").replace("/dev/disk/by-partuuid/03ba ", "");
        let extra = format!("{changed}ID_NEW=1\n");
        let UdevAgreement::Differs(differences) = data.compare(&UdevRecord::parse_udevadm(&extra)) else {
            panic!("differences must be reported");
        };
        assert!(differences.contains(&UdevDifference::ValueDiffers {
            key: "ID_FS_TYPE".into(),
            data_file: "vfat".into(),
            udevadm: "xfs".into()
        }));
        assert!(differences.contains(&UdevDifference::OnlyInUdevadm { key: "ID_NEW".into(), value: "1".into() }));
        assert!(differences.contains(&UdevDifference::LinkOnlyInDataFile("disk/by-partuuid/03ba".into())));
        assert_eq!(differences.len(), 3);
    }

    #[test]
    fn partition_types_and_signatures_map_to_core_kinds() {
        let typed = |guid: &str| UdevRecord::parse_data_file(&format!("E:ID_PART_ENTRY_TYPE={guid}\n")).part_type();
        assert_eq!(typed("a19d880f-05fc-4d3b-a006-743f0f84911e"), PartType::LinuxRaid);
        assert_eq!(typed("21686148-6449-6E6F-744E-656564454649"), PartType::BiosBoot);
        assert_eq!(typed("0fc63daf-8483-4772-8e79-3d69d8477de4"), PartType::LinuxFilesystem);
        assert_eq!(typed("e6d6d379-f507-44c2-a23c-238f2a3df928"), PartType::LinuxLvm);
        assert_eq!(typed("6a898cc3-1dd2-11b2-99a6-080020736631"), PartType::Zfs);
        assert_eq!(typed("0xfd"), PartType::LinuxRaid);
        assert_eq!(typed("abcd"), PartType::Other("abcd".into()));
        let kind = |fs: &str| UdevRecord::parse_data_file(&format!("E:ID_FS_TYPE={fs}\n")).signature().unwrap().kind;
        assert_eq!(kind("linux_raid_member"), SigKind::LinuxRaidMember);
        assert_eq!(kind("zfs_member"), SigKind::ZfsMember);
        assert_eq!(kind("LVM2_member"), SigKind::LvmPv);
        assert_eq!(kind("btrfs"), SigKind::Other("btrfs".into()));
        assert_eq!(UdevRecord::default().signature(), None);
        assert_eq!(UdevRecord::default().partition_table(), PartitionTable::None);
    }

    #[test]
    fn udevadm_never_sees_a_name_that_is_not_a_kernel_name() {
        assert_eq!(UdevRecord::run_udevadm("../etc"), Err(UdevadmError::BadName("../etc".into())));
        assert_eq!(UdevRecord::run_udevadm("--help"), Err(UdevadmError::BadName("--help".into())));
        assert_eq!(DevNum::parse("259:3\n"), Some(DevNum { major: 259, minor: 3 }));
        assert_eq!(DevNum::parse("259"), None);
    }
}
