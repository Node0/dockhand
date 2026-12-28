//! MD planning: flat and nested creates, and the redundancy check.
use super::{check_name, fingerprints, provider_needs, short_bytes};
use crate::catalog::{MdOp, OpId};
use crate::diagnostic::{DiagCode, Diagnostic};
use crate::ids::{ArrayUuid, DeviceRef, StableId};
use crate::inventory::{Inventory, PartType, SigKind};
use crate::layout::{Consistency, MdArraySpec, MdLevel, MdNode, Survival};
use crate::plan::{Acknowledgement, Action, Plan, PlanDevice, PlanOutcome, Step};
use crate::provider::Provider;
use crate::remedy::{Manager, Predicate, Remedy};

/// The notice shown on the create and review pages on Proxmox VE: DH-22, S-15.
pub const PROXMOX_MD_NOTICE: &str = "Proxmox VE does not support Linux software RAID. It will not monitor this array, \
and its documentation warns that some programs, including virtual machines, can make a redundant array inconsistent. \
Keep VM disks off redundant MD arrays.";

pub(super) fn create(inventory: &Inventory, spec: &MdArraySpec) -> PlanOutcome {
    if let Some(needs) = provider_needs(inventory, Provider::Mdadm) {
        return needs;
    }
    let mut problems = structure_problems(inventory, spec);
    let members: Vec<DeviceRef> = spec.leaf_members().into_iter().cloned().collect();

    // Whole disks are not MD members: partitions protect against tools that
    // treat an unpartitioned disk as empty (open decision 1). A blank disk is
    // a handoff to the Partition Manager, not an error.
    let whole_disks: Vec<StableId> =
        members.iter().filter(|m| matches!(m, DeviceRef::Disk(_))).cloned().map(StableId::Device).collect();
    if !whole_disks.is_empty() && problems.is_empty() {
        let blocked: Vec<Diagnostic> = members
            .iter()
            .filter_map(|m| match m {
                DeviceRef::Disk(disk) => Some(inventory.disk_blockers(disk)),
                _ => None,
            })
            .flatten()
            .collect();
        if !blocked.is_empty() {
            return PlanOutcome::Blocked { diagnostics: blocked };
        }
        return PlanOutcome::Needs {
            because: "MD members must be Linux RAID partitions, and these disks have none yet.".to_owned(),
            remedies: vec![Remedy::GoTo {
                manager: Manager::Partition,
                predicate: Predicate::VerifiedLinuxRaidPartitions,
                targets: whole_disks,
            }],
        };
    }
    for member in &members {
        problems.extend(member_problems(inventory, member));
    }
    problems.extend(pairing_problems(inventory, &members));
    if !problems.is_empty() {
        return PlanOutcome::Blocked { diagnostics: problems };
    }

    let legs = spec.legs();
    let mut steps = Vec::new();
    for (index, leg) in legs.iter().enumerate() {
        steps.push(create_step(inventory, leg, Some((index, legs.len())), None));
    }
    steps.push(create_step(inventory, spec, None, legs.first().copied()));

    let Survival { guaranteed, best_case } = spec.shape().claimed();
    let disks = members.len();
    let title = format!(
        "create {} \"{}\"  {disks} {}",
        spec_label(spec),
        spec.name,
        if spec.is_nested() { "disks" } else { "members" }
    );
    let mut notices = Vec::new();
    if inventory.host.product.is_proxmox() {
        notices.push(Diagnostic::notice(DiagCode::MdUnsupportedByProxmox, PROXMOX_MD_NOTICE));
    }
    let mut acknowledgements = Vec::new();
    if guaranteed == 0 {
        // Never suggest parity or spares for RAID 0. Require the acknowledgement.
        acknowledgements.push(Acknowledgement {
            key: "no_redundancy",
            text: format!("Losing one member destroys array \"{}\". Use it for replaceable data only.", spec.name),
        });
    }
    PlanOutcome::Ready(Box::new(Plan {
        title,
        summary: Some(survival_summary(spec, guaranteed, best_case)),
        generation: inventory.generation,
        steps,
        notices,
        acknowledgements,
        afterward: Vec::new(),
        fingerprints: fingerprints(inventory, members),
    }))
}

/// `RAID 50`, `RAID 1+0`, `RAID 0`, and so on.
pub fn spec_label(spec: &MdArraySpec) -> String {
    let legs = spec.legs();
    match (spec.level, legs.first().map(|l| l.level)) {
        (MdLevel::Raid0, Some(MdLevel::Raid5)) => "RAID 50".to_owned(),
        (MdLevel::Raid0, Some(MdLevel::Raid6)) => "RAID 60".to_owned(),
        (MdLevel::Raid0, Some(MdLevel::Raid1)) => "RAID 1+0".to_owned(),
        (MdLevel::Raid1, Some(MdLevel::Raid0)) => "RAID 0+1".to_owned(),
        (outer, Some(inner)) => format!("{} over {}", outer.display_name(), inner.display_name()),
        (level, None) => level.display_name().to_owned(),
    }
}

fn survival_summary(spec: &MdArraySpec, guaranteed: u32, best_case: u32) -> String {
    let disks = spec.leaf_members().len() as u32;
    let usable = usable_members(spec);
    let failures = |n: u32| {
        if n == 1 { "1 failure".to_owned() } else { format!("{n} failures") }
    };
    let survival = if guaranteed == 0 {
        "survives no failure: one lost member loses everything".to_owned()
    } else if best_case > guaranteed {
        let condition = if spec.is_nested() { "if in different legs" } else { "in the best case" };
        format!("survives {} for certain, {best_case} {condition}", failures(guaranteed))
    } else {
        format!("survives {} for certain", failures(guaranteed))
    };
    format!("usable {usable} of {disks} disks, {survival}")
}

/// Usable space in members, before metadata.
fn usable_members(spec: &MdArraySpec) -> u32 {
    let per_slot: Vec<u32> = spec
        .slots
        .iter()
        .map(|node| match node {
            MdNode::Member(_) => 1,
            MdNode::Array(leg) => usable_members(leg),
        })
        .collect();
    let smallest = per_slot.iter().copied().min().unwrap_or(0);
    match spec.level {
        MdLevel::Linear | MdLevel::Raid0 => per_slot.iter().sum(),
        other => smallest * other.data_slots(per_slot.len() as u32),
    }
}

/// Shape problems that need no inventory lookup beyond names.
fn structure_problems(inventory: &Inventory, spec: &MdArraySpec) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let legs = spec.legs();
    for array in std::iter::once(spec).chain(legs.iter().copied()) {
        out.extend(check_name("array", &array.name));
        if inventory.array_named(&array.name).is_some() {
            out.push(
                Diagnostic::error(DiagCode::NameTaken, format!("An array named \"{}\" already exists.", array.name))
                    .with_advice("Choose another name, or inspect the existing array."),
            );
        }
        let slots = array.slots.len() as u32;
        let min = array.level.min_slots();
        if slots < min {
            out.push(
                Diagnostic::error(
                    DiagCode::LayoutTooFew,
                    format!("{} \"{}\" needs {min} members, {slots} chosen.", array.level.display_name(), array.name),
                )
                .with_advice(format!("Add {} more, or press L to compare every layout for these disks.", min - slots)),
            );
        }
        match (&array.consistency, array.level) {
            (Consistency::PartialParityLog, level) if level != MdLevel::Raid5 => {
                out.push(Diagnostic::error(DiagCode::InvalidGeometry, "A partial parity log is for RAID 5 only."))
            }
            (Consistency::Journal(_), level) if !matches!(level, MdLevel::Raid4 | MdLevel::Raid5 | MdLevel::Raid6) => {
                out.push(Diagnostic::error(DiagCode::InvalidGeometry, "A write journal is for RAID 4, 5, and 6 only."))
            }
            _ => {}
        }
        if let Some(chunk) = array.chunk_bytes
            && (chunk < 4096 || chunk % 4096 != 0)
        {
            out.push(Diagnostic::error(
                DiagCode::InvalidGeometry,
                format!("Chunk {} is not a multiple of 4K.", short_bytes(chunk)),
            ));
        }
    }
    // Exactly two layers: an outer array whose slots are legs (DH-4).
    if legs.iter().any(|leg| leg.is_nested()) {
        out.push(Diagnostic::error(
            DiagCode::InvalidGeometry,
            "A nested array has exactly two layers. Deeper nesting is rejected.",
        ));
    }
    if spec.is_nested() && legs.len() != spec.slots.len() {
        out.push(Diagnostic::error(DiagCode::InvalidGeometry, "Every slot of a nested array must be a leg."));
    }
    if let Some(first) = legs.first() {
        for leg in &legs[1..] {
            if leg.slots.len() != first.slots.len() {
                let (short, long) = if leg.slots.len() < first.slots.len() { (leg, first) } else { (first, leg) };
                let total = spec.leaf_members().len();
                out.push(
                    Diagnostic::error(
                        DiagCode::LegWidthMismatch,
                        format!(
                            "Leg {} has {} members, {} has {}.",
                            short.name,
                            short.slots.len(),
                            long.name,
                            long.slots.len()
                        ),
                    )
                    .with_advice(format!(
                        "Add {} more to {}, or choose {} across {total} disks.",
                        long.slots.len() - short.slots.len(),
                        short.name,
                        first.level.display_name()
                    )),
                );
                break;
            }
        }
    }
    out
}

/// Problems with one member partition.
fn member_problems(inventory: &Inventory, member: &DeviceRef) -> Vec<Diagnostic> {
    let DeviceRef::Part(part_id) = member else {
        return match member {
            DeviceRef::Array(_) => vec![Diagnostic::error(
                DiagCode::InvalidGeometry,
                "An existing array cannot be a member here. Build nested arrays from the layout picker.",
            )],
            _ => Vec::new(),
        };
    };
    let Some((disk, part)) = inventory.partition(part_id) else {
        return vec![
            Diagnostic::error(DiagCode::IdentityChanged, format!("Partition {part_id} is no longer in the inventory."))
                .with_advice("Press R to refresh, then choose the members again."),
        ];
    };
    // Disk-level blockers, minus IN_USE: a partition of a busy disk can still be free.
    let mut out: Vec<Diagnostic> =
        inventory.disk_blockers(&disk.id).into_iter().filter(|d| d.code != DiagCode::InUse).collect();
    if part.part_type != PartType::LinuxRaid {
        out.push(Diagnostic::error(
            DiagCode::InvalidGeometry,
            format!("{} is not a Linux RAID partition.", part.kname),
        ));
    }
    if let Some(array) = inventory.array_holding(member) {
        out.push(Diagnostic::error(
            DiagCode::InUse,
            format!("{} is already a member of array \"{}\".", part.kname, array.name),
        ));
    } else if !inventory.mounts_of(member).is_empty() {
        out.push(Diagnostic::error(DiagCode::InUse, format!("{} is mounted.", part.kname)));
    } else if let Some(signature) = &part.signature {
        let advice = match signature.kind {
            SigKind::LinuxRaidMember => {
                "It may belong to an array that is not assembled. Inspect it before clearing anything."
            }
            _ => {
                "Clearing a signature is its own destructive operation, fs.clear_signature. It is never implied by Create."
            }
        };
        out.push(
            Diagnostic::error(
                DiagCode::AmbiguousSignature,
                format!("{} already carries a {} signature.", part.kname, signature.kind.label()),
            )
            .with_advice(advice),
        );
    }
    out
}

/// Problems between members: repeated parents and mismatched sectors.
fn pairing_problems(inventory: &Inventory, members: &[DeviceRef]) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let parents: Vec<_> = members.iter().filter_map(|m| inventory.parent_disk(m)).collect();
    for (index, disk) in parents.iter().enumerate() {
        if parents[..index].iter().any(|earlier| earlier.id == disk.id) {
            out.push(
                Diagnostic::error(
                    DiagCode::InvalidGeometry,
                    format!("Two members sit on the same disk, {}.", disk.kname),
                )
                .with_advice("One failed disk would then take two members. Choose members on different disks."),
            );
        }
    }
    let mut sectors: Vec<u32> = parents.iter().map(|d| d.geometry.logical_sector).collect();
    sectors.dedup();
    if sectors.len() > 1 {
        out.push(Diagnostic::error(DiagCode::InvalidGeometry, "Members have different logical sector sizes."));
    }
    out
}

fn plan_device(inventory: &Inventory, node: &MdNode) -> PlanDevice {
    match node {
        MdNode::Member(device) => PlanDevice::Existing {
            device: device.clone(),
            path: inventory.device_path(device).unwrap_or_else(|| inventory.device_label(device)),
        },
        MdNode::Array(leg) => PlanDevice::Pending { name: leg.name.clone() },
    }
}

fn create_step(
    inventory: &Inventory,
    array: &MdArraySpec,
    leg_of: Option<(usize, usize)>,
    first_leg: Option<&MdArraySpec>,
) -> Step {
    let slots = array.slots.len() as u32;
    let data = array.level.data_slots(slots);
    let level = array.level.display_name();
    let targets: Vec<String> = array
        .slots
        .iter()
        .map(|node| match node {
            MdNode::Member(device) => inventory.device_label(device),
            MdNode::Array(leg) => leg.name.clone(),
        })
        .collect();
    let does = match (leg_of, first_leg) {
        (Some((index, total)), _) => format!("create leg {} of {total}, a {level} across {slots} members", index + 1),
        (None, Some(leg)) => format!(
            "{} across the {slots} verified {} legs",
            if array.level == MdLevel::Raid1 { "mirror" } else { "stripe" },
            leg.level.display_name()
        ),
        (None, None) => format!("create a {level} across {slots} members, in the slot order shown"),
    };
    let why = match (array.chunk_bytes, first_leg) {
        (Some(chunk), Some(leg)) => match leg.chunk_bytes {
            // Rule 4: one full data stripe of a leg.
            Some(inner) => format!(
                "chunk {} = {} inner chunk x {} data disks per leg",
                short_bytes(chunk),
                short_bytes(inner),
                leg.level.data_slots(leg.slots.len() as u32)
            ),
            None => format!("chunk {} across {slots} mirrored legs", short_bytes(chunk)),
        },
        (Some(chunk), None) => format!(
            "chunk {} x {data} data members = {} full stripe",
            short_bytes(chunk),
            short_bytes(chunk * u64::from(data))
        ),
        (None, _) => {
            format!("{level} keeps a full copy on each of its {slots} slots, so it has no chunk")
        }
    };
    let level_word = format!("raid{}", array.level.mdadm_value()).replace("raidlinear", "linear");
    let verify = format!("array found by UUID, {level_word}, {slots} slots in this order, state clean, size within 1%");
    Step {
        op: OpId::Md(MdOp::Create),
        targets,
        does,
        why,
        verify,
        action: Action::MdCreate {
            name: array.name.clone(),
            level: array.level,
            chunk_bytes: array.chunk_bytes,
            metadata: array.metadata,
            consistency: array.consistency.clone(),
            devices: array.slots.iter().map(|node| plan_device(inventory, node)).collect(),
            spares: array.spares.iter().map(|s| plan_device(inventory, &MdNode::Member(s.clone()))).collect(),
        },
        origin: if leg_of.is_some() { "md.legs" } else { "md.members" },
    }
}

/// Dockhand owns the redundancy check: E-18, T-13. It runs before mdadm is
/// ever launched, on every release.
pub(super) fn fail(inventory: &Inventory, array: &ArrayUuid, member: &DeviceRef) -> PlanOutcome {
    if let Some(needs) = provider_needs(inventory, Provider::Mdadm) {
        return needs;
    }
    let Some(target) = inventory.array(array) else {
        return PlanOutcome::blocked(Diagnostic::error(
            DiagCode::IdentityChanged,
            "That array is no longer in the inventory.",
        ));
    };
    let member_name = inventory.device_label(member);
    if !target.slots.iter().any(|s| s.device.as_ref() == Some(member)) {
        return PlanOutcome::blocked(Diagnostic::error(
            DiagCode::IdentityChanged,
            format!("{member_name} is not a member of array \"{}\".", target.name),
        ));
    }
    if inventory.failing_would_lose_array(array, member) {
        let (lost, tolerated) = inventory.redundancy_margin(array).unwrap_or((0, 0));
        let state = match (lost, tolerated) {
            (0, 0) => "It has no redundancy.".to_owned(),
            (0, n) => {
                format!("It tolerates {n} lost member{}, and this would exceed that.", if n == 1 { "" } else { "s" })
            }
            (lost, n) => {
                format!("It is already missing {lost} member{} and tolerates {n}.", if lost == 1 { "" } else { "s" })
            }
        };
        return PlanOutcome::blocked(
            Diagnostic::error(
                DiagCode::RedundancyLost,
                format!("Failing {member_name} would lose array \"{}\". {state}", target.name),
            )
            .with_advice("Replace the first member instead."),
        );
    }
    PlanOutcome::blocked(Diagnostic::error(
        DiagCode::NotLabVerified,
        "md.fail is planned. The redundancy check passed, but the operation itself is not implemented yet.",
    ))
}
