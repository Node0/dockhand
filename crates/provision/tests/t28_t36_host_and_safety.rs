//! T-28 to T-36 (T-34 is a terminal test and lives with the TUI). Driven by
//! `FakeHost`, with apt and ZFS output taken from the captured logs wherever
//! a capture exists. Text that was not captured is marked "synthetic".
mod common;

use common::*;
use dockhand_core::host::{Elevation, Privilege};
use dockhand_core::provider::{Provider, ProviderState};
use dockhand_core::remedy::{Grade, Remedy};
use dockhand_provision::{
    AptPolicy, ChildIdentity, CommandResult, Diagnosis, DryRun, Environment, FakeHost, HostFacts, IndexState, Invoker,
    KernelModule, KernelRelease, LiveHost, OwnerDoubt, OwnershipQuery, Package, PackageManager, PersonalityState,
    Probe,
};

fn user() -> Invoker {
    Invoker::OrdinaryUser
}

#[test]
fn t28_inside_a_container() {
    let mut host = ubuntu_2404_without_mdadm(user());
    host.file("/run/systemd/container", "lxc\n");
    let diagnosis = Diagnosis::probe(&host);
    assert_eq!(diagnosis.environment, Environment::Container { kind: "lxc".to_owned() });
    for provider in [Provider::Mdadm, Provider::Zfs] {
        let found = status(&diagnosis, provider);
        let ProviderState::EnvironmentBlocked { reason } = &found.state else { panic!("{found:?}") };
        assert!(reason.contains("container") && reason.contains("kernel module"));
        assert_eq!(found.remedy, Some(Remedy::NoneAvailable { because: reason.clone() }));
    }
    // Say so and stop: no install is resolved, and no module is probed.
    let stopped = |probe: &Probe| {
        matches!(probe, Probe::AptDryRun(_) | Probe::AptPolicy(_) | Probe::Modinfo(_) | Probe::ModprobeDryRun(_))
    };
    assert!(!host.calls().iter().any(|call| stopped(&call.probe)), "{:?}", host.calls());
    assert!(diagnosis.doctor_text().contains("inside a container"));

    for (marker, kind) in [("/.dockerenv", "docker"), ("/run/.containerenv", "podman")] {
        let mut host = ubuntu_2404(user());
        host.present(marker);
        assert_eq!(Diagnosis::probe(&host).environment, Environment::Container { kind: kind.to_owned() });
    }
    let mut wsl = ubuntu_2404(user());
    wsl.file("/proc/sys/kernel/osrelease", "5.15.153.1-microsoft-standard-WSL2\n");
    let diagnosis = Diagnosis::probe(&wsl);
    assert_eq!(diagnosis.environment, Environment::Wsl);
    assert!(matches!(status(&diagnosis, Provider::Zfs).state, ProviderState::EnvironmentBlocked { .. }));
}

#[test]
fn t29_dnf_and_pacman_installed_on_an_apt_host() {
    let mut host = ubuntu_2404_without_mdadm(user());
    // E-1: Ubuntu's own repositories offer these, so their binaries prove nothing.
    for binary in ["/usr/bin/dnf", "/usr/bin/rpm", "/usr/bin/pacman", "/usr/bin/zypper"] {
        host.present(binary);
    }
    // Synthetic: the foreign databases exist and own nothing.
    host.command(
        Probe::OsReleaseOwner(OwnershipQuery::Rpm),
        1,
        "file /usr/lib/os-release is not owned by any package\n",
    );
    host.command(Probe::OsReleaseOwner(OwnershipQuery::Pacman), 1, "error: No package owns /usr/lib/os-release\n");
    let diagnosis = Diagnosis::probe(&host);
    assert_eq!(diagnosis.package_manager, PackageManager::Apt);
    assert_eq!(run_command(remedy(&diagnosis, Provider::Mdadm)).0, ["apt", "install", "mdadm"]);
    // Every database was asked. None was skipped because of what is in PATH.
    for query in OwnershipQuery::ALL {
        assert!(host.calls().iter().any(|call| call.probe == Probe::OsReleaseOwner(query)), "{query:?}");
    }
}

#[test]
fn t30_two_managers_claim_os_release_or_none_does() {
    let mut two = ubuntu_2404_without_mdadm(user());
    two.command(Probe::OsReleaseOwner(OwnershipQuery::Rpm), 0, "fedora-release-common-41-29.noarch\n");
    let diagnosis = Diagnosis::probe(&two);
    assert_eq!(diagnosis.package_manager, PackageManager::Unknown(OwnerDoubt::SeveralOwners));
    assert!(
        matches!(remedy(&diagnosis, Provider::Mdadm), Remedy::ReadDocs { because, .. } if because.contains("More than one"))
    );
    assert!(matches!(remedy(&diagnosis, Provider::Zfs), Remedy::ReadDocs { .. }));
    // Unknown means documentation: no dry run was attempted with a guessed manager.
    assert!(!two.calls().iter().any(|call| matches!(call.probe, Probe::AptDryRun(_))));

    let mut none = ubuntu_2404_without_mdadm(user());
    none.command(Probe::OsReleaseOwner(OwnershipQuery::Dpkg), 1, "dpkg-query: no path found matching pattern\n");
    let diagnosis = Diagnosis::probe(&none);
    assert_eq!(diagnosis.package_manager, PackageManager::Unknown(OwnerDoubt::NoOwner));
    assert!(
        matches!(remedy(&diagnosis, Provider::Mdadm), Remedy::ReadDocs { because, .. } if because.contains("No package database"))
    );
    assert!(!none.calls().iter().any(|call| matches!(call.probe, Probe::AptDryRun(_))));

    // NixOS and ostree are checked before any database is asked.
    let mut nixos = FakeHost::new(user());
    nixos.file("/etc/os-release", "ID=nixos\nPRETTY_NAME=\"NixOS 26.05\"\n");
    nixos.file("/proc/mdstat", "Personalities : \n");
    let diagnosis = Diagnosis::probe(&nixos);
    assert_eq!(diagnosis.package_manager, PackageManager::NixOs);
    assert!(
        matches!(remedy(&diagnosis, Provider::Mdadm), Remedy::EditConfig { lines, .. } if lines == &["boot.swraid.enable = true;"])
    );
    assert!(!nixos.calls().iter().any(|call| matches!(call.probe, Probe::OsReleaseOwner(_))));

    let mut ostree = FakeHost::new(user());
    ostree.file("/etc/os-release", "ID=fedora\nVERSION_ID=43\n");
    ostree.present("/run/ostree-booted");
    ostree.file("/proc/mdstat", "Personalities : \n");
    let diagnosis = Diagnosis::probe(&ostree);
    assert_eq!(diagnosis.package_manager, PackageManager::Ostree);
    let (argv, _, grade, evidence) = run_command(remedy(&diagnosis, Provider::Mdadm));
    assert_eq!((argv, grade), (vec!["rpm-ostree", "install", "mdadm"], Grade::Documented));
    assert!(evidence.notices[0].contains("next boot"));

    // The other adapters are documentation until someone captures output: appendix C.
    let mut fedora = FakeHost::new(user());
    fedora.file("/etc/os-release", "ID=fedora\nVERSION_ID=43\n");
    fedora.file("/proc/mdstat", "Personalities : \n");
    fedora.command(Probe::OsReleaseOwner(OwnershipQuery::Rpm), 0, "fedora-release-common-43-1.noarch\n");
    let diagnosis = Diagnosis::probe(&fedora);
    assert_eq!(diagnosis.package_manager, PackageManager::Dnf);
    let (argv, _, grade, _) = run_command(remedy(&diagnosis, Provider::Mdadm));
    assert_eq!((argv, grade), (vec!["dnf", "install", "mdadm"], Grade::Documented));
    assert!(matches!(remedy(&diagnosis, Provider::Zfs), Remedy::ReadDocs { url, .. } if url.contains("Fedora")));
    assert!(diagnosis.doctor_text().contains("From the distribution's documentation, not checked here"));
}

#[test]
fn t31_the_dry_run_would_remove_packages() {
    let mut host = ubuntu_2404_without_mdadm(user());
    // Synthetic, in apt's format: no removal was captured in the lab.
    host.command(
        Probe::AptDryRun(Package::Mdadm),
        0,
        "Reading package lists...\nBuilding dependency tree...\nReading state information...\n\
         The following packages will be REMOVED:\n  dracut dracut-core*\n\
         The following NEW packages will be installed:\n  initramfs-tools mdadm\n\
         0 upgraded, 2 newly installed, 2 to remove and 34 not upgraded.\n\
         Remv dracut [060+5-1ubuntu3.4]\nRemv dracut-core [060+5-1ubuntu3.4]\n\
         Inst initramfs-tools (0.142ubuntu25.8 Ubuntu:24.04/noble-updates [all])\n\
         Inst mdadm (4.3-1ubuntu2.1 Ubuntu:24.04/noble-updates [amd64])\n\
         Conf initramfs-tools (0.142ubuntu25.8 Ubuntu:24.04/noble-updates [all])\n\
         Conf mdadm (4.3-1ubuntu2.1 Ubuntu:24.04/noble-updates [amd64])\n",
    );
    let diagnosis = Diagnosis::probe(&host);
    let (argv, _, grade, evidence) = run_command(remedy(&diagnosis, Provider::Mdadm));
    assert_eq!((argv, grade), (vec!["apt", "install", "mdadm"], Grade::Simulated));
    assert_eq!(evidence.removed, ["dracut", "dracut-core"]);
    assert_eq!(evidence.new_packages, 2);

    // Prominent: named, in capitals, and above the command.
    let text = diagnosis.doctor_text();
    let warning = text.find("WARNING    this install would REMOVE: dracut, dracut-core").expect("warning shown");
    assert!(warning < text.find("sudo apt install mdadm").unwrap(), "{text}");
    assert!(text.contains("2 new packages, 2 removed"), "{text}");

    // A count with an unreadable list still warns rather than staying silent.
    let unlisted = CommandResult {
        exit: Some(0),
        output: "0 upgraded, 1 newly installed, 3 to remove and 0 not upgraded.\n".to_owned(),
    };
    let DryRun::Resolved { removed, .. } = DryRun::parse("mdadm", &unlisted) else { panic!() };
    assert_eq!(removed, ["3 packages that could not be listed"]);
}

#[test]
fn t32_the_dry_run_times_out() {
    let mut host = ubuntu_2404_without_mdadm(user());
    host.timeout(Probe::AptDryRun(Package::Mdadm));
    let diagnosis = Diagnosis::probe(&host);
    let (argv, privilege, grade, evidence) = run_command(remedy(&diagnosis, Provider::Mdadm));
    // Documented, never a guess: nothing about version, repository, or counts.
    assert_eq!(argv, ["apt", "install", "mdadm"]);
    assert_eq!((privilege, grade), (Privilege::Root, Grade::Documented));
    assert_eq!((evidence.version.as_ref(), evidence.repository.as_ref(), evidence.new_packages), (None, None, 0));
    assert_eq!(evidence.probes[0].exit_status, None);
    let text = diagnosis.doctor_text();
    assert!(text.contains("From the distribution's documentation, not checked here"), "{text}");
    let mdadm_section = text.split("\nZFS\n").next().unwrap();
    assert!(!mdadm_section.contains("can install this now"), "{text}");
    // A timeout is not followed by a second, weaker probe dressed up as proof.
    assert!(!host.calls().iter().any(|call| matches!(call.probe, Probe::AptPolicy(_))));

    // The captured dry run that an outer timeout killed (exit 124) printed a
    // full plan. It still does not count as resolved.
    let standin = Fixture::load("proxmox-ve-standin/apt.log");
    let (exit, output) = standin.command("-s install zfs-dkms");
    assert_eq!(exit, 124);
    assert_eq!(DryRun::parse("zfs-dkms", &CommandResult { exit: Some(exit), output }), DryRun::Failed);
    assert_eq!(DryRun::parse("mdadm", &CommandResult::not_run()), DryRun::TimedOut);

    // apt answered but did not resolve: the index is consulted, and the
    // weaker grade says so (E-2: only the Candidate line counts).
    let (_, policy) = apt_fixture().command("apt-cache policy mdadm");
    host.command(Probe::AptDryRun(Package::Mdadm), 100, "E: Unmet dependencies.\n");
    host.command(Probe::AptPolicy(Package::Mdadm), 0, &policy);
    let diagnosis = Diagnosis::probe(&host);
    let (_, _, grade, evidence) = run_command(remedy(&diagnosis, Provider::Mdadm));
    assert_eq!((grade, evidence.version.as_deref()), (Grade::Indexed, Some("4.3-1ubuntu2.1")));
    assert!(diagnosis.doctor_text().contains("Found in your package index"));
}

/// Every probe that can be built, for the structural checks.
fn every_probe() -> Vec<Probe> {
    let kernel = release(KERNEL_2404);
    let modules = [
        KernelModule::Zfs,
        KernelModule::MdMod,
        KernelModule::Raid0,
        KernelModule::Raid1,
        KernelModule::Raid10,
        KernelModule::Raid456,
        KernelModule::Linear,
    ];
    let packages = [Package::Mdadm, Package::ZfsUtils, Package::ZfsModuleFor(kernel.clone())];
    let mut probes =
        vec![Probe::KernelImageOwner(kernel), Probe::InstalledPackages, Probe::MdadmVersion, Probe::ZfsVersion];
    probes.extend(OwnershipQuery::ALL.map(Probe::OsReleaseOwner));
    probes.extend(modules.map(Probe::Modinfo));
    probes.extend(modules.map(Probe::ModprobeDryRun));
    probes.extend(packages.clone().map(Probe::AptDryRun));
    probes.extend(packages.map(Probe::AptPolicy));
    probes
}

#[test]
fn t33_no_remedy_can_reach_a_process_launcher() {
    // 1. The launcher's only input is the closed `Probe` enum. A Remedy holds
    //    `Vec<String>`, and nothing converts strings into a Probe.
    let source = |name: &str| std::fs::read_to_string(format!("{}/src/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let facts = source("facts.rs");
    assert!(facts.contains("fn run(&self, probe: &Probe) -> CommandResult;"));
    assert!(!facts.contains("impl From<") && !facts.contains("FromStr"), "a Probe must not be built from text");
    let free_text_variant = facts
        .split("pub enum Probe {")
        .nth(1)
        .and_then(|rest| rest.split("\n}\n").next())
        .is_some_and(|body| body.contains("String") || body.contains("Vec<"));
    assert!(!free_text_variant, "a Probe variant carries free text");

    // 2. Only live.rs launches processes, and it does not know what a Remedy is.
    let sources: Vec<String> = std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/src"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(sources.len() >= 8);
    for name in &sources {
        let text = source(name);
        let launches = ["std::process", "Command::new", "libc::", "exec("].iter().any(|needle| text.contains(needle));
        assert_eq!(launches, name == "live.rs", "{name}");
        assert!(!text.contains("unsafe"), "{name}");
    }
    let live = source("live.rs");
    assert!(!live.contains("Remedy") && !live.contains("remedy") && !live.contains("sudo"));
    assert_eq!(live.matches("Command::new").count(), 1);
    assert!(live.contains("let argv = probe.argv();"));

    // 3. Every probe that exists is read-only and is not an install.
    for probe in every_probe() {
        assert_read_only(&probe.argv());
    }

    // 4. Across hosts whose remedies are commands, no remedy's argv was run.
    let mut hosts =
        vec![ubuntu_2404_without_mdadm(user()), ubuntu_2404_without_mdadm(Invoker::Root), tools_without_module()];
    let mut not_loaded = ubuntu_2404(user());
    add_zfs_tools(&mut not_loaded);
    hosts.push(not_loaded);
    let mut commands_seen = 0;
    for host in &hosts {
        let diagnosis = Diagnosis::probe(host);
        let ran: Vec<Vec<String>> = host.calls().iter().map(|call| call.probe.argv()).collect();
        ran.iter().for_each(|argv| assert_read_only(argv));
        for status in &diagnosis.statuses {
            if let Some(Remedy::RunCommand { argv, .. }) = &status.remedy {
                commands_seen += 1;
                assert!(!ran.contains(argv), "remedy {argv:?} was executed");
            }
        }
    }
    assert!(commands_seen >= 5, "the hosts above must produce command remedies");
}

#[test]
fn t35_the_same_remedy_renders_for_root_sudo_and_no_sudo() {
    let mut rendered = Vec::new();
    for (invoker, sudo_installed) in [(Invoker::Root, true), (user(), true), (user(), false)] {
        let mut host = ubuntu_2404_without_mdadm(invoker);
        if !sudo_installed {
            host.remove("/usr/bin/sudo");
        }
        let diagnosis = Diagnosis::probe(&host);
        assert_commands_are_bare(&diagnosis);
        let remedy = remedy(&diagnosis, Provider::Mdadm).clone();
        let shown = remedy.displayed_command(diagnosis.host.elevation).unwrap();
        rendered.push((diagnosis.host.elevation, shown.lead_in, shown.line, remedy, diagnosis.doctor_text()));
    }
    // The stored remedy is identical. Only the rendering differs.
    assert!(rendered.iter().all(|r| r.3 == rendered[0].3));
    let (root, sudo, bare) = (&rendered[0], &rendered[1], &rendered[2]);
    assert_eq!((root.0, root.1, root.2.as_str()), (Elevation::AlreadyRoot, None, "apt install mdadm"));
    assert_eq!((sudo.0, sudo.1, sudo.2.as_str()), (Elevation::SudoPresent, None, "sudo apt install mdadm"));
    assert_eq!((bare.0, bare.1, bare.2.as_str()), (Elevation::NoSudo, Some("Run this as root:"), "apt install mdadm"));

    assert!(root.4.contains("Run this in another terminal:\n\n  apt install mdadm\n") && !root.4.contains("sudo apt"));
    assert!(sudo.4.contains("Run this in another terminal:\n\n  sudo apt install mdadm\n"));
    assert!(bare.4.contains("Run this as root:\n\n  apt install mdadm\n") && !bare.4.contains("sudo apt"));
}

#[test]
fn t36_the_package_dry_run_never_runs_as_root() {
    // Started as root: every probe, the dry run included, is dropped to nobody.
    assert_eq!(Invoker::Root.child_identity(), ChildIdentity::Nobody);
    assert_eq!(Invoker::OrdinaryUser.child_identity(), ChildIdentity::Inherited);
    let host = ubuntu_2404_without_mdadm(Invoker::Root);
    let diagnosis = Diagnosis::probe(&host);
    assert_eq!(diagnosis.host.elevation, Elevation::AlreadyRoot);
    let calls = host.calls();
    let dry_runs: Vec<_> = calls.iter().filter(|call| matches!(call.probe, Probe::AptDryRun(_))).collect();
    assert_eq!(dry_runs.len(), 2, "mdadm and zfsutils-linux");
    assert!(calls.iter().all(|call| call.identity == ChildIdentity::Nobody), "{calls:?}");
    // The answer is still the verified one, shown bare because root started Dockhand.
    let (argv, _, grade, _) = run_command(remedy(&diagnosis, Provider::Mdadm));
    assert_eq!((argv, grade), (vec!["apt", "install", "mdadm"], Grade::Simulated));
    assert!(diagnosis.doctor_text().contains("Probes still ran as an unprivileged user"));

    // The live launcher takes its identity from the same function, applies it
    // in the child before exec, and has no branch that keeps root.
    let live = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/live.rs")).unwrap();
    assert!(live.contains("if self.invoker.child_identity() == ChildIdentity::Nobody {"));
    assert!(live.contains("command.gid(NOBODY).uid(NOBODY);") && live.contains("const NOBODY: u32 = 65534;"));
    // An ordinary user's LiveHost records itself as such on this host.
    assert_eq!(LiveHost::new().invoker(), Invoker::OrdinaryUser);

    // E-23, as captured: run as nobody, the dry run gives the same answer
    // that root got, so nothing is lost by dropping.
    let fixture = Fixture::load("apt/ubuntu-24.04-dry-run-as-root.log");
    let parse = |nth| {
        let (exit, output) = fixture.command_nth("-s install mdadm", nth);
        DryRun::parse("mdadm", &CommandResult { exit: Some(exit), output })
    };
    let (as_nobody, as_root) = (parse(0), parse(1));
    assert!(matches!(&as_nobody, DryRun::Resolved { new_packages: 13, removed, .. } if removed.is_empty()));
    assert_eq!(as_nobody, as_root);
}

#[test]
fn parsers_agree_with_the_captured_logs() {
    let apt = apt_fixture();
    let dry = |needle: &str, package: &str| {
        let (exit, output) = apt.command(needle);
        DryRun::parse(package, &CommandResult { exit: Some(exit), output })
    };
    assert_eq!(
        dry("apt-get -s install mdadm", "mdadm"),
        DryRun::Resolved {
            version: Some("4.3-1ubuntu2.1".to_owned()),
            repository: Some("noble-updates".to_owned()),
            new_packages: 13,
            removed: vec![],
        }
    );
    assert_eq!(dry("apt-get -s install no-such-package-x", "no-such-package-x"), DryRun::NotFound);
    assert_eq!(dry("Dir::State::Lists=/tmp/emptylists -s install mdadm", "mdadm"), DryRun::NotFound);

    // 26.04's apt, already installed, from the stand-in capture.
    let standin = Fixture::load("proxmox-ve-standin/apt.log");
    let (exit, output) = standin.command("-s install mdadm");
    let installed = DryRun::parse("mdadm", &CommandResult { exit: Some(exit), output });
    assert_eq!(installed, DryRun::AlreadyInstalled { version: "4.5-5ubuntu1.1".to_owned() });

    // E-2: policy exits 0 for a package that does not exist.
    assert_eq!(AptPolicy::candidate(&apt.command("apt-cache policy mdadm").1).as_deref(), Some("4.3-1ubuntu2.1"));
    let (exit, output) = apt.command("apt-cache policy no-such-package-x");
    assert_eq!((exit, AptPolicy::candidate(&output)), (0, None));

    // The index is judged by its lists: any Packages file, and the newest date.
    let entry = |name: &str, age| dockhand_provision::DirEntry { name: name.to_owned(), age_days: Some(age) };
    let empty: Vec<_> = EMPTY_LISTS.iter().map(|name| entry(name, 0)).collect();
    assert_eq!(IndexState::from_lists(&empty), IndexState::Empty);
    assert_eq!(IndexState::from_lists(&[]), IndexState::Empty);
    let mixed = [
        entry("a_dists_noble_main_binary-amd64_Packages", 250),
        entry("a_dists_noble-updates_InRelease", 3),
        entry("lock", 0),
    ];
    assert_eq!(IndexState::from_lists(&mixed), IndexState::Populated { age_days: Some(3) });

    // A kernel release is checked before it may enter argv.
    for bad in ["", "-rf", "6.8 generic", "6.8;reboot", "$(id)", "a/b"] {
        assert_eq!(KernelRelease::parse(bad), None, "{bad:?}");
    }
    assert!(
        KernelRelease::parse("6.8.0-163-generic\n").is_some() && KernelRelease::parse("6.12.38+deb13-amd64").is_some()
    );

    // E-3 and the personalities line, from the captured /proc/mdstat.
    let mut host = ubuntu_2404(user());
    host.file("/proc/mdstat", &Fixture::load("proxmox-ve-standin/modules.log").command("cat /proc/mdstat").1);
    host.command(Probe::ModprobeDryRun(KernelModule::Raid0), 0, "");
    host.command(Probe::ModprobeDryRun(KernelModule::Linear), 0, "");
    let diagnosis = Diagnosis::probe(&host);
    let state = |module| diagnosis.personalities.iter().find(|p| p.module == module).unwrap().state;
    assert_eq!(state(KernelModule::Raid1), PersonalityState::Loaded);
    assert_eq!(state(KernelModule::Raid0), PersonalityState::Loadable);
    assert_eq!(state(KernelModule::Raid10), PersonalityState::Unknown);
    assert_eq!(diagnosis.linear_personality(), PersonalityState::Loadable);
}
