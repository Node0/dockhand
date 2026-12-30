//! remedy-check: every provider state that is not ready has a remedy, graded
//! honestly, stored bare.
use crate::{Report, production_sources};
use dockhand_core::remedy::{Grade, Remedy};
use dockhand_providers::sim::Stage;

fn check(report: &mut Report, at: &str, remedy: &Remedy, forbids_dkms: bool) {
    let json = serde_json::to_string(remedy).unwrap_or_default();
    if forbids_dkms && json.contains("zfs-dkms") {
        report.problems.push(format!("{at}: a remedy on a Proxmox host or kernel mentions zfs-dkms"));
    }
    let Remedy::RunCommand { argv, grade, evidence, .. } = remedy else { return };
    // Sudo is a display decision. No stored command contains it: DH-15.
    if argv.iter().any(|a| a == "sudo") {
        report.problems.push(format!("{at}: a stored command contains sudo"));
    }
    if argv.iter().any(|a| a == "-y" || a == "--noconfirm" || a.contains("&&")) {
        report
            .problems
            .push(format!("{at}: a stored command skips the package manager's own confirmation or chains steps"));
    }
    // "Checked: apt can install this now" needs a dry run that was actually captured.
    let dry_run = evidence.probes.iter().any(|p| p.probe.contains("-s install") && p.exit_status == Some(0));
    if *grade == Grade::Simulated && !dry_run {
        report.problems.push(format!("{at}: graded Simulated without captured dry-run evidence"));
    }
}

pub fn run() -> Result<Report, String> {
    let mut report = Report::new();
    let mut remedies = 0;
    for stage in Stage::ALL {
        let inventory = stage.inventory();
        let forbids_dkms = inventory.host.forbids_zfs_dkms();
        for status in &inventory.providers {
            let at = format!("stage {} / {}", stage.name(), status.provider.display_name());
            match (&status.remedy, status.state.is_usable()) {
                // Every outcome must have a remedy.
                (None, false) => report.problems.push(format!("{at}: not ready, and no remedy")),
                (Some(remedy), _) => {
                    remedies += 1;
                    check(&mut report, &at, remedy, forbids_dkms);
                }
                (None, true) => {}
            }
        }
        if let Some(block) = inventory.pve_write_block() {
            match &block.remedy {
                Some(remedy) => {
                    check(&mut report, &format!("stage {} / configuration", stage.name()), remedy, forbids_dkms)
                }
                None if block.advice.is_none() => {
                    report.problems.push(format!("stage {}: a blocked write has no way forward", stage.name()))
                }
                None => {}
            }
        }
    }
    // No source file builds a command with sudo in it.
    for (file, source) in production_sources()? {
        for line in source.lines().filter(|l| !l.trim_start().starts_with("//")) {
            // Two places may name it: the display renderer, and the detection
            // of whether sudo is installed (which decides Elevation).
            let allowed = file.ends_with("core/src/remedy.rs") || file.ends_with("provision/src/identity.rs");
            if line.contains("\"sudo\"") && !allowed {
                report
                    .problems
                    .push(format!("{file}: names \"sudo\" outside the display renderer and elevation detection"));
            }
        }
    }
    if remedies == 0 {
        return Err("no remedy was found in any fixture stage".to_owned());
    }
    report.notes.push(format!("{remedies} remedies across {} fixture stages; the apt adapter's own states are covered by T-20 to T-53 in dockhand-provision", Stage::ALL.len()));
    Ok(report)
}
