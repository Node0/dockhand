//! The review page's first view: what a plan changes, in the user's terms.
//!
//! The rendered plan (`render.rs`) is the exact record: every step, its
//! hints, and its command. This is the answer to "what am I about to
//! approve": each device now and afterwards, what is lost, and what comes
//! next. It is derived from the same `Plan`, so the two cannot disagree.

use super::{Action, Plan, PlanDevice};
use crate::catalog::Hazard;
use crate::ids::{DeviceRef, DiskId};
use crate::inventory::Inventory;
use crate::layout::Vdev;
use crate::planner::human_bytes;
use crate::remedy::Manager;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BriefTone {
    Heading,
    Text,
    Warning,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BriefLine {
    pub tone: BriefTone,
    pub text: String,
}

/// One paragraph of the summary before wrapping. Kept unwrapped so the
/// review can be paged again when the terminal is resized.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BriefItem {
    pub tone: BriefTone,
    /// What the first line starts with, and what continuation lines start with.
    pub first: String,
    pub rest: String,
    pub text: String,
}

impl BriefItem {
    /// Wraps the summary to `width` display cells. Paging counts these lines.
    pub fn wrap(items: &[BriefItem], width: usize) -> Vec<BriefLine> {
        let width = width.max(40);
        let mut out = Vec::new();
        for item in items {
            let mut line = item.first.clone();
            let mut empty = true;
            for word in item.text.split_whitespace() {
                if !empty && line.chars().count() + 1 + word.chars().count() > width {
                    out.push(BriefLine { tone: item.tone, text: std::mem::replace(&mut line, item.rest.clone()) });
                    empty = true;
                }
                if !empty {
                    line.push(' ');
                }
                line.push_str(word);
                empty = false;
            }
            out.push(BriefLine { tone: item.tone, text: line.trim_end().to_owned() });
        }
        out
    }
}

/// One device or object the plan touches.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Change {
    target: String,
    now: String,
    after: String,
}

impl Plan {
    /// The summary, unwrapped. `returns_to` is the manager a handoff came
    /// from, and `here` says what Apply does in this mode.
    pub fn brief(&self, inventory: &Inventory, returns_to: Option<Manager>, here: &str) -> Vec<BriefItem> {
        let mut changes: Vec<Change> = Vec::new();
        let mut lost: Vec<String> = Vec::new();
        for step in &self.steps {
            self.describe(inventory, &step.action, &step.does, &step.targets, &mut changes, &mut lost);
        }

        let mut out = Brief { items: Vec::new() };
        // The plan title separates its parts with two spaces, for the one-line header.
        let mut title = self.title.split("  ").map(str::trim).filter(|p| !p.is_empty()).collect::<Vec<_>>().join(", ");
        if let Some(first) = title.get(..1) {
            title = first.to_uppercase() + &title[1..];
        }
        out.heading(&title);
        if let Some(summary) = &self.summary {
            out.text(summary, BriefTone::Text);
        }
        out.text(&self.step_count(), BriefTone::Text);

        out.blank();
        out.heading("What changes");
        let column = changes.iter().map(|c| c.target.chars().count()).max().unwrap_or(0).min(24);
        for change in &changes {
            out.pair(&change.target, column, "now  ", &change.now);
            out.pair("", column, "after", &change.after);
        }

        out.blank();
        // The review names each hazard and the devices it applies to (section 8).
        out.heading("What is lost");
        let mut destructive = false;
        let mut named: Vec<&str> = Vec::new();
        for (hazard, lead, tail) in [
            (Hazard::Destructive, "Destructive to", "data and metadata on them are discarded."),
            (Hazard::Salvage, "Salvage on", "a recovery attempt that can make things worse."),
            (Hazard::OneWay, "One-way on", "data is kept, but the step cannot be undone."),
            (Hazard::Reversible, "Reversible on", "another operation undoes it without loss."),
        ] {
            // A device already named under a graver hazard is not repeated under a lesser one.
            let mut targets: Vec<&str> = Vec::new();
            for step in self.steps.iter().filter(|s| s.op.operation().hazard == hazard) {
                for target in &step.targets {
                    if !targets.contains(&target.as_str()) && !named.contains(&target.as_str()) {
                        targets.push(target);
                    }
                }
            }
            named.extend(targets.iter().copied());
            if !targets.is_empty() {
                let tone = if hazard == Hazard::Reversible { BriefTone::Text } else { BriefTone::Warning };
                out.text(&format!("{lead} {}: {tail}", targets.join(", ")), tone);
                destructive |= matches!(hazard, Hazard::Destructive | Hazard::Salvage);
            }
        }
        if lost.is_empty() {
            let line = if destructive {
                "Right now they hold nothing: every device this plan writes to is blank or empty."
            } else {
                "Nothing. No step in this plan discards data."
            };
            out.text(line, BriefTone::Text);
        }
        for line in &lost {
            out.text(line, BriefTone::Warning);
        }
        for notice in &self.notices {
            out.text(&notice.cause, BriefTone::Warning);
        }

        out.blank();
        out.heading("What comes next");
        if let Some(origin) = returns_to {
            out.text(
                &format!("Dockhand takes you back to the {} with the draft you left there.", origin.title()),
                BriefTone::Text,
            );
        } else if let Some(hint) = self.steps.first().and_then(|s| Self::next_hint(&s.action)) {
            out.text(hint, BriefTone::Text);
        }
        for afterward in &self.afterward {
            out.text(
                &format!("For you to do yourself: {}. The exact lines are in the step view.", afterward.title),
                BriefTone::Text,
            );
        }
        if self.steps.iter().any(|s| matches!(s.action, Action::Display { .. })) {
            out.text("One line is shown for you to run yourself. Dockhand never runs it.", BriefTone::Text);
        }

        out.blank();
        out.heading("On this host");
        out.text(here, BriefTone::Text);
        out.items
    }

    fn step_count(&self) -> String {
        let count = |hazard: Hazard| self.steps.iter().filter(|s| s.op.operation().hazard == hazard).count();
        let mut parts = Vec::new();
        for (hazard, word) in [
            (Hazard::Destructive, "destructive"),
            (Hazard::Salvage, "salvage"),
            (Hazard::OneWay, "one-way"),
            (Hazard::Reversible, "reversible"),
        ] {
            let n = count(hazard);
            if n > 0 {
                parts.push(format!("{n} {word}"));
            }
        }
        let steps = if self.steps.len() == 1 { "1 step".to_owned() } else { format!("{} steps", self.steps.len()) };
        let kinds = if parts.is_empty() { String::new() } else { format!(" ({})", parts.join(", ")) };
        format!("{steps}{kinds}. Press D to see each step and its exact command.")
    }

    fn next_hint(action: &Action) -> Option<&'static str> {
        match action {
            Action::GptInitialize { .. } | Action::GptAddPartition { .. } => {
                Some("The new partitions can be checked as array members in the MDADM Manager (press 3).")
            }
            Action::MdCreate { .. } => Some("The array can be formatted in the Filesystem Manager (press 2)."),
            Action::MkfsExt4 { .. } => Some("The filesystem can be mounted with M in the Filesystem Manager."),
            Action::ZpoolExport { .. } => Some("The pool can be imported again on this host or another."),
            _ => None,
        }
    }

    fn describe(
        &self,
        inventory: &Inventory,
        action: &Action,
        does: &str,
        targets: &[String],
        changes: &mut Vec<Change>,
        lost: &mut Vec<String>,
    ) {
        match action {
            Action::GptInitialize { disk, .. } => {
                let (name, now, holds) = Self::disk_now(inventory, disk);
                if let Some(what) = holds {
                    lost.push(format!("Everything on {name}: {what}."));
                }
                changes.push(Change { target: name, now, after: "an empty GPT".to_owned() });
            }
            Action::GptAddPartition { disk, number, extent, label, .. } => {
                let (name, now, _) = Self::disk_now(inventory, disk);
                let sector = inventory.disk(disk).map_or(512, |d| d.geometry.logical_sector);
                let size = extent.bytes(sector).map_or_else(String::new, |b| format!(", {}", human_bytes(b)));
                let part = format!("partition {number}: {label}{size}");
                match changes.iter_mut().find(|c| c.target == name) {
                    Some(change) if change.after == "an empty GPT" => change.after = format!("GPT with {part}"),
                    Some(change) => change.after = format!("{}; {part}", change.after),
                    None => changes.push(Change { target: name, now, after: format!("GPT with {part} added") }),
                }
            }
            Action::MdCreate { name, level, devices, spares, .. } => {
                let mut members = Vec::new();
                for device in devices.iter().chain(spares) {
                    match device {
                        PlanDevice::Existing { device, .. } => {
                            let label = inventory.device_label(device);
                            Self::lost_signature(inventory, device, &label, lost);
                            members.push(label);
                        }
                        PlanDevice::Pending { name } => members.push(name.clone()),
                    }
                }
                changes.push(Change {
                    target: format!("array {name}"),
                    now: "does not exist".to_owned(),
                    after: format!("{} across {}, in that slot order", level.display_name(), members.join(", ")),
                });
            }
            Action::MkfsExt4 { device, label, .. } => {
                let name = inventory.device_label(device);
                let now = inventory
                    .device_signature(device)
                    .map_or("no filesystem".to_owned(), |s| s.kind.label().to_owned());
                Self::lost_signature(inventory, device, &name, lost);
                changes.push(Change { target: name, now, after: format!("ext4 filesystem labelled {label}") });
            }
            Action::Mount { device, mountpoint, options, .. } => {
                changes.push(Change {
                    target: inventory.device_label(device),
                    now: "not mounted".to_owned(),
                    after: format!("mounted at {mountpoint} ({options}) until the next reboot"),
                });
            }
            Action::ZpoolCreate { spec, .. } => {
                let vdevs: Vec<String> = spec.data.iter().map(|v| Self::vdev_words(inventory, v, lost)).collect();
                let shape =
                    if vdevs.len() > 1 { format!("a stripe of {}", vdevs.join(" and ")) } else { vdevs.concat() };
                changes.push(Change {
                    target: format!("pool {}", spec.name),
                    now: "does not exist".to_owned(),
                    after: format!("{shape}; the pool root is not mounted"),
                });
            }
            Action::ZfsCreate { dataset, mountpoint, .. } => changes.push(Change {
                target: format!("dataset {dataset}"),
                now: "does not exist".to_owned(),
                after: format!("mounted at {mountpoint}"),
            }),
            Action::ZpoolExport { name, .. } => changes.push(Change {
                target: format!("pool {name}"),
                now: "imported on this host".to_owned(),
                after: "exported: unavailable here until it is imported again".to_owned(),
            }),
            Action::Display { .. } => {}
            #[allow(unreachable_patterns)]
            _ => changes.push(Change { target: targets.join(", "), now: String::new(), after: does.to_owned() }),
        }
    }

    /// A disk's name, what it is now, and what it holds if it is not blank.
    fn disk_now(inventory: &Inventory, id: &DiskId) -> (String, String, Option<String>) {
        let Some(disk) = inventory.disk(id) else { return (id.0.clone(), "not in the inventory".to_owned(), None) };
        let size = human_bytes(disk.geometry.size_bytes);
        if disk.is_blank() {
            return (disk.kname.clone(), format!("blank disk, {size}"), None);
        }
        let holds = match (&disk.signature, disk.partitions.len()) {
            (Some(signature), _) => signature.kind.label().to_owned(),
            (None, 1) => "1 partition".to_owned(),
            (None, n) => format!("{n} partitions"),
        };
        (disk.kname.clone(), format!("disk with {holds}, {size}"), Some(holds))
    }

    fn lost_signature(inventory: &Inventory, device: &DeviceRef, name: &str, lost: &mut Vec<String>) {
        if let Some(signature) = inventory.device_signature(device) {
            lost.push(format!("Whatever {name} holds now: {}.", signature.kind.label()));
        }
    }

    fn vdev_words(inventory: &Inventory, vdev: &Vdev, lost: &mut Vec<String>) -> String {
        let names: Vec<String> = vdev
            .disks()
            .into_iter()
            .map(|id| {
                let (name, _, holds) = Self::disk_now(inventory, id);
                if let Some(what) = holds {
                    lost.push(format!("Everything on {name}: {what}."));
                }
                name
            })
            .collect();
        let list = names.join(", ");
        match vdev {
            Vdev::Disk(_) => list,
            Vdev::Mirror(_) => format!("a mirror of {list}"),
            Vdev::Raidz { parity, .. } => format!("a RAIDZ{} of {list}", parity.count()),
            Vdev::Draid { parity, .. } => format!("a dRAID{} of {list}", parity.count()),
        }
    }
}

struct Brief {
    items: Vec<BriefItem>,
}

impl Brief {
    fn push(&mut self, tone: BriefTone, first: &str, rest: &str, text: &str) {
        self.items.push(BriefItem { tone, first: first.to_owned(), rest: rest.to_owned(), text: text.to_owned() });
    }

    fn heading(&mut self, text: &str) {
        self.push(BriefTone::Heading, "", "", text);
    }

    fn blank(&mut self) {
        self.push(BriefTone::Text, "", "", "");
    }

    fn text(&mut self, text: &str, tone: BriefTone) {
        self.push(tone, "  ", "  ", text);
    }

    fn pair(&mut self, target: &str, column: usize, word: &str, value: &str) {
        let first = format!("  {target:<column$}  {word}  ");
        let rest = " ".repeat(first.chars().count());
        self.push(BriefTone::Text, &first, &rest, value);
    }
}
