//! The three host facts that shape every remedy: spec section 6.
use serde::{Deserialize, Serialize};
use std::fmt;

/// A dotted version, compared at major.minor for `lab_verified` coverage.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Version {
    pub major: u16,
    pub minor: u16,
    /// The full text as the tool printed it, for display.
    pub text: String,
}

impl Version {
    /// Reads the leading `major.minor` out of text such as `2.2.2-0ubuntu9.4` or `24.04.5`.
    pub fn parse(text: &str) -> Option<Self> {
        let start = text.find(|c: char| c.is_ascii_digit())?;
        let mut parts = text[start..].split(|c: char| !c.is_ascii_digit());
        let major = parts.next()?.parse().ok()?;
        let minor = parts.next().and_then(|p| p.parse().ok()).unwrap_or(0);
        Some(Self { major, minor, text: text.trim().to_owned() })
    }

    pub fn at_least(&self, major: u16, minor: u16) -> bool {
        (self.major, self.minor) >= (major, minor)
    }

    pub fn major_minor(&self) -> (u16, u16) {
        (self.major, self.minor)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

/// What the host is. Proxmox VE is its own product, not a kind of Debian: DH-14.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Product {
    Ubuntu(Version),
    Debian(Version),
    ProxmoxVe(Version),
    Other(String),
}

impl Product {
    /// The header text, such as `Ubuntu 24.04` or `Proxmox VE 9.3`.
    pub fn display_name(&self) -> String {
        match self {
            Product::Ubuntu(v) => format!("Ubuntu {:02}.{:02}", v.major, v.minor),
            Product::Debian(v) => format!("Debian {}", v.major),
            Product::ProxmoxVe(v) => format!("Proxmox VE {}.{}", v.major, v.minor),
            Product::Other(name) => name.clone(),
        }
    }

    pub fn is_proxmox(&self) -> bool {
        matches!(self, Product::ProxmoxVe(_))
    }
}

/// Who built the running kernel. Product and kernel can disagree: spec section 6.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KernelOrigin {
    Ubuntu,
    Debian,
    Proxmox,
    Other,
}

/// How the user who started Dockhand can become root. Recorded before any
/// privilege is dropped: DH-15.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Elevation {
    AlreadyRoot,
    SudoPresent,
    NoSudo,
}

/// Whether a displayed command needs root. Stored beside the bare argv: DH-15.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Privilege {
    Root,
    AnyUser,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Host {
    pub name: String,
    pub product: Product,
    pub kernel: KernelOrigin,
    pub kernel_release: String,
    pub elevation: Elevation,
}

impl Host {
    /// zfs-dkms is never suggested on a Proxmox host or a Proxmox kernel: DH-14, T-51.
    pub fn forbids_zfs_dkms(&self) -> bool {
        self.product.is_proxmox() || self.kernel == KernelOrigin::Proxmox
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_reads_major_minor_from_package_text() {
        let v = Version::parse("2.2.2-0ubuntu9.4").unwrap();
        assert_eq!(v.major_minor(), (2, 2));
        assert!(v.at_least(2, 1) && !v.at_least(2, 3));
        assert_eq!(Version::parse("mdadm - v4.3 - 2024-02-15").unwrap().major_minor(), (4, 3));
        assert!(Version::parse("none").is_none());
    }

    #[test]
    fn product_names_match_the_header_contract() {
        let ubuntu = Product::Ubuntu(Version::parse("24.04.5").unwrap());
        assert_eq!(ubuntu.display_name(), "Ubuntu 24.04");
        let pve = Product::ProxmoxVe(Version::parse("9.3.1").unwrap());
        assert_eq!(pve.display_name(), "Proxmox VE 9.3");
    }
}
