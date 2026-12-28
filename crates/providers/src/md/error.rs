//! Errors of the MD parsers. Output is untrusted: a parser never panics, it
//! says which of two things went wrong.
use std::fmt;

/// Which input a parser was reading, for error messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MdOutput {
    Mdstat,
    Detail,
    DetailExport,
    Sysfs,
}

impl MdOutput {
    pub fn label(self) -> &'static str {
        match self {
            MdOutput::Mdstat => "/proc/mdstat",
            MdOutput::Detail => "mdadm --detail",
            MdOutput::DetailExport => "mdadm --detail --export",
            MdOutput::Sysfs => "MD sysfs attributes",
        }
    }
}

/// mdadm printed a message where data was expected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MdToolReport {
    /// "must be super-user to perform this action". Installed, but needs
    /// root: not the same as missing (E-14).
    NeedsRoot,
    /// "cannot open /dev/md/name: No such file or directory". The array may
    /// still exist under its kernel node: E-4.
    CannotOpen(String),
    /// "does not appear to be an md device".
    NotAnArray(String),
    /// Any other `mdadm:` message, with its first line.
    Other(String),
}

impl MdToolReport {
    /// Recognizes a message by the first non-empty line. `None` means the
    /// text does not start with an `mdadm:` message.
    pub fn detect(text: &str) -> Option<Self> {
        let first = text.lines().map(str::trim).find(|l| !l.is_empty())?;
        let message = first.strip_prefix("mdadm: ")?;
        Some(if message.starts_with("must be super-user") {
            MdToolReport::NeedsRoot
        } else if message.starts_with("cannot open ") {
            MdToolReport::CannotOpen(message.to_owned())
        } else if message.contains("does not appear to be an md device") {
            MdToolReport::NotAnArray(message.to_owned())
        } else {
            MdToolReport::Other(message.to_owned())
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MdError {
    /// mdadm reported something instead of data.
    Tool(MdToolReport),
    /// The text is not in a format this parser knows. `line` counts from 1,
    /// and is 0 when the fault is not tied to one line.
    Unrecognized { output: MdOutput, line: usize, detail: String },
    /// The input is well formed but lacks a value the result needs.
    Missing { output: MdOutput, field: &'static str },
}

impl MdError {
    pub(super) fn unrecognized(output: MdOutput, line: usize, detail: impl Into<String>) -> Self {
        MdError::Unrecognized { output, line, detail: detail.into() }
    }

    pub(super) fn missing(output: MdOutput, field: &'static str) -> Self {
        MdError::Missing { output, field }
    }
}

impl fmt::Display for MdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MdError::Tool(report) => write!(f, "mdadm reported: {report:?}"),
            MdError::Unrecognized { output, line, detail } => {
                write!(f, "unrecognized {} at line {line}: {detail}", output.label())
            }
            MdError::Missing { output, field } => write!(f, "{} has no {field}", output.label()),
        }
    }
}

impl std::error::Error for MdError {}
