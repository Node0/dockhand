//! Partition geometry. Computed from device geometry with checked integer byte
//! math, converted to logical LBAs only at the boundaries: spec section 4.
use serde::{Deserialize, Serialize};

pub const MIB: u64 = 1024 * 1024;
/// The Linux RAID partition type GUID.
pub const LINUX_RAID_TYPE_GUID: &str = "A19D880F-05FC-4D3B-A006-743F0F84911E";
/// A GPT holds 128 entries of 128 bytes in each of its two copies.
const GPT_ENTRY_ARRAY_BYTES: u64 = 128 * 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskGeometry {
    pub size_bytes: u64,
    pub logical_sector: u32,
    pub physical_sector: u32,
    /// Bytes by which the start of the device is offset from a physical boundary.
    pub alignment_offset: u32,
}

/// An inclusive range of logical sectors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Extent {
    pub first_lba: u64,
    pub last_lba: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GeometryError {
    /// Sector sizes must be powers of two, with physical at least logical.
    BadSectorSize,
    /// The size is not a whole number of logical sectors.
    RaggedSize,
    Overflow,
    /// No aligned extent fits between the two GPT copies.
    TooSmall,
}

impl Extent {
    pub fn sectors(self) -> u64 {
        self.last_lba - self.first_lba + 1
    }

    pub fn bytes(self, logical_sector: u32) -> Option<u64> {
        self.sectors().checked_mul(u64::from(logical_sector))
    }

    pub fn overlaps(self, other: Extent) -> bool {
        self.first_lba <= other.last_lba && other.first_lba <= self.last_lba
    }
}

impl DiskGeometry {
    fn validate(&self) -> Result<(), GeometryError> {
        let (l, p) = (self.logical_sector, self.physical_sector);
        if l < 512 || !l.is_power_of_two() || !p.is_power_of_two() || p < l {
            return Err(GeometryError::BadSectorSize);
        }
        if !self.size_bytes.is_multiple_of(u64::from(l)) {
            return Err(GeometryError::RaggedSize);
        }
        Ok(())
    }

    pub fn total_sectors(&self) -> Result<u64, GeometryError> {
        self.validate()?;
        Ok(self.size_bytes / u64::from(self.logical_sector))
    }

    /// Sectors one copy of the partition entry array occupies: 32 at 512 bytes,
    /// 4 at 4096.
    pub fn entry_array_sectors(&self) -> u64 {
        GPT_ENTRY_ARRAY_BYTES.div_ceil(u64::from(self.logical_sector))
    }

    /// The sectors GPT leaves for partitions, reserving both copies.
    pub fn usable(&self) -> Result<Extent, GeometryError> {
        let total = self.total_sectors()?;
        let entries = self.entry_array_sectors();
        // Protective MBR, primary header, primary entries.
        let first_lba = 2 + entries;
        // Backup entries, then the backup header in the last sector.
        let last_lba = total.checked_sub(2 + entries).ok_or(GeometryError::TooSmall)?;
        if last_lba < first_lba {
            return Err(GeometryError::TooSmall);
        }
        Ok(Extent { first_lba, last_lba })
    }

    /// At least 1 MiB, and never finer than a physical sector.
    pub fn alignment_bytes(&self) -> u64 {
        MIB.max(u64::from(self.physical_sector))
    }

    /// The extent of a "Linux RAID member" spanning the aligned usable region.
    /// One alignment unit stays free at the end, so that a replacement disk a
    /// few sectors smaller can still hold the same partition.
    pub fn raid_member_extent(&self) -> Result<Extent, GeometryError> {
        let usable = self.usable()?;
        let logical = u64::from(self.logical_sector);
        let align = self.alignment_bytes();
        let offset = u64::from(self.alignment_offset) % align;
        let usable_start = usable.first_lba.checked_mul(logical).ok_or(GeometryError::Overflow)?;
        let usable_end = (usable.last_lba + 1).checked_mul(logical).ok_or(GeometryError::Overflow)?;
        // Aligned positions are k * align + offset.
        let up = |bytes: u64| -> Option<u64> {
            let k = bytes.saturating_sub(offset).div_ceil(align);
            k.checked_mul(align)?.checked_add(offset)
        };
        let down = |bytes: u64| -> Option<u64> {
            let k = bytes.checked_sub(offset)? / align;
            k.checked_mul(align)?.checked_add(offset)
        };
        let start = up(usable_start).ok_or(GeometryError::Overflow)?;
        let end = down(usable_end).and_then(|end| end.checked_sub(align)).ok_or(GeometryError::TooSmall)?;
        if end <= start {
            return Err(GeometryError::TooSmall);
        }
        Ok(Extent { first_lba: start / logical, last_lba: end / logical - 1 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NVME: DiskGeometry =
        DiskGeometry { size_bytes: 2_000_398_934_016, logical_sector: 512, physical_sector: 4096, alignment_offset: 0 };

    #[test]
    fn t5_512e_extent_is_aligned_and_inside_both_gpt_copies() {
        let usable = NVME.usable().unwrap();
        assert_eq!((usable.first_lba, usable.last_lba), (34, 3_907_029_134));
        let extent = NVME.raid_member_extent().unwrap();
        assert_eq!((extent.first_lba, extent.last_lba), (2_048, 3_907_026_943));
        assert_eq!(extent.first_lba * 512 % MIB, 0);
        assert_eq!((extent.last_lba + 1) * 512 % MIB, 0);
    }

    #[test]
    fn t5_4kn_extent_uses_four_entry_sectors() {
        let disk = DiskGeometry { logical_sector: 4096, physical_sector: 4096, ..NVME };
        assert_eq!(disk.entry_array_sectors(), 4);
        let usable = disk.usable().unwrap();
        assert_eq!(usable.first_lba, 6);
        let extent = disk.raid_member_extent().unwrap();
        assert_eq!(extent.first_lba, 256); // 1 MiB in 4096-byte sectors
        assert!(extent.last_lba <= usable.last_lba);
        assert_eq!((extent.last_lba + 1) * 4096 % MIB, 0);
    }

    #[test]
    fn t5_alignment_offset_shifts_the_start() {
        let disk = DiskGeometry { alignment_offset: 3584, ..NVME };
        let extent = disk.raid_member_extent().unwrap();
        assert_eq!((extent.first_lba * 512 - 3584) % MIB, 0);
        assert!(extent.first_lba >= disk.usable().unwrap().first_lba);
    }

    #[test]
    fn t5_bad_and_overflowing_geometry_is_refused() {
        let ragged = DiskGeometry { size_bytes: 1_000_001, ..NVME };
        assert_eq!(ragged.usable(), Err(GeometryError::RaggedSize));
        let odd = DiskGeometry { logical_sector: 520, ..NVME };
        assert_eq!(odd.usable(), Err(GeometryError::BadSectorSize));
        let swapped = DiskGeometry { logical_sector: 4096, physical_sector: 512, ..NVME };
        assert_eq!(swapped.usable(), Err(GeometryError::BadSectorSize));
        let tiny = DiskGeometry { size_bytes: 2 * MIB, ..NVME };
        assert_eq!(tiny.raid_member_extent(), Err(GeometryError::TooSmall));
        let huge = DiskGeometry { size_bytes: u64::MAX - 511, ..NVME };
        assert!(huge.raid_member_extent().is_ok(), "the largest 512-byte disk must not overflow");
    }

    #[test]
    fn t5_overlap_is_detected_on_inclusive_bounds() {
        let a = Extent { first_lba: 2048, last_lba: 4095 };
        assert!(a.overlaps(Extent { first_lba: 4095, last_lba: 8191 }));
        assert!(!a.overlaps(Extent { first_lba: 4096, last_lba: 8191 }));
        assert_eq!(a.sectors(), 2048);
    }
}
