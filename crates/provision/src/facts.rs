//! `HostFacts` is the only way diagnosis touches the host: spec section 6.
//!
//! The launcher takes a `Probe`, a closed list of read-only commands. There is
//! no way to hand it free-form argv, so a `Remedy` cannot reach it: T-33.
use std::time::Duration;

/// Who started Dockhand, recorded before any privilege is dropped: DH-15.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Invoker {
    Root,
    OrdinaryUser,
}

/// The identity a probe's child process runs under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ChildIdentity {
    /// The ordinary user who started Dockhand.
    Inherited,
    /// uid and gid 65534. A dry run as root writes to disk: E-23, T-36.
    Nobody,
}

impl Invoker {
    /// No probe needs root, so none ever runs as root: E-23, T-36.
    pub fn child_identity(self) -> ChildIdentity {
        match self {
            Invoker::Root => ChildIdentity::Nobody,
            Invoker::OrdinaryUser => ChildIdentity::Inherited,
        }
    }
}

/// A kernel release such as `6.8.0-163-generic`, checked before it may enter argv.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct KernelRelease(String);

impl KernelRelease {
    /// Conservative allowlist, no leading dash: spec section 9, parsing rules.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim();
        let allowed = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '+' | '~');
        let starts_well = text.chars().next().is_some_and(|c| c.is_ascii_alphanumeric());
        (starts_well && text.len() <= 128 && text.chars().all(allowed)).then(|| Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The packages a dry run may be asked about. Closed, so argv is never free text.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Package {
    Mdadm,
    ZfsUtils,
    /// The split module package of 26.04 and the 24.04 HWE kernel: E-16, T-26.
    ZfsModuleFor(KernelRelease),
}

impl Package {
    pub fn name(&self) -> String {
        match self {
            Package::Mdadm => "mdadm".to_owned(),
            Package::ZfsUtils => "zfsutils-linux".to_owned(),
            Package::ZfsModuleFor(release) => format!("linux-main-modules-zfs-{}", release.as_str()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KernelModule {
    Zfs,
    MdMod,
    Raid0,
    Raid1,
    Raid10,
    Raid456,
    Linear,
}

impl KernelModule {
    pub fn name(self) -> &'static str {
        match self {
            KernelModule::Zfs => "zfs",
            KernelModule::MdMod => "md_mod",
            KernelModule::Raid0 => "raid0",
            KernelModule::Raid1 => "raid1",
            KernelModule::Raid10 => "raid10",
            KernelModule::Raid456 => "raid456",
            KernelModule::Linear => "linear",
        }
    }
}

/// The package databases that can be asked who owns os-release: DH-7.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OwnershipQuery {
    Dpkg,
    Rpm,
    Pacman,
    Apk,
    Xbps,
}

impl OwnershipQuery {
    pub const ALL: [OwnershipQuery; 5] =
        [OwnershipQuery::Dpkg, OwnershipQuery::Rpm, OwnershipQuery::Pacman, OwnershipQuery::Apk, OwnershipQuery::Xbps];
}

/// Every command diagnosis can run. All are read-only, and none uses the network.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Probe {
    OsReleaseOwner(OwnershipQuery),
    KernelImageOwner(KernelRelease),
    /// Installed state and version of pve-manager, zfsutils-linux, and mdadm.
    InstalledPackages,
    /// Full resolution without a lock, as an unprivileged user: E-2, E-23.
    AptDryRun(Package),
    /// Used only when the dry run could not finish. Its exit code is useless: E-2.
    AptPolicy(Package),
    /// Loadable and absent are different answers: E-16.
    Modinfo(KernelModule),
    /// `modprobe -n -q`, which loads nothing: E-3.
    ModprobeDryRun(KernelModule),
    MdadmVersion,
    /// Run only while the module is loaded. Otherwise zfs tries to load it.
    ZfsVersion,
}

impl Probe {
    /// Cached data only, so two seconds is generous: spec section 6.
    pub const DEADLINE: Duration = Duration::from_secs(2);

    /// The bare argv. The program name is resolved against fixed directories,
    /// never PATH, by the live launcher.
    pub fn argv(&self) -> Vec<String> {
        let words: Vec<&str> = match self {
            Probe::OsReleaseOwner(OwnershipQuery::Dpkg) => vec!["dpkg-query", "-S", "/usr/lib/os-release"],
            Probe::OsReleaseOwner(OwnershipQuery::Rpm) => vec!["rpm", "-qf", "/usr/lib/os-release"],
            Probe::OsReleaseOwner(OwnershipQuery::Pacman) => vec!["pacman", "-Qo", "/usr/lib/os-release"],
            Probe::OsReleaseOwner(OwnershipQuery::Apk) => vec!["apk", "info", "--who-owns", "/etc/os-release"],
            Probe::OsReleaseOwner(OwnershipQuery::Xbps) => vec!["xbps-query", "-o", "/usr/lib/os-release"],
            Probe::KernelImageOwner(release) => {
                return ["dpkg-query", "-S", &format!("/boot/vmlinuz-{}", release.as_str())].map(str::to_owned).into();
            }
            Probe::InstalledPackages => vec![
                "dpkg-query",
                "-W",
                "-f",
                "${db:Status-Abbrev} ${Package} ${Version}\\n",
                "pve-manager",
                "zfsutils-linux",
                "mdadm",
            ],
            Probe::AptDryRun(package) => {
                return ["apt-get", "-s", "install", &package.name()].map(str::to_owned).into();
            }
            Probe::AptPolicy(package) => return ["apt-cache", "policy", &package.name()].map(str::to_owned).into(),
            Probe::Modinfo(module) => vec!["modinfo", "-F", "filename", module.name()],
            Probe::ModprobeDryRun(module) => vec!["modprobe", "-n", "-q", module.name()],
            Probe::MdadmVersion => vec!["mdadm", "--version"],
            Probe::ZfsVersion => vec!["zfs", "version"],
        };
        words.into_iter().map(str::to_owned).collect()
    }
}

/// What a probe returned. Output is stdout followed by stderr, bounded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandResult {
    /// `None` when the probe timed out or could not be launched.
    pub exit: Option<i32>,
    pub output: String,
}

impl CommandResult {
    pub fn not_run() -> Self {
        Self { exit: None, output: String::new() }
    }

    pub fn succeeded(&self) -> bool {
        self.exit == Some(0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    /// Whole days since the entry was last modified, when the host can tell.
    pub age_days: Option<u32>,
}

/// Where executables are looked for. The sbin directories are often missing
/// from an ordinary user's PATH: spec section 6, T-23.
pub const TOOL_DIRS: [&str; 5] = ["/usr/sbin", "/sbin", "/usr/bin", "/bin", "/run/current-system/sw/bin"];

pub trait HostFacts {
    fn invoker(&self) -> Invoker;
    fn read_file(&self, path: &str) -> Option<String>;
    fn list_dir(&self, path: &str) -> Option<Vec<DirEntry>>;
    fn path_exists(&self, path: &str) -> bool;
    /// Runs one read-only probe within `Probe::DEADLINE`.
    fn run(&self, probe: &Probe) -> CommandResult;
}
