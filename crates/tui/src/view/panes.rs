//! The body: the manager's list, its details, and the lower panel.
use super::Layout;
use crate::screen::{Screen, Tone};
use dockhand_core::ids::DeviceRef;
use dockhand_core::inventory::{Inventory, PartitionTable};
use dockhand_core::layout::{LayoutPicker, MdArraySpec, PoolSpec, Verdict};
use dockhand_core::planner::{
    CacheRecommendation, FormatTarget, MOUNT_OPTIONS, PORTABLE_RAIDZ_COST, Planner, PoolPurpose, human_bytes,
    short_bytes, spec_label,
};
use dockhand_core::remedy::Manager;
use dockhand_core::session::{Field, Row, RowState, RowTarget, Session};

type Detail = (String, String, Tone);

fn detail(label: &str, value: impl Into<String>) -> Detail {
    (label.to_owned(), value.into(), Tone::Text)
}

pub(super) fn body(
    screen: &mut Screen,
    session: &Session,
    inventory: &Inventory,
    layout: Layout,
    top: u16,
    bottom: u16,
) {
    let width = screen.width - 4;
    let height = bottom - top;
    let rows = session.rows(inventory);
    let (title, details) = details(session, inventory, &rows);
    let (lower_title, lower_lines) = lower(session, inventory, &rows);
    match layout {
        Layout::Wide => {
            let lower_height = 8;
            let left = width * 3 / 5;
            list(screen, session, &rows, 2, top, left, height - lower_height - 1);
            pane(screen, &title, &details, 2 + left + 1, top, width - left - 1, height - lower_height - 1);
            text_pane(screen, &lower_title, &lower_lines, 2, bottom - lower_height, width, lower_height);
        }
        Layout::Inspector | Layout::Single => {
            // The details collapse into an inspector under the list.
            let inspector = if layout == Layout::Single { 7 } else { 10 };
            list(screen, session, &rows, 2, top, width, height - inspector);
            pane(screen, &title, &details, 2, bottom - inspector, width, inspector);
        }
        Layout::TooSmall => {}
    }
}

fn list_title(session: &Session) -> (&'static str, [&'static str; 4]) {
    match session.active {
        Manager::Partition => ("Physical disks", ["DEVICE", "SIZE", "TABLE", "ROLE"]),
        Manager::Filesystem => ("Volumes", ["VOLUME", "SIZE", "CONTENT", "MOUNTED AT"]),
        Manager::Mdadm => ("Member selection", ["DEVICE", "SIZE", "SERIAL", "ROLE"]),
        Manager::Zfs => ("Disks and pools", ["DEVICE", "SIZE", "SERIAL", "ROLE"]),
    }
}

/// The mark in front of a row. Locked, pending, and checked are symbols as well as colors.
fn mark(state: &RowState) -> (&'static str, Tone) {
    match state {
        RowState::Free => ("[ ]", Tone::Text),
        RowState::Checked(_) => ("[x]", Tone::Active),
        RowState::Locked { .. } => ("[-]", Tone::Warning),
        RowState::Pending => (" ~ ", Tone::Warning),
        RowState::Observed => ("   ", Tone::Muted),
    }
}

fn list(screen: &mut Screen, session: &Session, rows: &[Row], x: u16, y: u16, width: u16, height: u16) {
    let (title, columns) = list_title(session);
    screen.frame(x, y, width, height, title);
    let inner = width - 4;
    // Column widths share the pane: device, size, a middle column, and the rest.
    let widths = [inner * 24 / 100, (inner * 16 / 100).max(11), inner * 19 / 100];
    let starts = [x + 6, x + 6 + widths[0], x + 6 + widths[0] + widths[1], x + 6 + widths[0] + widths[1] + widths[2]];
    let last = (x + width - 2).saturating_sub(starts[3] + 9);
    for (i, column) in columns.iter().enumerate() {
        screen.put(starts[i], y + 1, column, Tone::Muted);
    }
    screen.put(x + width - 10, y + 1, "STATE", Tone::Muted);
    let visible = usize::from(height.saturating_sub(3));
    let cursor = session.cursor().min(rows.len().saturating_sub(1));
    // Scroll so the cursor stays in view.
    let first = cursor.saturating_sub(visible.saturating_sub(1));
    for (line, row) in rows.iter().enumerate().skip(first).take(visible) {
        let row_y = y + 2 + (line - first) as u16;
        // While focus is on the tabs no row is highlighted; the cursor mark stays.
        let at_cursor = line == cursor;
        let focused = at_cursor && !session.tab_focus;
        if focused {
            screen.put(x + 1, row_y, &" ".repeat(usize::from(width) - 2), Tone::Focus);
        }
        let (symbol, tone) = mark(&row.state);
        let tone = if focused { Tone::Focus } else { tone };
        screen.put(x + 1, row_y, if at_cursor { "›" } else { " " }, tone);
        screen.put(x + 2, row_y, symbol, tone);
        let cell_widths = [widths[0] - 1, widths[1] - 1, widths[2] - 1, last];
        for (i, cell) in row.cells.iter().enumerate() {
            screen.put_fit(starts[i], row_y, cell, cell_widths[i], tone);
        }
        let state = match &row.state {
            RowState::Free => "free",
            RowState::Checked(_) => "selected",
            RowState::Locked { word, .. } => word,
            RowState::Pending => "pending",
            RowState::Observed => "",
        };
        screen.put_fit(x + width - 10, row_y, state, 9, tone);
    }
    if rows.len() > visible {
        let more = format!(" {} of {} ", cursor + 1, rows.len());
        screen.put(x + width - more.len() as u16 - 2, y + height - 1, &more, Tone::Muted);
    }
}

fn pane(screen: &mut Screen, title: &str, details: &[Detail], x: u16, y: u16, width: u16, height: u16) {
    screen.frame(x, y, width, height, title);
    let label_width = 20.min(width / 2);
    for (line, (label, value, tone)) in details.iter().take(usize::from(height.saturating_sub(2))).enumerate() {
        let row = y + 1 + line as u16;
        screen.put_fit(x + 2, row, label, label_width - 1, Tone::Muted);
        screen.put_fit(x + 2 + label_width, row, value, width.saturating_sub(label_width + 4), *tone);
    }
}

fn text_pane(screen: &mut Screen, title: &str, lines: &[(String, Tone)], x: u16, y: u16, width: u16, height: u16) {
    screen.frame(x, y, width, height, title);
    let mut row = y + 1;
    for (text, tone) in lines {
        for wrapped in crate::screen::wrap(text, usize::from(width) - 4) {
            if row >= y + height - 1 {
                return;
            }
            screen.put(x + 2, row, &wrapped, *tone);
            row += 1;
        }
    }
}

fn editing_mark(session: &Session, field: Field, value: &str) -> (String, Tone) {
    if session.editing == Some(field) {
        (format!("{value}▏"), Tone::Active)
    } else if value.is_empty() {
        ("(empty)".to_owned(), Tone::Muted)
    } else {
        (value.to_owned(), Tone::Active)
    }
}

fn survival(guaranteed: u32, best: u32) -> (String, Tone) {
    // Always two numbers, shown separately.
    let text = if guaranteed == 0 {
        "0 drives".to_owned()
    } else if best > guaranteed {
        format!("{guaranteed} for certain, {best} at best")
    } else {
        format!("{guaranteed} for certain")
    };
    (text, if guaranteed == 0 { Tone::Warning } else { Tone::Text })
}

fn details(session: &Session, inventory: &Inventory, rows: &[Row]) -> (String, Vec<Detail>) {
    let current = rows.get(session.cursor());
    match session.active {
        Manager::Partition => {
            let Some(RowTarget::Disk(id)) = current.map(|r| &r.target) else { return ("GPT layout".into(), vec![]) };
            let Some(disk) = inventory.disk(id) else { return ("GPT layout".into(), vec![]) };
            let staged = session.partition.staged.contains(id);
            let mut out = vec![
                detail("Path", &disk.stable_path),
                detail("Serial", &disk.serial),
                detail(
                    "Logical / physical",
                    format!("{} B / {} B", disk.geometry.logical_sector, disk.geometry.physical_sector),
                ),
            ];
            // Observed and pending states are labelled separately.
            let table = match (disk.table, staged) {
                (PartitionTable::None, true) => ("new • staged".to_owned(), Tone::Warning),
                (PartitionTable::None, false) => ("none • observed".to_owned(), Tone::Text),
                (PartitionTable::Gpt, _) => ("GPT • observed".to_owned(), Tone::Text),
                (_, _) => ("not GPT • observed".to_owned(), Tone::Text),
            };
            out.push(("GPT".into(), table.0, table.1));
            if staged && let Ok(extent) = disk.geometry.raid_member_extent() {
                out.push(detail("First LBA", extent.first_lba.to_string()));
                out.push(detail("Last LBA", extent.last_lba.to_string()));
                out.push(detail("Type", "Linux RAID"));
                out.push(detail("Alignment", short_bytes(disk.geometry.alignment_bytes())));
            }
            if let Some(RowState::Locked { reason, .. }) = current.map(|r| &r.state) {
                out.push(("Locked".into(), reason.clone(), Tone::Warning));
            }
            ("GPT layout".into(), out)
        }
        Manager::Filesystem => {
            let fs = &session.filesystem;
            let target = match &fs.target {
                Some(FormatTarget::PendingArray { name }) => (format!("md/{name} (draft)"), Tone::Warning),
                Some(FormatTarget::Existing(device)) => (inventory.device_label(device), Tone::Text),
                None => ("(move to a volume, then E)".to_owned(), Tone::Muted),
            };
            let label = editing_mark(session, Field::FsLabel, &fs.label);
            let mountpoint = editing_mark(session, Field::FsMountpoint, &fs.mountpoint);
            let waiting = session.pending_array(inventory).is_some();
            (
                "Format draft".into(),
                vec![
                    ("Target".into(), target.0, target.1),
                    detail("Filesystem", "ext4"),
                    ("Label".into(), label.0, label.1),
                    ("Mount path".into(), mountpoint.0, mountpoint.1),
                    detail("Options", MOUNT_OPTIONS),
                    detail("Persistence", "session only, gone after reboot"),
                    (
                        "State".into(),
                        if waiting { "waiting for MD".into() } else { "ready to review".into() },
                        if waiting { Tone::Warning } else { Tone::Text },
                    ),
                ],
            )
        }
        Manager::Mdadm => {
            let md = &session.md;
            let name = editing_mark(session, Field::MdName, &md.name);
            let sizes: Vec<u64> = md.checked.iter().filter_map(|d| inventory.device_size(d)).collect();
            let row = LayoutPicker::row(md.layout, &sizes);
            let spec = MdArraySpec::compose(&md.name, md.layout, &md.checked).ok();
            let mut out = vec![
                ("Name".into(), name.0, name.1),
                detail("Level", spec.as_ref().map_or_else(|| row.label.clone(), spec_label)),
                detail("Members", format!("{} checked", md.checked.len())),
            ];
            if let Some(spec) = &spec {
                if let Some(chunk) = spec.legs().first().and_then(|l| l.chunk_bytes).or(spec.chunk_bytes) {
                    out.push(detail(
                        "Chunk",
                        format!("{}iB", short_bytes(chunk).replace('K', " K").replace('M', " M")),
                    ));
                }
                if let Some(stripe) = spec.full_stripe_bytes() {
                    out.push(detail("Full stripe", human_bytes(stripe)));
                }
                out.push(detail("Metadata", spec.metadata.mdadm_value()));
            }
            match &row.verdict {
                Verdict::Legal(facts) => {
                    // An estimate until MD reports the actual size.
                    out.push(detail("Usable estimate", format!("≈ {}", human_bytes(facts.usable_bytes))));
                    let (text, tone) = survival(facts.guaranteed, facts.best_case);
                    out.push(("Fault tolerance".into(), text, tone));
                    out.push(detail("Grows by", facts.growth));
                }
                Verdict::Illegal { reason, .. } if !md.checked.is_empty() => {
                    out.push(("Not yet".into(), reason.clone(), Tone::Warning))
                }
                Verdict::Illegal { .. } => {}
            }
            if inventory.host.product.is_proxmox() {
                out.push(("Notice".into(), "Proxmox VE does not support Linux software RAID".into(), Tone::Warning));
            }
            ("New array".into(), out)
        }
        Manager::Zfs => {
            let zfs = &session.zfs;
            let name = editing_mark(session, Field::ZfsName, &zfs.name);
            let sizes: Vec<u64> =
                zfs.checked.iter().filter_map(|d| inventory.disk(d)).map(|d| d.geometry.size_bytes).collect();
            let row = LayoutPicker::row(zfs.layout, &sizes);
            let mut out = vec![
                ("Name".into(), name.0, name.1),
                detail("Layout", row.label.clone()),
                detail("Disks", format!("{} checked", zfs.checked.len())),
            ];
            match &row.verdict {
                Verdict::Legal(facts) => {
                    out.push(detail(
                        "Usable, approx.",
                        format!("≈ {} before ZFS overhead", human_bytes(facts.usable_bytes)),
                    ));
                    out.push(detail("Raw", human_bytes(facts.raw_bytes)));
                    let (text, tone) = survival(facts.guaranteed, facts.best_case);
                    out.push(("Fault tolerance".into(), text, tone));
                }
                Verdict::Illegal { reason, .. } if !zfs.checked.is_empty() => {
                    out.push(("Not yet".into(), reason.clone(), Tone::Warning))
                }
                Verdict::Illegal { .. } => {}
            }
            // Asked once, in plain words: which hosts must be able to open this pool.
            out.push(detail("Opens on", "Ubuntu 22.04 and 24.04 (portable)"));
            if PoolSpec::compose(&zfs.name, zfs.layout, &zfs.checked, 12).is_ok_and(|s| s.has_raidz()) {
                out.push(("Costs".into(), PORTABLE_RAIDZ_COST.into(), Tone::Warning));
            }
            out.push(detail("Pool root", "mountpoint=none, compression=lz4"));
            out.push(detail(
                "Purpose",
                if zfs.purpose == PoolPurpose::GuestDisks { "guest disks" } else { "this host only" },
            ));
            if Planner::cache_recommendation(inventory) == CacheRecommendation::ZfsStripe {
                out.push(("Fast cache".into(), "recommended here: a three-disk ZFS stripe".into(), Tone::Active));
            }
            ("New pool".into(), out)
        }
    }
}

fn lower(session: &Session, inventory: &Inventory, rows: &[Row]) -> (String, Vec<(String, Tone)>) {
    let text = |s: String| (s, Tone::Text);
    match session.active {
        Manager::Partition => {
            let Some(RowTarget::Disk(id)) = rows.get(session.cursor()).map(|r| &r.target) else {
                return ("Partition map".into(), vec![]);
            };
            let Some(disk) = inventory.disk(id) else { return ("Partition map".into(), vec![]) };
            let logical = disk.geometry.logical_sector;
            let mut lines: Vec<(String, Tone)> = disk
                .partitions
                .iter()
                .map(|p| {
                    text(format!(
                        "{:02}  {:<12} {:>10}   LBA {} to {}   observed",
                        p.number,
                        format!("{:?}", p.part_type),
                        human_bytes(p.extent.bytes(logical).unwrap_or(0)),
                        p.extent.first_lba,
                        p.extent.last_lba
                    ))
                })
                .collect();
            if session.partition.staged.contains(id)
                && let Ok(extent) = disk.geometry.raid_member_extent()
            {
                lines.push((
                    format!(
                        "01  Linux RAID   {:>10}   LBA {} to {}   pending, inclusive",
                        human_bytes(extent.bytes(logical).unwrap_or(0)),
                        extent.first_lba,
                        extent.last_lba
                    ),
                    Tone::Warning,
                ));
            }
            if lines.is_empty() {
                lines.push((
                    "No partitions. A blank disk offers an explicit GPT initialization: press N.".into(),
                    Tone::Muted,
                ));
            }
            (format!("Partition map  /  {}", disk.kname), lines)
        }
        Manager::Filesystem => {
            let lines = match session.pending_array(inventory) {
                Some(name) => vec![
                    (format!("The array md/{name} exists only as a draft. No format action can target it yet."), Tone::Warning),
                    text("Press F to visit MDADM Manager. Your label and mount path will be kept.".into()),
                ],
                None => vec![
                    text("Formatting and mounting are reviewed separately. A member of an array or pool is never formatted.".into()),
                    ("Signatures here are reported by udev, not probed, unless Dockhand was started as root.".into(), Tone::Muted),
                ],
            };
            ("Prerequisite".into(), lines)
        }
        Manager::Mdadm => {
            let names: Vec<String> = session.md.checked.iter().map(|d| inventory.device_label(d)).collect();
            let mut lines = Vec::new();
            if names.is_empty() {
                lines.push(("Check members with Space. The stripe preview follows slot order.".into(), Tone::Muted));
            } else {
                // Two stripes' worth of chunks, in slot order.
                let blocks: Vec<String> =
                    (0..names.len() * 2).map(|i| format!("[{:02} {}]", i, names[i % names.len()])).collect();
                lines.push((blocks.join(" "), Tone::Active));
            }
            if let Ok(spec) = MdArraySpec::compose(&session.md.name, session.md.layout, &session.md.checked)
                && spec.shape().claimed().guaranteed == 0
            {
                lines.push((
                    "One failed member loses the whole array. Use this volume for replaceable cache data only.".into(),
                    Tone::Warning,
                ));
            }
            for array in &inventory.arrays {
                let health = inventory.array_health(&array.uuid);
                if health != dockhand_core::inventory::Health::Healthy {
                    let own = format!("{:?}", array.state).to_lowercase();
                    lines.push((
                        format!(
                            "! Array \"{}\" is {} (computed from its members; the kernel says {own}).",
                            array.name,
                            health.label()
                        ),
                        Tone::Error,
                    ));
                }
            }
            ("Stripe preview  /  slot order".to_owned(), lines)
        }
        Manager::Zfs => {
            let mut lines = Vec::new();
            match PoolSpec::compose(&session.zfs.name, session.zfs.layout, &session.zfs.checked, 12) {
                Ok(spec) => {
                    for (index, vdev) in spec.data.iter().enumerate() {
                        let disks: Vec<String> = vdev
                            .disks()
                            .iter()
                            .map(|d| inventory.device_label(&DeviceRef::Disk((*d).clone())))
                            .collect();
                        let kind = vdev.zpool_keyword().unwrap_or_else(|| "disk".into());
                        lines.push((format!("{kind}-{index}:  {}", disks.join("  ")), Tone::Active));
                    }
                    lines.push(("Whole disks go directly to ZFS, which partitions them itself.".into(), Tone::Muted));
                }
                Err(_) => lines
                    .push(("Check blank disks with Space, then press L to compare every layout.".into(), Tone::Muted)),
            }
            ("Topology preview".into(), lines)
        }
    }
}
