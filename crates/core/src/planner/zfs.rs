//! ZFS planning: pool creation, and the refusals that need version facts.
use super::{PoolPurpose, check_name, fingerprints, provider_needs};
use crate::catalog::{OpId, PveOp, ZfsOp, ZpoolOp};
use crate::diagnostic::{DiagCode, Diagnostic};
use crate::ids::{DeviceRef, DiskId, PoolGuid};
use crate::inventory::{Inventory, VdevKind};
use crate::layout::{PoolSpec, Portability, Survival, Vdev};
use crate::plan::{Acknowledgement, Action, Afterward, Plan, PlanOutcome, Step};
use crate::provider::{Provider, ProviderState};
use crate::pve::PveStorage;
use crate::remedy::{Grade, Remedy};

/// What the portable answer costs a RAIDZ layout: E-26, T-46.
pub const PORTABLE_RAIDZ_COST: &str =
    "Keeping this pool portable turns RAIDZ expansion off, even on a host whose ZFS supports it.";

/// Said in the detail view of pools that have no compatibility setting: E-15.
pub const NOT_PORTABLE_NOTE: &str =
    "This pool has no compatibility setting, so Ubuntu 22.04 may not be able to open it.";

fn vdev_label(vdev: &Vdev) -> String {
    match vdev {
        Vdev::Disk(_) => "single disk".to_owned(),
        Vdev::Mirror(disks) => format!("{}-way mirror", disks.len()),
        Vdev::Raidz { parity, disks } => format!("{}-disk RAIDZ{}", disks.len(), parity.count()),
        Vdev::Draid { parity, disks, .. } => {
            format!("{}-disk dRAID{}", disks.len(), parity.count())
        }
    }
}

/// `3-disk stripe`, `stripe of 4 mirrors`, `2 x 4-disk RAIDZ2`.
pub fn pool_label(spec: &PoolSpec) -> String {
    match spec.data.as_slice() {
        [single] => vdev_label(single),
        all if all.iter().all(|v| matches!(v, Vdev::Disk(_))) => {
            format!("{}-disk stripe", all.len())
        }
        all if all.iter().all(|v| matches!(v, Vdev::Mirror(_))) => {
            format!("stripe of {} mirrors", all.len())
        }
        all => format!("{} x {}", all.len(), vdev_label(&all[0])),
    }
}

pub(super) fn create(
    inventory: &Inventory,
    spec: &PoolSpec,
    dataset: Option<&(String, String)>,
    purpose: PoolPurpose,
    allow_mixed: bool,
) -> PlanOutcome {
    if let Some(needs) = provider_needs(inventory, Provider::Zfs) {
        return needs;
    }
    let mut problems: Vec<Diagnostic> = check_name("pool", &spec.name).into_iter().collect();
    if inventory.pool_named(&spec.name).is_some() {
        problems
            .push(Diagnostic::error(DiagCode::NameTaken, format!("A pool named {} is already imported.", spec.name)));
    }
    if spec.data.is_empty() {
        problems.push(Diagnostic::error(DiagCode::LayoutTooFew, "The pool has no data vdev."));
    }
    let disks: Vec<DiskId> = spec.all_disks().into_iter().cloned().collect();
    for (index, id) in disks.iter().enumerate() {
        if disks[..index].contains(id) {
            let name = inventory.disk(id).map_or_else(|| id.0.clone(), |d| d.kname.clone());
            problems.push(Diagnostic::error(DiagCode::InvalidGeometry, format!("{name} appears twice in the pool.")));
            continue;
        }
        problems.extend(inventory.disk_blockers(id));
        // Whole disks go directly to ZFS, which partitions them itself. They
        // must be blank: never stack a pool on something else's member.
        if let Some(disk) = inventory.disk(id).filter(|d| !d.is_blank())
            && !problems.iter().any(|d| d.cause.contains(&disk.kname))
        {
            problems.push(
                Diagnostic::error(DiagCode::AmbiguousSignature, format!("{} is not blank.", disk.kname))
                    .with_advice("ZFS takes whole blank disks. Clearing old contents is its own reviewed operation."),
            );
        }
    }
    // ZFS accepts some lopsided pools silently (E-11), so the planner makes its
    // own uniformity check: every data vdev shares type, width, and parity.
    if let Some(first) = spec.data.first() {
        if let Some(odd) = spec.data.iter().find(|v| v.uniformity_key() != first.uniformity_key())
            && !allow_mixed
        {
            problems.push(
                    Diagnostic::error(
                        DiagCode::MixedVdevs,
                        format!("Data vdevs differ: a {} beside a {}.", vdev_label(first), vdev_label(odd)),
                    )
                    .with_advice("ZFS would accept this without asking. Make them the same, or acknowledge the exception on the review page."),
                );
        }
        // Losing a special or dedup vdev loses the pool.
        let needed = spec.data.iter().map(Vdev::redundancy).min().unwrap_or(0);
        for (class, vdevs) in [("special", &spec.special), ("dedup", &spec.dedup)] {
            if let Some(weak) = vdevs.iter().find(|v| v.redundancy() < needed) {
                problems.push(
                    Diagnostic::error(
                        DiagCode::SupportVdevWeaker,
                        format!("The {class} vdev ({}) survives fewer failures than the data vdevs.", vdev_label(weak)),
                    )
                    .with_advice(format!("Losing it loses the pool. Give it at least {needed}-failure redundancy.")),
                );
            }
        }
    }
    if let Some((name, mountpoint)) = dataset {
        problems.extend(check_name("dataset", name));
        if !mountpoint.starts_with('/') || mountpoint.contains("..") || mountpoint.len() < 2 {
            problems
                .push(Diagnostic::error(DiagCode::InvalidName, format!("{mountpoint} is not an absolute mountpoint.")));
        }
    }
    if !problems.is_empty() {
        return PlanOutcome::Blocked { diagnostics: problems };
    }

    let Survival { guaranteed, best_case } = spec.shape().claimed();
    let label = pool_label(spec);
    // One list of paths per vdev, in the order data, special, dedup, logs,
    // then one list for cache devices and one for spares.
    let paths = |disks: Vec<&DiskId>| -> Vec<String> { disks.into_iter().map(|d| disk_path(inventory, d)).collect() };
    let mut vdev_paths: Vec<Vec<String>> =
        spec.data.iter().chain(&spec.special).chain(&spec.dedup).chain(&spec.logs).map(|v| paths(v.disks())).collect();
    vdev_paths.push(paths(spec.cache.iter().collect()));
    vdev_paths.push(paths(spec.spares.iter().collect()));
    let mut steps = vec![Step {
        op: OpId::Zpool(ZpoolOp::Create),
        targets: disks.iter().filter_map(|d| inventory.disk(d)).map(|d| d.kname.clone()).collect(),
        does: format!("create pool {} as a {label}; OpenZFS partitions each whole disk itself", spec.name),
        why: format!(
            "ashift {} from the largest physical sector; pool root unmounted; compression lz4; {}",
            spec.ashift,
            match spec.portability.compatibility() {
                Some(set) => format!("feature set {set} so both LTS releases can import it"),
                None => "this host's newest features, so older hosts cannot import it".to_owned(),
            }
        ),
        verify: "pool found by GUID, vdev shape and leaves match, every leaf ONLINE, properties as set".to_owned(),
        action: Action::ZpoolCreate { spec: spec.clone(), vdev_paths },
        origin: "zfs.layout",
    }];
    let afterward: Vec<Afterward> = Vec::new();
    if let Some((name, mountpoint)) = dataset {
        let full = format!("{}/{name}", spec.name);
        steps.push(Step {
            op: OpId::Zfs(ZfsOp::Create),
            targets: vec![full.clone()],
            does: format!("create dataset {full}, mounted at {mountpoint}"),
            why: "the pool root keeps mountpoint=none, so data lives in a child dataset with a reviewed mountpoint"
                .to_owned(),
            verify: format!("dataset {full} present and mounted at {mountpoint}"),
            action: Action::ZfsCreate { dataset: full.clone(), mountpoint: mountpoint.clone(), properties: Vec::new() },
            origin: "zfs.dataset",
        });
        // The child dataset, never the pool root, is what gets registered: DH-20.
        if inventory.host.product.is_proxmox() && purpose == PoolPurpose::GuestDisks {
            let storage = format!("{}-{name}", spec.name);
            let argv = PveStorage::registration_argv(&storage, &full);
            steps.push(Step {
                op: OpId::Pve(PveOp::ShowRegistration),
                targets: Vec::new(),
                does: format!("show the line that registers {full} as Proxmox guest storage"),
                why: "a container disk directly under a mountpoint=none pool root cannot be mounted, so the child dataset is registered".to_owned(),
                verify: "nothing to verify: Dockhand displays the line and never runs it".to_owned(),
                action: Action::Display { argv, grade: Grade::Documented },
                origin: "zfs.purpose",
            });
        }
    }
    let mut notices = Vec::new();
    // Say what the portable answer costs, for RAIDZ layouts and only those: T-46.
    if spec.portability == Portability::BothLtsReleases && spec.has_raidz() {
        notices.push(Diagnostic::notice(DiagCode::FeatureOffForPortability, PORTABLE_RAIDZ_COST));
    }
    if spec.portability == Portability::ThisHostsNewestFeatures {
        notices.push(Diagnostic::notice(
            DiagCode::PoolNotPortable,
            "A host with older OpenZFS will not be able to import this pool.",
        ));
    }
    let mut acknowledgements = Vec::new();
    if guaranteed == 0 {
        acknowledgements.push(Acknowledgement {
            key: "no_redundancy",
            text: format!("Losing one disk destroys pool {}. Use it for replaceable data only.", spec.name),
        });
    }
    if allow_mixed && spec.data.iter().any(|v| v.uniformity_key() != spec.data[0].uniformity_key()) {
        acknowledgements.push(Acknowledgement {
            key: "mixed_vdevs",
            text: "The data vdevs differ in type, width, or parity. This is deliberate.".to_owned(),
        });
    }
    let failures = |n: u32| {
        if n == 1 { "1 failure".to_owned() } else { format!("{n} failures") }
    };
    let summary = if guaranteed == 0 {
        "survives no failure: one lost disk loses everything".to_owned()
    } else if best_case > guaranteed {
        format!("survives {} for certain, {best_case} if in different vdevs", failures(guaranteed))
    } else {
        format!("survives {} for certain", failures(guaranteed))
    };
    PlanOutcome::Ready(Box::new(Plan {
        title: format!("create pool {}  {label}  {} disks", spec.name, disks.len()),
        summary: Some(summary),
        generation: inventory.generation,
        steps,
        notices,
        acknowledgements,
        afterward,
        fingerprints: fingerprints(inventory, disks.into_iter().map(DeviceRef::Disk)),
    }))
}

fn disk_path(inventory: &Inventory, disk: &DiskId) -> String {
    inventory.disk(disk).map_or_else(|| disk.0.clone(), |d| d.stable_path.clone())
}

/// A plain replace on a bootable pool would rebuild the data and leave the
/// new disk unable to boot. Recognize it, refuse, and link the documentation.
pub(super) fn replace(inventory: &Inventory, guid: PoolGuid, new_disk: &DiskId) -> PlanOutcome {
    let Some(pool) = inventory.pool(guid) else {
        return PlanOutcome::blocked(Diagnostic::error(DiagCode::IdentityChanged, "That pool is no longer imported."));
    };
    let protection = inventory.protection();
    let is_root_pool = inventory.mounts.iter().any(|m| {
        m.target == "/"
            && matches!(&m.source, crate::inventory::BlockSource::Dataset(d) if d.split('/').next() == Some(&pool.name))
    });
    if is_root_pool {
        return PlanOutcome::blocked(
            Diagnostic::error(
                DiagCode::BootDisk,
                format!("Pool {} holds the running system. A plain replace would leave the new disk unable to boot.", pool.name),
            )
            .with_advice("pve.replace_boot_disk is planned and not yet designed. Follow the Proxmox procedure for now.")
            .with_remedy(Remedy::ReadDocs {
                url: "https://pve.proxmox.com/wiki/ZFS_on_Linux#_zfs_administration".to_owned(),
                because: "Replacing a bootable disk also needs its partition table, new GUIDs, and an initialized EFI partition.".to_owned(),
            }),
        );
    }
    if protection.pools.contains(&pool.name) {
        return PlanOutcome::blocked(Diagnostic::error(
            DiagCode::Protected,
            format!("Pool {} is protected. It allows no mutation by default.", pool.name),
        ));
    }
    let blockers = inventory.disk_blockers(new_disk);
    if !blockers.is_empty() {
        return PlanOutcome::Blocked { diagnostics: blockers };
    }
    PlanOutcome::blocked(Diagnostic::error(
        DiagCode::NotLabVerified,
        "zpool.replace is planned. Every safety check passed, but the operation itself is not implemented yet.",
    ))
}

/// Show the actual reason before the fact, not an error after it: E-12, E-26.
pub(super) fn raidz_expand(inventory: &Inventory, guid: PoolGuid, new_disk: &DiskId) -> PlanOutcome {
    let Some(pool) = inventory.pool(guid) else {
        return PlanOutcome::blocked(Diagnostic::error(DiagCode::IdentityChanged, "That pool is no longer imported."));
    };
    if !pool.vdevs.iter().any(|v| matches!(v.kind, VdevKind::Raidz(_))) {
        return PlanOutcome::blocked(Diagnostic::error(
            DiagCode::InvalidGeometry,
            format!("Pool {} has no RAIDZ vdev to widen.", pool.name),
        ));
    }
    let mut problems = Vec::new();
    let versions = match inventory.provider(Provider::Zfs).map(|p| &p.state) {
        Some(ProviderState::Ready { tool, module }) => {
            Some((tool.clone(), module.clone().unwrap_or_else(|| tool.clone())))
        }
        Some(ProviderState::VersionSkew { tool, module }) => Some((tool.clone(), module.clone())),
        _ => None,
    };
    match versions {
        // New features stay limited by the older of the two (E-17).
        Some((tool, module)) if !(tool.at_least(2, 3) && module.at_least(2, 3)) => problems.push(
            Diagnostic::error(
                DiagCode::VersionUnsupported,
                format!(
                    "RAIDZ expansion needs OpenZFS 2.3 in both tools and module. Found tools {tool}, module {module}."
                ),
            )
            .with_advice("Add another vdev instead, which every version supports."),
        ),
        Some(_) => {}
        None => {
            return provider_needs(inventory, Provider::Zfs).unwrap_or_else(|| {
                PlanOutcome::blocked(Diagnostic::error(
                    DiagCode::ToolMissing,
                    "The OpenZFS version on this host is unknown.",
                ))
            });
        }
    }
    if pool.compatibility.is_some() {
        problems.push(
            Diagnostic::error(
                DiagCode::FeatureOffForPortability,
                "RAIDZ expansion is turned off to keep this pool portable.",
            )
            .with_advice("Upgrading the pool's features is one-way, and older hosts could then no longer import it."),
        );
    }
    problems.extend(inventory.disk_blockers(new_disk));
    if problems.is_empty() {
        problems.push(Diagnostic::error(
            DiagCode::NotLabVerified,
            "zpool.raidz_expand is planned. Every check passed, but the operation itself is not implemented yet.",
        ));
    }
    PlanOutcome::Blocked { diagnostics: problems }
}
