//! PCI addresses and `/etc/pve/mapping/pci.cfg`. A VM can name a controller
//! directly or through a mapping (S-14). The file layout is the one the
//! stand-in capture shows: a name line, then indented `map key=value,...`
//! lines. It has not been observed on Proxmox VE.
use crate::{NodeName, ParseReason, PveParseError, valid_name};
use std::collections::BTreeMap;

const FILE: &str = "mapping/pci.cfg";

/// Named PCI mappings, already narrowed to this node.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PciMappings {
    by_name: BTreeMap<String, Vec<String>>,
}

impl PciMappings {
    pub fn parse(text: &str, node: &NodeName) -> Result<Self, PveParseError> {
        let mut by_name: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut current: Option<String> = None;
        for (index, raw) in text.lines().enumerate() {
            let err = |reason| PveParseError::new(FILE, index + 1, reason);
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            if !raw.starts_with([' ', '\t']) {
                // Tolerate a `type: name` header as well as a bare name.
                let name = trimmed.rsplit(':').next().unwrap_or(trimmed).trim();
                if !valid_name(name) {
                    return Err(err(ParseReason::InvalidName));
                }
                by_name.entry(name.to_owned()).or_default();
                current = Some(name.to_owned());
                continue;
            }
            let name = current.as_ref().ok_or_else(|| err(ParseReason::PropertyOutsideSection))?;
            let Some(fields) = trimmed.strip_prefix("map").filter(|rest| rest.starts_with(char::is_whitespace)) else {
                continue; // description and other keys are never stored: T-64.
            };
            let mut entry_node = None;
            let mut paths = Vec::new();
            for field in fields.trim().split(',') {
                match field.split_once('=') {
                    Some(("node", value)) => entry_node = Some(value),
                    Some(("path", value)) => paths = Self::addresses(value).map_err(err)?,
                    _ => {}
                }
            }
            if paths.is_empty() {
                return Err(err(ParseReason::MissingKey));
            }
            // An entry without a node cannot be ruled out, so it counts.
            if entry_node.is_none_or(|candidate| node.matches(candidate)) {
                let known = by_name.entry(name.clone()).or_default();
                for path in paths {
                    if !known.contains(&path) {
                        known.push(path);
                    }
                }
            }
        }
        Ok(Self { by_name })
    }

    /// The addresses a mapping gives on this node. `None` when the name is
    /// not in the file at all.
    pub fn resolve(&self, name: &str) -> Option<&[String]> {
        self.by_name.get(name).map(Vec::as_slice)
    }

    /// One or more addresses separated by `;`, each normalized.
    pub(crate) fn addresses(value: &str) -> Result<Vec<String>, ParseReason> {
        value.split(';').map(Self::normalize).collect()
    }

    /// `01:00.0`, `0000:01:00.0`, and `0000:01:00` (every function of the
    /// device) all name the same controller. The result is lower case with
    /// the domain present, so it can be compared with sysfs.
    fn normalize(address: &str) -> Result<String, ParseReason> {
        let hex = |part: &str, len: usize| part.len() == len && part.chars().all(|c| c.is_ascii_hexdigit());
        let (rest, function) = match address.split_once('.') {
            Some((rest, function)) => (rest, Some(function)),
            None => (address, None),
        };
        let parts: Vec<&str> = rest.split(':').collect();
        let (domain, bus, slot) = match parts.as_slice() {
            [bus, slot] => ("0000", *bus, *slot),
            [domain, bus, slot] => (*domain, *bus, *slot),
            _ => return Err(ParseReason::InvalidPciAddress),
        };
        let function_ok = function.is_none_or(|f| f.len() == 1 && f.chars().all(|c| c.is_digit(8)));
        if !(hex(domain, 4) && hex(bus, 2) && hex(slot, 2) && function_ok) {
            return Err(ParseReason::InvalidPciAddress);
        }
        let mut out = format!("{domain}:{bus}:{slot}").to_ascii_lowercase();
        if let Some(function) = function {
            out.push('.');
            out.push_str(function);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_normalized_or_rejected() {
        assert_eq!(PciMappings::addresses("01:00.0;0000:0A:00").unwrap(), ["0000:01:00.0", "0000:0a:00"]);
        for bad in ["", "01", "01:00.9", "zz:00.0", "0000:01:00:00", "01:00.0,x", "0000:01:00.0 "] {
            assert_eq!(PciMappings::addresses(bad), Err(ParseReason::InvalidPciAddress), "{bad:?}");
        }
    }

    #[test]
    fn mappings_are_narrowed_to_the_local_node() {
        let text = "nvme-pass\n\tdescription SECRETDESC\n\tmap id=144d:a80a,node=pve1,path=0000:01:00.0\n\
                    \tmap id=144d:a80a,node=pve2,path=0000:02:00.0\nelsewhere\n\tmap node=pve2,path=0000:03:00.0\n";
        let local = PciMappings::parse(text, &NodeName::Known("pve1".into())).unwrap();
        assert_eq!(local.resolve("nvme-pass").unwrap(), ["0000:01:00.0"]);
        assert!(local.resolve("elsewhere").unwrap().is_empty());
        assert!(local.resolve("missing").is_none());
        assert!(!format!("{local:?}").contains("SECRET"));
        let masked = PciMappings::parse(text, &NodeName::Masked).unwrap();
        assert_eq!(masked.resolve("nvme-pass").unwrap(), ["0000:01:00.0", "0000:02:00.0"]);
    }

    #[test]
    fn malformed_mappings_are_typed_errors() {
        let node = NodeName::Masked;
        let reason = |text| PciMappings::parse(text, &node).unwrap_err().reason;
        assert_eq!(reason("\tmap path=0000:01:00.0\n"), ParseReason::PropertyOutsideSection);
        assert_eq!(reason("a\n\tmap node=x\n"), ParseReason::MissingKey);
        assert_eq!(reason("a\n\tmap path=nonsense\n"), ParseReason::InvalidPciAddress);
        assert_eq!(reason("bad name\n"), ParseReason::InvalidName);
    }
}
