//! Plain text for `dockhand doctor`. No widgets: it must work over a pipe.
use crate::diagnose::{Diagnosis, PersonalityState};
use crate::facts::KernelModule;
use dockhand_core::host::{Elevation, KernelOrigin};
use dockhand_core::inventory::ProviderStatus;
use dockhand_core::provider::{ModuleState, ProviderState};
use dockhand_core::remedy::{Evidence, Remedy};
use std::fmt::Write;

impl Diagnosis {
    pub fn doctor_text(&self) -> String {
        let mut out = String::from("Dockhand doctor\n\n");
        let manager = self.package_manager.display_name();
        let _ = writeln!(out, "Host         {}, managed by {manager}", self.pretty_name);
        if self.host.product.is_proxmox() {
            let _ = writeln!(out, "Product      {}", self.host.product.display_name());
        }
        let origin = match self.host.kernel {
            KernelOrigin::Ubuntu => "an Ubuntu kernel",
            KernelOrigin::Debian => "a Debian kernel",
            KernelOrigin::Proxmox => "a Proxmox kernel",
            KernelOrigin::Other => "not a kernel package Dockhand recognizes",
        };
        let _ = writeln!(out, "Kernel       {}, {origin}", self.host.kernel_release);
        for line in self.personality_lines() {
            let _ = writeln!(out, "             {line}");
        }
        let started = match self.host.elevation {
            Elevation::AlreadyRoot => "root. Probes still ran as an unprivileged user",
            Elevation::SudoPresent => "an ordinary user. sudo is installed",
            Elevation::NoSudo => "an ordinary user. sudo is not installed",
        };
        let _ = writeln!(out, "Started as   {started}");
        if let Some(reason) = self.environment.blocked_reason() {
            let _ = writeln!(out, "Environment  {reason}");
        }
        for status in &self.statuses {
            self.write_status(&mut out, status);
        }
        out.push_str("\nProbes\n");
        for probe in &self.probes {
            let exit = probe.exit_status.map_or("no exit".to_owned(), |code| format!("exit {code}"));
            let _ = writeln!(out, "  {}  [{exit}]  {}", probe.probe, probe.summary);
        }
        out
    }

    fn personality_lines(&self) -> Vec<String> {
        let label = |module| match module {
            KernelModule::Raid0 => "RAID 0",
            KernelModule::Raid1 => "RAID 1",
            KernelModule::Raid10 => "RAID 10",
            KernelModule::Raid456 => "RAID 4/5/6",
            _ => "linear",
        };
        let named = |wanted: &[PersonalityState]| -> Vec<&str> {
            let matching = self.personalities.iter().filter(|p| wanted.contains(&p.state));
            matching.map(|p| label(p.module)).collect()
        };
        let mut lines = Vec::new();
        let has = named(&[PersonalityState::Loaded, PersonalityState::Loadable]);
        if !has.is_empty() {
            lines.push(format!("has {}", has.join(", ")));
        }
        for missing in named(&[PersonalityState::NotInKernel]) {
            lines.push(format!("{missing} is not in this kernel"));
        }
        for unknown in named(&[PersonalityState::Unknown]) {
            lines.push(format!("{unknown} could not be probed"));
        }
        lines
    }

    fn write_status(&self, out: &mut String, status: &ProviderStatus) {
        let name = status.provider.display_name();
        let module_text = |module: &ModuleState| match module {
            ModuleState::Loaded => "its kernel module is loaded",
            ModuleState::OnDiskNotLoaded => "its kernel module is on disk, not loaded",
            ModuleState::Absent => "this kernel has no module for it",
            ModuleState::Unknown => "its kernel module could not be probed",
        };
        let headline = match &status.state {
            ProviderState::Ready { tool, module: Some(module) } => format!("ready. Tools {tool}, module {module}"),
            ProviderState::Ready { tool, module: None } => format!("ready. Version {tool}"),
            ProviderState::ToolMissing { module } => format!("not installed; {}", module_text(module)),
            ProviderState::ModuleNotLoaded => "installed, but its kernel module is not loaded".to_owned(),
            ProviderState::ModuleAbsent { kernel } => format!(
                "installed, but kernel {kernel} has no module for it on disk. modprobe will not help until the module \
                 is installed"
            ),
            ProviderState::VersionSkew { tool, module } => {
                format!("ready. Tools {tool} and module {module} differ, which is a notice and not a fault")
            }
            ProviderState::EnvironmentBlocked { .. } => "blocked by the environment".to_owned(),
            ProviderState::Unknown { .. } => "state unknown. See the probes below".to_owned(),
        };
        let _ = writeln!(out, "\n{name}\n  State      {headline}");
        if let (ProviderState::ModuleNotLoaded | ProviderState::ModuleAbsent { .. }, Some(version)) =
            (&status.state, self.zfs_tools_package.as_ref().filter(|_| name == "ZFS"))
        {
            let _ = writeln!(out, "  Tools      zfsutils-linux {version}");
        }
        // mdadm --detail answers "must be super-user" even when all is well: E-14.
        if status.state.is_usable() && name == "mdadm" && self.host.elevation != Elevation::AlreadyRoot {
            let _ = writeln!(out, "  Access     reading array details with mdadm needs root; sysfs and udev do not");
        }
        match &status.remedy {
            None => {}
            Some(remedy @ Remedy::RunCommand { grade, evidence, .. }) => {
                self.write_evidence(out, evidence, &grade.wording(self.package_manager.display_name()));
                // Sudo is added here and nowhere else: DH-15, T-35.
                if let Some(shown) = remedy.displayed_command(self.host.elevation) {
                    let _ = writeln!(
                        out,
                        "\n  {}\n\n  {}",
                        shown.lead_in.unwrap_or("Run this in another terminal:"),
                        shown.line
                    );
                }
            }
            Some(Remedy::EditConfig { file, lines, then }) => {
                let _ = writeln!(out, "  Add these lines to {file}:\n");
                for line in lines {
                    let _ = writeln!(out, "  {line}");
                }
                let _ = writeln!(out, "\n  {then}");
            }
            Some(other) => {
                let _ = writeln!(out, "  Remedy     {}", other.summary());
            }
        }
    }

    fn write_evidence(&self, out: &mut String, evidence: &Evidence, wording: &str) {
        if let Some(package) = &evidence.package {
            let version = evidence.version.as_ref().map_or(String::new(), |v| format!(" {v}"));
            let from = evidence.repository.as_ref().map_or(String::new(), |r| format!(" from {r}"));
            let _ = writeln!(out, "  Package    {package}{version}{from}");
            // The grade's sentence, verbatim. Wording is bound to the grade: DH-6.
            let counts = match evidence.version {
                Some(_) if evidence.new_packages > 0 || !evidence.removed.is_empty() => {
                    format!(": {} new packages, {} removed", evidence.new_packages, evidence.removed.len())
                }
                _ => String::new(),
            };
            let _ = writeln!(out, "  {wording}{counts}");
        }
        if !evidence.removed.is_empty() {
            let _ = writeln!(out, "  WARNING    this install would REMOVE: {}", evidence.removed.join(", "));
        }
        for notice in &evidence.notices {
            let _ = writeln!(out, "  Note       {notice}");
        }
    }
}
