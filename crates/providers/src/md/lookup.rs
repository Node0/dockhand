//! Finding arrays among parsed ones. Always by UUID: a create can return 0
//! before `/dev/md/<name>` exists, and the link may never appear (E-4).
use dockhand_core::ids::{ArrayUuid, DeviceRef};
use dockhand_core::inventory::{MdArray, MemberState};

/// A set of parsed arrays to search.
#[derive(Debug, Clone, Copy)]
pub struct ArrayLookup<'a> {
    pub arrays: &'a [MdArray],
}

/// Whether an array that is already there is the one a step expected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PresentArray {
    /// Same UUID and the same members: udev got there first, and that is
    /// success, even though `mdadm --assemble` then exits 2 (E-6, T-12).
    Accepted,
    /// No array with the expected UUID is up, and the members are free.
    Absent,
    /// No array with the expected UUID is up, but another array holds at
    /// least one of the expected members.
    HeldByOther { uuid: ArrayUuid },
    /// The UUID is up with other members than expected.
    WrongMembers { missing: Vec<DeviceRef>, unexpected: Vec<DeviceRef> },
}

impl<'a> ArrayLookup<'a> {
    pub fn new(arrays: &'a [MdArray]) -> Self {
        Self { arrays }
    }

    /// The array with this UUID, whatever its /dev/md name is and whether or
    /// not that link exists. The caller gets the kernel node from the result: T-10.
    pub fn by_uuid(&self, uuid: &ArrayUuid) -> Option<&'a MdArray> {
        self.arrays.iter().find(|a| &a.uuid == uuid)
    }

    /// Decides whether the array expected under `uuid` is already present
    /// with exactly the `members` expected, in any order. Spares are not
    /// part of the comparison.
    pub fn present(&self, uuid: &ArrayUuid, members: &[DeviceRef]) -> PresentArray {
        let Some(array) = self.by_uuid(uuid) else {
            let holds = |a: &&MdArray| a.slots.iter().any(|s| s.device.as_ref().is_some_and(|d| members.contains(d)));
            return match self.arrays.iter().find(holds) {
                Some(other) => PresentArray::HeldByOther { uuid: other.uuid.clone() },
                None => PresentArray::Absent,
            };
        };
        let found: Vec<&DeviceRef> =
            array.slots.iter().filter(|s| s.state != MemberState::Spare).filter_map(|s| s.device.as_ref()).collect();
        let missing: Vec<DeviceRef> = members.iter().filter(|m| !found.contains(m)).cloned().collect();
        let unexpected: Vec<DeviceRef> = found.into_iter().filter(|f| !members.contains(f)).cloned().collect();
        if missing.is_empty() && unexpected.is_empty() {
            PresentArray::Accepted
        } else {
            PresentArray::WrongMembers { missing, unexpected }
        }
    }
}
