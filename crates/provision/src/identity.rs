//! Know the host first: product, kernel origin, elevation, environment, and the
//! package manager that owns the system. Spec sections 6 and 16.
use crate::facts::{CommandResult, HostFacts, Invoker, KernelRelease, OwnershipQuery, Probe, TOOL_DIRS};
use dockhand_core::host::{Elevation, Host, KernelOrigin, Product, Version};
use dockhand_core::provider::ProbeResult;
use std::cell::RefCell;

/// One diagnosis pass: the facts plus a record of every probe for Details.
pub(crate) struct Session<'a> {
    facts: &'a dyn HostFacts,
    probes: RefCell<Vec<ProbeResult>>,
}

impl<'a> Session<'a> {
    pub(crate) fn new(facts: &'a dyn HostFacts) -> Self {
        Self { facts, probes: RefCell::new(Vec::new()) }
    }

    pub(crate) fn facts(&self) -> &dyn HostFacts {
        self.facts
    }

    pub(crate) fn run(&self, probe: Probe) -> CommandResult {
        let result = self.facts.run(&probe);
        let summary = match result.exit {
            None => "timed out or could not be launched".to_owned(),
            Some(_) => {
                // A dry run is summed up by its totals, anything else by its last line.
                let lines = || result.output.lines().filter(|l| !l.trim().is_empty());
                let line = lines().find(|l| l.contains(" newly installed, ")).or_else(|| lines().next_back());
                line.unwrap_or("").trim().chars().take(100).collect()
            }
        };
        self.probes.borrow_mut().push(ProbeResult { probe: probe.argv().join(" "), exit_status: result.exit, summary });
        result
    }

    /// Looks in the fixed directories, never PATH: T-23.
    pub(crate) fn tool(&self, name: &str) -> Option<String> {
        TOOL_DIRS.iter().map(|dir| format!("{dir}/{name}")).find(|path| self.facts.path_exists(path))
    }

    pub(crate) fn last_probe(&self) -> Option<ProbeResult> {
        self.probes.borrow().last().cloned()
    }

    pub(crate) fn into_probes(self) -> Vec<ProbeResult> {
        self.probes.into_inner()
    }
}

/// The fields of os-release that diagnosis reads. PRETTY_NAME is display only.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OsRelease {
    pub id: String,
    pub id_like: String,
    pub version_id: String,
    pub pretty_name: String,
}

impl OsRelease {
    pub fn parse(text: &str) -> Self {
        let mut os = Self::default();
        for line in text.lines() {
            let Some((key, value)) = line.split_once('=') else { continue };
            let value = value.trim().trim_matches(['"', '\'']).to_owned();
            match key.trim() {
                "ID" => os.id = value.to_ascii_lowercase(),
                "ID_LIKE" => os.id_like = value.to_ascii_lowercase(),
                "VERSION_ID" => os.version_id = value,
                "PRETTY_NAME" => os.pretty_name = value,
                _ => {}
            }
        }
        os
    }

    pub(crate) fn read(facts: &dyn HostFacts) -> Self {
        let text = facts.read_file("/etc/os-release").or_else(|| facts.read_file("/usr/lib/os-release"));
        Self::parse(&text.unwrap_or_default())
    }
}

/// Layer one. A container shares the host's kernel: spec section 6.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Environment {
    HostOrVm,
    Container { kind: String },
    Wsl,
}

impl Environment {
    pub(crate) fn detect(facts: &dyn HostFacts, kernel_release: &str) -> Self {
        if kernel_release.to_ascii_lowercase().contains("microsoft")
            || facts.path_exists("/proc/sys/fs/binfmt_misc/WSLInterop")
        {
            return Environment::Wsl;
        }
        if let Some(kind) = facts.read_file("/run/systemd/container") {
            return Environment::Container { kind: kind.trim().to_owned() };
        }
        for (marker, kind) in [("/.dockerenv", "docker"), ("/run/.containerenv", "podman")] {
            if facts.path_exists(marker) {
                return Environment::Container { kind: kind.to_owned() };
            }
        }
        let cgroup = facts.read_file("/proc/1/cgroup").unwrap_or_default();
        match ["docker", "lxc", "kubepods", "containerd"].into_iter().find(|kind| cgroup.contains(kind)) {
            Some(kind) => Environment::Container { kind: kind.to_owned() },
            None => Environment::HostOrVm,
        }
    }

    /// The sentence shown when this environment stops diagnosis.
    pub fn blocked_reason(&self) -> Option<String> {
        match self {
            Environment::HostOrVm => None,
            Environment::Container { kind } => Some(format!(
                "Dockhand is running inside a container ({kind}). A container shares its host's kernel, so installing \
                 a package here cannot supply a kernel module. Run Dockhand on the host instead."
            )),
            Environment::Wsl => Some(
                "Dockhand is running under WSL, whose kernel is supplied by Windows. Storage providers cannot be \
                 installed here."
                    .to_owned(),
            ),
        }
    }
}

/// Why no adapter was selected: T-30.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OwnerDoubt {
    NoOwner,
    SeveralOwners,
}

/// The manager whose database owns os-release, not the first binary in PATH: DH-7, E-1.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageManager {
    Apt,
    Dnf,
    Zypper,
    Pacman,
    Apk,
    Xbps,
    Portage,
    NixOs,
    /// An image-based system: a change takes effect in the next boot.
    Ostree,
    Unknown(OwnerDoubt),
}

impl PackageManager {
    pub fn display_name(self) -> &'static str {
        match self {
            PackageManager::Apt => "apt",
            PackageManager::Dnf => "dnf",
            PackageManager::Zypper => "zypper",
            PackageManager::Pacman => "pacman",
            PackageManager::Apk => "apk",
            PackageManager::Xbps => "xbps",
            PackageManager::Portage => "portage",
            PackageManager::NixOs => "the NixOS configuration",
            PackageManager::Ostree => "rpm-ostree",
            PackageManager::Unknown(OwnerDoubt::NoOwner) => "no package manager Dockhand recognizes",
            PackageManager::Unknown(OwnerDoubt::SeveralOwners) => "more than one package manager",
        }
    }

    pub(crate) fn identify(session: &Session<'_>, os: &OsRelease) -> Self {
        // Both change what "install" means, so they are checked first.
        if os.id == "nixos" || session.facts().path_exists("/etc/NIXOS") {
            return PackageManager::NixOs;
        }
        if session.facts().path_exists("/run/ostree-booted") {
            return PackageManager::Ostree;
        }
        let owners: Vec<OwnershipQuery> = OwnershipQuery::ALL
            .into_iter()
            .filter(|query| {
                let answer = session.run(Probe::OsReleaseOwner(*query));
                answer.succeeded() && !answer.output.trim().is_empty()
            })
            .collect();
        match owners.as_slice() {
            [OwnershipQuery::Dpkg] => PackageManager::Apt,
            [OwnershipQuery::Rpm] if os.id.contains("suse") || os.id_like.contains("suse") => PackageManager::Zypper,
            [OwnershipQuery::Rpm] => PackageManager::Dnf,
            [OwnershipQuery::Pacman] => PackageManager::Pacman,
            [OwnershipQuery::Apk] => PackageManager::Apk,
            [OwnershipQuery::Xbps] => PackageManager::Xbps,
            // Portage has no captured ownership query, so only its own ID selects it.
            [] if os.id == "gentoo" => PackageManager::Portage,
            [] => PackageManager::Unknown(OwnerDoubt::NoOwner),
            _ => PackageManager::Unknown(OwnerDoubt::SeveralOwners),
        }
    }
}

/// One line of `dpkg-query -W -f '${db:Status-Abbrev} ${Package} ${Version}\n'`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledPackage {
    pub name: String,
    pub version: String,
}

impl InstalledPackage {
    /// Keeps only packages whose status letter is `i`. A removed package still
    /// prints a line (`un  zfs-zed`), and "no packages found" lines are noise.
    pub fn parse_list(output: &str) -> Vec<Self> {
        let installed = |line: &str| {
            let mut words = line.split_whitespace();
            let (status, name, version) = (words.next()?, words.next()?, words.next()?);
            (status.chars().nth(1) == Some('i') && status.len() <= 3)
                .then(|| Self { name: name.to_owned(), version: version.to_owned() })
        };
        output.lines().filter_map(installed).collect()
    }

    pub fn version_of(list: &[Self], name: &str) -> Option<Version> {
        list.iter().find(|package| package.name == name).and_then(|package| Version::parse(&package.version))
    }
}

/// Builds `Host` from the three facts of section 6.
pub(crate) struct HostIdentity;

impl HostIdentity {
    pub(crate) fn establish(
        session: &Session<'_>,
        os: &OsRelease,
        manager: PackageManager,
        installed: &[InstalledPackage],
        kernel_release: &str,
    ) -> Host {
        let facts = session.facts();
        // Proxmox VE is its installed pve-manager package, whatever os-release says: DH-14.
        let product = match (InstalledPackage::version_of(installed, "pve-manager"), os.id.as_str()) {
            (Some(version), _) => Some(Product::ProxmoxVe(version)),
            (None, "ubuntu") => Version::parse(&os.version_id).map(Product::Ubuntu),
            (None, "debian") => Version::parse(&os.version_id).map(Product::Debian),
            _ => None,
        }
        .unwrap_or_else(|| {
            Product::Other(if os.pretty_name.is_empty() { os.id.clone() } else { os.pretty_name.clone() })
        });

        // The kernel is judged by the package that owns its image, not by the product: T-50.
        let owner = match (manager, KernelRelease::parse(kernel_release)) {
            (PackageManager::Apt, Some(release)) => {
                let answer = session.run(Probe::KernelImageOwner(release));
                if answer.succeeded() {
                    answer.output.split(':').next().unwrap_or("").trim().to_owned()
                } else {
                    String::new()
                }
            }
            _ => String::new(),
        };
        let kernel = if owner.starts_with("proxmox-kernel-") || owner.starts_with("pve-kernel-") {
            KernelOrigin::Proxmox
        } else if owner.starts_with("linux-image-") && os.id == "ubuntu" {
            KernelOrigin::Ubuntu
        } else if owner.starts_with("linux-image-") && os.id == "debian" {
            KernelOrigin::Debian
        } else {
            KernelOrigin::Other
        };

        // Finding sudo does not prove this user may use it; the screen does not claim so: DH-15.
        let elevation = match facts.invoker() {
            Invoker::Root => Elevation::AlreadyRoot,
            Invoker::OrdinaryUser if session.tool("sudo").is_some() => Elevation::SudoPresent,
            Invoker::OrdinaryUser => Elevation::NoSudo,
        };
        let name = facts.read_file("/proc/sys/kernel/hostname").unwrap_or_default().trim().to_owned();
        Host { name, product, kernel, kernel_release: kernel_release.to_owned(), elevation }
    }
}
