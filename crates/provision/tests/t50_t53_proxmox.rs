//! T-50 to T-53: Proxmox VE recognition and remedies (spec section 16).
//!
//! No Proxmox VE host has been captured. The Proxmox hosts below are
//! synthetic, built from what section 16 and S-2/S-4 say such a host looks
//! like. They test Dockhand's decisions, and are not evidence about Proxmox VE.
mod common;

use common::*;
use dockhand_core::host::{Elevation, KernelOrigin, Privilege, Product};
use dockhand_core::planner::PROXMOX_MD_NOTICE;
use dockhand_core::provider::{ModuleState, Provider, ProviderState};
use dockhand_core::remedy::{Grade, Remedy};
use dockhand_provision::{
    Diagnosis, ENTERPRISE_REPOSITORY_NOTICE, FakeHost, InstalledPackage, Invoker, KernelModule, OsRelease,
    OwnershipQuery, Package, PackageManager, Probe,
};

const KERNEL_DEBIAN: &str = "6.12.38+deb13-amd64";
const DEBIAN_LISTS: [&str; 4] = [
    "deb.debian.org_debian_dists_trixie_InRelease",
    "deb.debian.org_debian_dists_trixie_main_binary-amd64_Packages",
    "lock",
    "partial",
];
/// Synthetic, in apt's format, as Debian's repository would answer.
const MDADM_FROM_DEBIAN: &str = "Reading package lists...\nBuilding dependency tree...\nReading state information...\n\
The following NEW packages will be installed:\n  mdadm\n\
0 upgraded, 1 newly installed, 0 to remove and 0 not upgraded.\n\
Inst mdadm (4.4-11 Debian:13.2/stable [amd64])\nConf mdadm (4.4-11 Debian:13.2/stable [amd64])\n";
const ENTERPRISE_SOURCE: &str = "Types: deb\nURIs: https://enterprise.proxmox.com/debian/pve\nSuites: trixie\n\
Components: pve-enterprise\nSigned-By: /usr/share/keyrings/proxmox-archive-keyring.gpg\n";

enum Kernel {
    Proxmox,
    Debian,
}

/// A Debian-family host. `pve_manager` makes it Proxmox VE: os-release still
/// describes Debian either way (section 16). mdadm is not installed.
fn debian_family(invoker: Invoker, pve_manager: bool, kernel: Kernel) -> FakeHost {
    let mut host = FakeHost::new(invoker);
    let (kernel_release, owner) = match kernel {
        Kernel::Proxmox => (KERNEL_PVE, "proxmox-kernel-6.17.2-1-pve-signed: /boot/vmlinuz-6.17.2-1-pve\n"),
        Kernel::Debian => (KERNEL_DEBIAN, "linux-image-6.12.38+deb13-amd64: /boot/vmlinuz-6.12.38+deb13-amd64\n"),
    };
    host.file("/etc/os-release", OS_RELEASE_DEBIAN);
    host.file("/proc/sys/kernel/osrelease", &format!("{kernel_release}\n"));
    host.file("/proc/1/cgroup", "0::/init.scope\n");
    host.file("/proc/mdstat", "Personalities : \nunused devices: <none>\n");
    host.directory("/var/lib/apt/lists", &DEBIAN_LISTS, 1);
    host.command(Probe::OsReleaseOwner(OwnershipQuery::Dpkg), 0, "base-files: /usr/lib/os-release\n");
    host.command(Probe::KernelImageOwner(release(kernel_release)), 0, owner);
    let pve =
        if pve_manager { "ii  pve-manager 9.3.1\n" } else { "dpkg-query: no packages found matching pve-manager\n" };
    let listing = format!("{pve}dpkg-query: no packages found matching mdadm\nii  zfsutils-linux 2.4.1-pve1\n");
    host.command(Probe::InstalledPackages, 1, &listing);
    host.command(Probe::AptDryRun(Package::Mdadm), 0, MDADM_FROM_DEBIAN);
    // ZFS tools installed. The Proxmox kernel carries the module (S-2); the Debian kernel has none.
    add_zfs_tools(&mut host);
    match kernel {
        Kernel::Proxmox => {
            host.present("/sys/module/zfs");
            host.file("/sys/module/zfs/version", "2.4.1-pve1\n");
            host.command(Probe::ZfsVersion, 0, "zfs-2.4.1-pve1\nzfs-kmod-2.4.1-pve1\n");
        }
        Kernel::Debian => host.command(Probe::Modinfo(KernelModule::Zfs), 1, "modinfo: ERROR: Module zfs not found.\n"),
    }
    host
}

#[test]
fn t50_proxmox_ve_plain_debian_and_debian_on_a_proxmox_kernel_are_told_apart() {
    let probe = |pve_manager, kernel| Diagnosis::probe(&debian_family(Invoker::Root, pve_manager, kernel));

    let pve = probe(true, Kernel::Proxmox);
    assert!(matches!(&pve.host.product, Product::ProxmoxVe(v) if v.major_minor() == (9, 3)), "{:?}", pve.host);
    assert_eq!(pve.host.product.display_name(), "Proxmox VE 9.3");
    assert_eq!(pve.host.kernel, KernelOrigin::Proxmox);

    let debian = probe(false, Kernel::Debian);
    assert!(matches!(&debian.host.product, Product::Debian(v) if v.major == 13), "{:?}", debian.host);
    assert_eq!(debian.host.kernel, KernelOrigin::Debian);

    let mixed = probe(false, Kernel::Proxmox);
    assert!(matches!(mixed.host.product, Product::Debian(_)));
    assert_eq!(mixed.host.kernel, KernelOrigin::Proxmox);

    // The fourth corner: Proxmox VE booted into a Debian kernel.
    let fallback = probe(true, Kernel::Debian);
    assert!(fallback.host.product.is_proxmox());
    assert_eq!(fallback.host.kernel, KernelOrigin::Debian);

    // Only plain Debian may ever be pointed at zfs-dkms, and apt serves all four.
    let forbids: Vec<bool> = [&pve, &debian, &mixed, &fallback].iter().map(|d| d.host.forbids_zfs_dkms()).collect();
    assert_eq!(forbids, [true, false, true, true]);
    for diagnosis in [&pve, &debian, &mixed, &fallback] {
        assert_eq!(diagnosis.package_manager, PackageManager::Apt);
    }
    assert!(pve.doctor_text().contains("Product      Proxmox VE 9.3"));
    assert!(pve.doctor_text().contains("a Proxmox kernel"));

    // The stand-in capture is Ubuntu 26.04 with a fake `pveversion`. The real
    // parsers must not be fooled: no pve-manager package, so not Proxmox VE.
    let identity = Fixture::load("proxmox-ve-standin/identity.log");
    let (exit, listing) = identity.command("dpkg-query -W -f");
    assert_eq!(exit, 1);
    let installed = InstalledPackage::parse_list(&listing);
    let names: Vec<&str> = installed.iter().map(|package| package.name.as_str()).collect();
    assert_eq!(
        names,
        ["gdisk", "libc6", "mdadm", "udev", "util-linux", "zfsutils-linux"],
        "`un  zfs-zed` is not installed"
    );
    assert_eq!(InstalledPackage::version_of(&installed, "pve-manager"), None);
    assert_eq!(InstalledPackage::version_of(&installed, "zfsutils-linux").unwrap().major_minor(), (2, 4));
    let os = OsRelease::parse(&identity.command("cat /etc/os-release").1);
    assert_eq!(
        (os.id.as_str(), os.version_id.as_str(), os.pretty_name.as_str()),
        ("ubuntu", "26.04", "Ubuntu 26.04 LTS")
    );

    let mut standin = ubuntu_2404(Invoker::OrdinaryUser);
    standin.file("/etc/os-release", &identity.command("cat /etc/os-release").1);
    standin.present("/usr/bin/pveversion");
    standin.command(Probe::InstalledPackages, exit, &listing);
    let diagnosis = Diagnosis::probe(&standin);
    assert!(
        matches!(&diagnosis.host.product, Product::Ubuntu(v) if v.major_minor() == (26, 4)),
        "{:?}",
        diagnosis.host
    );
}

#[test]
fn t51_no_remedy_on_a_proxmox_host_or_kernel_mentions_zfs_dkms() {
    let not_offered = "Reading package lists...\nE: Unable to locate package zfsutils-linux\n";
    let mut checked = 0;
    for (pve_manager, kernel_is_proxmox) in [(true, true), (true, false), (false, true)] {
        // Each ZFS finding: ready, tools missing (offered and not offered),
        // module on disk, module absent, module unknown.
        for finding in 0..6 {
            let kernel = if kernel_is_proxmox { Kernel::Proxmox } else { Kernel::Debian };
            let mut host = debian_family(Invoker::Root, pve_manager, kernel);
            match finding {
                0 => {}
                1 | 2 => {
                    host.remove("/usr/sbin/zpool");
                    host.remove("/usr/sbin/zfs");
                    let offered = finding == 1;
                    let output = if offered {
                        MDADM_FROM_DEBIAN.replace("mdadm", "zfsutils-linux")
                    } else {
                        not_offered.to_owned()
                    };
                    host.command(Probe::AptDryRun(Package::ZfsUtils), if offered { 0 } else { 100 }, &output);
                }
                3 => {
                    host.remove("/sys/module/zfs");
                    host.command(Probe::Modinfo(KernelModule::Zfs), 0, "/lib/modules/x/zfs/zfs.ko\n");
                }
                4 => {
                    host.remove("/sys/module/zfs");
                    host.command(Probe::Modinfo(KernelModule::Zfs), 1, "modinfo: ERROR: Module zfs not found.\n");
                }
                _ => {
                    host.remove("/sys/module/zfs");
                    host.timeout(Probe::Modinfo(KernelModule::Zfs));
                }
            }
            let diagnosis = Diagnosis::probe(&host);
            assert!(diagnosis.host.forbids_zfs_dkms());
            let shown = everything_shown(&diagnosis).to_ascii_lowercase();
            assert!(
                !shown.contains("dkms"),
                "pve={pve_manager} proxmox_kernel={kernel_is_proxmox} finding={finding}: {shown}"
            );
            // The OpenZFS pages recommend DKMS, so they are not linked here either.
            assert!(!shown.contains("openzfs.github.io"), "{shown}");
            assert!(!host.calls().iter().any(|call| call.probe.argv().iter().any(|w| w.contains("dkms"))));
            assert_commands_are_bare(&diagnosis);
            checked += 1;

            // The section 16 table, row by row.
            let zfs = status(&diagnosis, Provider::Zfs);
            match (finding, pve_manager, kernel_is_proxmox) {
                (1, _, _) => {
                    assert_eq!(run_command(zfs.remedy.as_ref().unwrap()).0, ["apt", "install", "zfsutils-linux"])
                }
                (3, _, _) => assert_eq!(run_command(zfs.remedy.as_ref().unwrap()).0, ["modprobe", "zfs"]),
                (4, true, false) => {
                    assert!(
                        matches!(&zfs.remedy, Some(Remedy::Reboot { because }) if because.contains("Reboot into the installed Proxmox kernel"))
                    );
                }
                (4, _, true) => {
                    assert!(matches!(&zfs.state, ProviderState::ModuleAbsent { kernel } if kernel == KERNEL_PVE));
                    assert!(matches!(&zfs.remedy, Some(Remedy::ReadDocs { url, because })
                        if url.contains("pve.proxmox.com") && because.starts_with("Unexpected")));
                }
                _ => {}
            }
        }
    }
    assert_eq!(checked, 18);

    // The control: the same findings on Ubuntu with a custom kernel do
    // mention zfs-dkms, so the check above can fail.
    let mut custom = ubuntu_2404(Invoker::OrdinaryUser);
    add_zfs_tools(&mut custom);
    custom.command(Probe::KernelImageOwner(release(KERNEL_2404)), 1, "dpkg-query: no path found matching pattern\n");
    custom.command(Probe::Modinfo(KernelModule::Zfs), 1, "modinfo: ERROR: Module zfs not found.\n");
    assert!(everything_shown(&Diagnosis::probe(&custom)).contains("zfs-dkms"));
    // Plain Debian with a Debian kernel is sent to the OpenZFS Debian page.
    let debian = Diagnosis::probe(&debian_family(Invoker::Root, false, Kernel::Debian));
    assert!(
        matches!(remedy(&debian, Provider::Zfs), Remedy::ReadDocs { url, .. } if url.contains("openzfs.github.io") && url.contains("Debian"))
    );
}

#[test]
fn t52_mdadm_missing_on_proxmox_ve_as_root_gives_the_bare_command_and_the_support_notice() {
    let host = debian_family(Invoker::Root, true, Kernel::Proxmox);
    let diagnosis = Diagnosis::probe(&host);
    assert_eq!(diagnosis.host.elevation, Elevation::AlreadyRoot);
    assert_eq!(status(&diagnosis, Provider::Mdadm).state, ProviderState::ToolMissing { module: ModuleState::Loaded });
    let remedy = remedy(&diagnosis, Provider::Mdadm);
    let (argv, privilege, grade, evidence) = run_command(remedy);
    assert_eq!(argv, ["apt", "install", "mdadm"]);
    assert_eq!((privilege, grade), (Privilege::Root, Grade::Simulated));
    assert_eq!(evidence.repository.as_deref(), Some("stable"), "from Debian's repository");
    assert_eq!(evidence.notices, [PROXMOX_MD_NOTICE]);

    let shown = remedy.displayed_command(diagnosis.host.elevation).unwrap();
    assert_eq!((shown.lead_in, shown.line.as_str()), (None, "apt install mdadm"));
    let text = diagnosis.doctor_text();
    assert!(text.contains("\n  apt install mdadm\n") && !text.contains("sudo"), "{text}");
    assert!(text.contains(PROXMOX_MD_NOTICE), "{text}");
    // Root started Dockhand, and still no probe ran as root: T-36.
    assert!(host.calls().iter().all(|call| call.identity == dockhand_provision::ChildIdentity::Nobody));
    // The ZFS provider is simply ready on a Proxmox kernel.
    assert!(matches!(status(&diagnosis, Provider::Zfs).state, ProviderState::Ready { .. }));

    // On Ubuntu and on plain Debian the notice does not appear (T-63).
    let ubuntu = Diagnosis::probe(&ubuntu_2404_without_mdadm(Invoker::Root));
    assert!(run_command(common::remedy(&ubuntu, Provider::Mdadm)).3.notices.is_empty());
    let debian = Diagnosis::probe(&debian_family(Invoker::Root, false, Kernel::Debian));
    assert!(run_command(common::remedy(&debian, Provider::Mdadm)).3.notices.is_empty());
}

#[test]
fn t53_a_refresh_that_fails_only_for_pve_enterprise_still_leads_to_a_verified_command() {
    // After `apt update` failed for the enterprise repository alone: it is
    // enabled, it left no list behind, and Debian's lists are present.
    let mut host = debian_family(Invoker::Root, true, Kernel::Proxmox);
    host.directory("/etc/apt/sources.list.d", &["debian.sources", "pve-enterprise.sources"], 40);
    host.file(
        "/etc/apt/sources.list.d/debian.sources",
        "Types: deb\nURIs: http://deb.debian.org/debian\nSuites: trixie\n",
    );
    host.file("/etc/apt/sources.list.d/pve-enterprise.sources", ENTERPRISE_SOURCE);
    let diagnosis = Diagnosis::probe(&host);
    let (argv, _, grade, evidence) = run_command(remedy(&diagnosis, Provider::Mdadm));
    // Judged by what the index contains, not by the refresh error.
    assert_eq!((argv, grade), (vec!["apt", "install", "mdadm"], Grade::Simulated));
    assert_eq!(evidence.version.as_deref(), Some("4.4-11"));
    assert_eq!(evidence.notices, [PROXMOX_MD_NOTICE, ENTERPRISE_REPOSITORY_NOTICE]);
    assert_eq!(
        ENTERPRISE_REPOSITORY_NOTICE,
        "The Proxmox enterprise repository needs a subscription key. mdadm comes from Debian and is not affected."
    );
    let text = diagnosis.doctor_text();
    assert_eq!(text.matches(ENTERPRISE_REPOSITORY_NOTICE).count(), 1, "one line: {text}");
    // Dockhand does not suggest changing repositories, and never refreshes.
    assert!(!text.contains("sources.list") && !text.contains("apt update"), "{text}");
    assert_commands_are_bare(&diagnosis);

    // With a subscription the refresh succeeded and left lists: no notice.
    let mut subscribed = DEBIAN_LISTS.to_vec();
    subscribed.push("enterprise.proxmox.com_debian_pve_dists_trixie_pve-enterprise_binary-amd64_Packages");
    host.directory("/var/lib/apt/lists", &subscribed, 1);
    assert_eq!(run_command(remedy(&Diagnosis::probe(&host), Provider::Mdadm)).3.notices, [PROXMOX_MD_NOTICE]);

    // Disabled in the sources (deb822 or commented out): no notice either.
    host.directory("/var/lib/apt/lists", &DEBIAN_LISTS, 1);
    host.file("/etc/apt/sources.list.d/pve-enterprise.sources", &format!("{ENTERPRISE_SOURCE}Enabled: no\n"));
    assert_eq!(run_command(remedy(&Diagnosis::probe(&host), Provider::Mdadm)).3.notices, [PROXMOX_MD_NOTICE]);
    host.remove("/etc/apt/sources.list.d/pve-enterprise.sources");
    host.file("/etc/apt/sources.list", "# deb https://enterprise.proxmox.com/debian/pve trixie pve-enterprise\n");
    assert_eq!(run_command(remedy(&Diagnosis::probe(&host), Provider::Mdadm)).3.notices, [PROXMOX_MD_NOTICE]);
    // The one-line format, enabled.
    host.file("/etc/apt/sources.list", "deb https://enterprise.proxmox.com/debian/pve trixie pve-enterprise\n");
    assert_eq!(run_command(remedy(&Diagnosis::probe(&host), Provider::Mdadm)).3.notices.len(), 2);
}
