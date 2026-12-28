//! Glue between the live session and the terminal.
use dockhand_core::inventory::Inventory;
use dockhand_core::planner::human_bytes;
use dockhand_core::session::{Key, Session};
use dockhand_providers::argv::Argv;
use dockhand_runtime::LiveSession;
use dockhand_tui::{Frontend, HeaderInfo};

pub struct Live(pub LiveSession);

impl Frontend for Live {
    fn session(&self) -> &Session {
        &self.0.session
    }
    fn session_mut(&mut self) -> &mut Session {
        &mut self.0.session
    }
    fn inventory(&self) -> &Inventory {
        &self.0.inventory
    }
    fn header(&self) -> HeaderInfo {
        HeaderInfo { freshness: self.0.freshness(), mcp_policy: "off".to_owned(), operations: None }
    }
    fn press(&mut self, key: Key) {
        self.0.press(key, &Argv);
    }
    fn wants_quit(&self) -> bool {
        self.0.quit
    }
    fn take_clipboard(&mut self) -> Option<String> {
        self.0.clipboard.pop()
    }
}

/// The live inventory as plain text, for `dockhand inventory`.
pub fn inventory_text(inventory: &Inventory) -> String {
    let mut out = format!(
        "{}  /  {}  kernel {}\n\n",
        inventory.host.name,
        inventory.host.product.display_name(),
        inventory.host.kernel_release
    );
    let protection = inventory.protection();
    for disk in &inventory.disks {
        let state = match protection.reasons(&disk.id).first() {
            Some(reason) => format!("protected: {}", reason.explain()),
            None if disk.is_blank() => "blank".to_owned(),
            None => "has contents".to_owned(),
        };
        out.push_str(&format!(
            "{:<10} {:>11}  {:<24} {state}\n",
            disk.kname,
            human_bytes(disk.geometry.size_bytes),
            disk.model
        ));
        for part in &disk.partitions {
            // Without root these are as udev last recorded them, not probed: E-14.
            let content = part
                .signature
                .as_ref()
                .map_or("no signature".to_owned(), |s| format!("{} (reported by udev)", s.kind.label()));
            let size = part.extent.bytes(disk.geometry.logical_sector).unwrap_or(0);
            out.push_str(&format!("  {:<10} {:>11}  {content}\n", part.kname, human_bytes(size)));
        }
    }
    for array in &inventory.arrays {
        let health = inventory.array_health(&array.uuid);
        out.push_str(&format!(
            "\narray {}  {}  {} slots  {}  {} (computed from members)\n",
            array.name,
            array.level.display_name(),
            array.slots.len(),
            human_bytes(array.size_bytes),
            health.label()
        ));
    }
    for pool in &inventory.pools {
        out.push_str(&format!("\npool {}  {} raw  {:?}\n", pool.name, human_bytes(pool.size_bytes), pool.state));
    }
    out.push('\n');
    for mount in inventory.mounts.iter().filter(|m| matches!(m.target.as_str(), "/" | "/boot" | "/boot/efi")) {
        out.push_str(&format!("mount {:<10} {}\n", mount.target, mount.fstype));
    }
    for status in &inventory.providers {
        let ready = if status.state.is_usable() { "ready" } else { "not ready (run `dockhand doctor`)" };
        out.push_str(&format!("{:<6} {ready}\n", status.provider.display_name()));
    }
    if let Some(broken) = &protection.chain_broken {
        out.push_str(&format!("\nNo disk is eligible for writes: {broken}\n"));
    }
    for reason in &inventory.incomplete {
        out.push_str(&format!("incomplete: {reason}\n"));
    }
    out
}
