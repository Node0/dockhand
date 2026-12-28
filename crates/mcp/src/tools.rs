//! What each MCP tool answers. Inspect and propose only: there is no apply
//! tool, no approval, no path access, and no raw command. Plain functions over
//! an inventory, so the same code is tested without a transport.
use crate::handles::Handles;
use dockhand_core::catalog::Catalog;
use dockhand_core::diagnostic::{DiagCode, Diagnostic};
use dockhand_core::ids::DeviceRef;
use dockhand_core::inventory::Inventory;
use dockhand_core::layout::{
    Family, LayoutKey, LayoutPicker, MdArraySpec, MdLevel, NestedKind, Parity, PoolSpec, Raid10Kind, Raid10Layout,
    Verdict,
};
use dockhand_core::plan::{Action, PlanOutcome};
use dockhand_core::planner::{FormatTarget, Intent, Planner, PoolPurpose};
use dockhand_providers::argv::Argv;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

/// Results are bounded. A caller pages with the cursor.
const PAGE_LIMIT: usize = 50;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InventoryListArgs {
    /// Only devices of this kind.
    pub kind: Option<DeviceKind>,
    /// The `next_cursor` of an earlier answer.
    pub cursor: Option<u32>,
    /// At most 50.
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKind {
    Disk,
    Partition,
    Array,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InspectArgs {
    pub generation: u64,
    /// An opaque ID from inventory_list.
    pub id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GenerationArgs {
    pub generation: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CatalogArgs {
    /// partition, filesystem, mdadm, or zfs.
    pub manager: Option<String>,
    /// observe, reversible, one_way, destructive, or salvage.
    pub hazard: Option<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LayoutArgs {
    pub generation: u64,
    /// Opaque disk or partition IDs, at most 24.
    #[schemars(length(max = 24))]
    pub disk_ids: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LevelArg {
    Linear,
    Raid0,
    Raid1,
    Raid4,
    Raid5,
    Raid6,
    Raid10,
    Raid1Plus0,
    Raid0Plus1,
    Raid50,
    Raid60,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PoolLayoutArg {
    Stripe,
    Mirror,
    Mirrors,
    Raidz1,
    Raidz2,
    Raidz3,
    StripedRaidz1,
    StripedRaidz2,
    StripedRaidz3,
    Draid1,
    Draid2,
    Draid3,
}

/// A tagged intent with IDs and typed settings. No free-form arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum IntentArg {
    RaidPartitions {
        #[schemars(length(max = 24))]
        disks: Vec<String>,
    },
    MdCreate {
        name: String,
        level: LevelArg,
        #[schemars(length(max = 24))]
        members: Vec<String>,
        chunk_bytes: Option<u64>,
        /// Only "1.2" and "1.0" are ever created.
        metadata: Option<String>,
    },
    FsFormat {
        target: String,
        label: String,
    },
    FsMount {
        device: String,
        mountpoint: String,
    },
    ZpoolCreate {
        name: String,
        layout: PoolLayoutArg,
        #[schemars(length(max = 24))]
        disks: Vec<String>,
        /// Create this child dataset and mount it at /<pool>/<dataset>.
        dataset: Option<String>,
        /// True when the pool is for Proxmox guest disks.
        guest_disks: Option<bool>,
    },
    ZpoolExport {
        /// The pool GUID, as a string.
        pool: String,
    },
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlanArgs {
    pub generation: u64,
    pub intent: IntentArg,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OperationArgs {
    pub operation_id: String,
}

pub struct Tools;

fn stale(inventory: &Inventory, generation: u64) -> Option<Value> {
    (generation != inventory.generation.0).then(|| {
        let d = Diagnostic::error(
            DiagCode::StaleInventory,
            format!("The request names generation {generation}, and the inventory is at {}.", inventory.generation.0),
        )
        .with_advice("Call inventory_list again and use the generation it returns.");
        json!({"outcome": "blocked", "diagnostics": [d], "write_authority": false})
    })
}

fn unknown_id(id: &str) -> Value {
    // A path, a kernel name, or anything else that is not an inventory identity.
    let d = Diagnostic::error(DiagCode::IdentityChanged, format!("\"{id}\" is not an ID in this inventory."))
        .with_advice("Use the opaque IDs that inventory_list returns. Paths and device names are not accepted.");
    json!({"outcome": "blocked", "diagnostics": [d], "write_authority": false})
}

impl Tools {
    pub fn inventory_list(inventory: &Inventory, args: &InventoryListArgs) -> Value {
        let protection = inventory.protection();
        let mut items: Vec<(DeviceKind, Value)> = Vec::new();
        for disk in &inventory.disks {
            let blockers = inventory.disk_blockers(&disk.id);
            items.push((
                DeviceKind::Disk,
                json!({
                    "id": Handles::device(&DeviceRef::Disk(disk.id.clone())),
                    "kind": "disk",
                    "name": disk.kname,
                    "size_bytes": disk.geometry.size_bytes,
                    // The model, never the serial.
                    "summary": format!("{} {:?}", disk.model, disk.transport).to_lowercase(),
                    "capabilities": {
                        "blank": disk.is_blank(),
                        "eligible_for_new_member": blockers.is_empty() && disk.is_blank(),
                        "protected": protection.is_protected(&disk.id),
                    },
                }),
            ));
            for part in &disk.partitions {
                let device = DeviceRef::Part(part.id.clone());
                items.push((
                    DeviceKind::Partition,
                    json!({
                        "id": Handles::device(&device),
                        "kind": "partition",
                        "name": part.kname,
                        "size_bytes": inventory.device_size(&device),
                        "summary": part.signature.as_ref().map_or("no signature".to_owned(), |s| s.kind.label().to_owned()),
                        "capabilities": {"member_of_array": inventory.array_holding(&device).is_some()},
                    }),
                ));
            }
        }
        for array in &inventory.arrays {
            items.push((
                DeviceKind::Array,
                json!({
                    "id": Handles::device(&DeviceRef::Array(array.uuid.clone())),
                    "kind": "array",
                    "name": array.name,
                    "size_bytes": array.size_bytes,
                    "summary": format!("{} x{}", array.level.display_name(), array.slots.len()),
                    "capabilities": {"health": inventory.array_health(&array.uuid)},
                }),
            ));
        }
        let wanted: Vec<Value> =
            items.into_iter().filter(|(kind, _)| args.kind.is_none_or(|k| k == *kind)).map(|(_, v)| v).collect();
        let start = args.cursor.unwrap_or(0) as usize;
        let limit = (args.limit.unwrap_or(PAGE_LIMIT as u32) as usize).clamp(1, PAGE_LIMIT);
        let page: Vec<Value> = wanted.iter().skip(start).take(limit).cloned().collect();
        let next = (start + page.len() < wanted.len()).then_some(start + page.len());
        json!({
            "generation": inventory.generation.0,
            "host": {"product": inventory.host.product.display_name(), "kernel": inventory.host.kernel_release},
            "items": page,
            "next_cursor": next,
            "incomplete": inventory.incomplete,
        })
    }

    pub fn storage_inspect(inventory: &Inventory, args: &InspectArgs) -> Value {
        if let Some(refusal) = stale(inventory, args.generation) {
            return refusal;
        }
        let Some(device) = Handles::resolve(inventory, &args.id) else { return unknown_id(&args.id) };
        let reasons: Vec<Diagnostic> = match inventory.parent_disk(&device) {
            Some(disk) => inventory.disk_blockers(&disk.id),
            None => Vec::new(),
        };
        let signature = inventory
            .device_signature(&device)
            .map(|s| json!({"kind": s.kind.label(), "source": s.source, "label": s.label}));
        json!({
            "generation": inventory.generation.0,
            "id": args.id,
            "name": inventory.device_label(&device),
            "size_bytes": inventory.device_size(&device),
            "signature": signature,
            "relationships": {
                "parent_disk": inventory.parent_disk(&device).map(|d| Handles::device(&DeviceRef::Disk(d.id.clone()))),
                "member_of_array": inventory.array_holding(&device).map(|a| Handles::device(&DeviceRef::Array(a.uuid.clone()))),
                "member_of_pool": inventory.pool_holding(&device).map(|p| Handles::pool(p.guid)),
                "mounted_at": inventory.mounts_of(&device).iter().map(|m| m.target.clone()).collect::<Vec<_>>(),
            },
            "eligible": reasons.is_empty(),
            "reasons": reasons,
        })
    }

    pub fn md_list(inventory: &Inventory, args: &GenerationArgs) -> Value {
        if let Some(refusal) = args.generation.and_then(|g| stale(inventory, g)) {
            return refusal;
        }
        let arrays: Vec<Value> = inventory
            .arrays
            .iter()
            .map(|array| {
                json!({
                    "id": Handles::device(&DeviceRef::Array(array.uuid.clone())),
                    "name": array.name,
                    "level": array.level.display_name(),
                    "chunk_bytes": array.chunk_bytes,
                    "size_bytes": array.size_bytes,
                    // What the kernel says about this array alone, and what
                    // Dockhand computed from the leaves. They can differ: E-10.
                    "kernel_state": array.state,
                    "computed_health": inventory.array_health(&array.uuid),
                    "slots": array.slots.iter().map(|s| json!({
                        "slot": s.slot,
                        "state": s.state,
                        "device": s.device.as_ref().map(Handles::device),
                        "name": s.device.as_ref().map(|d| inventory.device_label(d)),
                    })).collect::<Vec<_>>(),
                })
            })
            .collect();
        json!({"generation": inventory.generation.0, "arrays": arrays})
    }

    pub fn zfs_list(inventory: &Inventory, args: &GenerationArgs) -> Value {
        if let Some(refusal) = args.generation.and_then(|g| stale(inventory, g)) {
            return refusal;
        }
        let pools: Vec<Value> = inventory
            .pools
            .iter()
            .map(|pool| {
                let consumers = inventory.pool_consumers(pool);
                json!({
                    "guid": Handles::pool(pool.guid),
                    "name": pool.name,
                    "state": pool.state,
                    "raw_size_bytes": pool.size_bytes,
                    "compatibility": pool.compatibility,
                    "vdevs": pool.vdevs.iter().map(|v| json!({
                        "class": v.class, "kind": v.kind, "name": v.name, "state": v.state,
                        "leaves": v.leaves.iter().map(|l| json!({"state": l.state, "device": l.device.as_ref().map(Handles::device)})).collect::<Vec<_>>(),
                    })).collect::<Vec<_>>(),
                    "datasets": pool.datasets.iter().map(|d| json!({
                        "name": d.name, "kind": d.kind, "mountpoint": d.mountpoint, "used_bytes": d.used_bytes, "open": d.open,
                    })).collect::<Vec<_>>(),
                    // Storage names and guest numbers, never guest names: T-64.
                    "proxmox_storage": consumers.storages.iter().map(|s| json!({"name": s.name, "enabled": s.enabled})).collect::<Vec<_>>(),
                    "proxmox_guests": consumers.guests.iter().map(|(g, open)| json!({"vmid": g.vmid, "kind": g.kind, "running": g.running, "open_volumes": open})).collect::<Vec<_>>(),
                })
            })
            .collect();
        json!({"generation": inventory.generation.0, "pools": pools})
    }

    pub fn provider_status(inventory: &Inventory) -> Value {
        json!({"generation": inventory.generation.0, "providers": inventory.providers})
    }

    pub fn catalog_list(args: &CatalogArgs) -> Value {
        let operations: Vec<Value> = Catalog::all()
            .into_iter()
            .filter(|op| args.hazard.as_deref().is_none_or(|h| h == op.hazard.name()))
            .filter(|op| args.manager.as_deref().is_none_or(|m| format!("{:?}", op.manager()).eq_ignore_ascii_case(m)))
            .map(|op| {
                json!({
                    "name": op.name, "does": op.does, "hazard": op.hazard.name(), "scope": op.scope,
                    "needs_root": op.needs.needs_root, "status": op.status.name(), "exercised_in_lab": op.lab,
                    // Nothing is live until it is lab_verified on the running platform.
                    "live_here": false,
                })
            })
            .collect();
        json!({"operations": operations})
    }

    pub fn layout_compare(inventory: &Inventory, args: &LayoutArgs) -> Value {
        if let Some(refusal) = stale(inventory, args.generation) {
            return refusal;
        }
        let mut sizes = Vec::new();
        for id in &args.disk_ids {
            let Some(size) = Handles::resolve(inventory, id).and_then(|d| inventory.device_size(&d)) else {
                return unknown_id(id);
            };
            sizes.push(size);
        }
        let rows = |family| -> Vec<Value> {
            LayoutPicker::compare(family, &sizes)
                .into_iter()
                .map(|row| match row.verdict {
                    Verdict::Legal(f) => json!({
                        "layout": row.label, "legal": true, "usable_bytes": f.usable_bytes,
                        "survives_for_certain": f.guaranteed, "survives_best_case": f.best_case,
                        "grouping": f.grouping, "rebuild": f.rebuild, "growth": f.growth, "note": f.note,
                    }),
                    Verdict::Illegal { reason, nearest } => {
                        json!({"layout": row.label, "legal": false, "reason": reason, "nearest": nearest})
                    }
                })
                .collect()
        };
        json!({"generation": inventory.generation.0, "disks": sizes.len(), "md": rows(Family::Md), "zfs": rows(Family::Zfs)})
    }

    fn intent(inventory: &Inventory, arg: &IntentArg) -> Result<Intent, Value> {
        let device = |id: &String| Handles::resolve(inventory, id).ok_or_else(|| unknown_id(id));
        let disk = |id: &String| Handles::resolve_disk(inventory, id).ok_or_else(|| unknown_id(id));
        Ok(match arg {
            IntentArg::RaidPartitions { disks } => {
                Intent::RaidPartitions { disks: disks.iter().map(disk).collect::<Result<_, _>>()? }
            }
            IntentArg::MdCreate { name, level, members, chunk_bytes, metadata } => {
                let members: Vec<DeviceRef> = members.iter().map(device).collect::<Result<_, _>>()?;
                let near = Raid10Layout { kind: Raid10Kind::Near, copies: 2 };
                let key = match level {
                    LevelArg::Linear => LayoutKey::Md(MdLevel::Linear),
                    LevelArg::Raid0 => LayoutKey::Md(MdLevel::Raid0),
                    LevelArg::Raid1 => LayoutKey::Md(MdLevel::Raid1),
                    LevelArg::Raid4 => LayoutKey::Md(MdLevel::Raid4),
                    LevelArg::Raid5 => LayoutKey::Md(MdLevel::Raid5),
                    LevelArg::Raid6 => LayoutKey::Md(MdLevel::Raid6),
                    LevelArg::Raid10 => LayoutKey::Md(MdLevel::Raid10(near)),
                    LevelArg::Raid1Plus0 => LayoutKey::MdNested(NestedKind::Raid1Plus0),
                    LevelArg::Raid0Plus1 => LayoutKey::MdNested(NestedKind::Raid0Plus1),
                    LevelArg::Raid50 => LayoutKey::MdNested(NestedKind::Raid50),
                    LevelArg::Raid60 => LayoutKey::MdNested(NestedKind::Raid60),
                };
                // An illegal count falls through to the flat form, so the planner explains it.
                let mut spec = MdArraySpec::compose(name, key, &members).unwrap_or_else(|_| {
                    let flat = if let LayoutKey::Md(level) = key { level } else { MdLevel::Raid0 };
                    MdArraySpec::flat(name, flat, &members)
                });
                if let Some(chunk) = chunk_bytes.filter(|_| !spec.is_nested() && spec.chunk_bytes.is_some()) {
                    spec.chunk_bytes = Some(chunk);
                }
                match metadata.as_deref() {
                    None | Some("1.2") => {}
                    Some("1.0") => spec.metadata = dockhand_core::layout::MdMetadata::V1_0,
                    Some(other) => {
                        let d = Diagnostic::error(
                            DiagCode::InvalidGeometry,
                            format!("Metadata {other} is recognized but never created."),
                        );
                        return Err(json!({"outcome": "blocked", "diagnostics": [d], "write_authority": false}));
                    }
                }
                Intent::MdCreate { spec }
            }
            IntentArg::FsFormat { target, label } => {
                Intent::FsFormat { target: FormatTarget::Existing(device(target)?), label: label.clone() }
            }
            IntentArg::FsMount { device: id, mountpoint } => {
                Intent::FsMount { device: device(id)?, mountpoint: mountpoint.clone() }
            }
            IntentArg::ZpoolCreate { name, layout, disks, dataset, guest_disks } => {
                let disks: Vec<_> = disks.iter().map(disk).collect::<Result<_, _>>()?;
                let key = match layout {
                    PoolLayoutArg::Stripe => LayoutKey::ZfsStripe,
                    PoolLayoutArg::Mirror => LayoutKey::ZfsMirror,
                    PoolLayoutArg::Mirrors => LayoutKey::ZfsMirrors,
                    PoolLayoutArg::Raidz1 => LayoutKey::ZfsRaidz(Parity::One),
                    PoolLayoutArg::Raidz2 => LayoutKey::ZfsRaidz(Parity::Two),
                    PoolLayoutArg::Raidz3 => LayoutKey::ZfsRaidz(Parity::Three),
                    PoolLayoutArg::StripedRaidz1 => LayoutKey::ZfsStripedRaidz(Parity::One),
                    PoolLayoutArg::StripedRaidz2 => LayoutKey::ZfsStripedRaidz(Parity::Two),
                    PoolLayoutArg::StripedRaidz3 => LayoutKey::ZfsStripedRaidz(Parity::Three),
                    PoolLayoutArg::Draid1 => LayoutKey::ZfsDraid(Parity::One),
                    PoolLayoutArg::Draid2 => LayoutKey::ZfsDraid(Parity::Two),
                    PoolLayoutArg::Draid3 => LayoutKey::ZfsDraid(Parity::Three),
                };
                let ashift = disks
                    .iter()
                    .filter_map(|d| inventory.disk(d))
                    .map(|d| d.geometry.physical_sector.trailing_zeros() as u8)
                    .max()
                    .unwrap_or(12);
                let spec = PoolSpec::compose(name, key, &disks, ashift).map_err(|e| {
                    let reason = match e {
                        dockhand_core::layout::ComposeError::Illegal(reason) => reason,
                        dockhand_core::layout::ComposeError::WrongFamily => "That is not a pool layout.".to_owned(),
                    };
                    json!({"outcome": "blocked", "diagnostics": [Diagnostic::error(DiagCode::LayoutTooFew, reason)], "write_authority": false})
                })?;
                let purpose =
                    if guest_disks.unwrap_or(false) { PoolPurpose::GuestDisks } else { PoolPurpose::ThisHostOnly };
                let dataset = dataset.as_ref().map(|d| (d.clone(), format!("/{name}/{d}")));
                Intent::ZpoolCreate { spec, dataset, purpose, allow_mixed: false }
            }
            IntentArg::ZpoolExport { pool } => {
                Intent::ZpoolExport { pool: Handles::resolve_pool(inventory, pool).ok_or_else(|| unknown_id(pool))? }
            }
        })
    }

    /// Ready with the rendered plan, needs with remedies, or blocked with
    /// diagnostics. Never write authority: an exported proposal must be
    /// replanned and locally approved.
    pub fn plan_preview(inventory: &Inventory, args: &PlanArgs) -> Value {
        if let Some(refusal) = stale(inventory, args.generation) {
            return refusal;
        }
        let intent = match Self::intent(inventory, &args.intent) {
            Ok(intent) => intent,
            Err(refusal) => return refusal,
        };
        match Planner::plan(inventory, &intent) {
            PlanOutcome::Ready(plan) => {
                let rendered = plan.render(&Argv);
                let mut answer = json!({
                    "outcome": "ready",
                    "generation": inventory.generation.0,
                    "plan_suffix": rendered.digest,
                    // The same text the terminal's review page shows.
                    "rendered_plan": rendered.text,
                    "notices": plan.notices,
                    "acknowledgements": plan.acknowledgements,
                    "write_authority": false,
                });
                if let Intent::MdCreate { spec } = &intent {
                    let survival = spec.shape().claimed();
                    answer["ordered_slots"] =
                        json!(spec.leaf_members().into_iter().map(Handles::device).collect::<Vec<_>>());
                    answer["full_stripe_bytes"] = json!(spec.full_stripe_bytes());
                    answer["tolerated_failures"] = json!(survival.guaranteed);
                    answer["best_case_failures"] = json!(survival.best_case);
                }
                if let Some(Action::Display { argv, .. }) = plan.steps.last().map(|s| &s.action) {
                    answer["displayed_line"] = json!(argv.join(" "));
                }
                answer
            }
            PlanOutcome::Needs { because, remedies } => {
                json!({"outcome": "needs", "because": because, "remedies": remedies, "write_authority": false})
            }
            PlanOutcome::Blocked { diagnostics } => {
                json!({"outcome": "blocked", "diagnostics": diagnostics, "write_authority": false})
            }
        }
    }

    /// There is no executor behind MCP, so there is no journal to summarize.
    pub fn operation_status(args: &OperationArgs) -> Value {
        json!({"operation_id": args.operation_id, "status": "unavailable", "because": "MCP is read and plan only. No operation was started from here."})
    }
}
