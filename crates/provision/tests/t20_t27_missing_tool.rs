//! T-20 to T-27: the missing-tool rows for mdadm and ZFS on Ubuntu. Driven by
//! `FakeHost`, with apt and ZFS output taken from the captured logs wherever
//! a capture exists. Text that was not captured is marked "synthetic".
mod common;

use common::*;
use dockhand_core::host::{KernelOrigin, Privilege, Product};
use dockhand_core::provider::{ModuleState, Provider, ProviderState};
use dockhand_core::remedy::{Grade, Remedy};
use dockhand_provision::{Diagnosis, Invoker, Package, PackageManager, PersonalityState, Probe};

fn user() -> Invoker {
    Invoker::OrdinaryUser
}

#[test]
fn t20_mdadm_missing_index_present() {
    let host = ubuntu_2404_without_mdadm(user());
    let diagnosis = Diagnosis::probe(&host);

    assert_eq!(diagnosis.package_manager, PackageManager::Apt);
    assert!(matches!(&diagnosis.host.product, Product::Ubuntu(v) if v.major_minor() == (24, 4)));
    assert_eq!(diagnosis.host.kernel, KernelOrigin::Ubuntu);
    let md = status(&diagnosis, Provider::Mdadm);
    assert_eq!(md.state, ProviderState::ToolMissing { module: ModuleState::Loaded });

    let (argv, privilege, grade, evidence) = run_command(remedy(&diagnosis, Provider::Mdadm));
    assert_eq!(argv, ["apt", "install", "mdadm"]);
    assert_eq!(privilege, Privilege::Root);
    assert_eq!(grade, Grade::Simulated);
    // Version, repository, and all 13 packages, as captured: E-2.
    assert_eq!(evidence.package.as_deref(), Some("mdadm"));
    assert_eq!(evidence.version.as_deref(), Some("4.3-1ubuntu2.1"));
    assert_eq!(evidence.repository.as_deref(), Some("noble-updates"));
    assert_eq!(evidence.new_packages, 13);
    assert!(evidence.removed.is_empty() && evidence.notices.is_empty());
    assert_eq!(evidence.index_age_days, Some(1));
    assert_eq!(evidence.probes[0].probe, "apt-get -s install mdadm");

    let text = diagnosis.doctor_text();
    assert!(text.contains("Package    mdadm 4.3-1ubuntu2.1 from noble-updates"), "{text}");
    assert!(text.contains("Checked: apt can install this now: 13 new packages, 0 removed"), "{text}");
    assert!(text.contains("\n  sudo apt install mdadm\n"), "{text}");
    assert!(text.contains("linear is not in this kernel"), "{text}");
    assert_eq!(diagnosis.linear_personality(), PersonalityState::NotInKernel);
    assert_commands_are_bare(&diagnosis);
}

#[test]
fn t21_mdadm_missing_index_empty() {
    let mut host = ubuntu_2404_without_mdadm(user());
    let apt = apt_fixture();
    script(&mut host, Probe::AptDryRun(Package::Mdadm), &apt, "Dir::State::Lists=/tmp/emptylists -s install mdadm");
    host.directory("/var/lib/apt/lists", &EMPTY_LISTS, 0);
    let diagnosis = Diagnosis::probe(&host);

    // Only the next verified step: the refresh alone, never chained with the install.
    let (argv, privilege, grade, evidence) = run_command(remedy(&diagnosis, Provider::Mdadm));
    assert_eq!(argv, ["apt", "update"]);
    assert_eq!((privilege, grade), (Privilege::Root, Grade::IndexMissing));
    assert_eq!(evidence.version, None);
    let text = diagnosis.doctor_text();
    assert!(text.contains("Your package index is empty. Refresh it first"), "{text}");
    assert!(text.contains("\n  sudo apt update\n") && !text.contains("apt install mdadm"), "{text}");

    // The same apt output and exit code 100 with a populated index is a
    // different answer (E-2), and it is not a command at all.
    host.directory("/var/lib/apt/lists", &UBUNTU_LISTS, 1);
    let populated = Diagnosis::probe(&host);
    match remedy(&populated, Provider::Mdadm) {
        Remedy::ReadDocs { because, .. } => assert!(because.starts_with(&Grade::NotOffered.wording("apt"))),
        other => panic!("expected the repository remedy, found {other:?}"),
    }
}

#[test]
fn t22_mdadm_missing_index_30_days_old() {
    let mut host = ubuntu_2404_without_mdadm(user());
    host.directory("/var/lib/apt/lists", &UBUNTU_LISTS, 30);
    let diagnosis = Diagnosis::probe(&host);

    // The verified command stays, with a refresh suggested first.
    let (argv, _, grade, evidence) = run_command(remedy(&diagnosis, Provider::Mdadm));
    assert_eq!(argv, ["apt", "install", "mdadm"]);
    assert_eq!(grade, Grade::Simulated);
    assert_eq!(evidence.index_age_days, Some(30));
    assert_eq!(evidence.notices.len(), 1);
    assert!(evidence.notices[0].contains("30 days old") && evidence.notices[0].contains("apt update"));
    assert!(diagnosis.doctor_text().contains("30 days old"));

    // Seven days is the boundary: no notice at seven, a notice at eight.
    host.directory("/var/lib/apt/lists", &UBUNTU_LISTS, 7);
    assert!(run_command(remedy(&Diagnosis::probe(&host), Provider::Mdadm)).3.notices.is_empty());
    host.directory("/var/lib/apt/lists", &UBUNTU_LISTS, 8);
    assert_eq!(run_command(remedy(&Diagnosis::probe(&host), Provider::Mdadm)).3.notices.len(), 1);
}

#[test]
fn t23_mdadm_present_in_sbin_but_not_in_path() {
    // `HostFacts` has no notion of PATH at all, so the lookup cannot depend on
    // it. The fake holds mdadm only in /usr/sbin, then only in /sbin.
    for directory in ["/usr/sbin", "/sbin"] {
        let mut host = ubuntu_2404_without_mdadm(user());
        host.present(&format!("{directory}/mdadm"));
        let diagnosis = Diagnosis::probe(&host);
        let md = status(&diagnosis, Provider::Mdadm);
        assert!(matches!(&md.state, ProviderState::Ready { tool, module: None } if tool.text == "4.3"), "{md:?}");
        assert_eq!(md.remedy, None);
        assert!(!host.calls().iter().any(|call| matches!(call.probe, Probe::AptDryRun(Package::Mdadm))));
    }
    // The live launcher resolves programs the same way, whatever PATH says.
    let live = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/live.rs")).unwrap();
    assert!(live.contains("TOOL_DIRS") && !live.contains("env::var") && !live.contains("var_os"));
    assert_eq!(dockhand_provision::TOOL_DIRS, ["/usr/sbin", "/sbin", "/usr/bin", "/bin", "/run/current-system/sw/bin"]);
}

#[test]
fn t24_zfs_tools_missing_module_available() {
    let host = ubuntu_2404(user());
    let diagnosis = Diagnosis::probe(&host);
    let zfs = status(&diagnosis, Provider::Zfs);
    assert_eq!(zfs.state, ProviderState::ToolMissing { module: ModuleState::OnDiskNotLoaded });

    let (argv, privilege, grade, evidence) = run_command(remedy(&diagnosis, Provider::Zfs));
    assert_eq!(argv, ["apt", "install", "zfsutils-linux"]);
    assert_eq!((privilege, grade), (Privilege::Root, Grade::Simulated));
    assert_eq!(evidence.version.as_deref(), Some("2.2.2-0ubuntu9.5"));
    assert_eq!(evidence.repository.as_deref(), Some("noble-updates"));
    assert_eq!(evidence.new_packages, 6);
    // With no module loaded, zfs would try to load one. It is never run here.
    assert!(!host.calls().iter().any(|call| call.probe == Probe::ZfsVersion));
    assert_commands_are_bare(&diagnosis);
}

#[test]
fn t25_zfs_tools_present_module_on_disk_but_not_loaded() {
    let mut host = ubuntu_2404(user());
    add_zfs_tools(&mut host);
    let diagnosis = Diagnosis::probe(&host);
    let zfs = status(&diagnosis, Provider::Zfs);
    assert_eq!(zfs.state, ProviderState::ModuleNotLoaded);
    let (argv, privilege, _, _) = run_command(remedy(&diagnosis, Provider::Zfs));
    assert_eq!(argv, ["modprobe", "zfs"]);
    assert_eq!(privilege, Privilege::Root);
    assert!(diagnosis.doctor_text().contains("\n  sudo modprobe zfs\n"));
    // Diagnosis itself loaded nothing: the only modprobe it runs is `-n -q`.
    assert!(!host.calls().iter().any(|call| call.probe == Probe::ZfsVersion));
}

#[test]
fn t26_zfs_tools_present_module_absent_split_package_indexed() {
    let mut host = tools_without_module();
    let split = Package::ZfsModuleFor(release(KERNEL_2604));
    assert_eq!(split.name(), "linux-main-modules-zfs-7.0.0-56-generic");
    // Synthetic: no dry run of the split module package was captured.
    host.command(
        Probe::AptDryRun(split.clone()),
        0,
        "Reading package lists...\nBuilding dependency tree...\nReading state information...\n\
         The following NEW packages will be installed:\n  linux-main-modules-zfs-7.0.0-56-generic\n\
         0 upgraded, 1 newly installed, 0 to remove and 65 not upgraded.\n\
         Inst linux-main-modules-zfs-7.0.0-56-generic (7.0.0-56.56 Ubuntu:26.04/resolute-updates [amd64])\n\
         Conf linux-main-modules-zfs-7.0.0-56-generic (7.0.0-56.56 Ubuntu:26.04/resolute-updates [amd64])\n",
    );
    let diagnosis = Diagnosis::probe(&host);
    let zfs = status(&diagnosis, Provider::Zfs);
    assert_eq!(zfs.state, ProviderState::ModuleAbsent { kernel: KERNEL_2604.to_owned() });
    let (argv, privilege, grade, evidence) = run_command(remedy(&diagnosis, Provider::Zfs));
    assert_eq!(argv, ["apt", "install", "linux-main-modules-zfs-7.0.0-56-generic"]);
    assert_eq!((privilege, grade), (Privilege::Root, Grade::Simulated));
    assert_eq!(evidence.new_packages, 1);

    // E-16: ZFS's own advice is wrong here, and Dockhand does not repeat it.
    assert!(!format!("{:?}", zfs.remedy).contains("modprobe"));
    let text = diagnosis.doctor_text();
    assert!(text.contains("modprobe will not help until the module is installed"), "{text}");
    assert!(!text.contains("modprobe zfs"), "{text}");
    assert!(text.contains("Tools      zfsutils-linux 2.4.1-1ubuntu5.1"), "{text}");
    assert!(!host.calls().iter().any(|call| call.probe == Probe::ZfsVersion));

    // No such package in a populated index: check the stock module package.
    let (exit, output) = apt_fixture().command("apt-get -s install no-such-package-x");
    host.command(Probe::AptDryRun(split.clone()), exit, &output);
    let diagnosis = Diagnosis::probe(&host);
    let (argv, privilege, grade, evidence) = run_command(remedy(&diagnosis, Provider::Zfs));
    assert_eq!(argv, ["dpkg-query", "-W", "linux-modules-7.0.0-56-generic"]);
    assert_eq!((privilege, grade), (Privilege::AnyUser, Grade::Documented));
    assert!(evidence.notices[0].contains("check that it is installed"));
    assert!(!everything_shown(&diagnosis).contains("modprobe zfs"));

    // Empty index: the refresh alone.
    host.directory("/var/lib/apt/lists", &EMPTY_LISTS, 0);
    assert_eq!(run_command(remedy(&Diagnosis::probe(&host), Provider::Zfs)).0, ["apt", "update"]);

    // A custom kernel on Ubuntu: the stock kernel first, then zfs-dkms with caveats.
    host.command(Probe::KernelImageOwner(release(KERNEL_2604)), 1, "dpkg-query: no path found matching pattern\n");
    let custom = Diagnosis::probe(&host);
    assert_eq!(custom.host.kernel, KernelOrigin::Other);
    let (argv, _, grade, evidence) = run_command(remedy(&custom, Provider::Zfs));
    assert_eq!((argv, grade), (vec!["apt", "install", "linux-generic"], Grade::Documented));
    assert!(evidence.notices[1].contains("zfs-dkms") && evidence.notices[1].contains("Secure Boot"));
    assert!(!everything_shown(&custom).contains("modprobe zfs"));
}

#[test]
fn t27_tools_and_module_versions_differ_on_both_lts_hwe_pairs() {
    for (log, tool, module) in [
        ("ubuntu-22.04-hwe/unprivileged-and-zfs.log", (2, 1), (2, 2)),
        ("ubuntu-24.04-hwe/unprivileged-and-zfs.log", (2, 2), (2, 4)),
    ] {
        let fixture = Fixture::load(log);
        let mut host = ubuntu_2404(user());
        add_zfs_tools(&mut host);
        host.present("/sys/module/zfs");
        host.file("/sys/module/zfs/version", &fixture.command("cat /sys/module/zfs/version").1);
        script(&mut host, Probe::ZfsVersion, &fixture, "zfs version");
        let diagnosis = Diagnosis::probe(&host);
        let zfs = status(&diagnosis, Provider::Zfs);
        match &zfs.state {
            ProviderState::VersionSkew { tool: t, module: m } => {
                assert_eq!((t.major_minor(), m.major_minor()), (tool, module), "{log}");
            }
            other => panic!("{log}: expected skew, found {other:?}"),
        }
        // A notice, not a blocker: usable, with nothing to fix (E-17).
        assert!(zfs.state.is_usable());
        assert_eq!(zfs.remedy, None);
        assert!(diagnosis.doctor_text().contains("a notice and not a fault"));
    }

    // The GA pair matches, so it is plainly ready.
    let fixture = Fixture::load("ubuntu-24.04-ga/unprivileged.log");
    let mut host = ubuntu_2404(user());
    add_zfs_tools(&mut host);
    host.present("/sys/module/zfs");
    script(&mut host, Probe::ZfsVersion, &fixture, "zfs version");
    let diagnosis = Diagnosis::probe(&host);
    match &status(&diagnosis, Provider::Zfs).state {
        ProviderState::Ready { tool, module: Some(module) } => {
            assert_eq!((tool.text.as_str(), module.text.as_str()), ("2.2.2-0ubuntu9.5", "2.2.2-0ubuntu9.5"));
        }
        other => panic!("expected ready, found {other:?}"),
    }
}
