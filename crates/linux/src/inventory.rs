//! The assembling entry point: one unprivileged, read-only pass over sysfs,
//! udev, mountinfo, and swaps (execution contract step 1, E-14).
use crate::ident::{DiskFacts, DiskIdentity, StablePathKind};
use crate::md::MdNode;
use crate::mounts::{MountRecord, MountTable, SwapKind, SwapTable};
use crate::root::{ReadError, SysRoot};
use crate::sysfs::{BlockNode, BlockScan, NodeClass, Removable, Rotational};
use crate::udev::{DevNum, UdevAgreement, UdevRecord, UdevSource, UdevadmError};
use dockhand_core::geometry::{DiskGeometry, Extent};
use dockhand_core::ids::{DeviceRef, DiskId};
use dockhand_core::inventory::{BlockSource, Disk, Mount, PartType, Partition, PartitionTable, VolumeGroup};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// A core `Disk` plus what the core type has no field for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskEntry {
    pub disk: Disk,
    /// Says whether `disk.id` may be trusted for a write.
    pub identity: DiskIdentity,
    pub stable_path_kind: StablePathKind,
    pub rotational: Option<Rotational>,
    pub removable: Option<Removable>,
    pub diskseq: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockInventory {
    pub disks: Vec<DiskEntry>,
    /// Every block node that was read, including partitions, MD, and device-mapper.
    pub nodes: Vec<BlockNode>,
    pub md_nodes: Vec<MdNode>,
    pub mounts: Vec<Mount>,
    pub swaps: Vec<BlockSource>,
    pub volume_groups: Vec<VolumeGroup>,
    pub device_numbers: BTreeMap<String, DevNum>,
    /// What each kernel name is in inventory terms.
    pub block_sources: BTreeMap<String, BlockSource>,
    /// Things that could not be followed. Any entry means the view is
    /// incomplete, and an incomplete view blocks writes (spec section 9).
    pub unresolved: Vec<String>,
}

/// The T-75 outcome for one device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UdevVerdict {
    Agreement(UdevAgreement),
    DataFileUnreadable(ReadError),
    UdevadmFailed(UdevadmError),
}

/// T-75 across the host: the data file reader against udevadm, per device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UdevCheck {
    pub verdicts: Vec<(String, UdevVerdict)>,
}

impl UdevCheck {
    /// Runs `udevadm info` once per block device. Only meaningful on the real root.
    pub fn run(root: &dyn SysRoot) -> Result<Self, ReadError> {
        let scan = BlockScan::read(root)?;
        let verdict = |node: &BlockNode| match (UdevRecord::read(root, node.dev), UdevRecord::run_udevadm(&node.kname))
        {
            (Ok(data), Ok(udevadm)) => UdevVerdict::Agreement(data.compare(&udevadm)),
            (Err(error), _) => UdevVerdict::DataFileUnreadable(error),
            (_, Err(error)) => UdevVerdict::UdevadmFailed(error),
        };
        Ok(Self { verdicts: scan.nodes.iter().map(|n| (n.kname.clone(), verdict(n))).collect() })
    }

    pub fn all_agree(&self) -> bool {
        self.verdicts.iter().all(|(_, v)| matches!(v, UdevVerdict::Agreement(UdevAgreement::Agrees)))
    }

    /// The reader to use: the data files when they agree everywhere, udevadm otherwise.
    pub fn source(&self) -> UdevSource {
        if self.all_agree() { UdevSource::DataFiles } else { UdevSource::Udevadm }
    }
}

impl BlockInventory {
    /// Reads the whole inventory. Fails only when /sys/block itself cannot be
    /// listed. Everything smaller is recorded in `unresolved`.
    pub fn read(root: &dyn SysRoot, source: UdevSource) -> Result<Self, ReadError> {
        let scan = BlockScan::read(root)?;
        let mut unresolved = scan.unresolved.clone();
        let mut udev: BTreeMap<String, UdevRecord> = BTreeMap::new();
        for node in &scan.nodes {
            let record = match source {
                UdevSource::DataFiles => UdevRecord::read(root, node.dev).map_err(|e| e.to_string()),
                UdevSource::Udevadm => UdevRecord::run_udevadm(&node.kname).map_err(|e| e.to_string()),
            };
            match record {
                Ok(record) => drop(udev.insert(node.kname.clone(), record)),
                Err(error) => unresolved.push(format!("{}: no udev record ({error})", node.kname)),
            }
        }

        let is_disk = |n: &&BlockNode| n.class == NodeClass::Disk && n.size_bytes > 0;
        let mut facts: Vec<(&BlockNode, DiskFacts)> = Vec::new();
        for node in scan.nodes.iter().filter(is_disk) {
            let device_path = node.device_path(root);
            let empty = UdevRecord::default();
            let record = udev.get(&node.kname).unwrap_or(&empty);
            facts.push((node, DiskFacts::gather(root, node, record, device_path.as_deref())));
        }
        Self::separate_shared_identities(&mut facts);
        let disks: Vec<DiskEntry> =
            facts.into_iter().map(|(node, f)| Self::build_disk(&scan, node, f, &udev)).collect();

        let md_nodes: Vec<MdNode> = scan
            .nodes
            .iter()
            .filter(|n| n.class == NodeClass::Md)
            .map(|n| MdNode::read(root, n, udev.get(&n.kname), &mut unresolved))
            .collect();

        let mut inventory = Self {
            disks,
            md_nodes,
            mounts: Vec::new(),
            swaps: Vec::new(),
            volume_groups: Vec::new(),
            device_numbers: scan.device_numbers(),
            block_sources: BTreeMap::new(),
            unresolved,
            nodes: scan.nodes,
        };
        let mut groups: BTreeMap<String, BTreeSet<DeviceRef>> = BTreeMap::new();
        for node in &inventory.nodes {
            let source = inventory.classify(root, node, udev.get(&node.kname));
            inventory.block_sources.insert(node.kname.clone(), source);
        }
        for node in inventory.nodes.iter().filter(|n| n.class == NodeClass::DeviceMapper) {
            if let Some(BlockSource::LogicalVolume { vg }) = inventory.block_sources.get(&node.kname) {
                groups.entry(vg.clone()).or_default().extend(inventory.physical_volumes(node, 0));
            }
        }
        inventory.volume_groups = groups
            .into_iter()
            .map(|(name, pvs)| VolumeGroup { name, physical_volumes: pvs.into_iter().collect() })
            .collect();
        inventory.read_mounts_and_swaps(root);
        Ok(inventory)
    }

    pub fn core_disks(&self) -> Vec<Disk> {
        self.disks.iter().map(|entry| entry.disk.clone()).collect()
    }

    pub fn disk(&self, kname: &str) -> Option<&DiskEntry> {
        self.disks.iter().find(|entry| entry.disk.kname == kname)
    }

    pub fn node(&self, kname: &str) -> Option<&BlockNode> {
        self.nodes.iter().find(|n| n.kname == kname)
    }

    /// The inventory identity behind a kernel name, when it has one.
    pub fn device_ref(&self, kname: &str) -> Option<DeviceRef> {
        match self.block_sources.get(kname)? {
            BlockSource::Device(device) => Some(device.clone()),
            _ => None,
        }
    }

    /// A compact text view, one line per device, for logs and test output.
    pub fn summary(&self) -> String {
        let mut out = String::new();
        for entry in &self.disks {
            let d = &entry.disk;
            let state = if d.is_blank() { "blank".to_owned() } else { format!("{:?}", d.table).to_lowercase() };
            let trust = if entry.identity.is_ambiguous() { " AMBIGUOUS" } else { "" };
            let _ = writeln!(
                out,
                "{} {:?} {} B ({}/{}) model={:?} pci={} {state}\n  id={}{trust}\n  path={}",
                d.kname,
                d.transport,
                d.geometry.size_bytes,
                d.geometry.logical_sector,
                d.geometry.physical_sector,
                d.model,
                d.pci_address.as_deref().unwrap_or("-"),
                d.id,
                d.stable_path
            );
            for p in &d.partitions {
                let sig = p.signature.as_ref().map_or("no signature", |s| s.kind.label());
                let _ = writeln!(
                    out,
                    "  {} #{} lba {}..{} {:?} {sig}",
                    p.kname, p.number, p.extent.first_lba, p.extent.last_lba, p.part_type
                );
            }
        }
        for md in &self.md_nodes {
            let members: Vec<&str> = md.members.iter().map(|m| m.kname.as_str()).collect();
            let level = md.raw.level.as_deref().unwrap_or("?");
            let uuid = md.uuid.as_ref().map_or("?", |u| u.as_hex());
            let _ = writeln!(out, "{} {level} uuid={uuid} members={}", md.kname, members.join(","));
        }
        for mount in self.mounts.iter().filter(|m| !matches!(m.source, BlockSource::Unknown(_))) {
            let _ = writeln!(out, "mount {} {} <- {:?}", mount.target, mount.fstype, mount.source);
        }
        for swap in &self.swaps {
            let _ = writeln!(out, "swap <- {swap:?}");
        }
        let _ = writeln!(out, "unresolved: {}", self.unresolved.len());
        for line in &self.unresolved {
            let _ = writeln!(out, "  {line}");
        }
        out
    }

    /// Two disks that report the same WWN and serial cannot be told apart by
    /// identity, so both become ambiguous and get the hardware path appended.
    fn separate_shared_identities(facts: &mut [(&BlockNode, DiskFacts)]) {
        let mut seen: BTreeMap<DiskId, usize> = BTreeMap::new();
        for (_, f) in facts.iter() {
            *seen.entry(f.identity.id().clone()).or_default() += 1;
        }
        for (node, f) in facts.iter_mut().filter(|(_, f)| seen[f.identity.id()] > 1) {
            let place = f.pci_address.clone().unwrap_or_else(|| format!("seq{}", node.diskseq.unwrap_or(0)));
            let DiskIdentity::Ambiguous { reason, .. } = f.identity.shared() else { continue };
            f.identity = DiskIdentity::Ambiguous { id: DiskId(format!("{}@{place}", f.identity.id())), reason };
        }
    }

    fn build_disk(
        scan: &BlockScan,
        node: &BlockNode,
        facts: DiskFacts,
        udev: &BTreeMap<String, UdevRecord>,
    ) -> DiskEntry {
        let record = udev.get(&node.kname);
        let logical = u64::from(node.logical_sector.max(1));
        let mut partitions = Vec::new();
        let children = |n: &&BlockNode| matches!(&n.class, NodeClass::Partition { parent } if parent == &node.kname);
        for part in scan.nodes.iter().filter(children) {
            let (Some(number), Some(start)) = (part.partition_number, part.start_bytes) else { continue };
            let first_lba = start / logical;
            let sectors = (part.size_bytes / logical).max(1);
            let part_udev = udev.get(&part.kname);
            partitions.push(Partition {
                id: facts.identity.partition(number),
                kname: part.kname.clone(),
                number,
                extent: Extent { first_lba, last_lba: first_lba.saturating_add(sectors - 1) },
                part_type: part_udev.map_or_else(|| PartType::Other(String::new()), UdevRecord::part_type),
                part_uuid: part_udev.and_then(UdevRecord::part_uuid),
                signature: part_udev.and_then(UdevRecord::signature),
            });
        }
        partitions.sort_by_key(|p| p.number);
        // "None" is a claim that the disk is blank. Without a udev record, or
        // with partitions udev did not explain, the honest answer is unknown.
        let table = match record.map(UdevRecord::partition_table) {
            Some(PartitionTable::None) if !partitions.is_empty() => PartitionTable::Unknown,
            Some(table) => table,
            None => PartitionTable::Unknown,
        };
        let disk = Disk {
            id: facts.identity.id().clone(),
            kname: node.kname.clone(),
            model: facts.model,
            serial: facts.serial,
            wwn: facts.wwn,
            transport: facts.transport,
            geometry: DiskGeometry {
                size_bytes: node.size_bytes,
                logical_sector: node.logical_sector,
                physical_sector: node.physical_sector,
                alignment_offset: node.alignment_offset,
            },
            table,
            partitions,
            signature: record.and_then(UdevRecord::signature),
            pci_address: facts.pci_address,
            stable_path: facts.stable_path.path,
        };
        DiskEntry {
            disk,
            identity: facts.identity,
            stable_path_kind: facts.stable_path.kind,
            rotational: node.rotational,
            removable: node.removable,
            diskseq: node.diskseq,
        }
    }

    /// What one block node is, in the terms mounts and swaps are reported in.
    fn classify(&self, root: &dyn SysRoot, node: &BlockNode, udev: Option<&UdevRecord>) -> BlockSource {
        let unknown = || BlockSource::Unknown(node.kname.clone());
        match &node.class {
            NodeClass::Disk => self.disk(&node.kname).map(|e| DeviceRef::Disk(e.disk.id.clone())),
            NodeClass::Partition { parent } => self
                .disk(parent)
                .and_then(|e| e.disk.partitions.iter().find(|p| p.kname == node.kname))
                .map(|p| DeviceRef::Part(p.id.clone())),
            NodeClass::Md => {
                self.md_nodes.iter().find(|m| m.kname == node.kname).and_then(|m| m.uuid.clone()).map(DeviceRef::Array)
            }
            NodeClass::DeviceMapper => {
                let name = node.attribute(root, "dm/name").unwrap_or_default();
                let is_lvm = node.attribute(root, "dm/uuid").is_some_and(|uuid| uuid.starts_with("LVM-"));
                return match Self::volume_group_of(&name) {
                    Some(vg) if is_lvm => BlockSource::LogicalVolume { vg },
                    _ => BlockSource::Unknown(format!("{} ({name})", node.kname)),
                };
            }
            NodeClass::Zvol => {
                let dataset = udev.and_then(|u| u.links.iter().find_map(|l| l.strip_prefix("zvol/")));
                return dataset.map_or_else(unknown, |name| BlockSource::Dataset(name.to_owned()));
            }
            NodeClass::Other => None,
        }
        .map_or_else(unknown, BlockSource::Device)
    }

    /// device-mapper names an LV `vg-lv`, doubling any dash inside either name.
    fn volume_group_of(dm_name: &str) -> Option<String> {
        let bytes = dm_name.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            if bytes[i] == b'-' {
                if bytes.get(i + 1) == Some(&b'-') {
                    i += 2;
                    continue;
                }
                return (i > 0).then(|| dm_name[..i].replace("--", "-"));
            }
            i += 1;
        }
        None
    }

    /// The devices below a device-mapper node, through any stack of them.
    fn physical_volumes(&self, node: &BlockNode, depth: u8) -> Vec<DeviceRef> {
        let mut found = Vec::new();
        for slave in node.slaves.iter().filter_map(|kname| self.node(kname)) {
            if slave.class == NodeClass::DeviceMapper && depth < 8 {
                found.extend(self.physical_volumes(slave, depth + 1));
            } else if let Some(device) = self.device_ref(&slave.kname) {
                found.push(device);
            }
        }
        found
    }

    fn read_mounts_and_swaps(&mut self, root: &dyn SysRoot) {
        let table = match MountTable::read(root) {
            Ok(table) => table,
            Err(error) => {
                self.unresolved.push(format!("mounts: {error}"));
                MountTable::default()
            }
        };
        self.unresolved.extend(table.malformed.iter().map(|line| format!("mounts: unparsed line {line:?}")));
        let mounts: Vec<Mount> = table
            .records
            .iter()
            .map(|r| Mount {
                source: self.mount_source(root, r),
                target: r.target.clone(),
                fstype: r.fstype.clone(),
                options: r.options.clone(),
            })
            .collect();
        self.mounts = mounts;
        match SwapTable::read(root) {
            Ok(swaps) => {
                self.unresolved.extend(swaps.malformed.iter().map(|line| format!("swaps: unparsed line {line:?}")));
                let resolved = swaps.records.iter().map(|swap| match swap.kind {
                    // A swap file sits on a filesystem, and that filesystem's
                    // device is what active swap protects (DH-21).
                    SwapKind::File => match table.containing(&swap.path) {
                        Some(record) => self.mount_source(root, record),
                        None => BlockSource::Unknown(swap.path.clone()),
                    },
                    _ => self.path_source(root, &swap.path),
                });
                self.swaps = resolved.collect();
            }
            Err(error) => self.unresolved.push(format!("swaps: {error}")),
        }
    }

    fn mount_source(&self, root: &dyn SysRoot, record: &MountRecord) -> BlockSource {
        if record.fstype == "zfs" {
            return BlockSource::Dataset(record.source.clone());
        }
        let by_number = self.nodes.iter().find(|n| n.dev == record.dev).and_then(|n| self.block_sources.get(&n.kname));
        match by_number {
            Some(source) => source.clone(),
            // Filesystems such as btrfs mount under an anonymous device
            // number, so the source path is the only lead.
            None if record.dev.major == 0 && record.source.starts_with("/dev/") => {
                self.path_source(root, &record.source)
            }
            None => BlockSource::Unknown(record.source.clone()),
        }
    }

    /// Resolves a /dev path, following its symlinks when the root has them.
    fn path_source(&self, root: &dyn SysRoot, path: &str) -> BlockSource {
        let real = root.canonicalize(path).unwrap_or_else(|_| path.to_owned());
        let kname = real.strip_prefix("/dev/").map(|name| name.replace('/', "!"));
        let known = kname.and_then(|kname| self.block_sources.get(&kname).cloned());
        known.unwrap_or_else(|| BlockSource::Unknown(path.to_owned()))
    }
}
