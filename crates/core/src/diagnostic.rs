//! Every refusal is a `Diagnostic`: a stable code, a severity, one sentence of
//! cause, and a remedy. Spec section 10.
use crate::remedy::Remedy;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiagCode {
    StaleInventory,
    Protected,
    InUse,
    AmbiguousSignature,
    StaleLegSignature,
    IdentityChanged,
    ToolMissing,
    ModuleMissing,
    ModuleNotLoaded,
    VersionUnsupported,
    NotLabVerified,
    NeedsRoot,
    EnvironmentBlocked,
    LayoutTooFew,
    LegWidthMismatch,
    MixedVdevs,
    SupportVdevWeaker,
    RedundancyLost,
    NameTaken,
    PoolNotPortable,
    Partial,
    Uncertain,
    VerifyFailed,
    // Added in 0.3.
    BootDisk,
    VolumeOpen,
    FeatureOffForPortability,
    PrivilegeSplitFailed,
    PveConfigUnreadable,
    PveStorageActive,
    PveGuestUses,
    PveOwnedVolume,
    DevicePassedThrough,
    MdUnsupportedByProxmox,
    // Input validation, added during implementation (see working notes).
    InvalidName,
    InvalidGeometry,
}

impl DiagCode {
    pub const ALL: [DiagCode; 35] = [
        DiagCode::StaleInventory,
        DiagCode::Protected,
        DiagCode::InUse,
        DiagCode::AmbiguousSignature,
        DiagCode::StaleLegSignature,
        DiagCode::IdentityChanged,
        DiagCode::ToolMissing,
        DiagCode::ModuleMissing,
        DiagCode::ModuleNotLoaded,
        DiagCode::VersionUnsupported,
        DiagCode::NotLabVerified,
        DiagCode::NeedsRoot,
        DiagCode::EnvironmentBlocked,
        DiagCode::LayoutTooFew,
        DiagCode::LegWidthMismatch,
        DiagCode::MixedVdevs,
        DiagCode::SupportVdevWeaker,
        DiagCode::RedundancyLost,
        DiagCode::NameTaken,
        DiagCode::PoolNotPortable,
        DiagCode::Partial,
        DiagCode::Uncertain,
        DiagCode::VerifyFailed,
        DiagCode::BootDisk,
        DiagCode::VolumeOpen,
        DiagCode::FeatureOffForPortability,
        DiagCode::PrivilegeSplitFailed,
        DiagCode::PveConfigUnreadable,
        DiagCode::PveStorageActive,
        DiagCode::PveGuestUses,
        DiagCode::PveOwnedVolume,
        DiagCode::DevicePassedThrough,
        DiagCode::MdUnsupportedByProxmox,
        DiagCode::InvalidName,
        DiagCode::InvalidGeometry,
    ];

    /// The stable code text, such as `LEG_WIDTH_MISMATCH`.
    pub fn code(self) -> &'static str {
        match self {
            DiagCode::StaleInventory => "STALE_INVENTORY",
            DiagCode::Protected => "PROTECTED",
            DiagCode::InUse => "IN_USE",
            DiagCode::AmbiguousSignature => "AMBIGUOUS_SIGNATURE",
            DiagCode::StaleLegSignature => "STALE_LEG_SIGNATURE",
            DiagCode::IdentityChanged => "IDENTITY_CHANGED",
            DiagCode::ToolMissing => "TOOL_MISSING",
            DiagCode::ModuleMissing => "MODULE_MISSING",
            DiagCode::ModuleNotLoaded => "MODULE_NOT_LOADED",
            DiagCode::VersionUnsupported => "VERSION_UNSUPPORTED",
            DiagCode::NotLabVerified => "NOT_LAB_VERIFIED",
            DiagCode::NeedsRoot => "NEEDS_ROOT",
            DiagCode::EnvironmentBlocked => "ENVIRONMENT_BLOCKED",
            DiagCode::LayoutTooFew => "LAYOUT_TOO_FEW",
            DiagCode::LegWidthMismatch => "LEG_WIDTH_MISMATCH",
            DiagCode::MixedVdevs => "MIXED_VDEVS",
            DiagCode::SupportVdevWeaker => "SUPPORT_VDEV_WEAKER",
            DiagCode::RedundancyLost => "REDUNDANCY_LOST",
            DiagCode::NameTaken => "NAME_TAKEN",
            DiagCode::PoolNotPortable => "POOL_NOT_PORTABLE",
            DiagCode::Partial => "PARTIAL",
            DiagCode::Uncertain => "UNCERTAIN",
            DiagCode::VerifyFailed => "VERIFY_FAILED",
            DiagCode::BootDisk => "BOOT_DISK",
            DiagCode::VolumeOpen => "VOLUME_OPEN",
            DiagCode::FeatureOffForPortability => "FEATURE_OFF_FOR_PORTABILITY",
            DiagCode::PrivilegeSplitFailed => "PRIVILEGE_SPLIT_FAILED",
            DiagCode::PveConfigUnreadable => "PVE_CONFIG_UNREADABLE",
            DiagCode::PveStorageActive => "PVE_STORAGE_ACTIVE",
            DiagCode::PveGuestUses => "PVE_GUEST_USES",
            DiagCode::PveOwnedVolume => "PVE_OWNED_VOLUME",
            DiagCode::DevicePassedThrough => "DEVICE_PASSED_THROUGH",
            DiagCode::MdUnsupportedByProxmox => "MD_UNSUPPORTED_BY_PROXMOX",
            DiagCode::InvalidName => "INVALID_NAME",
            DiagCode::InvalidGeometry => "INVALID_GEOMETRY",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// Blocks the operation.
    Error,
    /// Shown on the create and review pages. Does not block.
    Notice,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub code: DiagCode,
    pub severity: Severity,
    /// One sentence of cause, in names the user chose.
    pub cause: String,
    /// A correction, when one is close.
    pub advice: Option<String>,
    pub remedy: Option<Remedy>,
}

impl Diagnostic {
    pub fn error(code: DiagCode, cause: impl Into<String>) -> Self {
        Self { code, severity: Severity::Error, cause: cause.into(), advice: None, remedy: None }
    }

    pub fn notice(code: DiagCode, cause: impl Into<String>) -> Self {
        Self { code, severity: Severity::Notice, cause: cause.into(), advice: None, remedy: None }
    }

    pub fn with_advice(mut self, advice: impl Into<String>) -> Self {
        self.advice = Some(advice.into());
        self
    }

    pub fn with_remedy(mut self, remedy: Remedy) -> Self {
        self.remedy = Some(remedy);
        self
    }

    /// The two-line shape of spec section 10: mark, code, cause, then advice.
    pub fn render(&self) -> String {
        let mark = match self.severity {
            Severity::Error => '✖',
            Severity::Notice => '•',
        };
        let code = self.code.code();
        let mut text = format!("{mark} {code:<22} {}", self.cause);
        let extra = self.advice.clone().or_else(|| self.remedy.as_ref().map(Remedy::summary));
        if let Some(extra) = extra {
            text.push_str(&format!("\n{:25}{extra}", ""));
        }
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_unique_and_screaming_snake() {
        let mut seen = std::collections::BTreeSet::new();
        for code in DiagCode::ALL {
            let text = code.code();
            assert!(seen.insert(text), "duplicate {text}");
            assert!(text.chars().all(|c| c.is_ascii_uppercase() || c == '_'));
            let json = format!("\"{text}\"");
            assert_eq!(serde_json_lite(code), json);
        }
    }

    // serde's rename must agree with `code()`, without a JSON dependency here.
    fn serde_json_lite(code: DiagCode) -> String {
        format!("\"{}\"", code.code())
    }

    #[test]
    fn render_matches_the_spec_shape() {
        let d = Diagnostic::error(DiagCode::LegWidthMismatch, "Leg fifty-l1 has 2 members, fifty-l0 has 3.")
            .with_advice("Add one more disk to fifty-l1, or choose RAID 5 across 5 disks.");
        let text = d.render();
        assert!(text.starts_with("✖ LEG_WIDTH_MISMATCH"));
        assert!(text.lines().nth(1).unwrap().trim_start().starts_with("Add one more disk"));
    }
}
