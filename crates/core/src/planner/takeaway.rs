//! Taking storage away. On Proxmox VE a plain export or unmount would be
//! undone within seconds (S-6, E-27), and an export with an open volume can
//! hang beyond SIGKILL (E-25). Both are refused before launch: DH-18, DH-24.
use super::{DatasetChange, fingerprints};
use crate::catalog::{OpId, ZpoolOp};
use crate::diagnostic::{DiagCode, Diagnostic};
use crate::host::Privilege;
use crate::ids::{PoolGuid, StableId};
use crate::inventory::{Inventory, Pool, PoolConsumers};
use crate::plan::{Action, Afterward, Plan, PlanOutcome, Step};
use crate::pve::{PveStorageKind, PveView};
use crate::remedy::{Evidence, Grade, Remedy};

fn find_pool(inventory: &Inventory, guid: PoolGuid) -> Result<&Pool, PlanOutcome> {
    inventory.pool(guid).ok_or_else(|| {
        PlanOutcome::blocked(
            Diagnostic::error(DiagCode::IdentityChanged, "That pool is no longer imported.")
                .with_advice("Press R to refresh."),
        )
    })
}

/// The blocks shared by export, destroy, unmount, rename, and mountpoint
/// changes: protection, registrations, running guests, open volumes.
fn shared_blocks(inventory: &Inventory, pool: &Pool, consumers: &PoolConsumers, verb: &str) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    if let Some(block) = inventory.pve_write_block() {
        out.push(block);
    }
    if inventory.protection().pools.contains(&pool.name) {
        out.push(
            Diagnostic::error(
                DiagCode::Protected,
                format!("Pool {} is protected. It allows no mutation by default.", pool.name),
            )
            .with_advice("Inspection and scrub stay available."),
        );
    }
    let running: Vec<String> = consumers.running_guests().map(|g| format!("{} (running)", g.label())).collect();
    for storage in consumers.enabled_storages() {
        let used_by = if running.is_empty() { String::new() } else { format!(", used by {}", running.join(", ")) };
        out.push(
            Diagnostic::error(
                DiagCode::PveStorageActive,
                format!("Pool {} backs Proxmox storage \"{}\"{used_by}.", pool.name, storage.name),
            )
            .with_advice(format!("Proxmox would {verb} it again within seconds. Disable the storage first."))
            .with_remedy(Remedy::RunCommand {
                argv: storage.disable_argv(),
                privilege: Privilege::Root,
                // Read in Proxmox source (S-6), not observed on a Proxmox host.
                grade: Grade::Documented,
                evidence: Evidence::default(),
            }),
        );
    }
    for guest in consumers.running_guests() {
        out.push(
            Diagnostic::error(
                DiagCode::PveGuestUses,
                format!("{} is running and uses pool {}.", guest.label(), pool.name),
            )
            .with_advice(format!("Shut down {} in Proxmox, then check again.", guest.label())),
        );
    }
    // Checked on every version: 2.4.1 hangs where 2.2.2 fails at once (E-25).
    let open: Vec<&str> = pool.datasets.iter().filter(|d| d.open).map(|d| d.name.as_str()).collect();
    if !open.is_empty() {
        out.push(
            Diagnostic::error(DiagCode::VolumeOpen, format!("Volume {} on pool {} is open.", open.join(", "), pool.name))
                .with_advice("An export would wait in the kernel, beyond the reach of SIGKILL, until the volume is closed. Close it first."),
        );
    }
    out
}

pub(super) fn export(inventory: &Inventory, guid: PoolGuid) -> PlanOutcome {
    let pool = match find_pool(inventory, guid) {
        Ok(pool) => pool,
        Err(outcome) => return outcome,
    };
    let consumers = inventory.pool_consumers(pool);
    let problems = shared_blocks(inventory, pool, &consumers, "import");
    if !problems.is_empty() {
        return PlanOutcome::Blocked { diagnostics: problems };
    }
    let mut afterward = Vec::new();
    let mut notices = Vec::new();
    for storage in &consumers.storages {
        afterward.push(Afterward {
            title: format!("after importing the pool again, enable storage {}", storage.name),
            lines: vec![storage.enable_argv().join(" ")],
            grade: Some(Grade::Documented),
        });
    }
    for (guest, _) in &consumers.guests {
        notices.push(Diagnostic::notice(
            DiagCode::PveGuestUses,
            format!("{} will not start until the pool is back and enabled again.", guest.label()),
        ));
    }
    PlanOutcome::Ready(Box::new(Plan {
        title: format!("export pool {}", pool.name),
        summary: None,
        generation: inventory.generation,
        steps: vec![Step {
            op: OpId::Zpool(ZpoolOp::Export),
            targets: vec![pool.name.clone()],
            does: format!("export pool {} so another host can import it", pool.name),
            why: "no enabled storage, no running guest, and no open volume uses the pool, checked just before launch"
                .to_owned(),
            verify: format!(
                "pool GUID {} is no longer imported; a timeout is reported as uncertain, never as nothing happened",
                pool.guid
            ),
            action: Action::ZpoolExport { pool: guid, name: pool.name.clone() },
            origin: "zfs.pool",
        }],
        notices,
        acknowledgements: Vec::new(),
        afterward,
        fingerprints: fingerprints(inventory, []).into_iter().chain(pool_print(inventory, guid)).collect(),
    }))
}

fn pool_print(inventory: &Inventory, guid: PoolGuid) -> Option<(StableId, String)> {
    let id = StableId::Pool(guid);
    inventory.fingerprint(&id).map(|print| (id, print))
}

pub(super) fn destroy(inventory: &Inventory, guid: PoolGuid) -> PlanOutcome {
    let pool = match find_pool(inventory, guid) {
        Ok(pool) => pool,
        Err(outcome) => return outcome,
    };
    let consumers = inventory.pool_consumers(pool);
    let mut problems = shared_blocks(inventory, pool, &consumers, "import");
    // For destroy only: no guest configuration may refer to the pool at all,
    // whether the guest is running or not.
    for (guest, _) in consumers.guests.iter().filter(|(g, _)| !g.running) {
        problems.push(
            Diagnostic::error(
                DiagCode::PveGuestUses,
                format!("{} is stopped, but its configuration still refers to pool {}.", guest.label(), pool.name),
            )
            .with_advice(
                "A stopped guest is still a consumer: its disks hold its data. Move or remove them in Proxmox first.",
            ),
        );
    }
    if problems.is_empty() {
        problems.push(Diagnostic::error(
            DiagCode::NotLabVerified,
            "zpool.destroy is planned. Every safety check passed, but the operation itself is not implemented yet.",
        ));
    }
    PlanOutcome::Blocked { diagnostics: problems }
}

/// Whether a dataset is a guest volume: named after a guest number under a
/// registered storage's dataset (VM disks are volumes, container disks are
/// datasets).
fn guest_volume_owner(inventory: &Inventory, dataset: &str) -> Option<(String, u32)> {
    let PveView::Read(config) = &inventory.pve else {
        return None;
    };
    config.storages.iter().find_map(|storage| {
        let PveStorageKind::ZfsPool { dataset: base } = &storage.kind else {
            return None;
        };
        let leaf = dataset.strip_prefix(&format!("{base}/"))?;
        let leaf = leaf.split(['/', '@']).next()?;
        let mut parts = leaf.split('-');
        let prefix = parts.next()?;
        let vmid: u32 = parts.next()?.parse().ok()?;
        matches!(prefix, "vm" | "subvol" | "base").then(|| (storage.name.clone(), vmid))
    })
}

pub(super) fn dataset_change(inventory: &Inventory, dataset: &str, change: DatasetChange) -> PlanOutcome {
    let pool_name = dataset.split(['/', '@']).next().unwrap_or(dataset);
    let Some(pool) = inventory.pool_named(pool_name) else {
        return PlanOutcome::blocked(Diagnostic::error(
            DiagCode::IdentityChanged,
            format!("Pool {pool_name} is not imported."),
        ));
    };
    if let Some(block) = inventory.pve_write_block() {
        return PlanOutcome::blocked(block);
    }
    let verb = match change {
        DatasetChange::Destroy => "destroyed",
        DatasetChange::Rename => "renamed",
        DatasetChange::Rollback => "rolled back",
        DatasetChange::Snapshot => "snapshotted",
        DatasetChange::Unmount => "unmounted",
        DatasetChange::SetMountpoint => "moved to another mountpoint",
    };
    // Guest volumes can be inspected but not changed: T-62. Dockhand leaves
    // guest snapshots and guest disks to Proxmox.
    if let Some((storage, vmid)) = guest_volume_owner(inventory, dataset) {
        return PlanOutcome::blocked(
            Diagnostic::error(
                DiagCode::PveOwnedVolume,
                format!(
                    "{dataset} is a disk of guest {vmid} on Proxmox storage \"{storage}\". It cannot be {verb} here."
                ),
            )
            .with_advice("Proxmox manages guest disks and guest snapshots. Use Proxmox for this."),
        );
    }
    let mut problems = Vec::new();
    if matches!(
        change,
        DatasetChange::Unmount | DatasetChange::Rename | DatasetChange::SetMountpoint | DatasetChange::Destroy
    ) {
        let consumers = inventory.pool_consumers(pool);
        let relevant = PoolConsumers {
            storages: consumers.storages.iter().filter(|s| s.uses_dataset(dataset)).cloned().collect(),
            guests: consumers.guests.clone(),
        };
        if !relevant.storages.is_empty() {
            problems.extend(shared_blocks(inventory, pool, &relevant, "mount"));
        }
    }
    if inventory.protection().pools.contains(&pool.name) && !problems.iter().any(|d| d.code == DiagCode::Protected) {
        problems.push(Diagnostic::error(
            DiagCode::Protected,
            format!("Pool {} is protected. It allows no mutation by default.", pool.name),
        ));
    }
    if problems.is_empty() {
        problems.push(Diagnostic::error(
            DiagCode::NotLabVerified,
            format!("Changing a dataset this way is planned. Every safety check passed for {dataset}, but the operation is not implemented yet."),
        ));
    }
    PlanOutcome::Blocked { diagnostics: problems }
}
