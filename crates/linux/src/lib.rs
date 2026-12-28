//! sysfs, udev data files, mountinfo, swaps, host identity, low-level probes (spec section 9).
//!
//! Everything here is read-only and works as an ordinary user (E-14). There is
//! no libudev and no libblkid, so the build can stay static (DH-23).
mod host;
mod ident;
mod inventory;
mod md;
mod mounts;
mod root;
mod sysfs;
mod udev;

pub use host::{HostFacts, MdPersonalities, OsRelease};
pub use ident::{AmbiguityReason, DiskFacts, DiskIdentity, IdentityBasis, StablePath, StablePathKind};
pub use inventory::{BlockInventory, DiskEntry, UdevCheck, UdevVerdict};
pub use md::{MdMemberRaw, MdNode, MdRaw};
pub use mounts::{MountRecord, MountTable, SwapKind, SwapRecord, SwapTable};
pub use root::{HostRoot, MemoryRoot, ReadError, SysRoot};
pub use sysfs::{BlockNode, BlockScan, NodeClass, Removable, Rotational};
pub use udev::{DevNum, UdevAgreement, UdevDifference, UdevRecord, UdevSource, UdevadmError};
