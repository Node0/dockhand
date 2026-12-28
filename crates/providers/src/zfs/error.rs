//! Errors of the ZFS adapters. Output is untrusted: a parser never panics, it
//! says which of two things went wrong.
use std::fmt;

/// Which captured output a parser was reading, for error messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZfsOutput {
    ZpoolStatus,
    ZpoolList,
    ZpoolGet,
    ZfsList,
    ZfsVersion,
    Json,
}

impl ZfsOutput {
    pub fn label(self) -> &'static str {
        match self {
            ZfsOutput::ZpoolStatus => "zpool status",
            ZfsOutput::ZpoolList => "zpool list",
            ZfsOutput::ZpoolGet => "zpool get",
            ZfsOutput::ZfsList => "zfs list",
            ZfsOutput::ZfsVersion => "zfs version",
            ZfsOutput::Json => "JSON output",
        }
    }
}

/// The tool printed a message where data was expected. Some of these arrive
/// with exit 0, so the text decides, never the exit status alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolReport {
    /// "no pools available", printed with exit 0.
    NoPools,
    /// "no datasets available", printed with exit 0.
    NoDatasets,
    /// `zpool status -x` found nothing wrong and printed no table.
    AllHealthy,
    /// The kernel module is not loaded. Whether it can be is another question: E-16.
    ModulesNotLoaded,
    /// `-j` refused with "invalid option 'j'" and exit 2, as on both LTS releases: E-20.
    JsonUnsupported,
    PermissionDenied,
    /// "cannot open 'name': no such pool" and its dataset form.
    NoSuchObject(String),
    /// Any other "cannot ..." or usage message, with its first line.
    Other(String),
}

impl ToolReport {
    /// Recognizes a message by its first non-empty line. `None` means the
    /// text does not start with a known message and should be parsed as data.
    pub fn detect(text: &str) -> Option<Self> {
        let first = text.lines().map(str::trim).find(|l| !l.is_empty())?;
        let lower = first.to_ascii_lowercase();
        if lower.starts_with("no pools available") {
            Some(ToolReport::NoPools)
        } else if lower.starts_with("no datasets available") {
            Some(ToolReport::NoDatasets)
        } else if lower == "all pools are healthy" || (lower.starts_with("pool '") && lower.ends_with("is healthy")) {
            Some(ToolReport::AllHealthy)
        } else if lower.starts_with("the zfs modules are not loaded")
            || lower.starts_with("the zfs modules cannot be auto-loaded")
        {
            Some(ToolReport::ModulesNotLoaded)
        } else if lower.starts_with("invalid option 'j'") {
            Some(ToolReport::JsonUnsupported)
        } else if lower.starts_with("permission denied")
            || (lower.starts_with("cannot ") && lower.ends_with("permission denied"))
        {
            Some(ToolReport::PermissionDenied)
        } else if lower.starts_with("cannot open")
            && (lower.ends_with("no such pool") || lower.ends_with("does not exist"))
        {
            Some(ToolReport::NoSuchObject(first.to_owned()))
        } else if lower.starts_with("cannot ") || lower.starts_with("invalid option") || lower.starts_with("usage:") {
            Some(ToolReport::Other(first.to_owned()))
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ZfsError {
    /// The tool reported something instead of data.
    Tool(ToolReport),
    /// The text is not in a format this adapter knows. `line` counts from 1,
    /// and is 0 when the fault is not tied to one line.
    Unrecognized { output: ZfsOutput, line: usize, detail: String },
    /// A pool cannot be assembled because one input did not carry a fact.
    MissingFact { pool: String, fact: &'static str },
}

impl ZfsError {
    pub(super) fn unrecognized(output: ZfsOutput, line: usize, detail: impl Into<String>) -> Self {
        ZfsError::Unrecognized { output, line, detail: detail.into() }
    }
}

impl fmt::Display for ZfsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ZfsError::Tool(report) => write!(f, "the ZFS tool reported: {report:?}"),
            ZfsError::Unrecognized { output, line, detail } => {
                write!(f, "unrecognized {} at line {line}: {detail}", output.label())
            }
            ZfsError::MissingFact { pool, fact } => write!(f, "pool {pool}: no {fact} in the parsed output"),
        }
    }
}

impl std::error::Error for ZfsError {}
