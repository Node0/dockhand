//! `mdadm --detail --export`: KEY=VALUE lines. udev stores the same keys, so
//! `udevadm info -q property` output parses here too, without root (E-14).
use super::error::{MdError, MdOutput, MdToolReport};
use super::level::{MdLevelName, bare_name};
use dockhand_core::ids::ArrayUuid;

const OUT: MdOutput = MdOutput::DetailExport;

/// The role a member has, from `MD_DEVICE_<dev>_ROLE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportRole {
    Slot(u32),
    Spare,
    Journal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportMember {
    pub role: ExportRole,
    /// The path mdadm chose to print. It can be a /dev/md name link.
    pub device: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdExport {
    /// Normalized: mdadm writes colons, sysfs writes dashes (E-14).
    pub uuid: ArrayUuid,
    /// The layout of a RAID 10 is not in this output.
    pub level: MdLevelName,
    /// Slots the array has, from `MD_DEVICES`.
    pub raid_devices: u32,
    pub metadata: Option<String>,
    /// `MD_DEVNAME`: the name under /dev/md. The link itself may be absent: E-4.
    pub devname: Option<String>,
    /// `MD_NAME` without the host prefix.
    pub name: Option<String>,
    /// Members in slot order, then spares. Empty in udev's copy, which has none.
    pub members: Vec<ExportMember>,
}

impl MdExport {
    pub fn parse(text: &str) -> Result<MdExport, MdError> {
        let (mut uuid, mut level, mut raid_devices) = (None, None, None);
        let (mut metadata, mut devname, mut name) = (None, None, None);
        // Keyed by the device part of `MD_DEVICE_<dev>_ROLE` and `_DEV`.
        let mut drafts: Vec<(&str, Option<ExportRole>, Option<&str>)> = Vec::new();
        // An `mdadm:` line can be a warning ahead of real output, so it is
        // skipped here and reported only when nothing else was found.
        let data = |line: &str| !line.trim().is_empty() && !line.starts_with("mdadm: ");
        for (index, line) in text.lines().enumerate().filter(|(_, l)| data(l)) {
            let number = index + 1;
            let bad = |what: &str| MdError::unrecognized(OUT, number, format!("{what}: {line:?}"));
            let (key, value) = line.split_once('=').ok_or_else(|| bad("not KEY=VALUE"))?;
            match key {
                "MD_UUID" => uuid = Some(ArrayUuid::parse(value).ok_or_else(|| bad("bad UUID"))?),
                "MD_LEVEL" => level = Some(MdLevelName::parse(value).ok_or_else(|| bad("unknown level"))?),
                "MD_DEVICES" => raid_devices = Some(value.parse().map_err(|_| bad("bad device count"))?),
                "MD_METADATA" => metadata = Some(value.to_owned()),
                "MD_DEVNAME" => devname = Some(value.to_owned()),
                "MD_NAME" => name = Some(bare_name(value).to_owned()),
                _ => {
                    let Some(device_key) = key.strip_prefix("MD_DEVICE_") else { continue };
                    let (device, is_role) = match (device_key.strip_suffix("_ROLE"), device_key.strip_suffix("_DEV")) {
                        (Some(device), _) => (device, true),
                        (_, Some(device)) => (device, false),
                        _ => continue,
                    };
                    let at = drafts.iter().position(|d| d.0 == device).unwrap_or_else(|| {
                        drafts.push((device, None, None));
                        drafts.len() - 1
                    });
                    if is_role {
                        drafts[at].1 = Some(match value {
                            "spare" => ExportRole::Spare,
                            "journal" => ExportRole::Journal,
                            slot => ExportRole::Slot(slot.parse().map_err(|_| bad("bad role"))?),
                        });
                    } else {
                        drafts[at].2 = Some(value);
                    }
                }
            }
        }
        if let (None, Some(report)) = (&uuid, MdToolReport::detect(text)) {
            return Err(MdError::Tool(report));
        }
        let mut members = Vec::new();
        for (_, role, device) in drafts {
            let role = role.ok_or_else(|| MdError::missing(OUT, "MD_DEVICE_*_ROLE"))?;
            let device = device.ok_or_else(|| MdError::missing(OUT, "MD_DEVICE_*_DEV"))?.to_owned();
            members.push(ExportMember { role, device });
        }
        // mdadm prints members in no useful order. Slot order is what was reviewed.
        members.sort_by_key(|m| match m.role {
            ExportRole::Slot(slot) => (0, slot),
            ExportRole::Spare => (1, 0),
            ExportRole::Journal => (2, 0),
        });
        Ok(MdExport {
            uuid: uuid.ok_or_else(|| MdError::missing(OUT, "MD_UUID"))?,
            level: level.ok_or_else(|| MdError::missing(OUT, "MD_LEVEL"))?,
            raid_devices: raid_devices.ok_or_else(|| MdError::missing(OUT, "MD_DEVICES"))?,
            metadata,
            devname,
            name,
            members,
        })
    }

    /// The device in a slot, when it is present.
    pub fn slot(&self, slot: u32) -> Option<&ExportMember> {
        self.members.iter().find(|m| m.role == ExportRole::Slot(slot))
    }
}
