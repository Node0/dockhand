//! One run against the real development host. Asserts invariants only, since
//! what is installed here may change. Print the text with `--nocapture`.
mod common;

use common::*;
use dockhand_core::remedy::Remedy;
use dockhand_provision::{CommandResult, Diagnosis, DirEntry, HostFacts, Invoker, LiveHost, Probe};
use std::cell::RefCell;

/// Passes everything through and remembers which probes were launched.
struct Recording {
    live: LiveHost,
    probes: RefCell<Vec<Probe>>,
}

impl HostFacts for Recording {
    fn invoker(&self) -> Invoker {
        self.live.invoker()
    }
    fn read_file(&self, path: &str) -> Option<String> {
        self.live.read_file(path)
    }
    fn list_dir(&self, path: &str) -> Option<Vec<DirEntry>> {
        self.live.list_dir(path)
    }
    fn path_exists(&self, path: &str) -> bool {
        self.live.path_exists(path)
    }
    fn run(&self, probe: &Probe) -> CommandResult {
        self.probes.borrow_mut().push(probe.clone());
        self.live.run(probe)
    }
}

#[test]
fn live_probe_of_this_host_is_read_only_and_never_mentions_sudo_in_argv() {
    let host = Recording { live: LiveHost::new(), probes: RefCell::new(Vec::new()) };
    let started = std::time::Instant::now();
    let diagnosis = Diagnosis::probe(&host);
    let text = diagnosis.doctor_text();
    println!("{text}");
    println!("(diagnosis took {} ms)", started.elapsed().as_millis());

    let probes = host.probes.borrow();
    assert!(!probes.is_empty());
    for probe in probes.iter() {
        assert_read_only(&probe.argv());
    }
    assert_eq!(probes.len(), diagnosis.probes.len(), "every launched probe is listed in Details");
    assert_eq!(diagnosis.statuses.len(), 2);
    assert_commands_are_bare(&diagnosis);
    for status in &diagnosis.statuses {
        // A provider that is not usable always says what to do next, or why nothing can be done.
        assert!(
            status.state.is_usable()
                || status.remedy.is_some()
                || matches!(status.state, dockhand_core::provider::ProviderState::Unknown { .. })
        );
        if let Some(Remedy::RunCommand { argv, .. }) = &status.remedy {
            assert!(!probes.iter().any(|probe| &probe.argv() == argv), "remedy {argv:?} was executed");
        }
    }
    assert!(!diagnosis.host.kernel_release.is_empty());
    assert!(text.starts_with("Dockhand doctor"));
}
