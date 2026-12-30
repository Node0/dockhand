//! Plain `mdadm --detail` text. It needs root (E-14), so the live inventory
//! reads sysfs instead. This serves the root reader and the lab captures.
use super::error::{MdError, MdOutput, MdToolReport};
use super::level::{MdLevelName, bare_name, raid10_from_detail};
use super::{MemberName, MemberResolver};
use dockhand_core::ids::ArrayUuid;
use dockhand_core::inventory::{ArrayState, MdArray, MdSlot, MemberState};
use dockhand_core::layout::MdLevel;

const OUT: MdOutput = MdOutput::Detail;

/// The state column of the member table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetailMemberState {
    /// `active sync`
    InSync,
    /// `faulty`
    Faulty,
    /// `spare`
    Spare,
    /// `spare rebuilding`
    Rebuilding,
    /// `removed`: the slot is empty and the row names no device.
    Removed,
    /// `journal`: a write journal device, which holds no slot.
    Journal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailMember {
    /// The "Number" column, which /proc/mdstat prints in brackets. `-` is `None`.
    pub number: Option<u32>,
    /// The "RaidDevice" column. `None` for a member that holds no slot, such
    /// as a faulty disk already pushed out of its slot.
    pub slot: Option<u32>,
    pub state: DetailMemberState,
    pub device: Option<String>,
}

/// Whatever `Key : Value` lines and member rows a text contains. Lenient on
/// purpose: it also reads output that was cut down with grep or tail.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DetailFields {
    /// The first line, `/dev/md/name:`, without the colon.
    pub device: Option<String>,
    pairs: Vec<(String, String)>,
    pub members: Vec<DetailMember>,
}

impl DetailFields {
    pub fn parse(text: &str) -> Result<DetailFields, MdError> {
        let mut fields = DetailFields::default();
        let mut in_table = false;
        for (index, line) in text.lines().enumerate() {
            let trimmed = line.trim();
            // An `mdadm:` line can be a warning ahead of real output, so it is
            // skipped here and reported only when nothing else was found.
            if trimmed.is_empty() || trimmed.starts_with("mdadm: ") {
                continue;
            }
            if in_table {
                fields.members.push(DetailMember::parse(trimmed, index + 1)?);
            } else if trimmed.starts_with("Number") && trimmed.ends_with("State") {
                in_table = true;
            } else if let Some((key, value)) = trimmed.split_once(" : ") {
                fields.pairs.push((key.trim().to_owned(), value.trim().to_owned()));
            } else if let Some(device) = trimmed.strip_suffix(':').filter(|d| d.starts_with('/')) {
                fields.device = Some(device.to_owned());
            } else {
                return Err(MdError::unrecognized(OUT, index + 1, format!("unexpected line {line:?}")));
            }
        }
        match MdToolReport::detect(text) {
            Some(report) if fields.pairs.is_empty() && fields.members.is_empty() => Err(MdError::Tool(report)),
            _ => Ok(fields),
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    fn require(&self, key: &'static str) -> Result<&str, MdError> {
        self.get(key).ok_or_else(|| MdError::missing(OUT, key))
    }

    fn bad(key: &str, value: &str) -> MdError {
        MdError::unrecognized(OUT, 0, format!("{key} : {value:?}"))
    }

    fn number(&self, key: &'static str) -> Result<u32, MdError> {
        let value = self.require(key)?;
        value.parse().map_err(|_| Self::bad(key, value))
    }

    /// `Raid Level`, with `Layout` for RAID 10.
    pub fn level(&self) -> Result<MdLevel, MdError> {
        let word = self.require("Raid Level")?;
        let name = MdLevelName::parse(word).ok_or_else(|| Self::bad("Raid Level", word))?;
        let layout = match name {
            MdLevelName::Raid10 => {
                let text = self.require("Layout")?;
                Some(raid10_from_detail(text).ok_or_else(|| Self::bad("Layout", text))?)
            }
            _ => None,
        };
        name.with_layout(layout).ok_or_else(|| MdError::missing(OUT, "Layout"))
    }

    /// `Chunk Size : 64K`, in bytes. Absent for levels that do not stripe.
    pub fn chunk_bytes(&self) -> Result<Option<u64>, MdError> {
        let Some(text) = self.get("Chunk Size") else { return Ok(None) };
        let (digits, unit) = match text.find(|c: char| !c.is_ascii_digit()) {
            Some(at) => text.split_at(at),
            None => (text, ""),
        };
        let scale: u64 = match unit {
            "" => 1,
            "K" => 1 << 10,
            "M" => 1 << 20,
            "G" => 1 << 30,
            _ => return Err(Self::bad("Chunk Size", text)),
        };
        let chunk = digits.parse::<u64>().ok().and_then(|n| n.checked_mul(scale));
        chunk.map(Some).ok_or_else(|| Self::bad("Chunk Size", text))
    }

    /// `Array Size : 326656 (319.00 MiB 334.50 MB)`: the first number, in KiB.
    pub fn array_size_bytes(&self) -> Result<Option<u64>, MdError> {
        let Some(text) = self.get("Array Size") else { return Ok(None) };
        let kib = text.split_whitespace().next().and_then(|n| n.parse::<u64>().ok());
        kib.and_then(|k| k.checked_mul(1024)).map(Some).ok_or_else(|| Self::bad("Array Size", text))
    }

    pub fn consistency_policy(&self) -> Option<&str> {
        self.get("Consistency Policy")
    }
}

impl DetailMember {
    /// `4  252  32  1  spare rebuilding  /dev/vdc` or `-  0  0  1  removed`.
    fn parse(row: &str, number: usize) -> Result<DetailMember, MdError> {
        let bad = || MdError::unrecognized(OUT, number, format!("bad member row {row:?}"));
        let optional = |word: &str| match word {
            "-" => Ok(None),
            digits => digits.parse::<u32>().map(Some).map_err(|_| bad()),
        };
        let words: Vec<&str> = row.split_whitespace().collect();
        let [number_word, _major, _minor, slot_word, rest @ ..] = words.as_slice() else { return Err(bad()) };
        let path_at = rest.iter().position(|w| w.starts_with('/')).unwrap_or(rest.len());
        let (state_words, path_words) = rest.split_at(path_at);
        let has = |word: &str| state_words.contains(&word);
        let state = if has("faulty") {
            DetailMemberState::Faulty
        } else if has("removed") {
            DetailMemberState::Removed
        } else if has("journal") {
            DetailMemberState::Journal
        } else if has("rebuilding") {
            DetailMemberState::Rebuilding
        } else if has("spare") {
            DetailMemberState::Spare
        } else if has("sync") {
            DetailMemberState::InSync
        } else {
            return Err(bad());
        };
        let device = (!path_words.is_empty()).then(|| path_words.join(" "));
        Ok(DetailMember { number: optional(number_word)?, slot: optional(slot_word)?, state, device })
    }
}

/// A complete `mdadm --detail` of one array.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdDetail {
    pub device: Option<String>,
    /// Normalized: mdadm writes colons, sysfs writes dashes (E-14).
    pub uuid: ArrayUuid,
    /// Without the host prefix and the "(local to host ...)" note.
    pub name: Option<String>,
    pub metadata: String,
    pub level: MdLevel,
    pub chunk_bytes: Option<u64>,
    pub consistency_policy: Option<String>,
    pub array_size_bytes: u64,
    pub raid_devices: u32,
    /// What this array says about itself. For the outer layer of a nested
    /// array it stays `Clean` while a leg is dead: E-10.
    pub state: ArrayState,
    /// The `State :` words as printed, such as `clean, degraded`.
    pub state_text: String,
    pub members: Vec<DetailMember>,
}

impl MdDetail {
    pub fn parse(text: &str) -> Result<MdDetail, MdError> {
        Self::from_fields(DetailFields::parse(text)?)
    }

    pub fn from_fields(fields: DetailFields) -> Result<MdDetail, MdError> {
        let uuid_text = fields.require("UUID")?;
        let uuid = ArrayUuid::parse(uuid_text).ok_or_else(|| DetailFields::bad("UUID", uuid_text))?;
        let state_text = fields.require("State")?.to_owned();
        let flags: Vec<&str> = state_text.split(',').map(str::trim).collect();
        let state = if flags.contains(&"FAILED") {
            ArrayState::Failed
        } else if flags.contains(&"inactive") {
            ArrayState::Inactive
        } else if flags.contains(&"degraded") {
            ArrayState::Degraded
        } else if flags.contains(&"read-only") {
            ArrayState::ReadOnly
        } else if flags.contains(&"active") {
            ArrayState::Active
        } else if flags.contains(&"clean") {
            ArrayState::Clean
        } else {
            return Err(DetailFields::bad("State", &state_text));
        };
        // `gpu-lab:fifty  (local to host gpu-lab)`
        let name = fields.get("Name").and_then(|n| n.split_whitespace().next()).map(|n| bare_name(n).to_owned());
        Ok(MdDetail {
            uuid,
            name,
            metadata: fields.require("Version")?.to_owned(),
            level: fields.level()?,
            chunk_bytes: fields.chunk_bytes()?,
            consistency_policy: fields.consistency_policy().map(str::to_owned),
            array_size_bytes: fields.array_size_bytes()?.ok_or_else(|| MdError::missing(OUT, "Array Size"))?,
            raid_devices: fields.number("Raid Devices")?,
            state,
            state_text,
            device: fields.device,
            members: fields.members,
        })
    }

    /// The sysfs word for what the array is doing, from the `State :` words.
    fn sync_action(&self) -> Option<String> {
        let flags = self.state_text.split(',').map(str::trim);
        let mut action = flags.filter_map(|flag| match flag {
            "resyncing" => Some("resync"),
            "recovering" => Some("recover"),
            "reshaping" => Some("reshape"),
            "checking" => Some("check"),
            _ => None,
        });
        // Levels without redundancy have no sync_action in sysfs at all.
        action.next().or(self.level.has_redundancy().then_some("idle")).map(str::to_owned)
    }

    /// The inventory array. `kname` is the kernel node, which this output
    /// does not name. One entry per slot, in slot order, then the spares. A
    /// faulty disk that holds no slot is left out, because its empty slot is
    /// already counted as missing. Journal devices are left out too.
    pub fn to_array(&self, kname: &str, resolver: &dyn MemberResolver) -> MdArray {
        let resolve =
            |member: &DetailMember| member.device.as_deref().and_then(|d| resolver.resolve(MemberName::Path(d)));
        let mut slots: Vec<MdSlot> = (0..self.raid_devices)
            .map(|slot| match self.members.iter().find(|m| m.slot == Some(slot)) {
                Some(member) => {
                    let state = match member.state {
                        DetailMemberState::InSync => MemberState::InSync,
                        DetailMemberState::Faulty => MemberState::Faulty,
                        DetailMemberState::Rebuilding | DetailMemberState::Spare => MemberState::Rebuilding,
                        DetailMemberState::Removed | DetailMemberState::Journal => MemberState::Missing,
                    };
                    let device = if state == MemberState::Missing { None } else { resolve(member) };
                    MdSlot { slot, device, state }
                }
                None => MdSlot { slot, device: None, state: MemberState::Missing },
            })
            .collect();
        let spares = self.members.iter().filter(|m| m.slot.is_none() && m.state == DetailMemberState::Spare);
        for (slot, spare) in (self.raid_devices..).zip(spares) {
            slots.push(MdSlot { slot, device: resolve(spare), state: MemberState::Spare });
        }
        MdArray {
            uuid: self.uuid.clone(),
            kname: kname.to_owned(),
            name: self.name.clone().unwrap_or_else(|| kname.to_owned()),
            level: self.level,
            metadata: self.metadata.clone(),
            chunk_bytes: self.chunk_bytes,
            slots,
            state: self.state,
            size_bytes: self.array_size_bytes,
            // Probing the array's own content is the inventory's job.
            signature: None,
            sync_action: self.sync_action(),
        }
    }
}
