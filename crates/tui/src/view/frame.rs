//! The frame every screen shares: header, tabs, status, and the two bottom
//! rows reserved for context actions and navigation.
use super::{HeaderInfo, Layout};
use crate::screen::{Screen, Tone};
use dockhand_core::inventory::Inventory;
use dockhand_core::remedy::Manager;
use dockhand_core::session::{Field, Mode, Session};

/// Draws the header and tabs. Returns the first row of the body.
pub(super) fn header_and_tabs(
    screen: &mut Screen,
    session: &Session,
    inventory: &Inventory,
    header: &HeaderInfo,
    layout: Layout,
) -> u16 {
    let width = screen.width;
    let single = layout == Layout::Single;
    let row = if single { 0 } else { 1 };
    screen.fill(0, 0, width, if single { 1 } else { 3 }, Tone::Text);
    let mut x = screen.put(2, row, " ≋ DOCKHAND ", Tone::Inverse) + 2;
    // The header always identifies host, product, mode, freshness, and MCP policy.
    x = screen.put(x, row, &inventory.host.name, Tone::Text) + 2;
    screen.put(x, row, &format!("/  {}", inventory.host.product.display_name()), Tone::Muted);
    let mode = format!("● {}", session.mode.banner());
    let right = format!(
        "{mode}   inventory generation {}, {}   MCP {}   v{}",
        inventory.generation.0,
        header.freshness,
        header.mcp_policy,
        env!("CARGO_PKG_VERSION").trim_end_matches(".0")
    );
    // At 80 columns the full label does not fit beside the host, so only the mode is shown.
    let right = if single { mode.clone() } else { right };
    let start = width.saturating_sub(right.chars().count() as u16 + 2);
    screen.put(start, row, &right, Tone::Muted);
    let tone = if session.mode == Mode::Simulation { Tone::Warning } else { Tone::Active };
    screen.put(start, row, &mode, tone);

    let tab_row = if single { 1 } else { 4 };
    let slot = if single { (width - 2) / 4 } else { 29.min((width - 2) / 4) };
    for (index, manager) in Manager::ALL.into_iter().enumerate() {
        let title = if single {
            ["Partition", "Filesystem", "MDADM", "ZFS"][index].to_owned()
        } else {
            manager.title().to_owned()
        };
        let text = format!("  {}  {title}", manager.number());
        let x = 2 + slot * index as u16;
        let active = session.active == manager;
        let pad = usize::from(slot - 1);
        // The active tab is also marked with brackets, not color alone.
        // With focus on the tabs, arrows mark the tab that Left and Right will move from.
        let label = match (active, session.tab_focus) {
            (true, true) => format!("◂[{}]▸", text.trim_start()),
            (true, false) => format!("[{}]", text.trim_start()),
            (false, _) => text,
        };
        let tone = match (active, session.tab_focus) {
            (true, true) => Tone::Focus,
            (true, false) => Tone::Inverse,
            (false, _) => Tone::Muted,
        };
        screen.put(x, tab_row, &format!("{label:<pad$}"), tone);
    }
    tab_row + 2
}

fn context_actions(session: &Session) -> &'static str {
    if let Some(field) = session.editing {
        return match field {
            Field::FsLabel => "Type the label    Enter  Next field    Esc  Done",
            Field::FsMountpoint => "Type the mount path    Enter  Done    Esc  Done",
            Field::MdName | Field::ZfsName => "Type the name    Enter  Done    Esc  Done",
        };
    }
    if session.tab_focus {
        return "← → Choose a manager    ↓ Enter its list";
    }
    match session.active {
        Manager::Partition => "N New extent    D Remove from draft    U Undo    W Review",
        Manager::Filesystem => "E Edit form    F Format    M Mount    U Unmount    I Inspect",
        Manager::Mdadm => "Space Select    L Layouts    E Name    U Undo    W Review array",
        Manager::Zfs => "Space Select    L Layouts    E Name    G Purpose    X Export    W Review pool",
    }
}

/// Draws the status line and the two bottom rows. Returns the row after the body.
pub(super) fn footer(screen: &mut Screen, session: &Session, inventory: &Inventory) -> u16 {
    let (width, height) = (screen.width, screen.height);
    if let Some(status) = &session.status {
        screen.put_fit(2, height - 3, status, width - 4, Tone::Warning);
    }
    screen.put_fit(2, height - 2, context_actions(session), width.saturating_sub(34), Tone::Text);
    let draft = match session.active {
        Manager::Partition => format!("Draft  {} staged", session.partition.staged.len()),
        Manager::Filesystem => match &session.filesystem.target {
            Some(_) if session.pending_array(inventory).is_some() => "Waiting  1 step".to_owned(),
            Some(_) => "Draft  format".to_owned(),
            None => "No draft".to_owned(),
        },
        Manager::Mdadm => format!("Draft  {} members", session.md.checked.len()),
        Manager::Zfs => format!("Draft  {} disks", session.zfs.checked.len()),
    };
    screen.put(width.saturating_sub(draft.chars().count() as u16 + 2), height - 2, &draft, Tone::Active);
    screen.put_fit(
        2,
        height - 1,
        "1-4 Tabs   ↑↓ Move   Enter Inspect   R Refresh   ? Help   Q Quit   ↑ at top: tabs",
        width.saturating_sub(30),
        Tone::Muted,
    );
    let promise = match session.mode {
        Mode::Simulation => "No host writes possible",
        Mode::LiveReadOnly => "Read-only: writes disabled",
    };
    screen.put(width.saturating_sub(promise.chars().count() as u16 + 2), height - 1, promise, Tone::Active);
    height - 3
}
