//! Single words shared by the line and JSON adapters.
use super::error::{ZfsError, ZfsOutput};
use dockhand_core::inventory::{LeafState, VdevClass, VdevKind};

pub(super) fn leaf_state(word: &str) -> Option<LeafState> {
    Some(match word {
        "ONLINE" => LeafState::Online,
        "DEGRADED" => LeafState::Degraded,
        "FAULTED" => LeafState::Faulted,
        "OFFLINE" => LeafState::Offline,
        "UNAVAIL" => LeafState::Unavail,
        "REMOVED" => LeafState::Removed,
        "AVAIL" => LeafState::Avail,
        "INUSE" => LeafState::Inuse,
        _ => return None,
    })
}

pub(super) fn require_state(word: &str, output: ZfsOutput, line: usize) -> Result<LeafState, ZfsError> {
    leaf_state(word).ok_or_else(|| ZfsError::unrecognized(output, line, format!("unknown state {word:?}")))
}

/// `-` is how `-H -p` prints "no value". Anything else must be a whole number.
pub(super) fn optional_u64(field: &str, output: ZfsOutput, line: usize) -> Result<Option<u64>, ZfsError> {
    if field == "-" {
        return Ok(None);
    }
    field.parse().map(Some).map_err(|_| ZfsError::unrecognized(output, line, format!("not a number: {field:?}")))
}

/// The group a top-level row belongs to, read from its name. Device paths
/// start with a slash under `-P`, so only bare names are tested.
pub(super) fn vdev_kind(name: &str, class: VdevClass) -> VdevKind {
    // A dRAID distributed spare is named `draid2-0-0` and is a leaf.
    if matches!(class, VdevClass::Cache | VdevClass::Spare) || name.starts_with('/') {
        return VdevKind::Disk;
    }
    let Some((stem, index)) = name.rsplit_once('-') else { return VdevKind::Disk };
    if index.is_empty() || !index.bytes().all(|b| b.is_ascii_digit()) {
        return VdevKind::Disk;
    }
    if stem == "mirror" {
        return VdevKind::Mirror;
    }
    if stem == "raidz" {
        return VdevKind::Raidz(1);
    }
    if let Some(parity) = stem.strip_prefix("raidz").and_then(|p| p.parse().ok()) {
        return VdevKind::Raidz(parity);
    }
    // `draid2:4d:8c:1s-0`: parity, data, children, spares.
    if let Some(parity) =
        stem.strip_prefix("draid").and_then(|rest| rest.split_once(':')).and_then(|(p, _)| p.parse().ok())
    {
        return VdevKind::Draid(parity);
    }
    match stem {
        "replacing" | "spare" | "indirect" => VdevKind::Other(stem.to_owned()),
        _ => VdevKind::Disk,
    }
}
