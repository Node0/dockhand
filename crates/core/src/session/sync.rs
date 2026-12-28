//! Keeping drafts honest when the world moves: after a handoff, after an
//! apply, and after a rescan.
use super::dialog::Dialog;
use super::{ApplyReport, Session};
use crate::ids::{DeviceRef, StableId};
use crate::inventory::{Health, Inventory, PartType};
use crate::planner::FormatTarget;
use crate::remedy::{Manager, Predicate, Remedy};

impl Session {
    /// Follows a handoff. Navigation never applies an operation, and an
    /// approval is never transferred.
    pub(super) fn follow_handoff(
        &mut self,
        inventory: &Inventory,
        manager: Manager,
        predicate: Predicate,
        remedy: &Remedy,
    ) {
        if !self.push_return(predicate, inventory.generation) {
            return;
        }
        self.active = manager;
        self.tab_focus = false;
        let targets: &[StableId] = match remedy {
            Remedy::GoTo { targets, .. } => targets,
            _ => &[],
        };
        match manager {
            Manager::Partition => {
                self.partition.staged = targets
                    .iter()
                    .filter_map(|t| match t {
                        StableId::Device(DeviceRef::Disk(disk)) => Some(disk.clone()),
                        _ => None,
                    })
                    .collect();
                self.say("These disks are staged for one Linux RAID partition each. Press W to review.");
            }
            Manager::Mdadm => self.say("Check the members in slot order, then press W to review the array."),
            _ => {}
        }
    }

    /// Whether the state a return point waits for has been reached.
    pub fn predicate_holds(&self, inventory: &Inventory, predicate: Predicate) -> bool {
        match predicate {
            Predicate::VerifiedLinuxRaidPartitions => {
                !self.md.checked.is_empty()
                    && self.md.checked.iter().all(|d| self.raid_partition_of(inventory, d).is_some())
            }
            Predicate::VerifiedArray => {
                inventory.array_named(&self.md.name).is_some_and(|a| inventory.array_health(&a.uuid) == Health::Healthy)
            }
            Predicate::VerifiedFilesystem => true,
            Predicate::ProviderReady => inventory.providers.iter().all(|p| p.state.is_usable()),
            Predicate::PveStorageDisabled | Predicate::PveGuestsStopped => true,
        }
    }

    /// The free Linux RAID partition that stands for a checked member.
    fn raid_partition_of(&self, inventory: &Inventory, device: &DeviceRef) -> Option<DeviceRef> {
        match device {
            DeviceRef::Disk(disk) => inventory
                .disk(disk)?
                .partitions
                .iter()
                .find(|p| p.part_type == PartType::LinuxRaid)
                .map(|p| DeviceRef::Part(p.id.clone())),
            DeviceRef::Part(part) => inventory.partition(part).map(|_| device.clone()),
            DeviceRef::Array(_) => None,
        }
    }

    /// Returns to the origin of the last handoff, with the draft resolved
    /// against the verified result. A planned output is resolved through its
    /// producing operation, never through a guessed path.
    pub(super) fn return_to_origin(&mut self, inventory: &Inventory) {
        let Some(point) = self.return_stack.pop() else { return };
        self.active = point.origin;
        self.tab_focus = false;
        match point.predicate {
            Predicate::VerifiedLinuxRaidPartitions => {
                // Same disks, same order, now as their verified partitions.
                self.md.checked = self.md.checked.iter().filter_map(|d| self.raid_partition_of(inventory, d)).collect();
                self.say("Back in MDADM Manager with the verified partitions, in the same order.");
            }
            Predicate::VerifiedArray => {
                if let Some(array) = inventory.array_named(&self.md.name) {
                    let device = DeviceRef::Array(array.uuid.clone());
                    self.filesystem.target = Some(FormatTarget::Existing(device.clone()));
                    let rows = self.rows(inventory);
                    if let Some(at) = rows.iter().position(|r| r.target == super::RowTarget::Device(device.clone())) {
                        self.filesystem.cursor = at;
                    }
                    self.say("Back in Filesystem Manager. Your label and mount path were kept.");
                }
            }
            _ => self.say("Back where you left off."),
        }
    }

    /// Called by the runner after it applied a plan and rescanned.
    pub fn applied(&mut self, inventory: &Inventory, report: ApplyReport) {
        if report.verified {
            // The verified result replaces the draft that produced it.
            match self.active {
                Manager::Partition => {
                    self.partition.staged.clear();
                    self.partition.undo.clear();
                }
                Manager::Mdadm => {
                    self.md.checked.clear();
                    self.md.undo.clear();
                }
                Manager::Zfs => {
                    self.zfs.checked.clear();
                    self.zfs.undo.clear();
                }
                Manager::Filesystem => {}
            }
        }
        self.drop_vanished(inventory);
        let waiting = self.return_stack.last().map(|p| p.predicate);
        // The MD draft still names the disks; it is satisfied once each has its partition.
        let offers_return = report.verified && waiting.is_some_and(|p| self.predicate_holds(inventory, p));
        let mut lines = report.lines;
        lines.extend(report.diagnostics.iter().map(|d| d.render()));
        self.dialog = Some(Dialog::Outcome { verified: report.verified, lines, offers_return });
    }

    /// Called by the runner after a rescan. A refresh with relevant changes
    /// invalidates an open approval, and a replaced device leaves the draft.
    pub fn refreshed(&mut self, inventory: &Inventory) {
        let dropped = self.drop_vanished(inventory);
        match self.dialog.take() {
            Some(Dialog::Review { plan, raw, lines, brief, summary, page, seen, detail, accepted, focus }) => {
                if plan.check_fresh(inventory).is_err() || plan.generation != inventory.generation {
                    self.say("The inventory changed. The approval expired and nothing was written. Review again.");
                } else {
                    self.dialog =
                        Some(Dialog::Review { plan, raw, lines, brief, summary, page, seen, detail, accepted, focus });
                }
            }
            Some(Dialog::MissingTool { provider, because, remedy, kept, details }) => {
                let ready = inventory.provider(provider).is_some_and(|p| p.state.is_usable());
                if ready {
                    // Back to the exact field, with the draft untouched.
                    self.say(format!("{} is ready. Your draft was kept: {kept}", provider.display_name()));
                } else {
                    self.say(format!("{} is still not ready.", provider.display_name()));
                    self.dialog = Some(Dialog::MissingTool { provider, because, remedy, kept, details });
                }
            }
            // A refusal is re-evaluated by asking again.
            Some(Dialog::Blocked { .. }) => {
                self.say("Checked again. Repeat the action to see whether it is still blocked.")
            }
            other => self.dialog = other,
        }
        if dropped > 0 {
            self.say(format!("{dropped} selected device(s) changed identity and left the draft. Nothing was written."));
        }
    }

    /// Removes selections whose identity is gone. A replacement disk in the
    /// same slot is a different disk and stays unselected.
    fn drop_vanished(&mut self, inventory: &Inventory) -> usize {
        let before = self.partition.staged.len() + self.md.checked.len() + self.zfs.checked.len();
        self.partition.staged.retain(|d| inventory.disk(d).is_some());
        self.zfs.checked.retain(|d| inventory.disk(d).is_some());
        self.md.checked.retain(|d| match d {
            DeviceRef::Disk(disk) => inventory.disk(disk).is_some(),
            DeviceRef::Part(part) => inventory.partition(part).is_some(),
            DeviceRef::Array(uuid) => inventory.array(uuid).is_some(),
        });
        if let Some(FormatTarget::Existing(device)) = &self.filesystem.target
            && inventory.device_size(device).is_none()
        {
            self.filesystem.target = None;
        }
        before - (self.partition.staged.len() + self.md.checked.len() + self.zfs.checked.len())
    }
}
