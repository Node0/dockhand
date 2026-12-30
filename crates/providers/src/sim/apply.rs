//! What each action does to the synthetic inventory.
use super::parts;
use dockhand_core::ids::{ArrayUuid, DeviceRef};
use dockhand_core::inventory::{
    ArrayState, BlockSource, DatasetKind, Inventory, LeafState, MdArray, MdSlot, MemberState, PartType, PartitionTable,
    SigKind, VdevClass, VdevKind,
};
use dockhand_core::layout::{MdLevel, Vdev};
use dockhand_core::plan::{Action, PlanDevice};

fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

fn derived_uuid(seed: &str) -> String {
    format!("{:016x}{:016x}", fnv(seed), fnv(&format!("{seed}/b")))
}

/// MD metadata 1.2 keeps a data offset on each member. 128 MiB is typical of
/// what mdadm reserves on a large member.
const MD_DATA_OFFSET: u64 = 128 << 20;

fn resolve(inventory: &Inventory, device: &PlanDevice) -> Result<DeviceRef, String> {
    match device {
        PlanDevice::Existing { device, .. } => Ok(device.clone()),
        // Resolved through the verified producing step, by UUID: E-4.
        PlanDevice::Pending { name } => inventory
            .array_named(name)
            .map(|a| DeviceRef::Array(a.uuid.clone()))
            .ok_or_else(|| format!("leg {name} was not created earlier in this plan")),
    }
}

/// Applies one action. Returns a one-line description of what changed, which
/// for an array begins with its name.
pub(super) fn apply_action(inventory: &mut Inventory, action: &Action, sequence: u64) -> Result<String, String> {
    match action {
        Action::GptInitialize { disk, .. } => {
            let target = inventory.disks.iter_mut().find(|d| &d.id == disk).ok_or("disk is gone")?;
            if !target.is_blank() {
                return Err(format!("{} is no longer blank", target.kname));
            }
            target.table = PartitionTable::Gpt;
            Ok(format!("{} has a new empty GPT", target.kname))
        }
        Action::GptAddPartition { disk, extent, .. } => {
            let target = inventory.disks.iter_mut().find(|d| &d.id == disk).ok_or("disk is gone")?;
            if target.partitions.iter().any(|p| p.extent.overlaps(*extent)) {
                return Err(format!("the extent overlaps an existing partition on {}", target.kname));
            }
            let id = parts::add_partition(target, extent.sectors(), PartType::LinuxRaid, None);
            let part = target.partitions.last_mut().expect("just added");
            part.extent = *extent;
            Ok(format!("{} added as {}", part.kname, id.0))
        }
        Action::MdCreate { name, level, chunk_bytes, metadata, devices, spares, .. } => {
            let members: Vec<DeviceRef> = devices.iter().map(|d| resolve(inventory, d)).collect::<Result<_, _>>()?;
            for member in &members {
                if inventory.array_holding(member).is_some() || inventory.device_signature(member).is_some() {
                    return Err(format!("{} is not free", inventory.device_label(member)));
                }
            }
            let uuid = ArrayUuid::parse(&derived_uuid(&format!("{name}/{sequence}"))).expect("32 hex digits");
            let sizes: Vec<u64> = members.iter().filter_map(|m| inventory.device_size(m)).collect();
            let smallest = sizes.iter().copied().min().unwrap_or(0).saturating_sub(MD_DATA_OFFSET);
            let slots = members.len() as u32;
            let size = match level {
                MdLevel::Linear | MdLevel::Raid0 => sizes.iter().map(|s| s.saturating_sub(MD_DATA_OFFSET)).sum(),
                other => smallest * u64::from(other.data_slots(slots)),
            };
            // The kernel hands out md127 downward for named arrays.
            let node = (0..=127u32)
                .rev()
                .map(|n| format!("md{n}"))
                .find(|k| !inventory.arrays.iter().any(|a| &a.kname == k))
                .ok_or("no free md node")?;
            for member in &members {
                set_signature(inventory, member, SigKind::LinuxRaidMember, uuid.as_hex(), Some(name));
            }
            let mut md_slots: Vec<MdSlot> = members
                .into_iter()
                .enumerate()
                .map(|(i, device)| MdSlot { slot: i as u32, device: Some(device), state: MemberState::InSync })
                .collect();
            for (i, spare) in spares.iter().enumerate() {
                let device = resolve(inventory, spare)?;
                md_slots.push(MdSlot { slot: slots + i as u32, device: Some(device), state: MemberState::Spare });
            }
            let short = uuid.short().to_owned();
            inventory.arrays.push(MdArray {
                uuid,
                kname: node.clone(),
                name: name.clone(),
                level: *level,
                metadata: metadata.mdadm_value().to_owned(),
                chunk_bytes: *chunk_bytes,
                slots: md_slots,
                state: ArrayState::Clean,
                size_bytes: size,
                signature: None,
                sync_action: Some("idle".to_owned()),
            });
            Ok(format!("{name} verified as {node} by UUID {short}"))
        }
        Action::MkfsExt4 { device, label, .. } => {
            if inventory.device_signature(device).is_some() {
                return Err(format!("{} already carries a signature", inventory.device_label(device)));
            }
            let uuid = derived_uuid(&format!("ext4/{label}/{sequence}"));
            let uuid = format!("{}-{}-{}-{}-{}", &uuid[..8], &uuid[8..12], &uuid[12..16], &uuid[16..20], &uuid[20..32]);
            set_signature(inventory, device, SigKind::Ext4, &uuid, Some(label));
            Ok(format!("{} holds ext4 {label}, UUID {uuid}", inventory.device_label(device)))
        }
        Action::Mount { device, mountpoint, options, .. } => {
            if inventory.mounts.iter().any(|m| &m.target == mountpoint) {
                return Err(format!("{mountpoint} is already a mountpoint"));
            }
            let mut mount = parts::mount(BlockSource::Device(device.clone()), mountpoint, "ext4");
            mount.options = format!("rw,{options}");
            inventory.mounts.push(mount);
            Ok(format!("{} mounted at {mountpoint}", inventory.device_label(device)))
        }
        Action::ZpoolCreate { spec, .. } => {
            // GUIDs use the full unsigned range; keep the top bit set so the
            // fixture exercises it (T-43).
            let guid = fnv(&format!("{}/{sequence}", spec.name)) | (1 << 63);
            let mut vdevs = Vec::new();
            let classes = [
                (VdevClass::Data, &spec.data),
                (VdevClass::Special, &spec.special),
                (VdevClass::Dedup, &spec.dedup),
                (VdevClass::Log, &spec.logs),
            ];
            let mut raw = 0u64;
            for (class, list) in classes {
                for (index, vdev) in list.iter().enumerate() {
                    let (kind, name) = match vdev {
                        Vdev::Disk(d) => {
                            (VdevKind::Disk, inventory.disk(d).map_or_else(|| d.0.clone(), |x| x.kname.clone()))
                        }
                        Vdev::Mirror(_) => (VdevKind::Mirror, format!("mirror-{index}")),
                        Vdev::Raidz { parity, .. } => {
                            (VdevKind::Raidz(parity.count() as u8), format!("raidz{}-{index}", parity.count()))
                        }
                        Vdev::Draid { parity, .. } => {
                            (VdevKind::Draid(parity.count() as u8), format!("draid{}-{index}", parity.count()))
                        }
                    };
                    let mut leaves = Vec::new();
                    for id in vdev.disks() {
                        let disk = inventory.disk(id).ok_or("disk is gone")?;
                        if !disk.is_blank() {
                            return Err(format!("{} is no longer blank", disk.kname));
                        }
                        raw += disk.geometry.size_bytes;
                        leaves.push(parts::leaf(disk, LeafState::Online));
                    }
                    let mut built = parts::vdev(kind, &name, leaves);
                    built.class = class;
                    vdevs.push(built);
                }
            }
            for id in spec.all_disks() {
                // OpenZFS partitions a whole disk it is given.
                if let Some(disk) = inventory.disks.iter_mut().find(|d| &d.id == id) {
                    disk.table = PartitionTable::Gpt;
                    disk.signature = Some(parts::signature(SigKind::ZfsMember, &guid.to_string(), Some(&spec.name)));
                }
            }
            // The pool root keeps mountpoint=none: DH-20.
            let root = parts::dataset(&spec.name, DatasetKind::Filesystem, None, 0, raw);
            inventory.pools.push(parts::pool(
                &spec.name,
                guid,
                vdevs,
                raw,
                vec![root],
                spec.portability.compatibility(),
            ));
            Ok(format!("{} verified by GUID {guid}", spec.name))
        }
        Action::ZfsCreate { dataset, mountpoint, .. } => {
            let pool_name = dataset.split('/').next().unwrap_or(dataset).to_owned();
            let pool = inventory.pools.iter_mut().find(|p| p.name == pool_name).ok_or("pool is not imported")?;
            if pool.datasets.iter().any(|d| &d.name == dataset) {
                return Err(format!("{dataset} already exists"));
            }
            let available = pool.free_bytes;
            pool.datasets.push(parts::dataset(dataset, DatasetKind::Filesystem, Some(mountpoint), 0, available));
            inventory.mounts.push(parts::mount(BlockSource::Dataset(dataset.clone()), mountpoint, "zfs"));
            Ok(format!("{dataset} mounted at {mountpoint}"))
        }
        Action::ZpoolExport { pool, name } => {
            let before = inventory.pools.len();
            inventory
                .mounts
                .retain(|m| !matches!(&m.source, BlockSource::Dataset(d) if d.split('/').next() == Some(name)));
            inventory.pools.retain(|p| p.guid != *pool);
            if inventory.pools.len() == before {
                return Err(format!("pool {name} was not imported"));
            }
            Ok(format!("{name} is no longer imported"))
        }
        Action::Display { argv, .. } => Ok(format!("displayed: {}", argv.join(" "))),
    }
}

fn set_signature(inventory: &mut Inventory, device: &DeviceRef, kind: SigKind, uuid: &str, label: Option<&str>) {
    let signature = Some(parts::signature(kind, uuid, label));
    match device {
        DeviceRef::Disk(id) => {
            if let Some(disk) = inventory.disks.iter_mut().find(|d| &d.id == id) {
                disk.signature = signature;
            }
        }
        DeviceRef::Part(id) => {
            if let Some(part) = inventory.disks.iter_mut().flat_map(|d| d.partitions.iter_mut()).find(|p| &p.id == id) {
                part.signature = signature;
            }
        }
        DeviceRef::Array(uuid) => {
            if let Some(array) = inventory.arrays.iter_mut().find(|a| &a.uuid == uuid) {
                array.signature = signature;
            }
        }
    }
}
