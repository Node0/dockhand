//! Dialogs. Screens 05 to 09 and the review page share one small set.
use super::{Effect, Key, Mode, Session};
use crate::diagnostic::Diagnostic;
use crate::inventory::Inventory;
use crate::layout::{Family, LayoutPicker, LayoutRow, Verdict};
use crate::plan::{BriefItem, BriefLine, Plan};
use crate::provider::Provider;
use crate::remedy::{Manager, Predicate, Remedy};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReviewFocus {
    /// Confirmation defaults to Cancel.
    Cancel,
    Acknowledge(usize),
    Apply,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Dialog {
    /// Screen 05: offer navigation, explain missing state, preserve the form.
    Handoff {
        because: String,
        steps: Vec<String>,
        kept: String,
        manager: Manager,
        predicate: Predicate,
        remedy: Remedy,
    },
    /// Screen 07: a missing tool or module, with one checked command.
    MissingTool {
        provider: Provider,
        because: String,
        remedy: Remedy,
        kept: String,
        details: bool,
    },
    /// Screen 08: every layout for the checked disks, legal or not.
    LayoutPicker {
        family: Family,
        rows: Vec<LayoutRow>,
        cursor: usize,
        disks: usize,
    },
    /// Screen 06: what the plan changes, then a separate confirmation. The
    /// rendered steps and commands are one key away.
    Review {
        plan: Box<Plan>,
        /// The rendered plan before wrapping, kept so it can be paged again.
        raw: String,
        /// The rendered steps and commands, wrapped.
        lines: Vec<String>,
        /// The summary before and after wrapping.
        brief: Vec<BriefItem>,
        summary: Vec<BriefLine>,
        /// The summary page shown, and which summary pages have been shown.
        page: usize,
        seen: Vec<bool>,
        /// `Some(page)` while the step view is open.
        detail: Option<usize>,
        accepted: Vec<bool>,
        focus: ReviewFocus,
    },
    /// Screen 09 and every other refusal: causes, then the remedy.
    Blocked {
        title: String,
        diagnostics: Vec<Diagnostic>,
    },
    /// What happened after an apply. Offers Return when the origin's predicate now holds.
    Outcome {
        verified: bool,
        lines: Vec<String>,
        offers_return: bool,
    },
    Help,
    ConfirmQuit,
}

impl Dialog {
    /// Wraps a rendered plan to a width, so a narrow terminal never cuts off
    /// a destructive target. Continuation lines are indented.
    pub fn wrap_plan(rendered: &str, width: usize) -> Vec<String> {
        let width = width.max(20);
        let mut out = Vec::new();
        for line in rendered.lines() {
            let mut rest: Vec<char> = line.chars().collect();
            let mut first = true;
            while rest.len() > if first { width } else { width - 4 } {
                let limit = if first { width } else { width - 4 };
                let cut = rest[..limit].iter().rposition(|c| *c == ' ').filter(|at| *at > limit / 2).unwrap_or(limit);
                let head: String = rest[..cut].iter().collect();
                out.push(if first { head } else { format!("    {head}") });
                rest = rest[cut..].iter().skip_while(|c| **c == ' ').copied().collect();
                first = false;
            }
            let tail: String = rest.into_iter().collect();
            out.push(if first { tail } else { format!("    {tail}") });
        }
        out
    }

    pub fn review_pages(lines: &[String], per_page: usize) -> usize {
        lines.len().div_ceil(per_page.max(1)).max(1)
    }
}

impl Session {
    /// Opens the review page for a ready plan. Rendering is done by the caller,
    /// which owns the argv lowering.
    pub fn open_review(&mut self, inventory: &Inventory, plan: Plan, rendered: &str) {
        let here = match self.mode {
            Mode::Simulation => "This is a simulation. Apply changes the simulated host only. No real disk is touched.",
            Mode::LiveReadOnly => {
                "This build cannot write to disks. Apply is disabled, and nothing here changes the host."
            }
        };
        let returns_to = self.return_stack.last().map(|point| point.origin);
        let brief = plan.brief(inventory, returns_to, here);
        let summary = BriefItem::wrap(&brief, self.review_width);
        let lines = Dialog::wrap_plan(rendered, self.review_width);
        let mut seen = vec![false; summary.len().div_ceil(self.review_page_lines.max(1)).max(1)];
        seen[0] = true;
        let accepted = vec![false; plan.acknowledgements.len()];
        self.dialog = Some(Dialog::Review {
            plan: Box::new(plan),
            raw: rendered.to_owned(),
            lines,
            brief,
            summary,
            page: 0,
            seen,
            detail: None,
            accepted,
            focus: ReviewFocus::Cancel,
        });
    }

    /// Tells the session how much one review page can show. When that changes
    /// under an open review, both views are paged again and every summary
    /// page must be visited again: what counts as read is what was shown.
    pub fn set_review_geometry(&mut self, width: usize, page_lines: usize) {
        if (width, page_lines) == (self.review_width, self.review_page_lines) {
            return;
        }
        self.review_width = width;
        self.review_page_lines = page_lines;
        if let Some(Dialog::Review { raw, lines, brief, summary, page, seen, detail, .. }) = &mut self.dialog {
            *lines = Dialog::wrap_plan(raw, width);
            *summary = BriefItem::wrap(brief, width);
            *seen = vec![false; summary.len().div_ceil(page_lines.max(1)).max(1)];
            *page = 0;
            seen[0] = true;
            if detail.is_some() {
                *detail = Some(0);
            }
        }
    }

    pub(super) fn open_layout_picker(&mut self, inventory: &Inventory) {
        let (family, sizes): (Family, Vec<u64>) = match self.active {
            Manager::Mdadm => (Family::Md, self.md.checked.iter().filter_map(|d| inventory.device_size(d)).collect()),
            Manager::Zfs => (
                Family::Zfs,
                self.zfs.checked.iter().filter_map(|d| inventory.disk(d)).map(|d| d.geometry.size_bytes).collect(),
            ),
            _ => {
                self.say("L opens the layout picker in the MDADM and ZFS managers.");
                return;
            }
        };
        let rows = LayoutPicker::compare(family, &sizes);
        let current = if family == Family::Md { self.md.layout } else { self.zfs.layout };
        let cursor = rows.iter().position(|r| r.key == current).unwrap_or(0);
        self.dialog = Some(Dialog::LayoutPicker { family, rows, cursor, disks: sizes.len() });
    }

    pub(super) fn dialog_key(&mut self, inventory: &Inventory, key: Key) -> Effect {
        let Some(dialog) = self.dialog.take() else { return Effect::None };
        match dialog {
            Dialog::Help => Effect::None,
            Dialog::ConfirmQuit => match key {
                Key::Enter | Key::Char('d' | 'D') => Effect::Quit,
                Key::Esc => Effect::None,
                _ => {
                    self.dialog = Some(Dialog::ConfirmQuit);
                    Effect::None
                }
            },
            Dialog::Handoff { manager, predicate, remedy, .. } if key == Key::Enter => {
                self.follow_handoff(inventory, manager, predicate, &remedy);
                Effect::None
            }
            Dialog::MissingTool { provider, because, remedy, kept, details } => match key {
                Key::Char('c' | 'C') => {
                    let line = remedy.displayed_command(inventory.host.elevation).map(|c| c.line).unwrap_or_default();
                    // Terminals may ignore the request, so never say "copied".
                    self.say("Sent to clipboard.");
                    self.dialog = Some(Dialog::MissingTool { provider, because, remedy, kept, details });
                    Effect::Copy(line)
                }
                Key::Char('r' | 'R') => {
                    self.dialog = Some(Dialog::MissingTool { provider, because, remedy, kept, details });
                    Effect::Refresh
                }
                Key::Char('d' | 'D') => {
                    self.dialog = Some(Dialog::MissingTool { provider, because, remedy, kept, details: !details });
                    Effect::None
                }
                Key::Esc => Effect::None,
                _ => {
                    self.dialog = Some(Dialog::MissingTool { provider, because, remedy, kept, details });
                    Effect::None
                }
            },
            Dialog::LayoutPicker { family, rows, mut cursor, disks } => {
                match key {
                    Key::Up => cursor = cursor.saturating_sub(1),
                    Key::Down => cursor = (cursor + 1).min(rows.len() - 1),
                    Key::Esc => return Effect::None,
                    Key::Enter => match &rows[cursor].verdict {
                        Verdict::Legal(_) => {
                            match family {
                                Family::Md => self.md.layout = rows[cursor].key,
                                Family::Zfs => self.zfs.layout = rows[cursor].key,
                            }
                            self.say(format!("Layout set to {}.", rows[cursor].label));
                            return Effect::None;
                        }
                        Verdict::Illegal { reason, nearest } => self.say(format!("{reason}. {nearest}")),
                    },
                    _ => {}
                }
                self.dialog = Some(Dialog::LayoutPicker { family, rows, cursor, disks });
                Effect::None
            }
            Dialog::Review {
                plan,
                raw,
                lines,
                brief,
                summary,
                mut page,
                mut seen,
                mut detail,
                mut accepted,
                mut focus,
            } => {
                let pages = seen.len();
                let order: Vec<ReviewFocus> = std::iter::once(ReviewFocus::Cancel)
                    .chain((0..accepted.len()).map(ReviewFocus::Acknowledge))
                    .chain([ReviewFocus::Apply])
                    .collect();
                let at = order.iter().position(|f| *f == focus).unwrap_or(0);
                let mut effect = Effect::None;
                if let Some(shown) = detail {
                    // The step view: the exact record. Esc returns to the summary.
                    let detail_pages = Dialog::review_pages(&lines, self.review_page_lines);
                    match key {
                        Key::PageDown | Key::Down => detail = Some((shown + 1).min(detail_pages - 1)),
                        Key::PageUp | Key::Up => detail = Some(shown.saturating_sub(1)),
                        Key::Char('d' | 'D') | Key::Esc | Key::Enter => detail = None,
                        Key::Char('r' | 'R') => effect = Effect::Refresh,
                        _ => {}
                    }
                } else {
                    match key {
                        Key::Esc => {
                            self.say("Review cancelled. Nothing was written.");
                            return Effect::None;
                        }
                        // A rescan with relevant changes expires the approval.
                        Key::Char('r' | 'R') => effect = Effect::Refresh,
                        Key::Char('d' | 'D') => detail = Some(0),
                        Key::PageDown | Key::Down => page = (page + 1).min(pages - 1),
                        Key::PageUp | Key::Up => page = page.saturating_sub(1),
                        Key::Tab => focus = order[(at + 1) % order.len()],
                        Key::BackTab => focus = order[(at + order.len() - 1) % order.len()],
                        Key::Space => {
                            if let ReviewFocus::Acknowledge(index) = focus {
                                accepted[index] = !accepted[index];
                            }
                        }
                        Key::Enter => match focus {
                            ReviewFocus::Cancel => {
                                self.say("Review cancelled. Nothing was written.");
                                return Effect::None;
                            }
                            ReviewFocus::Acknowledge(index) => accepted[index] = !accepted[index],
                            ReviewFocus::Apply => {
                                if let Some(refusal) = self.apply_refusal(&plan, &seen, &accepted) {
                                    self.say(refusal);
                                } else {
                                    return Effect::Apply(plan);
                                }
                            }
                        },
                        _ => {}
                    }
                    seen[page] = true;
                }
                self.dialog =
                    Some(Dialog::Review { plan, raw, lines, brief, summary, page, seen, detail, accepted, focus });
                effect
            }
            Dialog::Blocked { title, diagnostics } => match key {
                Key::Char('c' | 'C') => {
                    let remedy = diagnostics.iter().find_map(|d| d.remedy.as_ref());
                    let line = remedy.and_then(|r| r.displayed_command(inventory.host.elevation)).map(|c| c.line);
                    self.dialog = Some(Dialog::Blocked { title, diagnostics });
                    match line {
                        Some(line) => {
                            self.say("Sent to clipboard.");
                            Effect::Copy(line)
                        }
                        None => Effect::None,
                    }
                }
                Key::Char('r' | 'R') => Effect::Refresh,
                Key::Esc | Key::Enter => Effect::None,
                _ => {
                    self.dialog = Some(Dialog::Blocked { title, diagnostics });
                    Effect::None
                }
            },
            Dialog::Outcome { verified, lines, offers_return } => {
                match key {
                    Key::Enter if offers_return => self.return_to_origin(inventory),
                    Key::Enter | Key::Esc => {}
                    _ => self.dialog = Some(Dialog::Outcome { verified, lines, offers_return }),
                }
                Effect::None
            }
            // Esc: stay in this manager. The form is preserved. Any other key
            // leaves the dialog open, because focus stays inside a dialog.
            other @ Dialog::Handoff { .. } => {
                if key != Key::Esc {
                    self.dialog = Some(other);
                }
                Effect::None
            }
        }
    }

    /// Why Apply may not proceed yet, if anything.
    fn apply_refusal(&self, plan: &Plan, seen: &[bool], accepted: &[bool]) -> Option<String> {
        if seen.iter().any(|s| !s) {
            return Some("Read every page of the summary first: PgDn.".to_owned());
        }
        if accepted.iter().any(|a| !a) {
            return Some("Accept each acknowledgement first: Tab to it, then Space.".to_owned());
        }
        if self.mode != Mode::Simulation {
            // Nothing is live until it is lab_verified on this platform (DH-2).
            let blockers = plan.live_blockers();
            return Some(blockers.first().map_or_else(
                || "Live writes are disabled in this mode.".to_owned(),
                |d| format!("Live writes are disabled: {}", d.cause),
            ));
        }
        None
    }
}
