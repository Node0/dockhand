//! Linux MD: parsers for sysfs, /proc/mdstat, and mdadm output.
//!
//! Pure parsers: text in, typed values out. Nothing here runs a command or
//! opens a file. An ordinary user can read sysfs and /proc/mdstat but not
//! `mdadm --detail` (E-14), so the sysfs path is the one the live inventory
//! uses, and the mdadm parsers serve the root reader and the fixtures.
mod detail;
mod error;
mod export;
mod level;
mod lookup;
mod mdstat;
mod sysfs;
mod test_exit;

pub use detail::{DetailFields, DetailMember, DetailMemberState, MdDetail};
pub use error::{MdError, MdOutput, MdToolReport};
pub use export::{ExportMember, ExportRole, MdExport};
pub use level::MdLevelName;
pub use lookup::{ArrayLookup, PresentArray};
pub use mdstat::{MdActivity, MdstatAccess, MdstatArray, MdstatFlag, MdstatMember, SlotMark, SyncKind, SyncProgress};
pub use mdstat::{Mdstat, SyncStage};
pub use sysfs::{SysfsMd, SysfsMemberState, SysfsRdLink};
pub use test_exit::DetailTestExit;

use dockhand_core::ids::DeviceRef;

/// How a parser names an array member, before the inventory knows which
/// device that is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberName<'a> {
    /// A kernel name from sysfs, such as `vdb` or `md126`.
    Kernel(&'a str),
    /// A path as mdadm printed it, such as `/dev/vdb` or `/dev/md/fifty-l0`.
    Path(&'a str),
}

/// Turns a member name into an inventory identity. The inventory implements
/// this, because only it knows the disks. A member that cannot be resolved
/// leaves its slot without a device, which health counts as lost.
pub trait MemberResolver {
    fn resolve(&self, member: MemberName<'_>) -> Option<DeviceRef>;
}

impl<F: Fn(MemberName<'_>) -> Option<DeviceRef>> MemberResolver for F {
    fn resolve(&self, member: MemberName<'_>) -> Option<DeviceRef> {
        self(member)
    }
}
