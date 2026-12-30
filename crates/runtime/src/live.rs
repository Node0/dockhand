//! The live read-only session: the same reducer as the demo, over a real
//! inventory. Nothing here can write. An approved plan is refused before it
//! reaches this point, and refused again here.
use crate::scan::LiveScan;
use dockhand_core::inventory::Inventory;
use dockhand_core::plan::Lowering;
use dockhand_core::pve::PveView;
use dockhand_core::session::{ApplyReport, Effect, Key, Mode, Session};
use std::time::Instant;

/// Asks the root reader for the Proxmox view. Present only when Dockhand was
/// started as root and split.
pub type PveSource = Box<dyn FnMut() -> PveView>;

pub struct LiveSession {
    pub inventory: Inventory,
    pub session: Session,
    pub clipboard: Vec<String>,
    pub quit: bool,
    scanned: Instant,
    pve: Option<PveSource>,
}

impl LiveSession {
    pub fn start(mut pve: Option<PveSource>) -> Result<Self, String> {
        let inventory = LiveScan::inventory_with(1, pve.as_mut().map(|ask| ask()))?;
        let session = Session::new(Mode::LiveReadOnly, &inventory);
        Ok(Self { inventory, session, clipboard: Vec::new(), quit: false, scanned: Instant::now(), pve })
    }

    /// How old the inventory is, for the header.
    pub fn freshness(&self) -> String {
        match self.scanned.elapsed().as_secs() {
            0..=4 => "fresh".to_owned(),
            seconds => format!("{seconds} s old"),
        }
    }

    pub fn press(&mut self, key: Key, lowering: &dyn Lowering) {
        match self.session.press(&self.inventory, key, lowering) {
            Effect::None => {}
            Effect::Refresh => {
                match LiveScan::inventory_with(self.inventory.generation.0 + 1, self.pve.as_mut().map(|ask| ask())) {
                    Ok(inventory) => {
                        self.inventory = inventory;
                        self.scanned = Instant::now();
                        self.session.refreshed(&self.inventory);
                    }
                    Err(why) => {
                        self.session.status = Some(format!("Rescan failed: {why}. The old inventory is still shown."))
                    }
                }
            }
            // The session refuses Apply outside simulation. If one arrives
            // anyway, refuse here too: no mocked result may appear as live success.
            Effect::Apply(plan) => {
                let report = ApplyReport {
                    verified: false,
                    lines: vec!["Nothing was run. Live writes are disabled.".to_owned()],
                    diagnostics: plan.live_blockers(),
                };
                self.session.applied(&self.inventory, report);
            }
            Effect::Copy(text) => self.clipboard.push(text),
            Effect::Quit => self.quit = true,
        }
    }
}
