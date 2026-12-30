//! Parsers for what the root reader runs. Output is untrusted data: nothing
//! here panics, and anything unrecognized is an error rather than a guess.
use dockhand_core::ids::ArrayUuid;
use dockhand_core::inventory::{SigKind, SigSource, Signature};
use dockhand_core::rootreq::{ImportablePool, MemberSuperblock};
use std::collections::BTreeMap;

fn key_values(text: &str) -> BTreeMap<&str, &str> {
    text.lines().filter_map(|line| line.split_once('=')).collect()
}

pub struct BlkidProbe;

impl BlkidProbe {
    /// `blkid -p -o export <device>`. Exit 2 means nothing was found, which is
    /// an answer, not an error. These signatures are probed, not reported by udev.
    pub fn parse(exit: Option<i32>, output: &str) -> Result<Vec<Signature>, String> {
        match exit {
            Some(2) => return Ok(Vec::new()),
            Some(0) => {}
            // Ambiguous results, permission errors, and unknown statuses stay distinct.
            Some(8) => return Err("blkid found conflicting signatures (ambiguous)".to_owned()),
            other => return Err(format!("blkid ended with status {other:?}")),
        }
        let fields = key_values(output);
        let Some(kind) = fields.get("TYPE") else {
            // A partition table alone is not a content signature.
            return Ok(Vec::new());
        };
        let kind = match *kind {
            "ext4" => SigKind::Ext4,
            "xfs" => SigKind::Xfs,
            "vfat" => SigKind::Vfat,
            "swap" => SigKind::Swap,
            "linux_raid_member" => SigKind::LinuxRaidMember,
            "zfs_member" => SigKind::ZfsMember,
            "LVM2_member" => SigKind::LvmPv,
            other => SigKind::Other(other.chars().filter(|c| c.is_ascii_graphic()).take(32).collect()),
        };
        let field =
            |key: &str| fields.get(key).map(|v| v.chars().filter(|c| !c.is_control()).take(128).collect::<String>());
        Ok(vec![Signature { kind, uuid: field("UUID"), label: field("LABEL"), source: SigSource::Probed }])
    }
}

pub struct ExamineExport;

impl ExamineExport {
    /// `mdadm --examine --export <device>`. No MD superblock is `None`.
    pub fn parse(exit: Option<i32>, output: &str) -> Result<Option<MemberSuperblock>, String> {
        if output.contains("No md superblock detected") {
            return Ok(None);
        }
        if exit != Some(0) {
            return Err(format!("mdadm --examine ended with status {exit:?}"));
        }
        let fields = key_values(output);
        let Some(uuid) = fields.get("MD_UUID").and_then(|u| ArrayUuid::parse(u)) else {
            return Ok(None);
        };
        // MD_NAME is `host:name`.
        let name = fields.get("MD_NAME").map(|n| n.rsplit(':').next().unwrap_or(n)).unwrap_or_default();
        Ok(Some(MemberSuperblock {
            array_uuid: uuid.as_hex().to_owned(),
            array_name: name.chars().filter(|c| c.is_ascii_graphic()).take(64).collect(),
            level: fields.get("MD_LEVEL").map(|l| (*l).to_owned()).unwrap_or_default(),
            events: fields.get("MD_EVENTS").and_then(|e| e.parse().ok()).ok_or("the superblock has no event count")?,
            slot: None,
        }))
    }
}

pub struct ImportScan;

impl ImportScan {
    /// `zpool import` with no pool named: a scan that imports nothing.
    pub fn parse(exit: Option<i32>, output: &str) -> Result<Vec<ImportablePool>, String> {
        if output.contains("no pools available to import") {
            return Ok(Vec::new());
        }
        if exit != Some(0) {
            return Err(format!("zpool import ended with status {exit:?}"));
        }
        let mut pools: Vec<ImportablePool> = Vec::new();
        for line in output.lines() {
            let Some((key, value)) = line.split_once(':') else { continue };
            let value = value.trim();
            match key.trim() {
                "pool" => pools.push(ImportablePool {
                    name: value.to_owned(),
                    guid: String::new(),
                    state: String::new(),
                    last_host: None,
                }),
                "id" => {
                    // The full unsigned 64-bit range, kept as a string (T-43).
                    let guid: u64 = value.parse().map_err(|_| format!("pool id {value:?} is not a GUID"))?;
                    pools.last_mut().ok_or("an id came before any pool")?.guid = guid.to_string();
                }
                "state" => pools.last_mut().ok_or("a state came before any pool")?.state = value.to_owned(),
                _ => {}
            }
            // "The pool was last accessed by another system." names the host on the next lines.
            if let Some(rest) =
                line.trim().strip_prefix("hostname:").or_else(|| line.trim().strip_prefix("Last accessed by "))
                && let Some(pool) = pools.last_mut()
            {
                pool.last_host = Some(rest.split_whitespace().next().unwrap_or("").to_owned());
            }
        }
        if pools.iter().any(|p| p.guid.is_empty()) {
            return Err("a pool in the scan has no id".to_owned());
        }
        Ok(pools)
    }
}
