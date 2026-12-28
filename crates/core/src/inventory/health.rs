//! Composite health is computed from the leaves, never read from the outer
//! array: DH-9, E-10.
use super::{ArrayState, Inventory, MdArray, MemberState};
use crate::ids::{ArrayUuid, DeviceRef};
use crate::layout::MdLevel;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Health {
    Healthy,
    Degraded,
    Failed,
}

impl Health {
    pub fn label(self) -> &'static str {
        match self {
            Health::Healthy => "healthy",
            Health::Degraded => "DEGRADED",
            Health::Failed => "FAILED",
        }
    }
}

impl MdLevel {
    /// How many lost slots this level survives.
    pub fn tolerated_slots(self, slots: u32) -> u32 {
        match self {
            MdLevel::Linear | MdLevel::Raid0 => 0,
            MdLevel::Raid1 => slots.saturating_sub(1),
            MdLevel::Raid4 | MdLevel::Raid5 => 1,
            MdLevel::Raid6 => 2,
            // The certain number. Native RAID 10 may survive more.
            MdLevel::Raid10(layout) => u32::from(layout.copies).saturating_sub(1),
        }
    }
}

impl Inventory {
    /// The worst consequence of any leaf. The outer RAID 0 of a RAID 50 says
    /// "clean" while a leg is dead and reads return I/O errors: E-10, T-11.
    pub fn array_health(&self, uuid: &ArrayUuid) -> Health {
        self.array(uuid).map_or(Health::Failed, |array| self.health_of(array))
    }

    fn health_of(&self, array: &MdArray) -> Health {
        let mut lost = 0;
        let mut degraded_leg = false;
        for slot in &array.slots {
            let slot_lost = match (&slot.device, slot.state) {
                (None, _) | (_, MemberState::Faulty | MemberState::Missing) => true,
                (_, MemberState::Rebuilding) => true,
                (Some(DeviceRef::Array(leg)), MemberState::InSync) => match self.array_health(leg) {
                    Health::Failed => true,
                    Health::Degraded => {
                        degraded_leg = true;
                        false
                    }
                    Health::Healthy => false,
                },
                (_, MemberState::InSync | MemberState::Spare) => false,
            };
            if slot_lost && slot.state != MemberState::Spare {
                lost += 1;
            }
        }
        let active_slots = array.slots.iter().filter(|s| s.state != MemberState::Spare).count() as u32;
        let tolerated = array.level.tolerated_slots(active_slots);
        if lost > tolerated || matches!(array.state, ArrayState::Failed | ArrayState::Inactive) {
            Health::Failed
        } else if lost > 0 || degraded_leg || array.state == ArrayState::Degraded {
            Health::Degraded
        } else {
            Health::Healthy
        }
    }

    /// Whether failing or removing `member` would lose the array. Dockhand owns
    /// this check, because mdadm 4.2 loses the array while reporting that it
    /// refused: E-18, T-13.
    pub fn failing_would_lose_array(&self, uuid: &ArrayUuid, member: &DeviceRef) -> bool {
        let Some(array) = self.array(uuid) else {
            return true;
        };
        let mut after = array.clone();
        for slot in &mut after.slots {
            if slot.device.as_ref() == Some(member) {
                slot.state = MemberState::Faulty;
            }
        }
        self.health_of(&after) == Health::Failed || self.outer_would_fail(&after)
    }

    /// A leg that fails takes its outer array with it when the outer level
    /// cannot lose a slot.
    fn outer_would_fail(&self, changed: &MdArray) -> bool {
        let as_member = DeviceRef::Array(changed.uuid.clone());
        let Some(outer) = self.array_holding(&as_member) else {
            return false;
        };
        if self.health_of(changed) != Health::Failed {
            return false;
        }
        let mut after = outer.clone();
        for slot in &mut after.slots {
            if slot.device.as_ref() == Some(&as_member) {
                slot.state = MemberState::Faulty;
            }
        }
        self.health_of(&after) == Health::Failed
    }

    /// How many slots are already lost and how many the level tolerates, for
    /// the REDUNDANCY_LOST message.
    pub fn redundancy_margin(&self, uuid: &ArrayUuid) -> Option<(u32, u32)> {
        let array = self.array(uuid)?;
        let lost = array
            .slots
            .iter()
            .filter(|s| matches!(s.state, MemberState::Faulty | MemberState::Missing) || s.device.is_none())
            .count() as u32;
        let active = array.slots.iter().filter(|s| s.state != MemberState::Spare).count() as u32;
        Some((lost, array.level.tolerated_slots(active)))
    }
}
