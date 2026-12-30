//! The exit status of `mdadm --detail --test` (spec section 9).

/// What `mdadm --detail --test` says about one array through its exit
/// status. For the outer layer of a nested array it is meaningless: the
/// outer RAID 0 exits 0 while a leg has failed and reads return I/O errors.
/// Composite health is `Inventory::array_health`, never this: E-10, DH-9.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetailTestExit {
    /// Exit 0.
    Healthy,
    /// Exit 1: at least one failed device, still usable.
    Degraded,
    /// Exit 2: too many failed devices to be usable.
    Failed,
    /// Exit 4: mdadm could not read the array, which includes a missing
    /// /dev/md name (E-4) and a caller without root (E-14).
    CannotRead,
    /// Any other status. Never assumed healthy.
    Unexpected(i32),
}

impl DetailTestExit {
    pub fn from_status(status: i32) -> DetailTestExit {
        match status {
            0 => DetailTestExit::Healthy,
            1 => DetailTestExit::Degraded,
            2 => DetailTestExit::Failed,
            4 => DetailTestExit::CannotRead,
            other => DetailTestExit::Unexpected(other),
        }
    }
}
