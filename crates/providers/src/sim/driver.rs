//! Runs a session against the simulated host: the same loop the terminal
//! uses for `dockhand demo`, without a terminal.
use super::{SimHost, Stage};
use crate::argv::Argv;
use dockhand_core::inventory::Inventory;
use dockhand_core::session::{ApplyReport, Effect, Key, Mode, Session};

pub struct Driver {
    pub host: SimHost,
    pub session: Session,
    /// Everything sent to the clipboard, newest last.
    pub clipboard: Vec<String>,
    pub quit: bool,
}

impl Driver {
    pub fn new(stage: Stage) -> Self {
        let host = SimHost::at(stage);
        let session = Session::new(Mode::Simulation, host.inventory());
        Self { host, session, clipboard: Vec::new(), quit: false }
    }

    pub fn inventory(&self) -> &Inventory {
        self.host.inventory()
    }

    /// One key, with its effect carried out against the fixture.
    pub fn press(&mut self, key: Key) {
        match self.session.press(self.host.inventory(), key, &Argv) {
            Effect::None => {}
            Effect::Apply(plan) => {
                let execution = self.host.apply(&plan);
                let lines = execution
                    .steps
                    .iter()
                    .map(|s| format!("{:<9} {}  {}", format!("{:?}", s.phase).to_lowercase(), s.op, s.detail))
                    .collect();
                let report = ApplyReport { verified: execution.verified(), lines, diagnostics: execution.diagnostics };
                self.session.applied(self.host.inventory(), report);
            }
            Effect::Refresh => self.rescan(),
            Effect::Copy(text) => self.clipboard.push(text),
            Effect::Quit => self.quit = true,
        }
    }

    /// A rescan, as R does, or after something changed outside Dockhand.
    pub fn rescan(&mut self) {
        self.host.refresh();
        self.session.refreshed(self.host.inventory());
    }

    /// Types each character as its own key.
    pub fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            self.press(Key::Char(c));
        }
    }

    /// Presses a sequence of keys.
    pub fn keys(&mut self, keys: &[Key]) {
        for key in keys {
            self.press(*key);
        }
    }
}
