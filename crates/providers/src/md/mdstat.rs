//! `/proc/mdstat`, readable without root (E-14).
use super::error::{MdError, MdOutput};
use super::level::{MdLevelName, raid10_from_mdstat};
use dockhand_core::layout::Raid10Layout;

const OUT: MdOutput = MdOutput::Mdstat;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mdstat {
    /// The loaded personalities, such as `raid1`, without the brackets.
    pub personalities: Vec<String>,
    pub arrays: Vec<MdstatArray>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MdActivity {
    Active,
    /// Assembled but not started. No level is printed.
    Inactive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MdstatAccess {
    ReadWrite,
    ReadOnly,
    /// Read-only until the first write.
    AutoReadOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MdstatFlag {
    /// `(F)`
    Faulty,
    /// `(S)`
    Spare,
    /// `(W)`
    WriteMostly,
    /// `(J)`
    Journal,
    /// `(R)`
    Replacement,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdstatMember {
    pub kname: String,
    /// The number in brackets. It is the member's device number, the
    /// "Number" column of `mdadm --detail`, and NOT its slot: after a
    /// replacement `vdg[3]` sits in slot 2 of a three-disk array. Slots come
    /// from sysfs `rdN` or from the "RaidDevice" column.
    pub number: u32,
    pub flags: Vec<MdstatFlag>,
}

impl MdstatMember {
    pub fn has(&self, flag: MdstatFlag) -> bool {
        self.flags.contains(&flag)
    }
}

/// One position of the `[UU_]` map, in slot order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotMark {
    Up,
    Down,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncKind {
    Resync,
    Recovery,
    Reshape,
    Check,
    Repair,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncStage {
    /// Progress in tenths of a percent, and in 1 KiB blocks done of total.
    Running { permille: u16, done_blocks: u64, total_blocks: u64 },
    /// Waiting for another array that shares a device.
    Delayed,
    /// Waiting for the array to become writable.
    Pending,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyncProgress {
    pub kind: SyncKind,
    pub stage: SyncStage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdstatArray {
    /// The kernel node, such as `md127`. mdstat never shows the /dev/md name.
    pub kname: String,
    pub activity: MdActivity,
    pub access: MdstatAccess,
    /// `None` for an inactive array.
    pub level: Option<MdLevelName>,
    pub raid10_layout: Option<Raid10Layout>,
    pub members: Vec<MdstatMember>,
    /// Size in 1 KiB blocks.
    pub blocks: Option<u64>,
    pub metadata: Option<String>,
    pub chunk_bytes: Option<u64>,
    /// `[n/m]`: slots the array has, and how many are working.
    pub raid_disks: Option<u32>,
    pub working_disks: Option<u32>,
    /// `[UU_]`, absent for levels without redundancy.
    pub slot_map: Vec<SlotMark>,
    pub sync: Option<SyncProgress>,
}

impl Mdstat {
    pub fn parse(text: &str) -> Result<Mdstat, MdError> {
        let mut lines = text.lines().enumerate().map(|(index, line)| (index + 1, line));
        // A capture can carry other output before the file's first line.
        let personalities = lines
            .find_map(|(_, line)| line.strip_prefix("Personalities :"))
            .ok_or_else(|| MdError::unrecognized(OUT, 1, "no `Personalities :` line"))?
            .split_whitespace()
            .map(|word| word.trim_matches(['[', ']']).to_owned())
            .collect();
        let mut arrays: Vec<MdstatArray> = Vec::new();
        for (number, line) in lines {
            if line.starts_with("unused devices:") {
                break;
            }
            if line.trim().is_empty() {
                continue;
            }
            if !line.starts_with([' ', '\t']) {
                arrays.push(MdstatArray::parse_head(line, number)?);
                continue;
            }
            let array = arrays.last_mut().ok_or_else(|| MdError::unrecognized(OUT, number, "detail before array"))?;
            array.read_detail_line(line.trim(), number)?;
        }
        Ok(Mdstat { personalities, arrays })
    }

    pub fn array(&self, kname: &str) -> Option<&MdstatArray> {
        self.arrays.iter().find(|a| a.kname == kname)
    }
}

impl MdstatArray {
    /// `md127 : active raid5 vdb[0](F) vdd[3] vdc[1]`
    fn parse_head(line: &str, number: usize) -> Result<MdstatArray, MdError> {
        let bad = |detail: &str| MdError::unrecognized(OUT, number, format!("{detail}: {line:?}"));
        let (kname, rest) = line.split_once(" : ").ok_or_else(|| bad("not an array line"))?;
        let mut words = rest.split_whitespace().peekable();
        let activity = match words.next() {
            Some("active") => MdActivity::Active,
            Some("inactive") => MdActivity::Inactive,
            _ => return Err(bad("unknown activity")),
        };
        let access = match words.peek().copied() {
            Some("(read-only)") => MdstatAccess::ReadOnly,
            Some("(auto-read-only)") => MdstatAccess::AutoReadOnly,
            _ => MdstatAccess::ReadWrite,
        };
        if access != MdstatAccess::ReadWrite {
            words.next();
        }
        // A member always has a bracket. A word without one is the level.
        let level = match words.next_if(|word| !word.contains('[')) {
            Some(word) => Some(MdLevelName::parse(word).ok_or_else(|| bad("unknown level"))?),
            None => None,
        };
        let members =
            words.map(|word| MdstatMember::parse(word).ok_or_else(|| bad("bad member"))).collect::<Result<_, _>>()?;
        Ok(MdstatArray {
            kname: kname.trim().to_owned(),
            activity,
            access,
            level,
            raid10_layout: None,
            members,
            blocks: None,
            metadata: None,
            chunk_bytes: None,
            raid_disks: None,
            working_disks: None,
            slot_map: Vec::new(),
            sync: None,
        })
    }

    fn read_detail_line(&mut self, line: &str, number: usize) -> Result<(), MdError> {
        let words: Vec<&str> = line.split_whitespace().collect();
        if let [blocks, "blocks", rest @ ..] = words.as_slice() {
            let blocks =
                blocks.parse().map_err(|_| MdError::unrecognized(OUT, number, format!("bad size: {line:?}")))?;
            self.blocks = Some(blocks);
            self.read_size_words(rest);
        } else if let Some(sync) = SyncProgress::parse(&words) {
            self.sync = Some(sync);
        }
        // Other lines, such as `bitmap:`, carry nothing the inventory uses.
        Ok(())
    }

    /// `super 1.2 level 5, 64k chunk, algorithm 2 [3/2] [_UU]`
    fn read_size_words(&mut self, words: &[&str]) {
        for (index, word) in words.iter().enumerate() {
            let next = words.get(index + 1).copied().unwrap_or("");
            if *word == "super" {
                self.metadata = Some(next.to_owned());
            } else if next.starts_with("chunk") {
                let kib = word.trim_end_matches(['k', 'K']).parse::<u64>().ok();
                self.chunk_bytes = kib.and_then(|k| k.checked_mul(1024));
            } else if next.ends_with("-copies") || next.ends_with("-copies,") {
                self.raid10_layout = raid10_from_mdstat(word, next);
            } else if let Some(inner) = word.strip_prefix('[').and_then(|w| w.strip_suffix(']')) {
                if let Some((total, working)) = inner.split_once('/') {
                    self.raid_disks = total.parse().ok();
                    self.working_disks = working.parse().ok();
                } else if !inner.is_empty() && inner.bytes().all(|b| matches!(b, b'U' | b'_')) {
                    self.slot_map =
                        inner.bytes().map(|b| if b == b'U' { SlotMark::Up } else { SlotMark::Down }).collect();
                }
            }
        }
    }
}

impl MdstatMember {
    /// `vdb[0](F)`
    fn parse(word: &str) -> Option<MdstatMember> {
        let (kname, rest) = word.split_once('[')?;
        let (number, mut flags_text) = rest.split_once(']')?;
        let mut flags = Vec::new();
        while let Some(rest) = flags_text.strip_prefix('(') {
            let (flag, after) = rest.split_once(')')?;
            flags.push(match flag {
                "F" => MdstatFlag::Faulty,
                "S" => MdstatFlag::Spare,
                "W" => MdstatFlag::WriteMostly,
                "J" => MdstatFlag::Journal,
                "R" => MdstatFlag::Replacement,
                _ => return None,
            });
            flags_text = after;
        }
        (!kname.is_empty() && flags_text.is_empty()).then(|| number.parse().ok()).flatten().map(|number| MdstatMember {
            kname: kname.to_owned(),
            number,
            flags,
        })
    }
}

impl SyncProgress {
    /// `[====>....]  resync = 44.9% (147328/326656) finish=0.0min speed=147328K/sec`
    /// or `resync=DELAYED`.
    fn parse(words: &[&str]) -> Option<SyncProgress> {
        let kind = |word: &str| {
            Some(match word {
                "resync" => SyncKind::Resync,
                "recovery" => SyncKind::Recovery,
                "reshape" => SyncKind::Reshape,
                "check" => SyncKind::Check,
                "repair" => SyncKind::Repair,
                _ => return None,
            })
        };
        match words {
            [waiting] => {
                let (name, stage) = waiting.split_once('=')?;
                let stage = match stage {
                    "DELAYED" => SyncStage::Delayed,
                    "PENDING" => SyncStage::Pending,
                    _ => return None,
                };
                Some(SyncProgress { kind: kind(name)?, stage })
            }
            [bar, name, "=", percent, counts, ..] if bar.starts_with('[') => {
                let (whole, tenth) = percent.strip_suffix('%')?.split_once('.')?;
                let permille = whole.parse::<u16>().ok()?.checked_mul(10)?.checked_add(tenth.parse().ok()?)?;
                let (done, total) = counts.strip_prefix('(')?.strip_suffix(')')?.split_once('/')?;
                let stage =
                    SyncStage::Running { permille, done_blocks: done.parse().ok()?, total_blocks: total.parse().ok()? };
                Some(SyncProgress { kind: kind(name)?, stage })
            }
            _ => None,
        }
    }
}
