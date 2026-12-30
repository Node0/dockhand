//! Phase 4, fixture side: the stages, the safety rules on them, and the
//! refusal contract. T-11, T-13 to T-15, T-41, T-45, T-46, T-54 to T-63.
use dockhand_core::diagnostic::DiagCode;
use dockhand_core::ids::{DeviceRef, DiskId};
use dockhand_core::inventory::{Health, Inventory, MemberState, ProtectReason};
use dockhand_core::layout::{
    Consistency, LayoutKey, LayoutPicker, MdArraySpec, MdLevel, NestedKind, Parity, PoolSpec, Raid10Kind, Raid10Layout,
    Vdev,
};
use dockhand_core::lifecycle::Phase;
use dockhand_core::plan::{Action, Lowering, Plan, PlanOutcome};
use dockhand_core::planner::{CacheRecommendation, DatasetChange, Intent, Planner, PoolPurpose};
use dockhand_core::pve::PveView;
use dockhand_core::remedy::{Grade, Remedy};
use dockhand_providers::argv::Argv;
use dockhand_providers::sim::{Fault, SimHost, Stage, StepPhase};

fn ready(inventory: &Inventory, intent: &Intent) -> Plan {
    match Planner::plan(inventory, intent) {
        PlanOutcome::Ready(plan) => *plan,
        other => panic!("expected a ready plan for {intent:?}, got {other:?}"),
    }
}

fn disk(inventory: &Inventory, kname: &str) -> DiskId {
    inventory.disks.iter().find(|d| d.kname == kname).unwrap_or_else(|| panic!("no disk {kname}")).id.clone()
}

fn blank_named(inventory: &Inventory, prefix: &str) -> Vec<DiskId> {
    inventory.disks.iter().filter(|d| d.kname.starts_with(prefix) && d.is_blank()).map(|d| d.id.clone()).collect()
}

fn pool_create(spec: PoolSpec) -> Intent {
    Intent::ZpoolCreate { spec, dataset: None, purpose: PoolPurpose::ThisHostOnly, allow_mixed: false }
}

#[test]
fn every_stage_builds_and_models_the_fixture() {
    for stage in Stage::ALL {
        let inventory = stage.inventory();
        assert_eq!(Stage::from_name(stage.name()), Some(stage));
        assert_eq!(inventory.host.product.is_proxmox(), stage.is_proxmox(), "{stage:?}");
        let nvme = inventory.disks.iter().filter(|d| d.geometry.size_bytes == 2_000_398_934_016).count();
        assert!(nvme >= 3, "{stage:?} models three 2 TB NVMe namespaces");
        assert_eq!(inventory.disks.iter().filter(|d| d.kname.starts_with("sd") && d.model.contains("HDD")).count(), 8);
        // The system's own disks are always known and protected.
        let protection = inventory.protection();
        assert!(protection.chain_broken.is_none(), "{stage:?}: {:?}", protection.chain_broken);
        assert!(!protection.disks.is_empty(), "{stage:?} protects its boot disk");
    }
    assert_eq!(Stage::Prepared.inventory().generation.0, 42);
    let boot = Stage::PveRpoolBoot.inventory();
    assert_eq!(boot.disks[0].geometry.size_bytes, 1_000_204_886_016);
    // The installer layout: BIOS boot, EFI of 1024 MiB, then the system partition (S-11).
    assert_eq!(boot.disks[0].partitions.len(), 3);
    assert_eq!(boot.disks[0].partitions[1].extent.sectors() * 512, 1024 << 20);
}

#[test]
fn the_simulated_cache_workflow_ends_with_exactly_one_mount() {
    let before = Stage::Blank.inventory();
    let after = Stage::Mounted.inventory();
    let mounts: Vec<_> = after.mounts.iter().filter(|m| m.target == "/srv/cache").collect();
    assert_eq!(mounts.len(), 1);
    let cache = after.array_named("cache").unwrap();
    assert_eq!(mounts[0].source, dockhand_core::inventory::BlockSource::Device(DeviceRef::Array(cache.uuid.clone())));
    // No individual slot is formatted: members carry only the MD signature.
    for slot in &cache.slots {
        let signature = after.device_signature(slot.device.as_ref().unwrap()).unwrap();
        assert_eq!(signature.kind, dockhand_core::inventory::SigKind::LinuxRaidMember);
    }
    // The boot device and the HDDs are untouched.
    for kname in ["sda", "sdb", "sdc", "sdd", "sde", "sdf", "sdg", "sdh", "sdi"] {
        let id = dockhand_core::ids::StableId::Device(DeviceRef::Disk(disk(&before, kname)));
        assert_eq!(before.fingerprint(&id), after.fingerprint(&id), "{kname} changed");
    }
    assert_eq!(cache.chunk_bytes.unwrap() * 3, 1_572_864, "full stripe is 3 x 512 KiB");
}

// T-11: a failed leg makes the composite FAILED although the outer array says clean.
#[test]
fn t11_failed_leg_fails_the_composite_while_the_outer_says_clean() {
    let healthy = Stage::Raid50Active.inventory();
    let fifty = healthy.array_named("fifty").unwrap();
    assert_eq!(healthy.array_health(&fifty.uuid), Health::Healthy);
    let failed = Stage::Raid50LegFailed.inventory();
    let fifty = failed.array_named("fifty").unwrap();
    assert_eq!(fifty.state, dockhand_core::inventory::ArrayState::Clean, "the kernel still says clean (E-10)");
    assert_eq!(failed.array_health(&fifty.uuid), Health::Failed);
    // One lost member of one leg is degraded, not failed.
    let mut degraded = healthy.clone();
    degraded.arrays.iter_mut().find(|a| a.name == "fifty-l1").unwrap().slots[2].state = MemberState::Faulty;
    assert_eq!(degraded.array_health(&degraded.array_named("fifty").unwrap().uuid), Health::Degraded);
}

// T-13: a second failure that would lose the array is blocked before mdadm is launched.
#[test]
fn t13_second_failure_is_blocked_before_launch() {
    let mut inventory = Stage::Raid50Active.inventory();
    let leg = inventory.array_named("fifty-l0").unwrap().clone();
    let first = leg.slots[0].device.clone().unwrap();
    let second = leg.slots[1].device.clone().unwrap();
    // The first failure is survivable, so only the "planned" status stops it.
    let outcome = Planner::plan(&inventory, &Intent::MdFail { array: leg.uuid.clone(), member: first.clone() });
    assert!(outcome.has_code(DiagCode::NotLabVerified) && !outcome.has_code(DiagCode::RedundancyLost));
    inventory.arrays.iter_mut().find(|a| a.name == "fifty-l0").unwrap().slots[0].state = MemberState::Faulty;
    let outcome = Planner::plan(&inventory, &Intent::MdFail { array: leg.uuid.clone(), member: second });
    assert!(outcome.has_code(DiagCode::RedundancyLost), "{outcome:?}");
    let text = outcome.diagnostics()[0].render();
    assert!(text.contains("would lose array \"fifty-l0\""), "{text}");
    assert!(text.contains("already missing 1 member and tolerates 1"), "{text}");
    // A RAID 0 has nothing to lose a member from.
    let cache = Stage::ArrayActive.inventory();
    let array = cache.array_named("cache").unwrap();
    let member = array.slots[0].device.clone().unwrap();
    assert!(
        Planner::plan(&cache, &Intent::MdFail { array: array.uuid.clone(), member }).has_code(DiagCode::RedundancyLost)
    );
}

fn raid50_plan(host: &mut SimHost) -> Plan {
    let disks: Vec<DiskId> = blank_named(host.inventory(), "sd").into_iter().take(6).collect();
    let partition = ready(host.inventory(), &Intent::RaidPartitions { disks: disks.clone() });
    assert!(host.apply(&partition).verified());
    let members: Vec<DeviceRef> =
        disks.iter().map(|d| DeviceRef::Part(host.inventory().disk(d).unwrap().partitions[0].id.clone())).collect();
    let spec = MdArraySpec::compose("fifty", LayoutKey::MdNested(NestedKind::Raid50), &members).unwrap();
    ready(host.inventory(), &Intent::MdCreate { spec })
}

// T-14: a stale superblock exposed inside a new leg stops the plan before the outer create.
#[test]
fn t14_stale_signature_in_a_leg_stops_before_the_outer_create() {
    let mut host = SimHost::at(Stage::Blank);
    let plan = raid50_plan(&mut host);
    host.inject(Fault::StaleSignatureInLeg("fifty-l1".into()));
    let execution = host.apply(&plan);
    assert_eq!(execution.phase, Phase::Partial);
    assert!(execution.diagnostics.iter().any(|d| d.code == DiagCode::StaleLegSignature));
    let phases: Vec<StepPhase> = execution.steps.iter().map(|s| s.phase).collect();
    assert_eq!(phases, [StepPhase::Verified, StepPhase::Verified, StepPhase::Skipped]);
    assert!(host.inventory().array_named("fifty").is_none(), "the outer array was not created");
    assert!(execution.diagnostics[0].advice.as_ref().unwrap().contains("fs.clear_signature"));
}

// T-15: no create argv contains --run; every one contains --metadata; every
// redundant level states its consistency choice.
#[test]
fn t15_create_argv_never_runs_blind() {
    let prepared = Stage::Prepared.inventory();
    let host = SimHost::new(prepared.clone());
    let members: Vec<DeviceRef> =
        ["nvme0n1p1", "nvme1n1p1", "nvme2n1p1"].iter().map(|k| host.part_ref(k).unwrap()).collect();
    let near = MdLevel::Raid10(Raid10Layout { kind: Raid10Kind::Near, copies: 2 });
    let mut specs: Vec<MdArraySpec> =
        [MdLevel::Raid0, MdLevel::Raid1, MdLevel::Raid4, MdLevel::Raid5, near, MdLevel::Linear]
            .into_iter()
            .map(|level| MdArraySpec::flat("probe", level, &members))
            .collect();
    let mut ppl = MdArraySpec::flat("probe", MdLevel::Raid5, &members);
    ppl.consistency = Consistency::PartialParityLog;
    specs.push(ppl);
    let mut plans: Vec<Plan> = specs.into_iter().map(|spec| ready(&prepared, &Intent::MdCreate { spec })).collect();
    let mut nested_host = SimHost::at(Stage::Blank);
    plans.push(raid50_plan(&mut nested_host));
    let mut creates = 0;
    for plan in &plans {
        for step in &plan.steps {
            let Action::MdCreate { level, .. } = &step.action else { continue };
            for argv in Argv.argv(&step.action) {
                creates += 1;
                assert!(
                    !argv.iter().any(|a| a == "--run" || a == "-R" || a == "--force" || a == "--assume-clean"),
                    "{argv:?}"
                );
                assert!(argv.iter().any(|a| a.starts_with("--metadata=")), "{argv:?}");
                let states_consistency =
                    argv.iter().any(|a| a.starts_with("--bitmap=") || a.starts_with("--consistency-policy="));
                assert_eq!(states_consistency, level.has_redundancy(), "{argv:?}");
                assert!(!argv.iter().any(|a| a == "sudo"));
            }
        }
    }
    assert_eq!(creates, 10);
}

// T-41: the mixed layouts of E-11 are blocked by the planner.
#[test]
fn t41_mixed_layouts_are_blocked() {
    let inventory = Stage::Blank.inventory();
    let d = blank_named(&inventory, "sd");
    let base = PoolSpec::compose("tank", LayoutKey::ZfsMirror, &d[..2], 12).unwrap();
    // Mirror plus RAIDZ1.
    let mut mixed = base.clone();
    mixed.data.push(Vdev::Raidz { parity: Parity::One, disks: d[2..5].to_vec() });
    assert!(Planner::plan(&inventory, &pool_create(mixed.clone())).has_code(DiagCode::MixedVdevs));
    // Three-disk RAIDZ1 plus four-disk RAIDZ1.
    let mut lopsided = base.clone();
    lopsided.data = vec![
        Vdev::Raidz { parity: Parity::One, disks: d[..3].to_vec() },
        Vdev::Raidz { parity: Parity::One, disks: d[3..7].to_vec() },
    ];
    assert!(Planner::plan(&inventory, &pool_create(lopsided)).has_code(DiagCode::MixedVdevs));
    // A deliberate exception is a separate acknowledgement on the review page.
    let Intent::ZpoolCreate { spec, dataset, purpose, .. } = pool_create(mixed) else { unreachable!() };
    let plan = ready(&inventory, &Intent::ZpoolCreate { spec, dataset, purpose, allow_mixed: true });
    assert!(plan.acknowledgements.iter().any(|a| a.key == "mixed_vdevs"));
    // An unmirrored special vdev beside mirrors loses the pool with it.
    let mut weak = base;
    weak.special = vec![Vdev::Disk(d[7].clone())];
    assert!(Planner::plan(&inventory, &pool_create(weak)).has_code(DiagCode::SupportVdevWeaker));
}

// T-45 (planning side): an open volume blocks export and destroy before launch.
#[test]
fn t45_open_volume_blocks_export_and_destroy_before_launch() {
    let mut inventory = Stage::MirrorsOnline.inventory();
    let tank = inventory.pool_named("tank").unwrap().guid;
    let free = inventory.pool_named("tank").unwrap().free_bytes;
    inventory.pools[0].datasets.push(dockhand_core::inventory::Dataset {
        name: "tank/vol0".into(),
        kind: dockhand_core::inventory::DatasetKind::Volume,
        mountpoint: None,
        mounted: false,
        used_bytes: 1 << 30,
        available_bytes: free,
        open: true,
    });
    for intent in [Intent::ZpoolExport { pool: tank }, Intent::ZpoolDestroy { pool: tank }] {
        let outcome = Planner::plan(&inventory, &intent);
        assert!(outcome.has_code(DiagCode::VolumeOpen), "{intent:?}: {outcome:?}");
    }
    // If an export is launched anyway and does not return, the outcome is uncertain.
    let mut host = SimHost::at(Stage::MirrorsOnline);
    let plan = ready(host.inventory(), &Intent::ZpoolExport { pool: tank });
    host.inject(Fault::TimeoutStep(0));
    let execution = host.apply(&plan);
    assert_eq!(execution.phase, Phase::Uncertain);
    assert!(execution.diagnostics.iter().any(|d| d.code == DiagCode::Uncertain));
    assert!(host.writes().is_empty(), "a timeout is never reported as a completed write");
}

// T-46: the portability question states the loss of RAIDZ expansion for RAIDZ layouts, and only for those.
#[test]
fn t46_portability_cost_is_stated_only_for_raidz() {
    let inventory = Stage::Blank.inventory();
    let d = blank_named(&inventory, "sd");
    for key in LayoutPicker::ZFS_KEYS {
        let Ok(spec) = PoolSpec::compose("tank", key, &d, 12) else { continue };
        let is_raidz = spec.has_raidz();
        let plan = ready(&inventory, &pool_create(spec));
        let stated = plan.notices.iter().any(|n| n.code == DiagCode::FeatureOffForPortability);
        assert_eq!(stated, is_raidz, "{key:?}");
    }
    // Expansion on a portable pool is refused with the actual reason, before the fact (E-26).
    let online = Stage::VaultOnline.inventory();
    assert!(online.pool_named("vault").unwrap().compatibility.is_some());
    let mut unprotected = online.clone();
    unprotected.protected_pools.clear();
    let vault = online.pool_named("vault").unwrap().guid;
    let outcome =
        Planner::plan(&unprotected, &Intent::ZpoolRaidzExpand { pool: vault, new_disk: disk(&online, "sda") });
    assert!(outcome.has_code(DiagCode::FeatureOffForPortability));
    // On both LTS releases the tools are older than 2.3 (E-12).
    assert!(outcome.has_code(DiagCode::VersionUnsupported));
}

// T-54: an unreadable storage configuration blocks every write, keeps inventory usable, and explains how to start as root.
#[test]
fn t54_unreadable_configuration_blocks_every_write() {
    let inventory = Stage::PveConfigUnreadable.inventory();
    assert_eq!(inventory.disks.len(), 12, "inventory stays usable");
    let nvme = blank_named(&inventory, "nvme");
    let hdd = blank_named(&inventory, "sd");
    let rpool = inventory.pool_named("rpool").unwrap().guid;
    let intents = [
        Intent::RaidPartitions { disks: nvme.clone() },
        pool_create(PoolSpec::compose("fast", LayoutKey::ZfsStripe, &nvme, 12).unwrap()),
        pool_create(PoolSpec::compose("tank", LayoutKey::ZfsMirrors, &hdd, 12).unwrap()),
        Intent::ZpoolExport { pool: rpool },
        Intent::DatasetChange { dataset: "rpool/data".into(), change: DatasetChange::Unmount },
    ];
    for intent in &intents {
        let outcome = Planner::plan(&inventory, intent);
        assert!(outcome.has_code(DiagCode::PveConfigUnreadable), "{intent:?}: {outcome:?}");
    }
    let block = inventory.pve_write_block().unwrap();
    assert!(block.advice.as_ref().unwrap().contains("Start Dockhand as root"));
    assert!(matches!(block.remedy, Some(Remedy::RunCommand { grade: Grade::Documented, .. })));
    // Layout comparison still works without the configuration (open decision 5).
    assert!(!LayoutPicker::compare(dockhand_core::layout::Family::Zfs, &[2_000_398_934_016; 3]).is_empty());
}

// T-55: /etc/pve existing without the cluster filesystem mounted is "unknown", never "no storage registered".
#[test]
fn t55_cluster_filesystem_down_is_unknown_not_empty() {
    let inventory = Stage::PveClusterFsDown.inventory();
    assert!(matches!(inventory.pve, PveView::Unreadable(_)));
    let block = inventory.pve_write_block().unwrap();
    assert_eq!(block.code, DiagCode::PveConfigUnreadable);
    assert!(block.advice.unwrap().contains("does not mean nothing is registered"));
    let nvme = blank_named(&inventory, "nvme");
    assert!(Planner::plan(&inventory, &Intent::RaidPartitions { disks: nvme }).has_code(DiagCode::PveConfigUnreadable));
}

// T-56: export, destroy, unmount, and mountpoint changes name the affected
// storage and guests and are blocked. Disabling the storage and stopping the
// guests clears the block for export and unmount. Destroy stays blocked while
// any guest configuration refers to the pool.
#[test]
fn t56_taking_storage_away_is_blocked_until_safe() {
    let mut host = SimHost::at(Stage::PveStorageRegistered);
    let tank = host.inventory().pool_named("tank").unwrap().guid;
    let export = Intent::ZpoolExport { pool: tank };
    let destroy = Intent::ZpoolDestroy { pool: tank };
    let unmount = Intent::DatasetChange { dataset: "tank/guests".into(), change: DatasetChange::Unmount };
    let remount = Intent::DatasetChange { dataset: "tank/guests".into(), change: DatasetChange::SetMountpoint };
    for intent in [&export, &destroy, &unmount, &remount] {
        let outcome = Planner::plan(host.inventory(), intent);
        assert!(outcome.has_code(DiagCode::PveStorageActive), "{intent:?}: {outcome:?}");
        assert!(outcome.has_code(DiagCode::PveGuestUses), "{intent:?}");
        let text: String = outcome.diagnostics().iter().map(|d| d.render()).collect::<Vec<_>>().join("\n");
        assert!(text.contains("tank-guests") && text.contains("VM 102"), "{text}");
    }
    let outcome = Planner::plan(host.inventory(), &export);
    let active = outcome.diagnostics().iter().find(|d| d.code == DiagCode::PveStorageActive).unwrap();
    assert_eq!(active.cause, "Pool tank backs Proxmox storage \"tank-guests\", used by VM 102 (running).");
    assert!(active.advice.as_ref().unwrap().contains("within seconds"));
    let Some(Remedy::RunCommand { argv, .. }) = &active.remedy else { panic!("the remedy is a displayed command") };
    assert_eq!(argv.join(" "), "pvesm set tank-guests --disable 1");
    assert!(outcome.has_code(DiagCode::VolumeOpen), "VM 102 has a disk open (E-25)");
    assert!(host.writes().is_empty(), "a refused plan writes nothing");

    host.pve_disable_storage("tank-guests");
    assert!(Planner::plan(host.inventory(), &export).has_code(DiagCode::PveGuestUses), "VM 102 still runs");
    host.pve_stop_guest(102);
    let plan = ready(host.inventory(), &export);
    assert!(plan.afterward.iter().any(|a| a.lines == ["pvesm set tank-guests --disable 0"]));
    assert!(plan.notices.iter().any(|n| n.cause.contains("CT 101 will not start until the pool is back")));
    // Unmount is no longer blocked by Proxmox either; only its planned status remains.
    let outcome = Planner::plan(host.inventory(), &unmount);
    assert!(outcome.has_code(DiagCode::NotLabVerified) && !outcome.has_code(DiagCode::PveStorageActive));
    // Destroy stays blocked: stopped guests still refer to the pool.
    let outcome = Planner::plan(host.inventory(), &destroy);
    assert!(outcome.has_code(DiagCode::PveGuestUses), "{outcome:?}");
    assert!(outcome.diagnostics().iter().any(|d| d.cause.contains("is stopped, but its configuration still refers")));
    assert!(host.apply(&plan).verified());
    assert!(host.inventory().pool_named("tank").is_none());
}

// T-57: a disk passed to a VM by path, by PCI address, or by a named PCI
// mapping is a consumer even when the VM is stopped and the disk looks blank.
#[test]
fn t57_passed_through_disks_are_consumers_even_when_blank() {
    let inventory = Stage::PvePassthrough.inventory();
    for kname in ["sdb", "nvme2n1"] {
        let id = disk(&inventory, kname);
        assert!(inventory.disk(&id).unwrap().is_blank(), "{kname} looks blank to the host");
        let blockers = inventory.disk_blockers(&id);
        let passed =
            blockers.iter().find(|d| d.code == DiagCode::DevicePassedThrough).unwrap_or_else(|| panic!("{kname}"));
        assert!(passed.cause.contains("VM 102 (stopped)"), "{}", passed.cause);
    }
    let nvme = blank_named(&inventory, "nvme");
    let stripe = PoolSpec::compose("fast", LayoutKey::ZfsStripe, &nvme, 12).unwrap();
    assert!(Planner::plan(&inventory, &pool_create(stripe)).has_code(DiagCode::DevicePassedThrough));
    assert!(Planner::plan(&inventory, &Intent::RaidPartitions { disks: nvme }).has_code(DiagCode::DevicePassedThrough));
    // The other drives stay eligible.
    assert!(inventory.disk_blockers(&disk(&inventory, "nvme1n1")).is_empty());
}

// T-58 (planning side): after pool creation, the registration line names the child dataset.
#[test]
fn t58_registration_line_names_the_child_dataset() {
    let inventory = Stage::PveRpoolBoot.inventory();
    let spec = PoolSpec::compose("tank", LayoutKey::ZfsMirrors, &blank_named(&inventory, "sd"), 12).unwrap();
    let guests = Some(("guests".to_owned(), "/tank/guests".to_owned()));
    let plan = ready(
        &inventory,
        &Intent::ZpoolCreate {
            spec: spec.clone(),
            dataset: guests.clone(),
            purpose: PoolPurpose::GuestDisks,
            allow_mixed: false,
        },
    );
    let Some(Action::Display { argv, grade }) = plan.steps.last().map(|s| &s.action) else {
        panic!("last step displays the line")
    };
    assert_eq!(argv.join(" "), "pvesm add zfspool tank-guests --pool tank/guests --content images,rootdir");
    assert_eq!(*grade, Grade::Documented, "not confirmed on a real Proxmox host");
    // "This host only" does not show it (open decision 6), and neither does Ubuntu.
    let host_only = ready(
        &inventory,
        &Intent::ZpoolCreate {
            spec: spec.clone(),
            dataset: guests.clone(),
            purpose: PoolPurpose::ThisHostOnly,
            allow_mixed: false,
        },
    );
    assert!(!host_only.steps.iter().any(|s| matches!(s.action, Action::Display { .. })));
    let ubuntu = Stage::Blank.inventory();
    let spec = PoolSpec::compose("tank", LayoutKey::ZfsMirrors, &blank_named(&ubuntu, "sd"), 12).unwrap();
    let plan = ready(
        &ubuntu,
        &Intent::ZpoolCreate { spec, dataset: guests, purpose: PoolPurpose::GuestDisks, allow_mixed: false },
    );
    assert!(!plan.steps.iter().any(|s| matches!(s.action, Action::Display { .. })));
    // Applying it leaves the pool root unmounted and the child mounted (DH-20).
    let mut host = SimHost::new(inventory);
    let spec = PoolSpec::compose("tank", LayoutKey::ZfsMirrors, &blank_named(host.inventory(), "sd"), 12).unwrap();
    let plan = ready(
        host.inventory(),
        &Intent::ZpoolCreate {
            spec,
            dataset: Some(("guests".into(), "/tank/guests".into())),
            purpose: PoolPurpose::GuestDisks,
            allow_mixed: false,
        },
    );
    assert!(host.apply(&plan).verified());
    let tank = host.inventory().pool_named("tank").unwrap();
    assert_eq!(tank.datasets[0].mountpoint, None);
    assert_eq!(tank.datasets[1].mountpoint.as_deref(), Some("/tank/guests"));
}

// T-60: an NVMe boot disk identical in model and size to the cache disks is
// never eligible, before or after renumbering.
#[test]
fn t60_lookalike_boot_disk_is_never_eligible() {
    let mut host = SimHost::at(Stage::PveLookalikeBoot);
    let boot = disk(host.inventory(), "nvme0n1");
    let cache = disk(host.inventory(), "nvme1n1");
    {
        let inv = host.inventory();
        let (b, c) = (inv.disk(&boot).unwrap(), inv.disk(&cache).unwrap());
        assert_eq!((&b.model, b.geometry.size_bytes, b.transport), (&c.model, c.geometry.size_bytes, c.transport));
    }
    for round in 0..3 {
        let inventory = host.inventory();
        let blockers = inventory.disk_blockers(&boot);
        assert!(blockers.iter().any(|d| d.code == DiagCode::BootDisk), "round {round}: {blockers:?}");
        assert!(inventory.disk_blockers(&cache).is_empty(), "round {round}");
        let all_nvme: Vec<DiskId> =
            inventory.disks.iter().filter(|d| d.kname.starts_with("nvme")).map(|d| d.id.clone()).collect();
        assert_eq!(all_nvme.len(), 4);
        let stripe = PoolSpec::compose("fast", LayoutKey::ZfsStripe, &all_nvme, 12).unwrap();
        assert!(Planner::plan(inventory, &pool_create(stripe)).has_code(DiagCode::BootDisk));
        assert!(Planner::plan(inventory, &Intent::RaidPartitions { disks: all_nvme }).has_code(DiagCode::BootDisk));
        // After a reboot the kernel may call the boot disk something else.
        host.renumber_nvme();
    }
    assert_ne!(host.inventory().disk(&boot).unwrap().kname, "nvme0n1");
}

// T-61: LVM boot, rpool boot, a boot partition that is listed but not
// mounted, and a 4Kn disk with no BIOS boot partition are all protected.
#[test]
fn t61_every_boot_layout_is_protected() {
    let lvm = Stage::PveLvmBoot.inventory();
    let reasons = lvm.protection();
    let boot = disk(&lvm, "nvme0n1");
    assert!(
        reasons.reasons(&boot).contains(&ProtectReason::BacksMount("/".into())),
        "root on LVM is followed to its disk"
    );
    assert!(reasons.reasons(&boot).contains(&ProtectReason::ActiveSwap));

    let rpool = Stage::PveRpoolBoot.inventory();
    let protection = rpool.protection();
    let boot = disk(&rpool, "nvme0n1");
    assert!(protection.reasons(&boot).contains(&ProtectReason::RootPool("rpool".into())));
    assert!(protection.pools.contains(&"rpool".to_owned()), "rpool is protected as a whole");
    // The EFI partition is not mounted here; the boot partition list protects it (S-12).
    assert!(!rpool.mounts.iter().any(|m| m.target.contains("efi")));
    assert!(protection.reasons(&boot).contains(&ProtectReason::PveBootPartition));

    let four_k = Stage::PveBoot4kn.inventory();
    let boot = disk(&four_k, "nvme0n1");
    assert_eq!(four_k.disk(&boot).unwrap().partitions.len(), 2, "no BIOS boot partition on 4Kn (S-11)");
    assert!(four_k.protection().is_protected(&boot));

    let mirror = Stage::PveRpoolMirrorDegraded.inventory();
    for kname in ["nvme0n1", "nvme1n1"] {
        assert!(mirror.protection().is_protected(&disk(&mirror, kname)), "{kname}");
    }
    // A plain replace on rpool is refused, with the documentation link.
    let rpool_guid = mirror.pool_named("rpool").unwrap().guid;
    let outcome =
        Planner::plan(&mirror, &Intent::ZpoolReplace { pool: rpool_guid, new_disk: disk(&mirror, "nvme2n1") });
    assert!(outcome.has_code(DiagCode::BootDisk));
    assert!(matches!(outcome.diagnostics()[0].remedy, Some(Remedy::ReadDocs { .. })));
    // Everything but observation and scrub is blocked on a protected pool.
    assert!(
        Planner::plan(&rpool, &Intent::ZpoolExport { pool: rpool.pool_named("rpool").unwrap().guid })
            .has_code(DiagCode::Protected)
    );
    // If the chain from root cannot be followed, no disk on the host is eligible.
    let mut broken = lvm.clone();
    broken.volume_groups.clear();
    let any = disk(&broken, "nvme2n1");
    assert!(broken.disk_blockers(&any).iter().any(|d| d.code == DiagCode::Protected));
}

// T-62: guest volumes can be inspected but not destroyed, renamed, rolled back, or snapshotted.
#[test]
fn t62_guest_volumes_cannot_be_changed() {
    let inventory = Stage::PveStorageRegistered.inventory();
    for volume in ["tank/guests/vm-102-disk-0", "tank/guests/subvol-101-disk-0"] {
        assert!(inventory.pool_named("tank").unwrap().datasets.iter().any(|d| d.name == volume), "it is visible");
        for change in [DatasetChange::Destroy, DatasetChange::Rename, DatasetChange::Rollback, DatasetChange::Snapshot]
        {
            let outcome = Planner::plan(&inventory, &Intent::DatasetChange { dataset: volume.into(), change });
            assert!(outcome.has_code(DiagCode::PveOwnedVolume), "{volume} {change:?}: {outcome:?}");
        }
    }
    // A snapshot of a dataset that is not a guest volume is not owned by Proxmox.
    let outcome = Planner::plan(
        &inventory,
        &Intent::DatasetChange { dataset: "tank/guests".into(), change: DatasetChange::Snapshot },
    );
    assert!(!outcome.has_code(DiagCode::PveOwnedVolume));
}

// T-63: on Proxmox VE the cache recommendation is a three-disk ZFS stripe,
// and MD shows the support notice. On Ubuntu neither appears.
#[test]
fn t63_cache_recommendation_and_md_notice_follow_the_product() {
    let mut pve = SimHost::at(Stage::PveRpoolBoot);
    assert_eq!(Planner::cache_recommendation(pve.inventory()), CacheRecommendation::ZfsStripe);
    let disks = blank_named(pve.inventory(), "nvme");
    let partition = ready(pve.inventory(), &Intent::RaidPartitions { disks: disks.clone() });
    assert!(pve.apply(&partition).verified());
    let members: Vec<DeviceRef> =
        disks.iter().map(|d| DeviceRef::Part(pve.inventory().disk(d).unwrap().partitions[0].id.clone())).collect();
    let plan =
        ready(pve.inventory(), &Intent::MdCreate { spec: MdArraySpec::flat("scratch", MdLevel::Raid0, &members) });
    let notice = plan
        .notices
        .iter()
        .find(|n| n.code == DiagCode::MdUnsupportedByProxmox)
        .expect("MD remains available, with the notice");
    assert!(notice.cause.starts_with("Proxmox VE does not support Linux software RAID."));
    assert!(plan.render(&Argv).text.contains("MD_UNSUPPORTED_BY_PROXMOX"));

    let ubuntu = Stage::Prepared.inventory();
    assert_eq!(Planner::cache_recommendation(&ubuntu), CacheRecommendation::MdRaid0);
    let host = SimHost::new(ubuntu.clone());
    let members: Vec<DeviceRef> =
        ["nvme0n1p1", "nvme1n1p1", "nvme2n1p1"].iter().map(|k| host.part_ref(k).unwrap()).collect();
    let plan = ready(&ubuntu, &Intent::MdCreate { spec: MdArraySpec::flat("cache", MdLevel::Raid0, &members) });
    assert!(plan.notices.is_empty());
}
