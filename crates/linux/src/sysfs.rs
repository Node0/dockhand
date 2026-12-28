//! Block devices as sysfs shows them, readable by any user (E-14).
use crate::root::{ReadError, SysRoot};
use crate::udev::DevNum;
use std::collections::BTreeMap;

/// What kind of node a kernel name is. Decided from sysfs, never from size or model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeClass {
    /// A whole disk backed by hardware or a hypervisor.
    Disk,
    Partition {
        parent: String,
    },
    Md,
    DeviceMapper,
    Zvol,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rotational {
    Spinning,
    SolidState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removable {
    Fixed,
    Removable,
}

/// One entry of /sys/block, or one partition below it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockNode {
    pub kname: String,
    pub class: NodeClass,
    pub dev: DevNum,
    /// The canonical sysfs directory, such as `/sys/devices/pci.../block/sda`.
    pub sys_path: String,
    pub size_bytes: u64,
    /// Queue limits. A partition reports its parent's.
    pub logical_sector: u32,
    pub physical_sector: u32,
    pub alignment_offset: u32,
    pub rotational: Option<Rotational>,
    pub removable: Option<Removable>,
    pub diskseq: Option<u64>,
    /// For a partition: its number and its start in bytes.
    pub partition_number: Option<u32>,
    pub start_bytes: Option<u64>,
    /// Nodes built on this one (`holders/`), and nodes this one is built on (`slaves/`).
    pub holders: Vec<String>,
    pub slaves: Vec<String>,
}

/// The result of one scan. `unresolved` lists what could not be followed, and
/// a caller must treat any entry as an incomplete view (spec section 9).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BlockScan {
    pub nodes: Vec<BlockNode>,
    pub unresolved: Vec<String>,
}

/// sysfs `size` and `start` count 512-byte units whatever the logical sector
/// size is, so they are normalized apart from it (spec section 9).
const SYSFS_UNIT: u64 = 512;

/// Kernel names that are never storage Dockhand manages or needs as a holder.
const SKIPPED_PREFIXES: [&str; 6] = ["loop", "ram", "zram", "sr", "fd", "nbd"];

impl BlockScan {
    /// Walks /sys/block and the partitions below each disk, then checks that
    /// /sys/class/block lists nothing the walk did not reach.
    pub fn read(root: &dyn SysRoot) -> Result<Self, ReadError> {
        let mut scan = Self::default();
        for kname in root.read_dir("/sys/block")? {
            if Self::is_skipped(&kname) {
                continue;
            }
            let dir = format!("/sys/block/{kname}");
            let Some(disk) = scan.node(root, &dir, &kname, None) else { continue };
            let children = root.read_dir(&dir).unwrap_or_default();
            scan.nodes.push(disk);
            for child in children {
                if child.starts_with(&kname) && root.exists(&format!("{dir}/{child}/partition")) {
                    let parent = scan.nodes.iter().rev().find(|n| n.kname == kname).cloned();
                    if let Some(part) = scan.node(root, &format!("{dir}/{child}"), &child, parent.as_ref()) {
                        scan.nodes.push(part);
                    }
                }
            }
        }
        match root.read_dir("/sys/class/block") {
            Ok(names) => {
                let reached = |n: &&String| !Self::is_skipped(n) && scan.get(n).is_none();
                // A node that failed to read is already recorded under its name.
                let reported = |n: &&String| !scan.unresolved.iter().any(|u| u.starts_with(&format!("{n}:")));
                let lost: Vec<String> = names
                    .iter()
                    .filter(reached)
                    .filter(reported)
                    .map(|n| format!("{n}: listed in /sys/class/block but not reached from /sys/block"))
                    .collect();
                scan.unresolved.extend(lost);
            }
            Err(error) if error.is_missing() => {}
            Err(error) => scan.unresolved.push(error.to_string()),
        }
        scan.check_edges();
        Ok(scan)
    }

    pub fn get(&self, kname: &str) -> Option<&BlockNode> {
        self.nodes.iter().find(|n| n.kname == kname)
    }

    pub fn by_dev(&self, dev: DevNum) -> Option<&BlockNode> {
        self.nodes.iter().find(|n| n.dev == dev)
    }

    pub fn device_numbers(&self) -> BTreeMap<String, DevNum> {
        self.nodes.iter().map(|n| (n.kname.clone(), n.dev)).collect()
    }

    fn is_skipped(kname: &str) -> bool {
        SKIPPED_PREFIXES.iter().any(|prefix| {
            kname.strip_prefix(prefix).is_some_and(|rest| rest.chars().next().is_some_and(|c| c.is_ascii_digit()))
        })
    }

    /// Reads one node. Anything that is required and unreadable is recorded
    /// and the node is left out, so that nothing is guessed.
    fn node(&mut self, root: &dyn SysRoot, dir: &str, kname: &str, parent: Option<&BlockNode>) -> Option<BlockNode> {
        let mut problems = Vec::new();
        let dev_path = format!("{dir}/dev");
        let dev = match root.read_trimmed(&dev_path) {
            Ok(text) => {
                let dev = DevNum::parse(&text);
                if dev.is_none() {
                    problems.push(ReadError::malformed(&dev_path, "not major:minor").to_string());
                }
                dev
            }
            Err(error) => {
                problems.push(error.to_string());
                None
            }
        };
        let mut required = |result: Result<u64, ReadError>| result.map_err(|e| problems.push(e.to_string())).ok();
        let size = required(root.read_u64(&format!("{dir}/size")));
        let (logical, physical) = match parent {
            Some(parent) => (Some(u64::from(parent.logical_sector)), Some(u64::from(parent.physical_sector))),
            None => (
                required(root.read_u64(&format!("{dir}/queue/logical_block_size"))),
                required(root.read_u64(&format!("{dir}/queue/physical_block_size"))),
            ),
        };
        let (number, start) = match parent {
            Some(_) => {
                (required(root.read_u64(&format!("{dir}/partition"))), required(root.read_u64(&format!("{dir}/start"))))
            }
            None => (None, None),
        };
        let mut optional = |name: &str| match root.read_optional(&format!("{dir}/{name}")) {
            Ok(Some(text)) => {
                text.parse::<u64>().map_err(|_| problems.push(format!("{dir}/{name}: not a number"))).ok()
            }
            Ok(None) => None,
            Err(error) => {
                problems.push(error.to_string());
                None
            }
        };
        let alignment_offset = optional("alignment_offset").unwrap_or(0);
        let rotational = optional("queue/rotational");
        let removable = optional("removable");
        let diskseq = optional("diskseq");
        let mut listing = |name: &str| match root.read_dir(&format!("{dir}/{name}")) {
            Ok(names) => names,
            // An empty directory and an absent one both mean "none".
            Err(error) if error.is_missing() => Vec::new(),
            Err(error) => {
                problems.push(error.to_string());
                Vec::new()
            }
        };
        let holders = listing("holders");
        let slaves = listing("slaves");
        let sys_path = root.canonicalize(dir).unwrap_or_else(|_| dir.to_owned());
        let narrow = |value: Option<u64>| value.and_then(|v| u32::try_from(v).ok());
        let complete = problems.is_empty();
        self.unresolved.extend(problems.into_iter().map(|p| format!("{kname}: {p}")));
        if !complete {
            return None;
        }
        if parent.is_some() && narrow(number).is_none() {
            self.unresolved.push(format!("{kname}: partition number out of range"));
            return None;
        }
        let Some(size_bytes) = size?.checked_mul(SYSFS_UNIT) else {
            self.unresolved.push(format!("{kname}: size overflows"));
            return None;
        };
        let class = match parent {
            Some(parent) => NodeClass::Partition { parent: parent.kname.clone() },
            None if kname.starts_with("md") => NodeClass::Md,
            None if kname.starts_with("dm-") => NodeClass::DeviceMapper,
            None if kname.starts_with("zd") => NodeClass::Zvol,
            // Hardware has a `device` link. Virtual nodes live under /sys/devices/virtual.
            None if root.exists(&format!("{dir}/device")) && !sys_path.contains("/virtual/") => NodeClass::Disk,
            None => NodeClass::Other,
        };
        Some(BlockNode {
            kname: kname.to_owned(),
            class,
            dev: dev?,
            sys_path,
            size_bytes,
            logical_sector: narrow(logical)?,
            physical_sector: narrow(physical)?,
            alignment_offset: narrow(Some(alignment_offset))?,
            rotational: rotational.map(|r| if r == 0 { Rotational::SolidState } else { Rotational::Spinning }),
            removable: removable.map(|r| if r == 0 { Removable::Fixed } else { Removable::Removable }),
            diskseq,
            partition_number: narrow(number),
            start_bytes: start.and_then(|s| s.checked_mul(SYSFS_UNIT)),
            holders,
            slaves,
        })
    }

    /// Holder and slave links must agree in both directions. A one-sided edge
    /// means the view of the host is incomplete (execution contract, step 2).
    fn check_edges(&mut self) {
        let mut problems = Vec::new();
        for node in &self.nodes {
            for holder in &node.holders {
                match self.get(holder) {
                    Some(other) if other.slaves.contains(&node.kname) => {}
                    Some(_) => problems.push(format!("{}: holder {holder} does not list it as a slave", node.kname)),
                    None => problems.push(format!("{}: holder {holder} is not a known block device", node.kname)),
                }
            }
            for slave in &node.slaves {
                match self.get(slave) {
                    Some(other) if other.holders.contains(&node.kname) => {}
                    Some(_) => problems.push(format!("{}: slave {slave} does not list it as a holder", node.kname)),
                    None => problems.push(format!("{}: slave {slave} is not a known block device", node.kname)),
                }
            }
        }
        self.unresolved.extend(problems);
    }
}

impl BlockNode {
    /// The directory of the hardware device behind a disk: the target of its
    /// `device` link, fully resolved.
    pub fn device_path(&self, root: &dyn SysRoot) -> Option<String> {
        root.canonicalize(&format!("{}/device", self.sys_path)).ok()
    }

    /// The last `dddd:bb:dd.f` component on the way to the device, which is
    /// the controller a passthrough entry names (S-14).
    pub fn pci_address(device_path: &str) -> Option<String> {
        device_path.split('/').rev().find(|part| Self::is_pci_address(part)).map(str::to_owned)
    }

    fn is_pci_address(part: &str) -> bool {
        let bytes = part.as_bytes();
        bytes.len() == 12
            && bytes.iter().enumerate().all(|(i, b)| match i {
                4 | 7 => *b == b':',
                10 => *b == b'.',
                _ => b.is_ascii_hexdigit(),
            })
    }

    /// A text attribute of the hardware device, such as `device/model`.
    pub fn attribute(&self, root: &dyn SysRoot, name: &str) -> Option<String> {
        let text = root.read_optional(&format!("{}/{name}", self.sys_path)).ok()??;
        // SCSI pads with spaces and some bridges append literal NULs.
        let cleaned = text.replace("\\0", "").replace('\0', "");
        let cleaned = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
        (!cleaned.is_empty()).then_some(cleaned)
    }
}
