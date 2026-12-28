//! Keys that act on the current manager. Every action goes through the
//! planner; a refusal becomes a dialog, never a silent no-op.
use super::dialog::Dialog;
use super::rows::{RowState, RowTarget};
use super::{Ask, Effect, Field, Key, Session};
use crate::diagnostic::{DiagCode, Diagnostic};
use crate::ids::DeviceRef;
use crate::inventory::Inventory;
use crate::layout::{MdArraySpec, PoolSpec};
use crate::plan::{Lowering, PlanOutcome};
use crate::planner::{FormatTarget, Intent, Planner, PoolPurpose, spec_label};
use crate::provider::Provider;
use crate::remedy::{Manager, Predicate, Remedy};

impl Session {
    pub(super) fn manager_key(&mut self, inventory: &Inventory, key: Key) -> Effect {
        let row = self.current_row(inventory);
        match (self.active, key) {
            (_, Key::Space) => self.toggle(inventory),
            (_, Key::Char('w' | 'W')) => self.ask = Some(Ask::Review),
            (Manager::Mdadm | Manager::Zfs, Key::Char('l' | 'L')) => self.open_layout_picker(inventory),
            (_, Key::Char('u' | 'U')) if self.active != Manager::Filesystem => self.undo(),
            (Manager::Partition, Key::Char('n' | 'N')) => self.toggle(inventory),
            (Manager::Partition, Key::Char('d' | 'D')) => {
                if let Some(RowTarget::Disk(disk)) = row.map(|r| r.target) {
                    self.partition.undo.push(self.partition.staged.clone());
                    self.partition.staged.retain(|d| d != &disk);
                }
            }
            (Manager::Mdadm, Key::Char('e' | 'E')) => self.editing = Some(Field::MdName),
            (Manager::Zfs, Key::Char('e' | 'E')) => self.editing = Some(Field::ZfsName),
            (Manager::Zfs, Key::Char('g' | 'G')) => {
                self.zfs.purpose = match self.zfs.purpose {
                    PoolPurpose::GuestDisks => PoolPurpose::ThisHostOnly,
                    PoolPurpose::ThisHostOnly => PoolPurpose::GuestDisks,
                };
                let what = if self.zfs.purpose == PoolPurpose::GuestDisks { "guest disks" } else { "this host only" };
                self.say(format!("This pool is for {what}."));
            }
            (Manager::Zfs, Key::Char('x' | 'X')) => self.ask = Some(Ask::Export),
            (Manager::Filesystem, Key::Char('e' | 'E')) => {
                self.point_form_at_cursor(inventory);
                self.editing = Some(Field::FsLabel);
            }
            (Manager::Filesystem, Key::Char('f' | 'F')) => {
                self.point_form_at_cursor(inventory);
                self.ask = Some(Ask::Format);
            }
            (Manager::Filesystem, Key::Char('m' | 'M')) => self.ask = Some(Ask::Mount),
            (Manager::Filesystem, Key::Char('u' | 'U')) => {
                self.say("Unmount is planned, not yet available. Nothing was changed.")
            }
            (_, Key::Enter | Key::Char('i' | 'I')) => self.inspect(inventory),
            (_, Key::Tab | Key::BackTab) => self.say("Details follow the cursor. E edits the form."),
            _ => {}
        }
        Effect::None
    }

    /// Presses a key and, when the key asked for a plan, plans it and opens
    /// the next screen. This is the entry point the terminal and tests use.
    pub fn press(&mut self, inventory: &Inventory, key: Key, lowering: &dyn Lowering) -> Effect {
        let effect = self.key(inventory, key);
        let Some(ask) = self.ask.take() else { return effect };
        let drafted = match ask {
            Ask::Review => self.intent(inventory),
            Ask::Format => match self.filesystem.target.clone() {
                Some(target) => Ok(Intent::FsFormat { target, label: self.filesystem.label.clone() }),
                None => Err("Move to a volume first, then press F.".to_owned()),
            },
            Ask::Mount => match self.current_row(inventory).map(|r| r.target) {
                Some(RowTarget::Device(device)) => {
                    Ok(Intent::FsMount { device, mountpoint: self.filesystem.mountpoint.clone() })
                }
                Some(RowTarget::PendingArray(name)) => Ok(Intent::FsFormat {
                    target: FormatTarget::PendingArray { name },
                    label: self.filesystem.label.clone(),
                }),
                _ => Err("A dataset mount is handled in the ZFS Manager.".to_owned()),
            },
            Ask::Export => match self.current_row(inventory).map(|r| r.target) {
                Some(RowTarget::Pool(pool)) => Ok(Intent::ZpoolExport { pool }),
                _ => Err("Move to a pool first, then press X.".to_owned()),
            },
        };
        match drafted {
            Err(why) => self.say(why),
            Ok(intent) => {
                let outcome = Planner::plan(inventory, &intent);
                self.planned(inventory, outcome, lowering);
            }
        }
        effect
    }

    /// The intent W reviews, for the current manager only.
    fn intent(&self, inventory: &Inventory) -> Result<Intent, String> {
        match self.active {
            Manager::Partition if self.partition.staged.is_empty() => {
                Err("Nothing is staged. Press N on a blank disk first.".to_owned())
            }
            Manager::Partition => Ok(Intent::RaidPartitions { disks: self.partition.staged.clone() }),
            Manager::Mdadm if self.md.checked.is_empty() => {
                Err("No member is checked. Press Space on a member first.".to_owned())
            }
            Manager::Mdadm => match MdArraySpec::compose(&self.md.name, self.md.layout, &self.md.checked) {
                Ok(spec) => Ok(Intent::MdCreate { spec }),
                Err(_) => {
                    // Let the planner explain, with the flat form of the request.
                    let level = match self.md.layout {
                        crate::layout::LayoutKey::Md(level) => level,
                        _ => crate::layout::MdLevel::Raid0,
                    };
                    let row = crate::layout::LayoutPicker::row(self.md.layout, &vec![1; self.md.checked.len()]);
                    match row.verdict {
                        crate::layout::Verdict::Illegal { reason, nearest } => Err(format!("{reason}. {nearest}")),
                        crate::layout::Verdict::Legal(_) => {
                            Ok(Intent::MdCreate { spec: MdArraySpec::flat(&self.md.name, level, &self.md.checked) })
                        }
                    }
                }
            },
            Manager::Zfs if self.zfs.checked.is_empty() => {
                Err("No disk is checked. Press Space on a blank disk first.".to_owned())
            }
            Manager::Zfs => {
                let ashift = self
                    .zfs
                    .checked
                    .iter()
                    .filter_map(|d| inventory.disk(d))
                    .map(|d| d.geometry.physical_sector.trailing_zeros() as u8)
                    .max()
                    .unwrap_or(12);
                match PoolSpec::compose(&self.zfs.name, self.zfs.layout, &self.zfs.checked, ashift) {
                    Ok(spec) => {
                        let child = if self.zfs.purpose == PoolPurpose::GuestDisks { "guests" } else { "data" };
                        let dataset = Some((child.to_owned(), format!("/{}/{child}", self.zfs.name)));
                        Ok(Intent::ZpoolCreate { spec, dataset, purpose: self.zfs.purpose, allow_mixed: false })
                    }
                    Err(crate::layout::ComposeError::Illegal(reason)) => {
                        Err(format!("{reason}. Press L to compare layouts."))
                    }
                    Err(crate::layout::ComposeError::WrongFamily) => Err("Press L to choose a pool layout.".to_owned()),
                }
            }
            Manager::Filesystem => Err("Press F to review a format, or M to review a mount.".to_owned()),
        }
    }

    /// Turns a planner outcome into the next screen.
    fn planned(&mut self, inventory: &Inventory, outcome: PlanOutcome, lowering: &dyn Lowering) {
        match outcome {
            PlanOutcome::Ready(plan) => {
                let text = plan.render(lowering).text;
                self.open_review(inventory, *plan, &text);
            }
            PlanOutcome::Needs { because, remedies } => {
                let Some(remedy) = remedies.into_iter().next() else { return };
                let kept = self.kept_in_draft();
                match &remedy {
                    Remedy::GoTo { manager, predicate, .. } => {
                        let steps = match predicate {
                            Predicate::VerifiedLinuxRaidPartitions => vec![
                                format!("Open {} with the selected disks.", manager.title()),
                                "Review and apply one Linux RAID partition on each.".to_owned(),
                                "Return here with the new partitions in the same order.".to_owned(),
                            ],
                            Predicate::VerifiedArray => vec![
                                format!("Open {} with the selected partitions.", manager.title()),
                                "Review, create and verify the array.".to_owned(),
                                "Return here to format the verified MD device.".to_owned(),
                            ],
                            _ => vec![format!("Open {}.", manager.title()), "Return here afterward.".to_owned()],
                        };
                        self.dialog = Some(Dialog::Handoff {
                            because,
                            steps,
                            kept,
                            manager: *manager,
                            predicate: *predicate,
                            remedy,
                        });
                    }
                    Remedy::RunCommand { .. } => {
                        let provider = if self.active == Manager::Zfs { Provider::Zfs } else { Provider::Mdadm };
                        self.dialog = Some(Dialog::MissingTool { provider, because, remedy, kept, details: false });
                    }
                    other => {
                        let diagnostic = Diagnostic::error(DiagCode::ToolMissing, because).with_remedy(other.clone());
                        self.dialog = Some(Dialog::Blocked {
                            title: "not available yet".to_owned(),
                            diagnostics: vec![diagnostic],
                        });
                    }
                }
            }
            PlanOutcome::Blocked { diagnostics } => {
                let pve = diagnostics.iter().any(|d| {
                    matches!(d.code, DiagCode::PveStorageActive | DiagCode::PveGuestUses | DiagCode::PveOwnedVolume)
                });
                let title = if pve { "in use by Proxmox" } else { "cannot do that yet" };
                self.dialog = Some(Dialog::Blocked { title: title.to_owned(), diagnostics });
            }
        }
    }

    /// One line naming what the draft holds, shown as "Kept in draft".
    pub fn kept_in_draft(&self) -> String {
        match self.active {
            Manager::Filesystem => {
                let label = if self.filesystem.label.is_empty() { "no label" } else { &self.filesystem.label };
                let mountpoint =
                    if self.filesystem.mountpoint.is_empty() { "no mountpoint" } else { &self.filesystem.mountpoint };
                format!("ext4  •  {label}  •  {mountpoint}")
            }
            Manager::Mdadm => {
                let label = MdArraySpec::compose(&self.md.name, self.md.layout, &self.md.checked)
                    .map(|spec| spec_label(&spec))
                    .unwrap_or_else(|_| crate::layout::LayoutPicker::label(self.md.layout));
                format!("{}  •  {label}  •  {} members", self.md.name, self.md.checked.len())
            }
            Manager::Zfs => format!(
                "{}  •  {}  •  {} disks",
                self.zfs.name,
                crate::layout::LayoutPicker::label(self.zfs.layout),
                self.zfs.checked.len()
            ),
            Manager::Partition => format!("{} disk(s) staged", self.partition.staged.len()),
        }
    }

    fn point_form_at_cursor(&mut self, inventory: &Inventory) {
        self.filesystem.target = match self.current_row(inventory).map(|r| r.target) {
            Some(RowTarget::PendingArray(name)) => Some(FormatTarget::PendingArray { name }),
            Some(RowTarget::Device(device)) => Some(FormatTarget::Existing(device)),
            _ => None,
        };
    }

    fn toggle(&mut self, inventory: &Inventory) {
        let Some(row) = self.current_row(inventory) else { return };
        if let RowState::Locked { reason, .. } = &row.state {
            // Protected rows can never be selected, and say why.
            self.say(reason.clone());
            return;
        }
        match (self.active, row.target) {
            (Manager::Partition, RowTarget::Disk(disk)) => {
                self.partition.undo.push(self.partition.staged.clone());
                Self::flip(&mut self.partition.staged, disk);
            }
            (Manager::Mdadm, RowTarget::Device(device)) if !matches!(device, DeviceRef::Array(_)) => {
                self.md.undo.push(self.md.checked.clone());
                Self::flip(&mut self.md.checked, device);
            }
            (Manager::Zfs, RowTarget::Disk(disk)) => {
                self.zfs.undo.push(self.zfs.checked.clone());
                Self::flip(&mut self.zfs.checked, disk);
            }
            _ => self.say("That row is shown for inspection. It is not part of a draft."),
        }
    }

    fn flip<T: PartialEq>(list: &mut Vec<T>, item: T) {
        match list.iter().position(|x| x == &item) {
            Some(index) => {
                list.remove(index);
            }
            None => list.push(item),
        }
    }

    fn undo(&mut self) {
        let undone = match self.active {
            Manager::Partition => self.partition.undo.pop().map(|v| self.partition.staged = v),
            Manager::Mdadm => self.md.undo.pop().map(|v| self.md.checked = v),
            Manager::Zfs => self.zfs.undo.pop().map(|v| self.zfs.checked = v),
            Manager::Filesystem => None,
        };
        self.say(if undone.is_some() { "Undone." } else { "Nothing to undo." });
    }

    fn inspect(&mut self, inventory: &Inventory) {
        let Some(row) = self.current_row(inventory) else { return };
        let text = match (&row.state, &row.target) {
            (RowState::Locked { reason, .. }, _) => reason.clone(),
            (_, RowTarget::Device(DeviceRef::Array(uuid))) => {
                let health = inventory.array_health(uuid);
                format!(
                    "Array {} is {} (computed from its members). UUID {}.",
                    row.cells[0],
                    health.label(),
                    uuid.short()
                )
            }
            (_, RowTarget::Pool(guid)) => match inventory.pool(*guid) {
                Some(pool) if pool.compatibility.is_none() => {
                    format!("Pool {}. {}", pool.name, crate::planner::NOT_PORTABLE_NOTE)
                }
                Some(pool) => {
                    format!("Pool {} keeps feature set {}.", pool.name, pool.compatibility.as_deref().unwrap_or(""))
                }
                None => String::new(),
            },
            (_, RowTarget::PendingArray(name)) => format!("md/{name} exists only as a draft in the MDADM Manager."),
            _ => format!("{}  {}  {}", row.cells[0], row.cells[1], row.cells[2]),
        };
        self.say(text);
    }
}
