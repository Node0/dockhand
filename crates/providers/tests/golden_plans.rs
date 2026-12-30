//! Phase 3: one renderer, with golden files. Run with DOCKHAND_BLESS=1 to
//! rewrite the files after an intended change, then review the diff.
use dockhand_core::ids::{DeviceRef, DiskId};
use dockhand_core::inventory::Inventory;
use dockhand_core::layout::{LayoutKey, MdArraySpec, MdLevel, NestedKind, Parity, PoolSpec};
use dockhand_core::plan::Plan;
use dockhand_core::planner::{FormatTarget, Intent, Planner, PoolPurpose};
use dockhand_providers::argv::Argv;
use dockhand_providers::sim::{SimHost, Stage};

fn golden(name: &str, plan: &Plan) -> String {
    let rendered = plan.render(&Argv);
    let path = format!("{}/tests/golden/{name}.plan", env!("CARGO_MANIFEST_DIR"));
    if std::env::var_os("DOCKHAND_BLESS").is_some() {
        std::fs::write(&path, &rendered.text).expect("write golden file");
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("missing golden file {path}"));
    assert_eq!(rendered.text, expected, "rendered plan differs from {path}");
    // Every hint is one line that starts with the greppable prefix.
    for line in rendered.text.lines().filter(|l| l.starts_with('#')) {
        assert!(line.starts_with("# [Dockhand]"), "{line}");
    }
    assert!(!rendered.text.contains("sudo"), "stored commands are bare (DH-15)");
    assert!(rendered.text.lines().next().unwrap().contains(&format!("plan {}", rendered.digest)));
    rendered.text
}

fn plan(inventory: &Inventory, intent: Intent) -> Plan {
    match Planner::plan(inventory, &intent) {
        dockhand_core::plan::PlanOutcome::Ready(plan) => *plan,
        other => panic!("expected a ready plan, got {other:?}"),
    }
}

fn hdds(inventory: &Inventory) -> Vec<DiskId> {
    inventory.disks.iter().filter(|d| d.kname.starts_with("sd") && d.is_blank()).map(|d| d.id.clone()).collect()
}

/// Partitions every blank HDD and returns the new Linux RAID members.
fn hdd_members(host: &mut SimHost, count: usize) -> Vec<DeviceRef> {
    let disks: Vec<DiskId> = hdds(host.inventory()).into_iter().take(count).collect();
    let partition = plan(host.inventory(), Intent::RaidPartitions { disks: disks.clone() });
    assert!(host.apply(&partition).verified());
    disks.iter().map(|d| DeviceRef::Part(host.inventory().disk(d).unwrap().partitions[0].id.clone())).collect()
}

#[test]
fn cache_raid0() {
    let inventory = Stage::Prepared.inventory();
    let members: Vec<DeviceRef> = ["nvme0n1p1", "nvme1n1p1", "nvme2n1p1"]
        .iter()
        .map(|k| SimHost::new(inventory.clone()).part_ref(k).unwrap())
        .collect();
    let text = golden(
        "cache_raid0",
        &plan(&inventory, Intent::MdCreate { spec: MdArraySpec::flat("cache", MdLevel::Raid0, &members) }),
    );
    assert!(text.contains("generation 42"));
    assert!(text.contains("chunk 512K x 3 data members = 1.5M full stripe"));
    assert!(text.contains("acknowledge: Losing one member destroys array \"cache\""));
}

#[test]
fn raid50() {
    let mut host = SimHost::at(Stage::Blank);
    let members = hdd_members(&mut host, 6);
    let spec = MdArraySpec::compose("fifty", LayoutKey::MdNested(NestedKind::Raid50), &members).unwrap();
    let text = golden("raid50", &plan(host.inventory(), Intent::MdCreate { spec }));
    assert!(text.contains("usable 4 of 6 disks, survives 1 failure for certain, 2 if in different legs"));
    assert!(text.contains("step 3 of 3  md.create  destructive: fifty-l0, fifty-l1"));
    assert!(text.contains("why: chunk 128K = 64K inner chunk x 2 data disks per leg"));
    assert!(text.contains("--level=0 --raid-devices=2 --chunk=128"));
}

#[test]
fn raid60() {
    let mut host = SimHost::at(Stage::Blank);
    let members = hdd_members(&mut host, 8);
    let spec = MdArraySpec::compose("sixty", LayoutKey::MdNested(NestedKind::Raid60), &members).unwrap();
    let text = golden("raid60", &plan(host.inventory(), Intent::MdCreate { spec }));
    assert!(text.contains("usable 4 of 8 disks, survives 2 failures for certain, 4 if in different legs"));
}

fn pool_intent(inventory: &Inventory, name: &str, key: LayoutKey, disks: &[DiskId], purpose: PoolPurpose) -> Intent {
    let _ = inventory;
    let spec = PoolSpec::compose(name, key, disks, 12).unwrap();
    Intent::ZpoolCreate { spec, dataset: Some(("data".into(), format!("/{name}/data"))), purpose, allow_mixed: false }
}

#[test]
fn stripe_of_mirrors() {
    let inventory = Stage::Blank.inventory();
    let intent = pool_intent(&inventory, "tank", LayoutKey::ZfsMirrors, &hdds(&inventory), PoolPurpose::ThisHostOnly);
    let text = golden("stripe_of_mirrors", &plan(&inventory, intent));
    assert!(text.contains("survives 1 failure for certain, 4 if in different vdevs"));
    assert!(text.contains("compatibility=openzfs-2.1-linux"));
    assert!(text.contains("-O mountpoint=none"));
}

#[test]
fn striped_raidz2() {
    let inventory = Stage::Blank.inventory();
    let intent = pool_intent(
        &inventory,
        "tank",
        LayoutKey::ZfsStripedRaidz(Parity::Two),
        &hdds(&inventory),
        PoolPurpose::ThisHostOnly,
    );
    let text = golden("striped_raidz2", &plan(&inventory, intent));
    // The portable answer costs RAIDZ expansion, and the plan says so: T-46.
    assert!(text.contains("FEATURE_OFF_FOR_PORTABILITY"));
}

#[test]
fn proxmox_cache_zfs_stripe_with_registration_line() {
    let inventory = Stage::PveRpoolBoot.inventory();
    let cache: Vec<DiskId> =
        inventory.disks.iter().filter(|d| d.kname.starts_with("nvme") && d.is_blank()).map(|d| d.id.clone()).collect();
    assert_eq!(cache.len(), 3);
    let spec = PoolSpec::compose("hotcache", LayoutKey::ZfsStripe, &cache, 12).unwrap();
    let intent = Intent::ZpoolCreate {
        spec,
        dataset: Some(("guests".into(), "/hotcache/guests".into())),
        purpose: PoolPurpose::GuestDisks,
        allow_mixed: false,
    };
    let text = golden("proxmox_cache_zfs_stripe", &plan(&inventory, intent));
    // The child dataset, never the pool root, is registered: DH-20.
    assert!(text.contains("pvesm add zfspool hotcache-guests --pool hotcache/guests --content images,rootdir"));
    assert!(text.contains("never runs it (from documentation, not checked here)"));
    assert!(text.contains("acknowledge: Losing one disk destroys pool hotcache"));
}

// The remaining simulated operations each need a golden file too (catalog-check).
#[test]
fn partition_format_mount_and_export() {
    let blank = Stage::Blank.inventory();
    let nvme: Vec<DiskId> = blank.disks.iter().filter(|d| d.kname.starts_with("nvme")).map(|d| d.id.clone()).collect();
    let text = golden("raid_partitions", &plan(&blank, Intent::RaidPartitions { disks: nvme }));
    assert!(text.contains("first-lba=2048 last-lba=3907026943"));

    let active = Stage::ArrayActive.inventory();
    let array = DeviceRef::Array(active.array_named("cache").unwrap().uuid.clone());
    let text = golden(
        "format_ext4",
        &plan(&active, Intent::FsFormat { target: FormatTarget::Existing(array), label: "hotcache".into() }),
    );
    assert!(text.contains("stride 128 blocks (512K chunk), stripe width 384 blocks"));

    let formatted = Stage::Formatted.inventory();
    let array = DeviceRef::Array(formatted.array_named("cache").unwrap().uuid.clone());
    let text = golden("mount", &plan(&formatted, Intent::FsMount { device: array, mountpoint: "/srv/cache".into() }));
    assert!(text.contains("mount -o nodev,nosuid,noexec /dev/md127 /srv/cache"));

    let mirrors = Stage::MirrorsOnline.inventory();
    let tank = mirrors.pool_named("tank").unwrap().guid;
    golden("export", &plan(&mirrors, Intent::ZpoolExport { pool: tank }));
}
