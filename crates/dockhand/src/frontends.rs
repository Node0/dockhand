//! Glue between the live session and the terminal.
use dockhand_core::ids::DeviceRef;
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
        let chunk = array.chunk_bytes.map_or("no chunk".to_owned(), |c| format!("chunk {}K", c / 1024));
        let sync = array.sync_action.as_deref().unwrap_or("idle");
        out.push_str(&format!(
            "  {}  uuid {}  metadata {}  {chunk}  {:?}  sync {sync}\n",
            array.kname,
            array.uuid.as_hex(),
            array.metadata,
            array.state
        ));
        for slot in &array.slots {
            let device = slot.device.as_ref().map_or("(missing)".to_owned(), |d| inventory.device_label(d));
            out.push_str(&format!("  slot {}  {device}  {:?}\n", slot.slot, slot.state));
        }
        if let Some(signature) = &array.signature {
            let label = signature.label.as_deref().map(|l| format!(" \"{l}\"")).unwrap_or_default();
            out.push_str(&format!("  contains {}{label} (reported by udev)\n", signature.kind.label()));
        }
        for mount in inventory.mounts_of(&DeviceRef::Array(array.uuid.clone())) {
            out.push_str(&format!("  mounted at {}  {}  {}\n", mount.target, mount.fstype, mount.options));
        }
    }
    for pool in &inventory.pools {
        out.push_str(&format!("\npool {}  {} raw  {:?}\n", pool.name, human_bytes(pool.size_bytes), pool.state));
        let ashift = pool.ashift.map_or("ashift unknown".to_owned(), |a| format!("ashift {a}"));
        let compatibility = pool.compatibility.as_deref().unwrap_or("no compatibility set");
        out.push_str(&format!(
            "  guid {}  {ashift}  {compatibility}  allocated {}\n",
            pool.guid.0,
            human_bytes(pool.allocated_bytes)
        ));
        for vdev in &pool.vdevs {
            out.push_str(&format!("  {:?} vdev {} ({:?})  {:?}\n", vdev.class, vdev.name, vdev.kind, vdev.state));
            for leaf in &vdev.leaves {
                // An unresolved leaf is printed as ZFS named it, so nothing is hidden.
                let device =
                    leaf.device.as_ref().map_or(format!("{} (not resolved)", leaf.path), |d| inventory.device_label(d));
                out.push_str(&format!("    {device}  {:?}\n", leaf.state));
            }
        }
        for dataset in &pool.datasets {
            let place = match (&dataset.mountpoint, dataset.mounted) {
                (Some(path), true) => format!("mounted at {path}"),
                (Some(path), false) => format!("not mounted, mountpoint {path}"),
                (None, _) => "no mountpoint".to_owned(),
            };
            out.push_str(&format!(
                "  {:?} {}  used {}  {place}\n",
                dataset.kind,
                dataset.name,
                human_bytes(dataset.used_bytes)
            ));
        }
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

/// Provider diagnosis for a fixture stage, in the shape of `dockhand doctor`.
pub fn providers_text(inventory: &Inventory) -> String {
    let elevation = match inventory.host.elevation {
        dockhand_core::host::Elevation::AlreadyRoot => "root",
        dockhand_core::host::Elevation::SudoPresent => "an ordinary user. sudo is installed",
        dockhand_core::host::Elevation::NoSudo => "an ordinary user. sudo is not installed",
    };
    let mut out = format!(
        "Dockhand doctor (fixture)\n\nHost         {}\nKernel       {}\nStarted as   {elevation}\n",
        inventory.host.product.display_name(),
        inventory.host.kernel_release
    );
    for status in &inventory.providers {
        use dockhand_core::provider::ProviderState;
        let state = match &status.state {
            ProviderState::Ready { tool, module: Some(module) } => format!("ready. Tools {tool}, module {module}"),
            ProviderState::Ready { tool, module: None } => format!("ready. Version {tool}"),
            ProviderState::ToolMissing { .. } => "not installed".to_owned(),
            ProviderState::ModuleNotLoaded => "module on disk, not loaded".to_owned(),
            ProviderState::ModuleAbsent { kernel } => {
                format!("tools installed, but kernel {kernel} has no module on disk")
            }
            ProviderState::VersionSkew { tool, module } => {
                format!("ready. Tools {tool} and module {module} differ (a notice, not a blocker)")
            }
            ProviderState::EnvironmentBlocked { reason } => format!("blocked: {reason}"),
            ProviderState::Unknown { .. } => "unknown".to_owned(),
        };
        out.push_str(&format!("\n{}\n  State      {state}\n", status.provider.display_name()));
        let Some(remedy) = &status.remedy else { continue };
        if let dockhand_core::remedy::Remedy::RunCommand { grade, evidence, .. } = remedy {
            if let (Some(package), Some(version)) = (&evidence.package, &evidence.version) {
                out.push_str(&format!(
                    "  Package    {package} {version} from {}\n",
                    evidence.repository.as_deref().unwrap_or("?")
                ));
            }
            out.push_str(&format!(
                "  {}: {} new packages, {} removed\n",
                grade.wording("apt"),
                evidence.new_packages,
                evidence.removed.len()
            ));
            for notice in &evidence.notices {
                out.push_str(&format!("  Note       {notice}\n"));
            }
        }
        if let Some(shown) = remedy.displayed_command(inventory.host.elevation) {
            out.push_str(&format!(
                "\n  {}\n\n  {}\n",
                shown.lead_in.unwrap_or("Run this in another terminal:"),
                shown.line
            ));
        }
    }
    if let Some(block) = inventory.pve_write_block() {
        out.push_str(&format!("\nProxmox configuration\n  {}\n", block.render().replace('\n', "\n  ")));
    }
    out
}
