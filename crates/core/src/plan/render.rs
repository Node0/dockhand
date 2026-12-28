//! One renderer for the review page, the journal, `plan_preview` over MCP, and
//! the golden files. The rendered plan is documentation. It is never executed
//! as a script.
use super::{Action, Plan, Step};
use crate::remedy::Grade;

/// Lowers a typed action to argument vectors. Implemented by the providers,
/// which own argv construction. Stored commands are bare: no sudo (DH-15).
pub trait Lowering {
    /// One argv per command. An action with no external command returns none.
    fn argv(&self, action: &Action) -> Vec<Vec<String>>;
}

/// The prefix every hint line starts with, so hints can be found with grep.
pub const HINT: &str = "# [Dockhand]";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedPlan {
    /// The four-digit suffix a confirmation phrase repeats.
    pub digest: String,
    pub text: String,
}

/// FNV-1a. A display suffix, not a security boundary: the executor compares
/// full plans, not this.
fn fnv1a(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3))
}

impl Step {
    fn header(&self, index: usize, total: usize) -> String {
        let op = self.op.operation();
        let targets = if self.targets.is_empty() { String::new() } else { format!(": {}", self.targets.join(", ")) };
        format!("{HINT} step {} of {total}  {}  {}{targets}", index + 1, op.name, op.hazard.name())
    }

    /// Lines for actions that Dockhand performs itself, without an external command.
    fn internal_lines(&self) -> Vec<String> {
        match &self.action {
            Action::GptInitialize { path, disk_guid, geometry, .. } => {
                let entries = geometry.entry_array_sectors();
                let total = geometry.total_sectors().unwrap_or(0);
                vec![
                    format!("(dockhand) gpt initialize {path} disk-guid={disk_guid}"),
                    format!("  writes LBA 0 (protective MBR), 1 (header), 2-{} (entries)", 1 + entries),
                    format!(
                        "  writes LBA {}-{} (backup entries), {} (backup header)",
                        total - 1 - entries,
                        total - 2,
                        total - 1
                    ),
                ]
            }
            Action::GptAddPartition { path, number, extent, type_guid, part_guid, label, .. } => vec![
                format!("(dockhand) gpt add {path} number={number} type={type_guid}"),
                format!("  first-lba={} last-lba={} name={label} guid={part_guid}", extent.first_lba, extent.last_lba),
                "  rewrites both entry arrays and both headers; no other sector changes".to_owned(),
            ],
            Action::Display { grade, .. } => {
                let checked = match grade {
                    Grade::Documented => " (from documentation, not checked here)",
                    _ => "",
                };
                vec![format!("(dockhand) displays this line and never runs it{checked}:")]
            }
            _ => Vec::new(),
        }
    }
}

impl Plan {
    /// Renders the plan. Each step has four hint lines followed by the command.
    pub fn render(&self, lowering: &dyn Lowering) -> RenderedPlan {
        let mut body = String::new();
        if let Some(summary) = &self.summary {
            body.push_str(&format!("{HINT} {summary}\n"));
        }
        for notice in &self.notices {
            body.push_str(&format!("{HINT} notice {}: {}\n", notice.code.code(), notice.cause));
        }
        for ack in &self.acknowledgements {
            body.push_str(&format!("{HINT} acknowledge: {}\n", ack.text));
        }
        if self.steps.iter().any(step_has_pending) {
            body.push_str(&format!(
                "{HINT} @name is the kernel node of an array created earlier in this plan, resolved by UUID\n"
            ));
        }
        let total = self.steps.len();
        for (index, step) in self.steps.iter().enumerate() {
            body.push('\n');
            body.push_str(&step.header(index, total));
            body.push_str(&format!(
                "\n{HINT} does: {}\n{HINT} why: {}\n{HINT} verify: {}\n",
                step.does, step.why, step.verify
            ));
            for line in step.internal_lines() {
                body.push_str(&line);
                body.push('\n');
            }
            // A displayed line stays whole, so it can be selected and copied.
            let whole = matches!(step.action, Action::Display { .. });
            for argv in lowering.argv(&step.action) {
                let line = if whole {
                    argv.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" ")
                } else {
                    wrap_command(&argv)
                };
                body.push_str(&line);
                body.push('\n');
            }
        }
        for after in &self.afterward {
            let grade = match after.grade {
                Some(Grade::Documented) => "  (from documentation, not checked here)",
                _ => "",
            };
            body.push_str(&format!("\n{HINT} afterward: {}{grade}\n", after.title));
            for line in &after.lines {
                body.push_str(line);
                body.push('\n');
            }
        }
        let digest = format!("{:04x}", fnv1a(&format!("{}\n{body}", self.title)) & 0xffff);
        let header = format!("{HINT} plan {digest}  {}  generation {}\n", self.title, self.generation.0);
        RenderedPlan { digest, text: header + &body }
    }
}

fn step_has_pending(step: &Step) -> bool {
    match &step.action {
        Action::MdCreate { devices, .. } => devices.iter().any(|d| matches!(d, super::PlanDevice::Pending { .. })),
        _ => false,
    }
}

/// Quotes an argument only when a shell would need it. The plan is
/// documentation, but it should still read unambiguously.
fn quote(arg: &str) -> String {
    let plain = !arg.is_empty() && arg.chars().all(|c| c.is_ascii_alphanumeric() || "-_=/.,:@+%".contains(c));
    if plain { arg.to_owned() } else { format!("'{}'", arg.replace('\'', "'\\''")) }
}

/// Wraps a command at 78 columns with backslash continuations. A switch and
/// its separate value stay on one line.
fn wrap_command(argv: &[String]) -> String {
    let mut units: Vec<String> = Vec::new();
    let mut args = argv.iter().peekable();
    while let Some(arg) = args.next() {
        let takes_value = arg.starts_with('-') && !arg.contains('=');
        match args.peek() {
            Some(value) if takes_value && !value.starts_with('-') && !units.is_empty() => {
                units.push(format!("{} {}", quote(arg), quote(value)));
                args.next();
            }
            _ => units.push(quote(arg)),
        }
    }
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    // A zpool vdev keyword starts its own line, so each vdev reads as a group.
    let is_zpool = argv.first().is_some_and(|a| a == "zpool");
    let starts_group = |unit: &str| {
        is_zpool
            && (["mirror", "special", "dedup", "log", "cache", "spare"].contains(&unit)
                || unit.starts_with("raidz")
                || unit.starts_with("draid"))
    };
    for unit in units {
        if !current.is_empty() && (current.len() + 1 + unit.len() > 76 || starts_group(&unit)) {
            lines.push(current);
            current = format!("      {unit}");
        } else if current.is_empty() {
            current = unit;
        } else {
            current.push(' ');
            current.push_str(&unit);
        }
    }
    lines.push(current);
    lines.join(" \\\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_commands_wrap_with_continuations() {
        let argv: Vec<String> =
            "mdadm --create /dev/md/fifty --level=0 --raid-devices=2 --chunk=128 --metadata=1.2 /dev/md127 /dev/md126"
                .split(' ')
                .map(str::to_owned)
                .collect();
        let text = wrap_command(&argv);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[0].ends_with(" \\"));
        assert!(lines[1].starts_with("      "));
        assert!(lines.iter().all(|l| l.len() <= 78));
    }

    #[test]
    fn arguments_with_spaces_are_quoted() {
        assert_eq!(quote("hot cache"), "'hot cache'");
        assert_eq!(quote("/dev/md127"), "/dev/md127");
        assert_eq!(quote("--chunk=512"), "--chunk=512");
    }
}
