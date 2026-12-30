//! Shared by the T-numbered tests: a reader for the captured logs in
//! `fixtures/`, and baseline fake hosts.
#![allow(dead_code)]
use dockhand_core::host::Privilege;
use dockhand_core::inventory::ProviderStatus;
use dockhand_core::provider::Provider;
use dockhand_core::remedy::{Evidence, Grade, Remedy};
use dockhand_provision::{Diagnosis, FakeHost, Invoker, KernelModule, KernelRelease, OwnershipQuery, Package, Probe};

/// One captured log: `$ command`, combined output, `[exit N]`.
pub struct Fixture(String);

impl Fixture {
    pub fn load(relative: &str) -> Self {
        let path = format!("{}/../../fixtures/{relative}", env!("CARGO_MANIFEST_DIR"));
        Self(std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("fixture {path}: {e}")))
    }

    /// Exit code and output of the first command line that contains `needle`.
    pub fn command(&self, needle: &str) -> (i32, String) {
        self.command_nth(needle, 0)
    }

    /// The same for the `nth` matching command line, counted from zero.
    pub fn command_nth(&self, needle: &str, nth: usize) -> (i32, String) {
        let lines: Vec<&str> = self.0.lines().collect();
        let matches = lines.iter().enumerate().filter(|(_, l)| l.starts_with("$ ") && l.contains(needle));
        let (start, _) = matches.into_iter().nth(nth).unwrap_or_else(|| panic!("no command #{nth} with {needle:?}"));
        let mut output = String::new();
        for line in &lines[start + 1..] {
            if let Some(code) = line.strip_prefix("[exit ").and_then(|rest| rest.strip_suffix(']')) {
                return (code.parse().expect("exit code"), output);
            }
            assert!(!line.starts_with("$ "), "command {needle:?} has no [exit N] line");
            output.push_str(line);
            output.push('\n');
        }
        panic!("command {needle:?} has no [exit N] line");
    }
}

pub const KERNEL_2404: &str = "6.8.0-163-generic";
pub const KERNEL_2604: &str = "7.0.0-56-generic";
pub const KERNEL_PVE: &str = "6.17.2-1-pve";

pub const OS_RELEASE_2404: &str = "PRETTY_NAME=\"Ubuntu 24.04.5 LTS\"\nNAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\n\
VERSION=\"24.04.5 LTS (Noble Numbat)\"\nVERSION_CODENAME=noble\nID=ubuntu\nID_LIKE=debian\n";
pub const OS_RELEASE_DEBIAN: &str = "PRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\nNAME=\"Debian GNU/Linux\"\n\
VERSION_ID=\"13\"\nVERSION=\"13 (trixie)\"\nVERSION_CODENAME=trixie\nID=debian\n";

pub const UBUNTU_LISTS: [&str; 5] = [
    "archive.ubuntu.com_ubuntu_dists_noble-updates_InRelease",
    "archive.ubuntu.com_ubuntu_dists_noble-updates_main_binary-amd64_Packages",
    "auxfiles",
    "lock",
    "partial",
];
/// What an apt lists directory holds before any refresh.
pub const EMPTY_LISTS: [&str; 3] = ["auxfiles", "lock", "partial"];

pub fn release(text: &str) -> KernelRelease {
    KernelRelease::parse(text).expect("kernel release")
}

pub fn apt_fixture() -> Fixture {
    Fixture::load("apt/ubuntu-24.04-unprivileged.log")
}

/// Scripts a probe from a captured command.
pub fn script(host: &mut FakeHost, probe: Probe, fixture: &Fixture, needle: &str) {
    let (exit, output) = fixture.command(needle);
    host.command(probe, exit, &output);
}

/// A healthy Ubuntu 24.04 GA host like the development machine: apt-managed,
/// mdadm installed, ZFS tools absent with the module on disk, lists one day old.
pub fn ubuntu_2404(invoker: Invoker) -> FakeHost {
    let mut host = FakeHost::new(invoker);
    let apt = apt_fixture();
    host.file("/etc/os-release", OS_RELEASE_2404);
    host.file("/proc/sys/kernel/osrelease", &format!("{KERNEL_2404}\n"));
    host.file("/proc/sys/kernel/hostname", "lab\n");
    host.file("/proc/1/cgroup", "0::/init.scope\n");
    host.file(
        "/proc/mdstat",
        "Personalities : [raid0] [raid1] [raid6] [raid5] [raid4] [raid10] \nunused devices: <none>\n",
    );
    for path in ["/usr/sbin/mdadm", "/usr/bin/sudo", "/usr/bin/apt-get", "/usr/bin/dpkg-query"] {
        host.present(path);
    }
    host.directory("/var/lib/apt/lists", &UBUNTU_LISTS, 1);
    script(&mut host, Probe::OsReleaseOwner(OwnershipQuery::Dpkg), &apt, "dpkg-query -S /usr/lib/os-release");
    host.command(
        Probe::KernelImageOwner(release(KERNEL_2404)),
        0,
        "linux-image-6.8.0-163-generic: /boot/vmlinuz-6.8.0-163-generic\n",
    );
    host.command(
        Probe::InstalledPackages,
        1,
        "dpkg-query: no packages found matching pve-manager\ndpkg-query: no packages found matching zfsutils-linux\n\
         ii  mdadm 4.3-1ubuntu2.1\n",
    );
    host.command(Probe::MdadmVersion, 0, "mdadm - v4.3 - 2024-02-15 - Ubuntu 4.3-1ubuntu2.1\n");
    host.command(Probe::Modinfo(KernelModule::Zfs), 0, "/lib/modules/6.8.0-163-generic/kernel/zfs/zfs.ko.zst\n");
    // Kernel 6.8 has no linear personality: E-3.
    host.command(Probe::ModprobeDryRun(KernelModule::Linear), 1, "");
    script(&mut host, Probe::AptDryRun(Package::Mdadm), &apt, "apt-get -s install mdadm");
    script(&mut host, Probe::AptDryRun(Package::ZfsUtils), &apt, "apt-get -s install zfsutils-linux");
    host
}

/// The same host with mdadm removed.
pub fn ubuntu_2404_without_mdadm(invoker: Invoker) -> FakeHost {
    let mut host = ubuntu_2404(invoker);
    host.remove("/usr/sbin/mdadm");
    host
}

/// Adds installed ZFS tools. The caller decides the module state.
pub fn add_zfs_tools(host: &mut FakeHost) {
    host.present("/usr/sbin/zpool");
    host.present("/usr/sbin/zfs");
}

pub fn status(diagnosis: &Diagnosis, provider: Provider) -> &ProviderStatus {
    diagnosis.status(provider).expect("both providers are always diagnosed")
}

pub fn remedy(diagnosis: &Diagnosis, provider: Provider) -> &Remedy {
    status(diagnosis, provider).remedy.as_ref().expect("a remedy")
}

pub fn run_command(remedy: &Remedy) -> (Vec<&str>, Privilege, Grade, &Evidence) {
    match remedy {
        Remedy::RunCommand { argv, privilege, grade, evidence } => {
            (argv.iter().map(String::as_str).collect(), *privilege, *grade, evidence)
        }
        other => panic!("expected a command, found {other:?}"),
    }
}

/// Every word a diagnosis could show or store, for "never mentions" checks.
pub fn everything_shown(diagnosis: &Diagnosis) -> String {
    format!("{:?}\n{}", diagnosis.statuses, diagnosis.doctor_text())
}

/// No stored command contains sudo or an auto-yes switch: DH-15, spec section 6.
pub fn assert_commands_are_bare(diagnosis: &Diagnosis) {
    for status in &diagnosis.statuses {
        if let Some(Remedy::RunCommand { argv, .. }) = &status.remedy {
            assert!(!argv.iter().any(|w| w.contains("sudo")), "sudo in stored argv: {argv:?}");
            assert!(!argv.iter().any(|w| w == "-y" || w == "--yes" || w == "--noconfirm"), "auto-yes: {argv:?}");
            assert!(!argv.iter().any(|w| w.contains("&&") || w.contains(';')), "chained command: {argv:?}");
        }
    }
}

/// What a probe's argv must look like to count as read-only.
pub fn assert_read_only(argv: &[String]) {
    let words: Vec<&str> = argv.iter().map(String::as_str).collect();
    let ok = matches!(
        words.as_slice(),
        ["dpkg-query", "-S", _]
            | ["dpkg-query", "-W", "-f", ..]
            | ["rpm", "-qf", _]
            | ["pacman", "-Qo", _]
            | ["apk", "info", "--who-owns", _]
            | ["xbps-query", "-o", _]
            | ["apt-get", "-s", "install", _]
            | ["apt-cache", "policy", _]
            | ["modinfo", "-F", "filename", _]
            | ["modprobe", "-n", "-q", _]
            | ["mdadm", "--version"]
            | ["zfs", "version"]
    );
    assert!(ok, "not on the read-only allowlist: {argv:?}");
    assert!(!words.iter().any(|w| w.contains("sudo") || *w == "-y" || *w == "update"), "{argv:?}");
}

/// A 26.04 host with the ZFS tools and no module package: E-16.
pub fn tools_without_module() -> FakeHost {
    let mut host = ubuntu_2404(Invoker::OrdinaryUser);
    add_zfs_tools(&mut host);
    host.file("/proc/sys/kernel/osrelease", &format!("{KERNEL_2604}\n"));
    host.command(
        Probe::KernelImageOwner(release(KERNEL_2604)),
        0,
        "linux-image-7.0.0-56-generic: /boot/vmlinuz-7.0.0-56-generic\n",
    );
    host.command(
        Probe::InstalledPackages,
        1,
        "dpkg-query: no packages found matching pve-manager\nii  mdadm 4.5-5ubuntu1.1\nii  zfsutils-linux 2.4.1-1ubuntu5.1\n",
    );
    // Captured on 26.04: "modinfo: ERROR: Module zfs not found." with exit 1.
    let (exit, output) = Fixture::load("ubuntu-26.04-ga/storage.log").command("modinfo -F version zfs");
    assert!(output.contains("Module zfs not found") && exit == 1);
    host.command(Probe::Modinfo(KernelModule::Zfs), exit, &output);
    host
}
