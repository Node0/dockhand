//! `zfs version` and `zpool version`: the tools and the kernel module are
//! versioned separately, and features such as RAIDZ expansion need both (E-12).
use super::error::{ToolReport, ZfsError, ZfsOutput};
use dockhand_core::host::Version;

const OUT: ZfsOutput = ZfsOutput::ZfsVersion;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZfsVersions {
    /// From the `zfs-<version>` line.
    pub tools: Version,
    /// From the `zfs-kmod-<version>` line.
    pub module: Version,
}

impl ZfsVersions {
    /// Parses the two lines `zfs version` and `zpool version` both print.
    pub fn parse(text: &str) -> Result<ZfsVersions, ZfsError> {
        if let Some(report) = ToolReport::detect(text) {
            return Err(ZfsError::Tool(report));
        }
        let mut tools = None;
        let mut module = None;
        for (index, line) in text.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
            let line_text = line.trim();
            // Test the longer prefix first: `zfs-` also starts the module line.
            let (slot, rest) = match (line_text.strip_prefix("zfs-kmod-"), line_text.strip_prefix("zfs-")) {
                (Some(rest), _) => (&mut module, rest),
                (None, Some(rest)) => (&mut tools, rest),
                (None, None) => {
                    return Err(ZfsError::unrecognized(OUT, index + 1, format!("unexpected line {line:?}")));
                }
            };
            let starts_with_digit = rest.starts_with(|c: char| c.is_ascii_digit());
            let version = Version::parse(rest).filter(|_| starts_with_digit);
            *slot =
                Some(version.ok_or_else(|| ZfsError::unrecognized(OUT, index + 1, format!("no version in {line:?}")))?);
        }
        match (tools, module) {
            (Some(tools), Some(module)) => Ok(ZfsVersions { tools, module }),
            (None, _) => Err(ZfsError::unrecognized(OUT, 1, "no `zfs-` line")),
            (_, None) => Err(ZfsError::unrecognized(OUT, 1, "no `zfs-kmod-` line")),
        }
    }

    /// True when both halves are at least the given release.
    pub fn both_at_least(&self, major: u16, minor: u16) -> bool {
        self.tools.at_least(major, minor) && self.module.at_least(major, minor)
    }
}
