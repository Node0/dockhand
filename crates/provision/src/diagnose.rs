//! Layered diagnosis: environment, tool, kernel module, version pair, access.
//! Stops at the first failing layer, because the remedy differs for each.
use crate::facts::{HostFacts, KernelModule, Probe};
use crate::guidance::Guidance;
use crate::identity::{Environment, HostIdentity, InstalledPackage, OsRelease, PackageManager, Session};
use dockhand_core::host::{Host, Version};
use dockhand_core::inventory::ProviderStatus;
use dockhand_core::provider::{ModuleState, ProbeResult, Provider, ProviderState};
use dockhand_core::remedy::Remedy;

/// Capability is probed, never inferred from the release name: E-3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PersonalityState {
    Loaded,
    Loadable,
    NotInKernel,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Personality {
    pub module: KernelModule,
    pub state: PersonalityState,
}

/// Everything `dockhand doctor` and the missing-tool screens need.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnosis {
    pub host: Host,
    /// PRETTY_NAME, for display only.
    pub pretty_name: String,
    pub environment: Environment,
    pub package_manager: PackageManager,
    /// One entry per provider, mdadm first.
    pub statuses: Vec<ProviderStatus>,
    /// Empty when the environment stopped diagnosis.
    pub personalities: Vec<Personality>,
    /// The installed zfsutils-linux version, known even with no module loaded.
    pub zfs_tools_package: Option<Version>,
    /// Every probe that ran, in order, for the Details view.
    pub probes: Vec<ProbeResult>,
}

impl Diagnosis {
    /// Read-only and unprivileged. Runs nothing but `Probe`s.
    pub fn probe(facts: &dyn HostFacts) -> Self {
        let session = Session::new(facts);
        let os = OsRelease::read(facts);
        let kernel_release = facts.read_file("/proc/sys/kernel/osrelease").unwrap_or_default().trim().to_owned();
        let environment = Environment::detect(facts, &kernel_release);
        let package_manager = PackageManager::identify(&session, &os);
        let installed = match package_manager {
            PackageManager::Apt => InstalledPackage::parse_list(&session.run(Probe::InstalledPackages).output),
            _ => Vec::new(),
        };
        let host = HostIdentity::establish(&session, &os, package_manager, &installed, &kernel_release);
        let layers = Layers {
            session: &session,
            guidance: Guidance { session: &session, host: &host, manager: package_manager, os: &os },
            blocked: environment.blocked_reason(),
            mdstat: facts.read_file("/proc/mdstat"),
        };
        let statuses = vec![layers.mdadm(), layers.zfs()];
        let personalities = if layers.blocked.is_some() { Vec::new() } else { layers.personalities() };
        Self {
            pretty_name: if os.pretty_name.is_empty() { host.product.display_name() } else { os.pretty_name.clone() },
            zfs_tools_package: InstalledPackage::version_of(&installed, "zfsutils-linux"),
            host,
            environment,
            package_manager,
            statuses,
            personalities,
            probes: session.into_probes(),
        }
    }

    pub fn status(&self, provider: Provider) -> Option<&ProviderStatus> {
        self.statuses.iter().find(|status| status.provider == provider)
    }

    /// Linear comes and goes between kernels: E-3.
    pub fn linear_personality(&self) -> PersonalityState {
        let linear = self.personalities.iter().find(|p| p.module == KernelModule::Linear);
        linear.map_or(PersonalityState::Unknown, |p| p.state)
    }
}

struct Layers<'a> {
    session: &'a Session<'a>,
    guidance: Guidance<'a>,
    blocked: Option<String>,
    mdstat: Option<String>,
}

impl Layers<'_> {
    fn status(provider: Provider, state: ProviderState, remedy: Option<Remedy>) -> ProviderStatus {
        ProviderStatus { provider, state, remedy }
    }

    /// Layer one: say so and stop. No package can supply a kernel module here.
    fn environment_blocked(&self, provider: Provider) -> Option<ProviderStatus> {
        let reason = self.blocked.clone()?;
        let remedy = Remedy::NoneAvailable { because: reason.clone() };
        Some(Self::status(provider, ProviderState::EnvironmentBlocked { reason }, Some(remedy)))
    }

    /// Loaded, on disk, and absent are three answers: E-16.
    fn module_state(&self, loaded: bool, module: KernelModule) -> ModuleState {
        if loaded {
            return ModuleState::Loaded;
        }
        match self.session.run(Probe::Modinfo(module)).exit {
            Some(0) => ModuleState::OnDiskNotLoaded,
            Some(_) => ModuleState::Absent,
            None => ModuleState::Unknown,
        }
    }

    fn unknown(&self) -> ProviderState {
        ProviderState::Unknown { evidence: self.session.last_probe().into_iter().collect() }
    }

    fn mdadm(&self) -> ProviderStatus {
        let provider = Provider::Mdadm;
        if let Some(blocked) = self.environment_blocked(provider) {
            return blocked;
        }
        let kernel = self.guidance.host.kernel_release.clone();
        let module = self.module_state(self.mdstat.is_some(), KernelModule::MdMod);
        if self.session.tool("mdadm").is_none() {
            return Self::status(provider, ProviderState::ToolMissing { module }, Some(self.guidance.mdadm_install()));
        }
        match module {
            ModuleState::OnDiskNotLoaded => {
                let remedy = Guidance::load_module(KernelModule::MdMod);
                return Self::status(provider, ProviderState::ModuleNotLoaded, Some(remedy));
            }
            ModuleState::Absent => {
                let because = format!("Kernel {kernel} was built without MD support. No package can add it.");
                let remedy = Remedy::NoneAvailable { because };
                return Self::status(provider, ProviderState::ModuleAbsent { kernel }, Some(remedy));
            }
            ModuleState::Unknown => return Self::status(provider, self.unknown(), None),
            ModuleState::Loaded => {}
        }
        // `mdadm - v4.3 - 2024-02-15 - Ubuntu 4.3-1ubuntu2.1`
        let banner = self.session.run(Probe::MdadmVersion).output;
        let number = banner.split("mdadm - v").nth(1).and_then(|rest| rest.split_whitespace().next());
        match number.and_then(Version::parse) {
            Some(tool) => Self::status(provider, ProviderState::Ready { tool, module: None }, None),
            None => Self::status(provider, self.unknown(), None),
        }
    }

    fn zfs(&self) -> ProviderStatus {
        let provider = Provider::Zfs;
        if let Some(blocked) = self.environment_blocked(provider) {
            return blocked;
        }
        let facts = self.session.facts();
        let module = self.module_state(facts.path_exists("/sys/module/zfs"), KernelModule::Zfs);
        if self.session.tool("zpool").is_none() || self.session.tool("zfs").is_none() {
            let remedy = self.guidance.zfs_tools_install();
            return Self::status(provider, ProviderState::ToolMissing { module }, Some(remedy));
        }
        match module {
            ModuleState::OnDiskNotLoaded => {
                let remedy = Guidance::load_module(KernelModule::Zfs);
                Self::status(provider, ProviderState::ModuleNotLoaded, Some(remedy))
            }
            ModuleState::Absent => {
                let kernel = self.guidance.host.kernel_release.clone();
                let remedy = self.guidance.zfs_module_absent();
                Self::status(provider, ProviderState::ModuleAbsent { kernel }, Some(remedy))
            }
            ModuleState::Unknown => Self::status(provider, self.unknown(), None),
            // `zfs version` is safe only now: with no module loaded, zfs
            // itself tries to load one, which is not an inspection.
            ModuleState::Loaded => {
                let output = self.session.run(Probe::ZfsVersion).output;
                let line = |prefix: &str| {
                    let rests = output.lines().filter_map(|l| l.trim().strip_prefix(prefix).map(str::to_owned));
                    rests.into_iter().find(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
                };
                let tool = line("zfs-").and_then(|text| Version::parse(&text));
                let kmod = line("zfs-kmod-").or_else(|| facts.read_file("/sys/module/zfs/version"));
                match (tool, kmod.and_then(|text| Version::parse(&text))) {
                    // A notice, not a blocker: E-17, T-27.
                    (Some(tool), Some(module)) if tool.major_minor() != module.major_minor() => {
                        Self::status(provider, ProviderState::VersionSkew { tool, module }, None)
                    }
                    (Some(tool), module) => Self::status(provider, ProviderState::Ready { tool, module }, None),
                    (None, _) => Self::status(provider, self.unknown(), None),
                }
            }
        }
    }

    fn personalities(&self) -> Vec<Personality> {
        let loaded =
            self.mdstat.as_deref().unwrap_or("").lines().find(|l| l.starts_with("Personalities")).unwrap_or("");
        let candidates: [(KernelModule, &[&str]); 5] = [
            (KernelModule::Raid0, &["[raid0]"]),
            (KernelModule::Raid1, &["[raid1]"]),
            (KernelModule::Raid10, &["[raid10]"]),
            (KernelModule::Raid456, &["[raid4]", "[raid5]", "[raid6]"]),
            (KernelModule::Linear, &["[linear]"]),
        ];
        let state = |module, tags: &[&str]| {
            if tags.iter().any(|tag| loaded.contains(tag)) {
                return PersonalityState::Loaded;
            }
            match self.session.run(Probe::ModprobeDryRun(module)).exit {
                Some(0) => PersonalityState::Loadable,
                Some(_) => PersonalityState::NotInKernel,
                None => PersonalityState::Unknown,
            }
        };
        candidates.into_iter().map(|(module, tags)| Personality { module, state: state(module, tags) }).collect()
    }
}
