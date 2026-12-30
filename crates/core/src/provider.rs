//! What a provider diagnosis can conclude: spec section 6.
use crate::host::Version;
use serde::{Deserialize, Serialize};

/// The two providers whose absence is a guided state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Provider {
    Mdadm,
    Zfs,
}

impl Provider {
    pub fn display_name(self) -> &'static str {
        match self {
            Provider::Mdadm => "mdadm",
            Provider::Zfs => "ZFS",
        }
    }
}

/// Loadable and absent are different answers: E-16.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModuleState {
    Loaded,
    OnDiskNotLoaded,
    Absent,
    Unknown,
}

/// One probe that fed a diagnosis, kept for the Details view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbeResult {
    pub probe: String,
    /// `None` when the probe timed out or could not be launched.
    pub exit_status: Option<i32>,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderState {
    Ready {
        tool: Version,
        module: Option<Version>,
    },
    ToolMissing {
        module: ModuleState,
    },
    /// On disk, not loaded.
    ModuleNotLoaded,
    /// No module for the running kernel. "Try modprobe" is wrong here: E-16.
    ModuleAbsent {
        kernel: String,
    },
    /// A notice, not a blocker: E-17.
    VersionSkew {
        tool: Version,
        module: Version,
    },
    /// Container or WSL.
    EnvironmentBlocked {
        reason: String,
    },
    Unknown {
        evidence: Vec<ProbeResult>,
    },
}

impl ProviderState {
    /// True when operations may be planned against this provider.
    pub fn is_usable(&self) -> bool {
        matches!(self, ProviderState::Ready { .. } | ProviderState::VersionSkew { .. })
    }
}
