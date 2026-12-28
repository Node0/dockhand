//! Live inventory: read-only and unprivileged. MD through sysfs and udev, ZFS
//! through the line-format adapter. Unknowns stay visible, and anything that
//! could not be followed makes the view incomplete, which blocks writes.
use crate::command::{Outcome, ReadOnly};
use dockhand_core::ids::{DeviceRef, Generation};
use dockhand_core::inventory::{ArrayState, Inventory, MdArray, MdSlot, MemberState, Pool};
use dockhand_core::layout::{Raid10Kind, Raid10Layout};
use dockhand_core::pve::{PveUnreadable, PveView};
use dockhand_linux::{BlockInventory, HostRoot, MdNode, SysRoot, UdevSource};
use dockhand_providers::md::MdLevelName;
use dockhand_providers::zfs::{DatasetColumn, DatasetList, GetColumns, PoolColumn, PoolFacts, PoolStatus};
use dockhand_provision::{Diagnosis, LiveHost};

pub struct LiveScan;

impl LiveScan {
    /// Reads the host. Never needs root; whatever needs root is reported as
    /// "needs root", not as missing.
    pub fn inventory(generation: u64) -> Result<Inventory, String> {
        Self::inventory_with(generation, None)
    }

    /// The same, with the Proxmox view the root reader supplied, when Dockhand
    /// was started as root and split (DH-16, DH-17).
    pub fn inventory_with(generation: u64, pve: Option<PveView>) -> Result<Inventory, String> {
        let root = HostRoot::system();
        let block = BlockInventory::read(&root, UdevSource::DataFiles).map_err(|e| e.to_string())?;
        let diagnosis = Diagnosis::probe(&LiveHost::new());
        let mut inventory = Self::assemble(generation, &root, &block, diagnosis, Self::pools(&block));
        if let (Some(view), true) = (pve, inventory.host.product.is_proxmox()) {
            inventory.pve = view;
        }
        Ok(inventory)
    }

    /// Puts the pieces together. Separate from the reading so it can be tested.
    pub fn assemble(
        generation: u64,
        root: &dyn SysRoot,
        block: &BlockInventory,
        diagnosis: Diagnosis,
        pools: Result<Vec<Pool>, String>,
    ) -> Inventory {
        let mut incomplete: Vec<String> = block.unresolved.clone();
        for entry in &block.disks {
            // An identity that is not unique cannot be a write target.
            if entry.identity.is_ambiguous() {
                incomplete.push(format!("{} has no stable, unique identity", entry.disk.kname));
            }
        }
        let arrays = block.md_nodes.iter().filter_map(|node| Self::array(block, node, &mut incomplete)).collect();
        let pools = pools.unwrap_or_else(|why| {
            incomplete.push(format!("ZFS pools could not be read: {why}"));
            Vec::new()
        });
        let host_name =
            root.read_to_string("/proc/sys/kernel/hostname").map(|s| s.trim().to_owned()).unwrap_or_default();
        let mut host = diagnosis.host;
        host.name = host_name;
        // Only the root reader reads Proxmox configuration (DH-17). Without
        // it, registrations are unknown and every write is blocked.
        let pve =
            if host.product.is_proxmox() { PveView::Unreadable(PveUnreadable::NeedsRoot) } else { PveView::NotProxmox };
        Inventory {
            generation: Generation(generation),
            host,
            disks: block.core_disks(),
            arrays,
            pools,
            volume_groups: block.volume_groups.clone(),
            mounts: block.mounts.clone(),
            swaps: block.swaps.clone(),
            providers: diagnosis.statuses,
            pve,
            protected_pools: Vec::new(),
            mount_root: "/srv".to_owned(),
            incomplete,
        }
    }

    /// One MD array from its sysfs values. Arrays are identified by UUID,
    /// never by their /dev/md name (E-4).
    fn array(block: &BlockInventory, node: &MdNode, incomplete: &mut Vec<String>) -> Option<MdArray> {
        let Some(uuid) = node.uuid.clone() else {
            incomplete.push(format!("{} has no readable array UUID", node.kname));
            return None;
        };
        let level = node.raw.level.as_deref().and_then(MdLevelName::parse).and_then(|name| {
            // sysfs does not say which RAID 10 layout; near 2 is mdadm's default.
            name.with_layout(None)
                .or_else(|| name.with_layout(Some(Raid10Layout { kind: Raid10Kind::Near, copies: 2 })))
        });
        let Some(level) = level else {
            let why = match node.raw.level.as_deref() {
                // A partly assembled array: udev claimed a member, nothing started it.
                None | Some("") => {
                    let members: Vec<&str> = node.members.iter().map(|m| m.kname.as_str()).collect();
                    format!("{} is an inactive, partly assembled array holding {}", node.kname, members.join(", "))
                }
                Some(other) => format!("{} has a level Dockhand does not model: {other}", node.kname),
            };
            incomplete.push(why);
            return None;
        };
        let raid_disks = node.raid_disks().unwrap_or(node.members.len() as u32);
        let mut slots: Vec<MdSlot> =
            (0..raid_disks).map(|slot| MdSlot { slot, device: None, state: MemberState::Missing }).collect();
        for member in &node.members {
            let device = block.device_ref(&member.kname);
            if device.is_none() {
                incomplete.push(format!("member {} of {} is not a known device", member.kname, node.kname));
            }
            let state = match member.state.as_deref() {
                Some(s) if s.contains("faulty") => MemberState::Faulty,
                // A member being rebuilt holds a slot and still says `spare`. Only a
                // slotless one is a hot spare. Seen on 24.04 with real NVMe members.
                Some(s) if s.contains("spare") && member.slot.is_some() => MemberState::Rebuilding,
                Some(s) if s.contains("spare") => MemberState::Spare,
                Some(s) if s.contains("in_sync") => MemberState::InSync,
                _ => MemberState::Rebuilding,
            };
            match member.slot.and_then(|s| slots.get_mut(s as usize)) {
                Some(slot) => *slot = MdSlot { slot: slot.slot, device, state },
                None if state == MemberState::Spare => {
                    let slot = slots.len() as u32;
                    slots.push(MdSlot { slot, device, state });
                }
                None => {}
            }
        }
        let degraded = node.degraded().unwrap_or(0);
        let state = match node.raw.array_state.as_deref() {
            Some("inactive" | "clear") => ArrayState::Inactive,
            Some("readonly" | "read-auto") => ArrayState::ReadOnly,
            _ if degraded > level.tolerated_slots(raid_disks) => ArrayState::Failed,
            _ if degraded > 0 => ArrayState::Degraded,
            Some("active" | "write-pending" | "active-idle") => ArrayState::Active,
            _ => ArrayState::Clean,
        };
        let signature = node.signature.clone();
        Some(MdArray {
            uuid,
            kname: node.kname.clone(),
            // udev gives `homehost:name`. The array's own name is the part after the host.
            name: node
                .name
                .as_deref()
                .map(|n| n.split_once(':').map_or(n, |(_, name)| name).to_owned())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| node.kname.clone()),
            level,
            metadata: node.raw.metadata_version.clone().unwrap_or_default(),
            chunk_bytes: node.chunk_bytes().filter(|c| *c > 0),
            slots,
            state,
            size_bytes: node.size_bytes,
            signature,
            sync_action: node.raw.sync_action.clone(),
        })
    }

    fn text(command: ReadOnly) -> Result<Option<String>, String> {
        match command.run() {
            Outcome::Missing => Ok(None),
            Outcome::TimedOut => Err(format!("{} did not answer in time", command.argv().join(" "))),
            Outcome::Finished { exit: Some(0), output } => Ok(Some(output)),
            Outcome::Finished { exit, output } => {
                Err(format!("{} exited {exit:?}: {}", command.argv().join(" "), output.lines().next().unwrap_or("")))
            }
        }
    }

    /// Imported pools. No tools, or no module loaded, is an empty list: the
    /// provider diagnosis says why. A failure to parse is an error, not empty.
    fn pools(block: &BlockInventory) -> Result<Vec<Pool>, String> {
        // Running zpool with no module loaded would try to load one. Do not.
        if !std::path::Path::new("/sys/module/zfs").exists() {
            return Ok(Vec::new());
        }
        let Some(status) = Self::text(ReadOnly::ZpoolStatus)? else { return Ok(Vec::new()) };
        if status.trim() == "no pools available" {
            return Ok(Vec::new());
        }
        let statuses = PoolStatus::parse_lines(&status).map_err(|e| format!("{e:?}"))?;
        let list = Self::text(ReadOnly::ZpoolList)?.unwrap_or_default();
        let columns = [
            PoolColumn::Name,
            PoolColumn::Size,
            PoolColumn::Allocated,
            PoolColumn::Free,
            PoolColumn::Health,
            PoolColumn::Guid,
        ];
        let mut facts = PoolFacts::parse_list(&list, &columns).map_err(|e| format!("{e:?}"))?;
        let get = Self::text(ReadOnly::ZpoolGet)?.unwrap_or_default();
        for extra in PoolFacts::parse_get(&get, GetColumns::NamePropertyValueSource).map_err(|e| format!("{e:?}"))? {
            if let Some(fact) = facts.iter_mut().find(|f| f.name == extra.name) {
                fact.merge(&extra);
            }
        }
        let zfs_list = Self::text(ReadOnly::ZfsList)?.unwrap_or_default();
        let dataset_columns = [
            DatasetColumn::Name,
            DatasetColumn::Kind,
            DatasetColumn::Used,
            DatasetColumn::Available,
            DatasetColumn::Mountpoint,
            DatasetColumn::Mounted,
        ];
        let datasets = DatasetList::parse_lines(&zfs_list, &dataset_columns).map_err(|e| format!("{e:?}"))?;
        let mut pools = Vec::new();
        for status in statuses {
            let mut pool = status.into_pool(&facts, &datasets).map_err(|e| format!("{e:?}"))?;
            for leaf in pool.vdevs.iter_mut().flat_map(|v| v.leaves.iter_mut()) {
                // Resolve the path the tool printed to an inventory device.
                leaf.device = std::fs::canonicalize(&leaf.path)
                    .ok()
                    .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                    .and_then(|kname| block.device_ref(&kname));
            }
            pools.push(pool);
        }
        Ok(pools)
    }

    /// Whether a reference still resolves. Used after a rescan.
    pub fn resolves(inventory: &Inventory, device: &DeviceRef) -> bool {
        inventory.device_size(device).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dockhand_core::ids::ArrayUuid;
    use dockhand_linux::{DevNum, MdMemberRaw, MdRaw};
    use std::collections::BTreeMap;

    fn block() -> BlockInventory {
        BlockInventory {
            disks: Vec::new(),
            nodes: Vec::new(),
            md_nodes: Vec::new(),
            mounts: Vec::new(),
            swaps: Vec::new(),
            volume_groups: Vec::new(),
            device_numbers: BTreeMap::new(),
            block_sources: BTreeMap::new(),
            unresolved: Vec::new(),
        }
    }

    fn member(kname: &str, slot: Option<u32>, state: &str) -> MdMemberRaw {
        MdMemberRaw { kname: kname.to_owned(), slot, state: Some(state.to_owned()) }
    }

    fn node(level: &str, raid_disks: &str, members: Vec<MdMemberRaw>) -> MdNode {
        MdNode {
            kname: "md127".to_owned(),
            dev: DevNum { major: 9, minor: 127 },
            uuid: ArrayUuid::parse("8b01a59a-e81f-215a-f201-29420f418749"),
            name: Some("labhost:five".to_owned()),
            raw: MdRaw {
                level: Some(level.to_owned()),
                raid_disks: Some(raid_disks.to_owned()),
                array_state: Some("clean".to_owned()),
                degraded: Some("1".to_owned()),
                metadata_version: Some("1.2".to_owned()),
                ..MdRaw::default()
            },
            members,
            size_bytes: 0,
            signature: None,
        }
    }

    // The values below are what sysfs showed on 24.04 with real NVMe members
    // (fixtures/ubuntu-24.04-nvme-lab/04-raid5).

    #[test]
    fn the_array_name_drops_the_homehost_prefix() {
        let n = node("raid5", "3", vec![member("a", Some(0), "in_sync")]);
        let array = LiveScan::array(&block(), &n, &mut Vec::new()).unwrap();
        assert_eq!(array.name, "five");
    }

    #[test]
    fn a_spare_that_holds_a_slot_is_rebuilding_and_a_slotless_one_is_a_spare() {
        let members = vec![
            member("a", Some(0), "in_sync"),
            member("b", Some(1), "in_sync"),
            member("c", Some(2), "spare"),
            member("d", None, "spare"),
        ];
        let array = LiveScan::array(&block(), &node("raid5", "3", members), &mut Vec::new()).unwrap();
        let states: Vec<MemberState> = array.slots.iter().map(|s| s.state).collect();
        assert_eq!(states, [MemberState::InSync, MemberState::InSync, MemberState::Rebuilding, MemberState::Spare]);
        assert_eq!(array.state, ArrayState::Degraded);
    }

    #[test]
    fn a_faulty_member_loses_its_slot_and_the_slot_reads_as_missing() {
        let members =
            vec![member("a", Some(0), "in_sync"), member("b", None, "faulty"), member("c", Some(2), "in_sync")];
        let array = LiveScan::array(&block(), &node("raid5", "3", members), &mut Vec::new()).unwrap();
        assert_eq!(array.slots[1].state, MemberState::Missing);
        assert_eq!(array.slots.len(), 3);
    }

    #[test]
    fn a_partly_assembled_array_makes_the_inventory_incomplete() {
        // udev claimed a leg that exposed an old superblock: level is empty.
        let mut n = node("", "", vec![member("md126", None, "spare")]);
        n.raw.array_state = Some("inactive".to_owned());
        let mut incomplete = Vec::new();
        assert!(LiveScan::array(&block(), &n, &mut incomplete).is_none());
        assert_eq!(incomplete, ["md127 is an inactive, partly assembled array holding md126"]);
    }
}
