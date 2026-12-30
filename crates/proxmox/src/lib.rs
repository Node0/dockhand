//! Proxmox VE storage and guest configuration parsers (spec section 16).
//!
//! Text in, typed values out. The root reader reads the files and hands their
//! contents to this crate, which never opens a file and never starts a
//! process: asking Proxmox for status can import a pool (S-7), and
//! `/etc/pve/priv` is never opened (section 9). T-66 checks both structurally.
//!
//! Every file format here was read in Proxmox source (S-n) or learned from the
//! stand-in capture, which is Ubuntu with an invented `/etc/pve`. Neither is
//! an observation of Proxmox VE, so nothing in this crate is verified until a
//! real capture arrives in `fixtures/proxmox-ve-9.3/` (T-65).
//!
//! Input is untrusted. A recognized key with a value that cannot be understood
//! is a typed error, never a guess and never a panic, and the caller turns it
//! into `PveUnreadable::ParseError`, which blocks every write (DH-17).

mod capture;
mod guest;
mod mapping;
mod storage;
mod view;

pub use capture::{CaptureCommand, CaptureLog, ConfigCapture};
pub use guest::{GuestConfig, GuestRefs};
pub use mapping::PciMappings;
pub use storage::StorageCfg;
pub use view::{BootUuids, ClusterFs, FileRead, GuestFile, ProductEvidence, PveEvidence};

use std::fmt;

/// Why a line was rejected. Deliberately carries no text from the file: the
/// error crosses the root reader's socket inside `PveUnreadable::ParseError`,
/// and a rejected line may hold a guest name or a credential (T-64).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseReason {
    /// A property line before any section header.
    PropertyOutsideSection,
    /// Neither a header, a property, a comment, nor blank.
    UnrecognizedLine,
    /// A storage or mapping name with characters Proxmox does not allow.
    InvalidName,
    /// A key Dockhand relies on appears twice in one section.
    DuplicateKey,
    /// `zfspool` without `pool`, `dir` without `path`, and so on.
    MissingKey,
    /// A recognized key whose value has the wrong shape.
    InvalidValue,
    /// A value with a control character, which could corrupt a terminal.
    ControlCharacter,
    InvalidPciAddress,
    /// `hostpciN: mapping=<name>` with no such name in `mapping/pci.cfg`.
    UnknownPciMapping,
    InvalidBootUuid,
    /// A capture block that never reached its `[exit N]` line.
    UnterminatedCapture,
    /// A capture section name that is not one the capture script writes.
    UnknownCaptureSection,
    /// A guest file was listed but gone when read.
    FileVanished,
}

/// Which file, which line, and why. Lines count from 1. Line 0 means the file
/// as a whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PveParseError {
    pub file: String,
    pub line: usize,
    pub reason: ParseReason,
}

impl PveParseError {
    pub(crate) fn new(file: &str, line: usize, reason: ParseReason) -> Self {
        Self { file: file.to_owned(), line, reason }
    }
}

impl fmt::Display for PveParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} line {}: {:?}", self.file, self.line, self.reason)
    }
}

impl std::error::Error for PveParseError {}

/// The name of this cluster node, used for `nodes` restrictions and PCI
/// mappings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NodeName {
    Known(String),
    /// The capture script replaces node names. Every entry then counts as
    /// local, because doubt resolves toward the stricter rule (section 16).
    Masked,
}

impl NodeName {
    pub fn matches(&self, candidate: &str) -> bool {
        match self {
            NodeName::Known(name) => name == candidate,
            NodeName::Masked => true,
        }
    }
}

/// Stored values reach a terminal and a displayed command line, so they must
/// be printable.
pub(crate) fn printable(value: &str) -> bool {
    !value.is_empty() && !value.chars().any(char::is_control)
}

/// Storage and mapping identifiers: letters, digits, `.`, `_`, `-`.
pub(crate) fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}
