//! Provider diagnosis, package manager adapters, grades, and the text of
//! `dockhand doctor`: spec section 6 and the Proxmox VE remedies of section 16.
//!
//! Everything here is read-only. Install commands are display data and are
//! never executed: T-33.
pub mod apt;
pub mod diagnose;
mod doctor;
pub mod facts;
pub mod fake;
mod guidance;
pub mod identity;
pub mod live;

pub use apt::{AptPolicy, DryRun, ENTERPRISE_REPOSITORY_NOTICE, IndexState};
pub use diagnose::{Diagnosis, Personality, PersonalityState};
pub use facts::{
    ChildIdentity, CommandResult, DirEntry, HostFacts, Invoker, KernelModule, KernelRelease, OwnershipQuery, Package,
    Probe, TOOL_DIRS,
};
pub use fake::{FakeHost, RecordedCall};
pub use identity::{Environment, InstalledPackage, OsRelease, OwnerDoubt, PackageManager};
pub use live::LiveHost;
