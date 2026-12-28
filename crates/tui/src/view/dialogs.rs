//! Dialogs: screens 05 to 09. One box, centered, over a dimmed page.
use crate::screen::{Screen, Tone, wrap};
use dockhand_core::diagnostic::{Diagnostic, Severity};
use dockhand_core::inventory::Inventory;
use dockhand_core::layout::{Family, Verdict};
use dockhand_core::plan::BriefTone;
use dockhand_core::planner::human_bytes;
use dockhand_core::remedy::Remedy;
use dockhand_core::session::{Dialog, Mode, ReviewFocus, Session};

/// One line of a dialog body.
struct Line(String, Tone);

fn text(s: impl Into<String>) -> Line {
    Line(s.into(), Tone::Text)
}

fn blank() -> Line {
    Line(String::new(), Tone::Text)
}

/// A remedy as the screen shows it: the grade sentence, a lead-in, then the
/// command alone on its line so it can be selected with a mouse.
fn remedy_lines(remedy: &Remedy, inventory: &Inventory, out: &mut Vec<Line>) {
    match remedy {
        Remedy::RunCommand { grade, evidence, .. } => {
            if let (Some(package), Some(version)) = (&evidence.package, &evidence.version) {
                let from = evidence.repository.as_deref().map(|r| format!(" from {r}")).unwrap_or_default();
                out.push(text(format!("Package    {package} {version}{from}")));
                // The wording is bound to what was actually checked: DH-6.
                let counts = format!(": {} new packages, {} removed", evidence.new_packages, evidence.removed.len());
                out.push(text(format!("{}{counts}", grade.wording("apt").replacen("Checked: ", "Checked    ", 1))));
            } else if *grade == dockhand_core::remedy::Grade::Documented {
                out.push(Line(format!("Note       {}", grade.wording("apt")), Tone::Muted));
            }
            if !evidence.removed.is_empty() {
                out.push(Line(format!("REMOVES    {}", evidence.removed.join(", ")), Tone::Error));
            }
            for notice in &evidence.notices {
                out.push(Line(format!("Note       {notice}"), Tone::Warning));
            }
            if let Some(shown) = remedy.displayed_command(inventory.host.elevation) {
                out.push(blank());
                out.push(text(shown.lead_in.unwrap_or("Run this in another terminal:")));
                out.push(blank());
                out.push(Line(shown.line, Tone::Active));
            }
        }
        Remedy::ReadDocs { url, because } => {
            out.push(text(because.clone()));
            out.push(Line(url.clone(), Tone::Active));
        }
        other => out.push(text(other.summary())),
    }
}

fn diagnostic_lines(diagnostics: &[Diagnostic], inventory: &Inventory, out: &mut Vec<Line>) {
    for d in diagnostics {
        let (mark, tone) = match d.severity {
            Severity::Error => ('✖', Tone::Error),
            Severity::Notice => ('•', Tone::Warning),
        };
        out.push(Line(format!("{mark} {}", d.code.code()), tone));
        out.push(text(format!("  {}", d.cause)));
        if let Some(advice) = &d.advice {
            out.push(Line(format!("  {advice}"), Tone::Muted));
        }
    }
    if let Some(remedy) = diagnostics.iter().find_map(|d| d.remedy.as_ref()) {
        out.push(blank());
        remedy_lines(remedy, inventory, out);
    }
}

pub(super) fn draw(screen: &mut Screen, session: &Session, inventory: &Inventory) {
    let Some(dialog) = &session.dialog else { return };
    let manager = session.active.title();
    let mut lines: Vec<Line> = Vec::new();
    let (title, keys): (String, String) = match dialog {
        Dialog::Handoff { because, steps, kept, manager: to, .. } => {
            lines.push(Line(because.clone(), Tone::Active));
            lines.push(blank());
            lines.extend(steps.iter().enumerate().map(|(i, s)| text(format!("{}. {s}", i + 1))));
            lines.push(blank());
            lines.push(Line(format!("Kept in draft    {kept}"), Tone::Warning));
            (format!("{manager} / prerequisite"), format!("[ Enter  Open {} ]    Esc  Back", to.title()))
        }
        Dialog::MissingTool { provider, because, remedy, kept, details } => {
            lines.push(Line(because.clone(), Tone::Active));
            lines.push(blank());
            lines.push(text(format!("Host       {}", inventory.host.product.display_name())));
            lines.push(text(format!("Kernel     {}", inventory.host.kernel_release)));
            remedy_lines(remedy, inventory, &mut lines);
            lines.push(blank());
            lines.push(Line(format!("Kept in draft    {kept}"), Tone::Warning));
            if *details && let Remedy::RunCommand { evidence, .. } = remedy {
                lines.push(blank());
                for probe in &evidence.probes {
                    let exit = probe.exit_status.map_or("no exit".to_owned(), |e| format!("exit {e}"));
                    lines.push(Line(format!("probe  {}  [{exit}]  {}", probe.probe, probe.summary), Tone::Muted));
                }
            }
            (
                format!("{manager} / missing {}", provider.display_name()),
                "[ C  Copy command ]    R  Check again    D  Details    Esc  Back".to_owned(),
            )
        }
        Dialog::LayoutPicker { family, rows, cursor, disks } => {
            lines.push(Line(format!("  {:<38} {:>11}  {}", "LAYOUT", "USABLE", "SURVIVES"), Tone::Muted));
            for (index, row) in rows.iter().enumerate() {
                let pointer = if index == *cursor { '›' } else { ' ' };
                let line = match &row.verdict {
                    Verdict::Legal(f) => {
                        let label = match &f.grouping {
                            Some(grouping) => format!("{} ({grouping})", row.label),
                            None => row.label.clone(),
                        };
                        // The two survival numbers, always shown separately.
                        let survives = format!("{} for certain, {} at best", f.guaranteed, f.best_case);
                        Line(
                            format!("{pointer} {label:<38} {:>11}  {survives}", human_bytes(f.usable_bytes)),
                            if index == *cursor { Tone::Focus } else { Tone::Text },
                        )
                    }
                    // Illegal rows stay visible, with the reason.
                    Verdict::Illegal { reason, .. } => Line(
                        format!("{pointer} {:<38} {:>11}  {reason}", row.label, "not here"),
                        if index == *cursor { Tone::Focus } else { Tone::Muted },
                    ),
                };
                lines.push(line);
            }
            lines.push(blank());
            // The row under the cursor, in full.
            match rows.get(*cursor).map(|r| &r.verdict) {
                Some(Verdict::Legal(f)) => {
                    lines.push(text(format!("Rebuild    {}", f.rebuild)));
                    lines.push(text(format!("Grows by   {}", f.growth)));
                    if let Some(note) = f.note {
                        lines.push(Line(format!("Note       {note}"), Tone::Warning));
                    }
                }
                Some(Verdict::Illegal { reason, nearest }) => {
                    lines.push(Line(format!("Why not    {reason}"), Tone::Warning));
                    lines.push(text(format!("Instead    {nearest}")));
                }
                None => {}
            }
            let kind = if *family == Family::Md { "Linux MD" } else { "OpenZFS" };
            (
                format!("{manager} / every {kind} layout for {disks} checked"),
                "↑↓  Move    Enter  Choose    Esc  Back".to_owned(),
            )
        }
        Dialog::Review { lines: plan_lines, detail: Some(shown), .. } => {
            // The step view: the exact record of every step and its command.
            let per_page = session.review_page_lines;
            let pages = plan_lines.len().div_ceil(per_page.max(1)).max(1);
            for line in plan_lines.iter().skip(shown * per_page).take(per_page) {
                let tone = if line.starts_with('#') { Tone::Muted } else { Tone::Active };
                lines.push(Line(line.clone(), tone));
            }
            lines.push(blank());
            lines.push(Line(format!("steps and commands, page {} of {pages}", shown + 1), Tone::Muted));
            (
                format!("{manager} / review / steps and commands"),
                "PgDn PgUp  Pages    D or Esc  Back to the summary".to_owned(),
            )
        }
        Dialog::Review { plan, summary, page, seen, accepted, focus, .. } => {
            let per_page = session.review_page_lines;
            for line in summary.iter().skip(page * per_page).take(per_page) {
                let tone = match line.tone {
                    BriefTone::Heading => Tone::Active,
                    BriefTone::Text => Tone::Text,
                    BriefTone::Warning => Tone::Warning,
                };
                lines.push(Line(line.text.clone(), tone));
            }
            lines.push(blank());
            let unseen = seen.iter().filter(|s| !**s).count();
            if seen.len() > 1 {
                lines.push(Line(
                    format!(
                        "page {} of {}{}",
                        page + 1,
                        seen.len(),
                        if unseen > 0 { format!("   {unseen} not read yet: PgDn") } else { String::new() }
                    ),
                    Tone::Muted,
                ));
            }
            for (index, ack) in plan.acknowledgements.iter().enumerate() {
                let focused = *focus == ReviewFocus::Acknowledge(index);
                let mark = if accepted[index] { "[x]" } else { "[ ]" };
                lines.push(Line(
                    format!("{}{mark} {}", if focused { "› " } else { "  " }, ack.text),
                    if focused { Tone::Focus } else { Tone::Warning },
                ));
            }
            let apply = if session.mode == Mode::Simulation { "Apply in simulation" } else { "Apply (disabled)" };
            let button = |label: &str, on: bool| if on { format!("[ {label} ]") } else { format!("  {label}  ") };
            lines.push(Line(
                format!(
                    "{}    {}",
                    button("Cancel", *focus == ReviewFocus::Cancel),
                    button(apply, *focus == ReviewFocus::Apply)
                ),
                Tone::Active,
            ));
            let kind = if session.mode == Mode::Simulation { "simulation preview" } else { "review" };
            let paging = if seen.len() > 1 { "PgDn PgUp  Pages    " } else { "" };
            (
                format!("{manager} / {kind}"),
                format!("{paging}D  Steps and commands    Tab  Focus    Space  Accept    Enter  Choose    Esc  Cancel"),
            )
        }
        Dialog::Blocked { title, diagnostics } => {
            diagnostic_lines(diagnostics, inventory, &mut lines);
            let copy = diagnostics.iter().any(|d| matches!(d.remedy, Some(Remedy::RunCommand { .. })));
            (
                format!("{manager} / {title}"),
                format!("{}R  Check again    Esc  Back", if copy { "[ C  Copy command ]    " } else { "" }),
            )
        }
        Dialog::Outcome { verified, lines: report, offers_return } => {
            let headline = if *verified {
                ("Verified: every step was re-read and matched.", Tone::Active)
            } else {
                ("Not verified. Read each step's outcome.", Tone::Error)
            };
            lines.push(Line(headline.0.to_owned(), headline.1));
            lines.push(blank());
            lines.extend(report.iter().map(|l| text(l.clone())));
            let keys =
                if *offers_return { "[ Enter  Return to where you were ]    Esc  Stay here" } else { "Enter  Close" };
            (format!("{manager} / result"), keys.to_owned())
        }
        Dialog::Help => {
            for line in [
                "1-4      choose a manager (outside text fields)",
                "↑ ↓      move the cursor; it is independent of the selection",
                "↑ at the top row moves to the manager tabs; ← → choose one, ↓ returns",
                "Space    check or uncheck the row for the current draft",
                "Enter    inspect the row, or follow the focused safe choice",
                "W        review the current manager's draft; nothing is written before approval",
                "L        compare every layout for the checked disks (MDADM and ZFS)",
                "E        edit the draft's name or the format form",
                "U        undo the last change to the draft",
                "R        rescan the host; a relevant change expires an open approval",
                "Esc      back out; Q quits and offers to discard a draft",
                "",
                "A tab change never writes. Each manager keeps its own cursor, form, and undo.",
            ] {
                lines.push(text(line));
            }
            (format!("{manager} / keys"), "Any key  Close".to_owned())
        }
        Dialog::ConfirmQuit => {
            lines.push(text("There is an unfinished draft. Nothing in it has been written."));
            ("Quit".to_owned(), "[ Enter  Discard and quit ]    Esc  Keep working".to_owned())
        }
    };

    screen.dim();
    let wide = matches!(dialog, Dialog::Review { .. } | Dialog::LayoutPicker { .. });
    let roomy = matches!(dialog, Dialog::Blocked { .. } | Dialog::Outcome { .. });
    let width = (screen.width - 4).min(if wide {
        116
    } else if roomy {
        100
    } else {
        76
    });
    let inner = usize::from(width) - 6;
    let mut wrapped: Vec<Line> = Vec::new();
    for Line(content, tone) in lines {
        // Plan lines and table rows are fitted, not wrapped: never elide a target silently.
        // A review's plan lines were already wrapped by the session, with
        // their indentation; wrapping again would lose it.
        if wide {
            wrapped.push(Line(content, tone));
            continue;
        }
        for part in wrap(&content, inner) {
            wrapped.push(Line(part, tone));
        }
    }
    let height = (wrapped.len() as u16 + 6).min(screen.height - 2);
    let x = (screen.width - width) / 2;
    let y = (screen.height - height) / 2;
    screen.frame(x, y, width, height, &title);
    for (index, Line(content, tone)) in wrapped.iter().take(usize::from(height) - 6).enumerate() {
        screen.put_fit(x + 3, y + 2 + index as u16, content, width - 6, *tone);
    }
    screen.put_fit(x + 3, y + height - 2, &keys, width - 6, Tone::Active);
    if let Some(status) = &session.status {
        screen.put_fit(x + 3, y + height - 3, status, width - 6, Tone::Warning);
    }
}
