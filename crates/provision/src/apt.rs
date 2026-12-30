//! The apt adapter: the only one that verifies a command on the host. Spec
//! section 6, "Verify the command, and be honest about how far".
use crate::facts::{CommandResult, DirEntry, Package, Probe};
use crate::identity::Session;
use dockhand_core::host::{Host, Privilege};
use dockhand_core::planner::PROXMOX_MD_NOTICE;
use dockhand_core::remedy::{Evidence, Grade, Remedy};

/// The one line that explains a refresh error on a healthy Proxmox VE host: S-4, T-53.
pub const ENTERPRISE_REPOSITORY_NOTICE: &str =
    "The Proxmox enterprise repository needs a subscription key. mdadm comes from Debian and is not affected.";

/// What `apt-get -s install <package>` said: E-2.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DryRun {
    Resolved {
        version: Option<String>,
        repository: Option<String>,
        new_packages: u32,
        removed: Vec<String>,
    },
    AlreadyInstalled {
        version: String,
    },
    /// Exit 100 for an unknown package and for an empty index alike: E-2.
    NotFound,
    /// apt answered, but did not resolve the install.
    Failed,
    TimedOut,
}

impl DryRun {
    pub fn parse(package: &str, result: &CommandResult) -> Self {
        let Some(exit) = result.exit else { return DryRun::TimedOut };
        let output = &result.output;
        if output.contains("E: Unable to locate package") {
            return DryRun::NotFound;
        }
        let newest = format!("{package} is already the newest version (");
        if let Some(rest) = output.lines().find_map(|line| line.strip_prefix(newest.as_str())) {
            return DryRun::AlreadyInstalled { version: rest.split(')').next().unwrap_or("").to_owned() };
        }
        let Some(totals) = output.lines().find(|line| line.contains(" newly installed, ")) else {
            return DryRun::Failed;
        };
        let (Some(new_packages), Some(remove_count), 0) =
            (Self::count_before(totals, " newly installed"), Self::count_before(totals, " to remove"), exit)
        else {
            return DryRun::Failed;
        };

        // `Inst mdadm (4.3-1ubuntu2.1 Ubuntu:24.04/noble-updates [amd64])`
        let inst = format!("Inst {package} ");
        let detail = output.lines().find(|line| line.starts_with(&inst)).and_then(|line| line.split_once('('));
        let mut words = detail.map(|(_, inside)| inside.split_whitespace()).into_iter().flatten();
        let version = words.next().map(str::to_owned);
        let repository = words
            .next()
            .and_then(|origin| origin.split_once('/'))
            .map(|(_, suite)| suite.trim_end_matches([',', ')']).to_owned());

        let mut removed: Vec<String> = Vec::new();
        let mut in_removed_block = false;
        for line in output.lines() {
            if let Some(rest) = line.strip_prefix("Remv ") {
                removed.extend(rest.split_whitespace().next().map(str::to_owned));
            } else if line.starts_with("The following packages will be REMOVED") {
                in_removed_block = true;
            } else if in_removed_block && line.starts_with(' ') {
                removed.extend(line.split_whitespace().map(|name| name.trim_end_matches('*').to_owned()));
            } else {
                in_removed_block = false;
            }
        }
        removed.sort();
        removed.dedup();
        if removed.is_empty() && remove_count > 0 {
            // The count is trusted over a list that could not be read: T-31.
            removed.push(format!("{remove_count} packages that could not be listed"));
        }
        DryRun::Resolved { version, repository, new_packages, removed }
    }

    fn count_before(line: &str, marker: &str) -> Option<u32> {
        line[..line.find(marker)?].split_whitespace().next_back()?.parse().ok()
    }
}

/// `apt-cache policy` exits 0 even for a package that does not exist, so only
/// its Candidate line counts: E-2.
pub struct AptPolicy;

impl AptPolicy {
    pub fn candidate(output: &str) -> Option<String> {
        let line = output.lines().find_map(|line| line.trim().strip_prefix("Candidate:"))?;
        let version = line.trim();
        (!version.is_empty() && version != "(none)").then(|| version.to_owned())
    }
}

/// The package lists themselves, which tell an empty index from an unknown
/// package where apt's exit code cannot: E-2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexState {
    Empty,
    Populated { age_days: Option<u32> },
}

impl IndexState {
    pub const LISTS_DIR: &'static str = "/var/lib/apt/lists";
    /// Older lists keep the verified command but ask for a refresh first: T-22.
    pub const STALE_AFTER_DAYS: u32 = 7;

    pub fn from_lists(entries: &[DirEntry]) -> Self {
        if !entries.iter().any(|entry| entry.name.contains("_Packages")) {
            return IndexState::Empty;
        }
        // The newest list or release file dates the last successful refresh.
        let dated = entries.iter().filter(|entry| entry.name.contains("_Packages") || entry.name.ends_with("Release"));
        IndexState::Populated { age_days: dated.filter_map(|entry| entry.age_days).min() }
    }

    pub(crate) fn read(session: &Session<'_>) -> Self {
        Self::from_lists(&session.facts().list_dir(Self::LISTS_DIR).unwrap_or_default())
    }
}

pub(crate) struct AptAdapter<'a> {
    pub(crate) session: &'a Session<'a>,
    pub(crate) host: &'a Host,
}

impl AptAdapter<'_> {
    /// Shows only the next verified step. `not_offered` is the repository
    /// remedy for a populated index that lacks the package.
    pub(crate) fn install(&self, package: Package, not_offered: Remedy) -> Remedy {
        let name = package.name();
        let result = self.session.run(Probe::AptDryRun(package.clone()));
        let index = IndexState::read(self.session);
        let mut evidence = Evidence { package: Some(name.clone()), ..Evidence::default() };
        evidence.probes.extend(self.session.last_probe());
        if let IndexState::Populated { age_days } = index {
            evidence.index_age_days = age_days;
        }
        if package == Package::Mdadm && self.host.product.is_proxmox() {
            // MD stays available on Proxmox VE, with the plain notice: DH-22, T-52.
            evidence.notices.push(PROXMOX_MD_NOTICE.to_owned());
            evidence.notices.extend(self.enterprise_notice());
        }
        // Stored bare, without -y. Sudo is a display decision: DH-15, T-35.
        let install = vec!["apt".to_owned(), "install".to_owned(), name.clone()];
        let command = |argv, grade, evidence| Remedy::RunCommand { argv, privilege: Privilege::Root, grade, evidence };

        match DryRun::parse(&name, &result) {
            DryRun::Resolved { version, repository, new_packages, removed } => {
                if let Some(days) = evidence.index_age_days.filter(|days| *days > IndexState::STALE_AFTER_DAYS) {
                    evidence.notices.push(format!(
                        "Your package lists are {days} days old. Refresh them first with apt update, because the \
                         indexed version may have left the mirror."
                    ));
                }
                command(install, Grade::Simulated, Evidence { version, repository, new_packages, removed, ..evidence })
            }
            DryRun::AlreadyInstalled { version } => Remedy::NoneAvailable {
                because: format!(
                    "apt reports that {name} {version} is already installed, but its programs were not found in the \
                     usual directories."
                ),
            },
            // Never chain an unverified install onto the refresh: spec section 6.
            DryRun::NotFound if index == IndexState::Empty => {
                command(vec!["apt".to_owned(), "update".to_owned()], Grade::IndexMissing, evidence)
            }
            DryRun::NotFound => not_offered,
            DryRun::Failed => {
                let policy = self.session.run(Probe::AptPolicy(package));
                evidence.probes.extend(self.session.last_probe());
                match AptPolicy::candidate(&policy.output) {
                    Some(version) => command(install, Grade::Indexed, Evidence { version: Some(version), ..evidence }),
                    None => command(install, Grade::Documented, evidence),
                }
            }
            // A timeout yields Documented, never a guess: T-32.
            DryRun::TimedOut => command(install, Grade::Documented, evidence),
        }
    }

    /// True evidence that a refresh could not reach the enterprise repository:
    /// it is enabled in the sources and has left no list behind. The index is
    /// judged by what it contains, not by the refresh error: T-53.
    fn enterprise_notice(&self) -> Option<String> {
        const HOST: &str = "enterprise.proxmox.com";
        let facts = self.session.facts();
        let mut sources = vec!["/etc/apt/sources.list".to_owned()];
        let extra = facts.list_dir("/etc/apt/sources.list.d").unwrap_or_default();
        sources.extend(extra.iter().map(|entry| format!("/etc/apt/sources.list.d/{}", entry.name)));
        let enabled = sources.iter().filter_map(|path| facts.read_file(path)).any(|text| {
            text.split("\n\n").any(|stanza| {
                let lines = || stanza.lines().map(str::trim).filter(|line| !line.starts_with('#'));
                lines().any(|line| line.contains(HOST)) && !lines().any(|line| line.eq_ignore_ascii_case("enabled: no"))
            })
        });
        let lists = facts.list_dir(IndexState::LISTS_DIR).unwrap_or_default();
        let fetched = lists.iter().any(|entry| entry.name.starts_with(HOST));
        (enabled && !fetched).then(|| ENTERPRISE_REPOSITORY_NOTICE.to_owned())
    }
}
