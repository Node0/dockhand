//! Which remedy fits which finding: the ZFS table of section 6, the Proxmox VE
//! table of section 16, and the documented adapters of appendix C.
use crate::apt::AptAdapter;
use crate::facts::{KernelModule, KernelRelease, Package};
use crate::identity::{OsRelease, OwnerDoubt, PackageManager, Session};
use dockhand_core::host::{Host, KernelOrigin, Privilege, Product};
use dockhand_core::remedy::{Evidence, Grade, Remedy};

const ZFS_DEBIAN: &str = "https://openzfs.github.io/openzfs-docs/Getting%20Started/Debian/index.html";
const ZFS_FEDORA: &str = "https://openzfs.github.io/openzfs-docs/Getting%20Started/Fedora/index.html";
const ZFS_RHEL: &str = "https://openzfs.github.io/openzfs-docs/Getting%20Started/RHEL-based%20distro/index.html";
const ZFS_NIXOS: &str = "https://openzfs.github.io/openzfs-docs/Getting%20Started/NixOS/index.html";
const ZFS_OTHERS: &str = "https://openzfs.github.io/openzfs-docs/Getting%20Started/index.html";
const ZFS_PROXMOX: &str = "https://pve.proxmox.com/wiki/ZFS_on_Linux";
const MD_KERNEL: &str = "https://docs.kernel.org/admin-guide/md.html";
const UBUNTU_REPOSITORIES: &str = "https://help.ubuntu.com/community/Repositories/Ubuntu";
const NIXOS_CONFIG: &str = "/etc/nixos/configuration.nix";
const NIXOS_THEN: &str = "Then rebuild the system with nixos-rebuild switch.";
const NEXT_BOOT: &str = "This is an image-based system: the change takes effect in the next boot.";

pub(crate) struct Guidance<'a> {
    pub(crate) session: &'a Session<'a>,
    pub(crate) host: &'a Host,
    pub(crate) manager: PackageManager,
    pub(crate) os: &'a OsRelease,
}

impl Guidance<'_> {
    fn apt(&self) -> AptAdapter<'_> {
        AptAdapter { session: self.session, host: self.host }
    }

    /// A command from appendix C that nothing on this host has checked.
    /// `package` is named only for install commands, which carry a grade sentence.
    fn documented(argv: &[&str], privilege: Privilege, package: Option<&str>, notices: &[&str]) -> Remedy {
        let notices = notices.iter().map(|n| (*n).to_owned()).collect();
        let evidence = Evidence { notices, package: package.map(str::to_owned), ..Evidence::default() };
        let argv = argv.iter().map(|word| (*word).to_owned()).collect();
        Remedy::RunCommand { argv, privilege, grade: Grade::Documented, evidence }
    }

    fn docs(url: &str, because: String) -> Remedy {
        Remedy::ReadDocs { url: url.to_owned(), because }
    }

    fn unknown_manager(&self, doubt: OwnerDoubt, url: &str) -> Remedy {
        let why = match doubt {
            OwnerDoubt::NoOwner => "No package database claims this system's os-release file",
            OwnerDoubt::SeveralOwners => "More than one package database claims this system's os-release file",
        };
        Self::docs(
            url,
            format!("{why}, so Dockhand cannot name an install command that fits. Follow the documentation."),
        )
    }

    pub(crate) fn mdadm_install(&self) -> Remedy {
        let (root, md) = (Privilege::Root, Some("mdadm"));
        match self.manager {
            PackageManager::Apt => {
                let wording = Grade::NotOffered.wording("apt");
                let because = format!("{wording}: mdadm. It comes from the distribution's main repository.");
                self.apt().install(Package::Mdadm, Self::docs(UBUNTU_REPOSITORIES, because))
            }
            PackageManager::Dnf => Self::documented(&["dnf", "install", "mdadm"], root, md, &[]),
            PackageManager::Zypper => Self::documented(&["zypper", "install", "mdadm"], root, md, &[]),
            // Never `pacman -Sy` with a package name: a partial upgrade, section 14.
            PackageManager::Pacman => Self::documented(&["pacman", "-Syu", "mdadm"], root, md, &[]),
            PackageManager::Apk => Self::documented(&["apk", "add", "mdadm"], root, md, &[]),
            PackageManager::Xbps => Self::documented(&["xbps-install", "-S", "mdadm"], root, md, &[]),
            PackageManager::Portage => {
                Self::documented(&["emerge", "--ask", "sys-fs/mdadm"], root, Some("sys-fs/mdadm"), &[])
            }
            PackageManager::Ostree => Self::documented(&["rpm-ostree", "install", "mdadm"], root, md, &[NEXT_BOOT]),
            PackageManager::NixOs => Remedy::EditConfig {
                file: NIXOS_CONFIG.to_owned(),
                lines: vec!["boot.swraid.enable = true;".to_owned()],
                then: NIXOS_THEN.to_owned(),
            },
            PackageManager::Unknown(doubt) => self.unknown_manager(doubt, MD_KERNEL),
        }
    }

    /// The repository-needed and declarative shapes. A multi-line recipe that
    /// adds a repository is never shown as a command: spec section 6.
    fn zfs_documented(&self) -> Remedy {
        match self.manager {
            // The OpenZFS pages build the module with DKMS, which a Proxmox
            // host or kernel must never be pointed at: DH-14, T-51.
            PackageManager::Apt if self.host.forbids_zfs_dkms() => Self::docs(
                ZFS_PROXMOX,
                format!(
                    "{}: zfsutils-linux. The Proxmox kernel already contains the ZFS module, so only the tools are \
                     needed.",
                    Grade::NotOffered.wording("apt")
                ),
            ),
            PackageManager::Apt if matches!(self.host.product, Product::Debian(_)) => Self::docs(
                ZFS_DEBIAN,
                "Debian keeps ZFS in its contrib component, which the enabled repositories do not offer here."
                    .to_owned(),
            ),
            PackageManager::Apt => Self::docs(ZFS_OTHERS, format!("{}: ZFS.", Grade::NotOffered.wording("apt"))),
            PackageManager::Dnf => Self::docs(
                if self.os.id == "fedora" { ZFS_FEDORA } else { ZFS_RHEL },
                "ZFS needs the OpenZFS release package, which adds a repository.".to_owned(),
            ),
            PackageManager::Pacman => Self::docs(ZFS_OTHERS, "Arch has no official ZFS package.".to_owned()),
            PackageManager::Zypper | PackageManager::Apk | PackageManager::Xbps => {
                Self::docs(ZFS_OTHERS, "Dockhand has no checked ZFS install command for this distribution.".to_owned())
            }
            PackageManager::Portage => {
                Self::documented(&["emerge", "--ask", "sys-fs/zfs"], Privilege::Root, Some("sys-fs/zfs"), &[])
            }
            PackageManager::Ostree => Self::docs(ZFS_FEDORA, format!("ZFS is layered onto the image. {NEXT_BOOT}")),
            PackageManager::NixOs => Remedy::EditConfig {
                file: NIXOS_CONFIG.to_owned(),
                lines: vec![
                    "boot.supportedFilesystems = [ \"zfs\" ];".to_owned(),
                    "networking.hostId = \"<eight hexadecimal digits>\";".to_owned(),
                ],
                then: format!("{NIXOS_THEN} See {ZFS_NIXOS}"),
            },
            PackageManager::Unknown(doubt) => self.unknown_manager(doubt, ZFS_OTHERS),
        }
    }

    pub(crate) fn zfs_tools_install(&self) -> Remedy {
        match self.manager {
            PackageManager::Apt => self.apt().install(Package::ZfsUtils, self.zfs_documented()),
            _ => self.zfs_documented(),
        }
    }

    /// Tools present, no module for the running kernel. "Try modprobe" is
    /// wrong here, so no branch offers it: E-16.
    pub(crate) fn zfs_module_absent(&self) -> Remedy {
        let release = &self.host.kernel_release;
        // The Proxmox kernel package contains the module, so there is nothing
        // to install or build, and zfs-dkms is never offered: S-2, DH-14, T-51.
        if self.host.kernel == KernelOrigin::Proxmox {
            return Self::docs(
                ZFS_PROXMOX,
                format!(
                    "Unexpected: kernel {release} is a Proxmox kernel, which should contain the ZFS module, but none \
                     was found for it. The probes below are the evidence."
                ),
            );
        }
        if self.host.product.is_proxmox() {
            return Remedy::Reboot {
                because: format!(
                    "Kernel {release} is not a Proxmox kernel and has no ZFS module. Reboot into the installed \
                     Proxmox kernel, which contains it."
                ),
            };
        }
        match (self.manager, &self.host.product, self.host.kernel, KernelRelease::parse(release)) {
            (PackageManager::Apt, _, KernelOrigin::Ubuntu, Some(parsed)) => {
                let stock = format!("linux-modules-{}", parsed.as_str());
                let check = Self::documented(
                    &["dpkg-query", "-W", &stock],
                    Privilege::AnyUser,
                    None,
                    &["No separate ZFS module package is offered for this kernel. The stock kernel's module package \
                       carries the ZFS module: check that it is installed."],
                );
                self.apt().install(Package::ZfsModuleFor(parsed), check)
            }
            (PackageManager::Apt, Product::Ubuntu(_), _, _) => Self::documented(
                &["apt", "install", "linux-generic"],
                Privilege::Root,
                Some("linux-generic"),
                &[
                    "This is a custom or mainline kernel. The stock Ubuntu kernel carries the ZFS module: install it \
                     and boot into it.",
                    "The alternative is zfs-dkms, which builds the module on this host. The build fails on a kernel \
                     newer than the packaged OpenZFS release supports, and with Secure Boot on the built module must \
                     be signed with an enrolled key before it will load.",
                ],
            ),
            _ => self.zfs_documented(),
        }
    }

    /// The module is on disk for this kernel, so loading it is the whole remedy.
    pub(crate) fn load_module(module: KernelModule) -> Remedy {
        Self::documented(&["modprobe", module.name()], Privilege::Root, None, &[])
    }
}
