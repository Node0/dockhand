//! The reducer. Four independent drafts over one inventory graph, a bounded
//! return stack, and dialogs. The terminal sends keys and renders what is
//! here; it holds no state of its own. Navigation never applies an operation,
//! and nothing is written on a tab change. Spec sections 4 and 7.
mod actions;
mod dialog;
mod rows;
mod sync;

pub use dialog::{Dialog, ReviewFocus};
pub use rows::{Row, RowState, RowTarget};

use crate::diagnostic::Diagnostic;
use crate::ids::{DeviceRef, DiskId, Generation};
use crate::inventory::Inventory;
use crate::layout::{LayoutKey, MdLevel};
use crate::plan::Plan;
use crate::planner::{FormatTarget, PoolPurpose};
use crate::remedy::{Manager, Predicate};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Simulation,
    LiveReadOnly,
}

impl Mode {
    /// The banner text. Color is never the only signal.
    pub fn banner(self) -> &'static str {
        match self {
            Mode::Simulation => "SIMULATION",
            Mode::LiveReadOnly => "LIVE READ-ONLY",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Esc,
    Tab,
    BackTab,
    Up,
    Down,
    Left,
    Right,
    Space,
    Backspace,
    PageUp,
    PageDown,
}

/// What the runner must do after a key. The session itself never touches the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    None,
    /// Apply a reviewed and approved plan, then call `Session::applied`.
    Apply(Box<Plan>),
    /// Rescan, then call `Session::refreshed`.
    Refresh,
    /// Send text to the clipboard through OSC 52.
    Copy(String),
    Quit,
}

/// What the runner reports back after applying a plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyReport {
    pub verified: bool,
    pub lines: Vec<String>,
    pub diagnostics: Vec<Diagnostic>,
}

/// A text field that takes typed characters. Keys 1 to 4 select managers only
/// outside text fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    MdName,
    ZfsName,
    FsLabel,
    FsMountpoint,
}

/// A key that asks for a plan. Taken by `Session::press`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ask {
    Review,
    Format,
    Mount,
    Export,
}

/// Where a handoff came from, so the user can return to the exact field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReturnPoint {
    pub origin: Manager,
    pub predicate: Predicate,
    pub generation: Generation,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct PartitionDraft {
    pub cursor: usize,
    /// Disks staged to receive a GPT and one Linux RAID partition.
    pub staged: Vec<DiskId>,
    pub undo: Vec<Vec<DiskId>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct FsDraft {
    pub cursor: usize,
    /// The format draft. It can point at a pending MD output.
    pub target: Option<FormatTarget>,
    pub label: String,
    pub mountpoint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MdDraft {
    pub cursor: usize,
    /// Checked members, in slot order. The cursor is independent of selection.
    pub checked: Vec<DeviceRef>,
    pub name: String,
    pub layout: LayoutKey,
    pub undo: Vec<Vec<DeviceRef>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ZfsDraft {
    pub cursor: usize,
    pub checked: Vec<DiskId>,
    pub name: String,
    pub layout: LayoutKey,
    pub purpose: PoolPurpose,
    pub undo: Vec<Vec<DiskId>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Session {
    pub mode: Mode,
    pub active: Manager,
    pub partition: PartitionDraft,
    pub filesystem: FsDraft,
    pub md: MdDraft,
    pub zfs: ZfsDraft,
    #[serde(skip)]
    pub dialog: Option<Dialog>,
    pub editing: Option<Field>,
    /// Focus is on the manager tabs, not in the list. Up from the top row
    /// goes there, Left and Right choose a manager, Down comes back.
    #[serde(default)]
    pub tab_focus: bool,
    #[serde(skip)]
    pub(crate) ask: Option<Ask>,
    /// Bounded, and cycles are refused.
    pub return_stack: Vec<ReturnPoint>,
    /// One line of feedback for the last key.
    pub status: Option<String>,
    /// Lines of a rendered plan shown per review page. Set by the terminal.
    pub review_page_lines: usize,
    /// Display cells a plan line may take before it is wrapped. Set by the terminal.
    pub review_width: usize,
}

/// A deeper stack than this is a navigation loop, not a workflow.
const RETURN_STACK_LIMIT: usize = 4;

impl Session {
    pub fn new(mode: Mode, inventory: &Inventory) -> Self {
        let proxmox = inventory.host.product.is_proxmox();
        Self {
            mode,
            active: Manager::Partition,
            partition: PartitionDraft::default(),
            filesystem: FsDraft::default(),
            md: MdDraft {
                cursor: 0,
                checked: Vec::new(),
                name: "cache".to_owned(),
                layout: LayoutKey::Md(MdLevel::Raid0),
                undo: Vec::new(),
            },
            zfs: ZfsDraft {
                cursor: 0,
                checked: Vec::new(),
                name: "tank".to_owned(),
                layout: LayoutKey::ZfsStripe,
                // Ask what the pool is for; on Proxmox VE guest disks are the usual answer.
                purpose: if proxmox { PoolPurpose::GuestDisks } else { PoolPurpose::ThisHostOnly },
                undo: Vec::new(),
            },
            dialog: None,
            editing: None,
            tab_focus: false,
            ask: None,
            return_stack: Vec::new(),
            status: None,
            review_page_lines: 18,
            review_width: 110,
        }
    }

    /// Whether any draft holds something the user would lose.
    pub fn is_dirty(&self) -> bool {
        !self.partition.staged.is_empty()
            || !self.md.checked.is_empty()
            || !self.zfs.checked.is_empty()
            || self.filesystem.target.is_some()
            || !self.filesystem.label.is_empty()
            || !self.filesystem.mountpoint.is_empty()
    }

    fn cursor_mut(&mut self) -> &mut usize {
        match self.active {
            Manager::Partition => &mut self.partition.cursor,
            Manager::Filesystem => &mut self.filesystem.cursor,
            Manager::Mdadm => &mut self.md.cursor,
            Manager::Zfs => &mut self.zfs.cursor,
        }
    }

    pub fn cursor(&self) -> usize {
        match self.active {
            Manager::Partition => self.partition.cursor,
            Manager::Filesystem => self.filesystem.cursor,
            Manager::Mdadm => self.md.cursor,
            Manager::Zfs => self.zfs.cursor,
        }
    }

    fn say(&mut self, text: impl Into<String>) {
        self.status = Some(text.into());
    }

    fn field_text(&mut self, field: Field) -> &mut String {
        match field {
            Field::MdName => &mut self.md.name,
            Field::ZfsName => &mut self.zfs.name,
            Field::FsLabel => &mut self.filesystem.label,
            Field::FsMountpoint => &mut self.filesystem.mountpoint,
        }
    }

    /// Handles one key without planning. `press` is the entry point callers use.
    pub(crate) fn key(&mut self, inventory: &Inventory, key: Key) -> Effect {
        self.status = None;
        // Focus stays inside a dialog.
        if self.dialog.is_some() {
            return self.dialog_key(inventory, key);
        }
        if let Some(field) = self.editing {
            self.edit_key(field, key);
            return Effect::None;
        }
        let rows = self.rows(inventory).len();
        match key {
            Key::Char(c @ '1'..='4') => {
                // Never write on tab change: this only moves the view.
                self.active = Manager::ALL[c as usize - '1' as usize];
            }
            // The arrows are not captive to the list: Up from its top row
            // reaches the tabs, and Down or Enter comes back.
            Key::Up if self.tab_focus => {}
            Key::Up if self.cursor() == 0 => self.tab_focus = true,
            Key::Up => *self.cursor_mut() = self.cursor().saturating_sub(1),
            Key::Down | Key::Enter | Key::Esc if self.tab_focus => self.tab_focus = false,
            Key::Down => *self.cursor_mut() = (self.cursor() + 1).min(rows.saturating_sub(1)),
            Key::Left | Key::Right if self.tab_focus => {
                // Never write on tab change: this only moves the view. No wrap.
                let at = Manager::ALL.iter().position(|m| *m == self.active).unwrap_or(0);
                let to = if key == Key::Left { at.saturating_sub(1) } else { (at + 1).min(Manager::ALL.len() - 1) };
                self.active = Manager::ALL[to];
            }
            Key::Left | Key::Right => self.say("Up from the top row reaches the manager tabs."),
            Key::Char('?') => self.dialog = Some(Dialog::Help),
            Key::Char('r' | 'R') => return Effect::Refresh,
            Key::Char('q' | 'Q') => {
                if self.is_dirty() {
                    self.dialog = Some(Dialog::ConfirmQuit);
                } else {
                    return Effect::Quit;
                }
            }
            Key::Esc => self.say("Nothing to back out of. Q quits."),
            // A row that does not look focused must not be acted on.
            _ if self.tab_focus => self.say("Left and Right choose a manager. Down enters its list."),
            other => return self.manager_key(inventory, other),
        }
        Effect::None
    }

    fn edit_key(&mut self, field: Field, key: Key) {
        match key {
            Key::Char(c) if !c.is_control() => {
                let text = self.field_text(field);
                if text.chars().count() < 64 {
                    text.push(c);
                }
            }
            Key::Space => self.say("Names and paths here take no spaces."),
            Key::Backspace => {
                self.field_text(field).pop();
            }
            Key::Enter | Key::Tab => {
                // The format form has two fields; Enter moves to the next, then out.
                self.editing = match field {
                    Field::FsLabel => Some(Field::FsMountpoint),
                    _ => None,
                };
            }
            Key::Esc => self.editing = None,
            _ => {}
        }
    }

    /// Records where to come back to, refusing cycles and runaway depth.
    fn push_return(&mut self, predicate: Predicate, generation: Generation) -> bool {
        let cycle = self.return_stack.iter().any(|p| p.origin == self.active && p.predicate == predicate);
        if cycle || self.return_stack.len() >= RETURN_STACK_LIMIT {
            self.say("That would go in a circle. Finish the open step first.");
            return false;
        }
        self.return_stack.push(ReturnPoint { origin: self.active, predicate, generation });
        true
    }
}
