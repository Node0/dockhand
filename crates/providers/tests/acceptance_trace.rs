//! The acceptance trace of spec section 7, driven key by key through the
//! same reducer the terminal uses, and its three repeats.
use dockhand_core::ids::DeviceRef;
use dockhand_core::inventory::{BlockSource, SigKind};
use dockhand_core::lifecycle::Phase;
use dockhand_core::planner::FormatTarget;
use dockhand_core::remedy::{Manager, Predicate};
use dockhand_core::session::{Dialog, Key, ReviewFocus, RowState};
use dockhand_providers::sim::{Driver, Stage};

use Key::{Char, Down, Enter, Space, Tab};

/// Reads every page of an open review, accepts every acknowledgement, and applies.
fn approve(driver: &mut Driver) {
    let Some(Dialog::Review { seen, accepted, .. }) = &driver.session.dialog else {
        panic!("expected a review, found {:?} / {:?}", driver.session.dialog, driver.session.status)
    };
    let (pages, acks) = (seen.len(), accepted.len());
    for _ in 1..pages {
        driver.press(Key::PageDown);
    }
    for _ in 0..acks {
        driver.keys(&[Tab, Space]);
    }
    driver.press(Tab);
    assert!(matches!(&driver.session.dialog, Some(Dialog::Review { focus: ReviewFocus::Apply, .. })));
    driver.press(Enter);
}

fn outcome(driver: &Driver) -> (bool, bool) {
    match &driver.session.dialog {
        Some(Dialog::Outcome { verified, offers_return, .. }) => (*verified, *offers_return),
        other => panic!("expected an outcome, found {other:?} / {:?}", driver.session.status),
    }
}

/// In MD, select the first three rows and ask for a review.
fn select_three_and_review(driver: &mut Driver) {
    driver.keys(&[Char('3'), Space, Down, Space, Down, Space, Char('w')]);
}

fn fingerprints(driver: &Driver, knames: &[&str]) -> Vec<Option<String>> {
    let inventory = driver.inventory();
    knames
        .iter()
        .map(|k| {
            let id = driver.host.disk_id(k).unwrap();
            inventory.fingerprint(&dockhand_core::ids::StableId::Device(DeviceRef::Disk(id)))
        })
        .collect()
}

const UNTOUCHED: [&str; 9] = ["sda", "sdb", "sdc", "sdd", "sde", "sdf", "sdg", "sdh", "sdi"];

/// The trace from the handoff dialog in MD to the mounted cache. Returns the
/// number of keys pressed, for the "shortest path" in the README.
fn finish_cache_workflow(driver: &mut Driver) {
    // The dialog explains the missing state and offers navigation.
    let Some(Dialog::Handoff { manager, predicate, kept, .. }) = &driver.session.dialog else {
        panic!("expected the handoff, found {:?} / {:?}", driver.session.dialog, driver.session.status)
    };
    assert_eq!((*manager, *predicate), (Manager::Partition, Predicate::VerifiedLinuxRaidPartitions));
    assert_eq!(kept, "cache  •  RAID 0  •  3 members");
    // Follow it. Navigation applies nothing.
    driver.press(Enter);
    assert_eq!(driver.session.active, Manager::Partition);
    assert_eq!(driver.session.partition.staged.len(), 3);
    assert!(driver.host.writes().is_empty());
    // Review all GPTs, apply in simulation, return.
    driver.press(Char('w'));
    approve(driver);
    assert_eq!(outcome(driver), (true, true));
    assert_eq!(driver.host.writes().len(), 6, "a GPT and a partition on each of three disks");
    driver.press(Enter);
    assert_eq!(driver.session.active, Manager::Mdadm);
    let checked = driver.session.md.checked.clone();
    assert_eq!(checked.len(), 3);
    assert!(checked.iter().all(|d| matches!(d, DeviceRef::Part(_))), "ordered candidates, now partitions");

    // Start a format draft against the pending array.
    driver.press(Char('2'));
    let rows = driver.session.rows(driver.inventory());
    assert_eq!(rows[0].cells[0], "md/cache");
    assert_eq!(rows[0].state, RowState::Pending);
    driver.press(Char('e'));
    driver.type_text("hotcache");
    driver.press(Enter);
    driver.type_text("/srv/cache");
    driver.press(Enter);
    assert_eq!(driver.session.editing, None);
    // Press F, then Enter: no format action can target an unresolved output.
    driver.press(Char('f'));
    let Some(Dialog::Handoff { manager, predicate, kept, because, .. }) = &driver.session.dialog else {
        panic!("expected the prerequisite dialog, found {:?}", driver.session.dialog)
    };
    assert_eq!((*manager, *predicate), (Manager::Mdadm, Predicate::VerifiedArray));
    assert_eq!(because, "/dev/md/cache has no verified block device yet.");
    assert_eq!(kept, "ext4  •  hotcache  •  /srv/cache");
    driver.press(Enter);
    assert_eq!(driver.session.active, Manager::Mdadm);

    // In MD inspect all slots, press W, simulate creation, and verify.
    let rows = driver.session.rows(driver.inventory());
    let slots: Vec<_> =
        rows.iter().filter_map(|r| if let RowState::Checked(slot) = r.state { Some(slot) } else { None }).collect();
    assert_eq!(slots, [0, 1, 2]);
    driver.press(Char('w'));
    let Some(Dialog::Review { plan, lines, .. }) = &driver.session.dialog else { panic!("expected the array review") };
    assert_eq!(plan.acknowledgements.len(), 1, "RAID 0 needs the explicit acknowledgement");
    assert!(lines.iter().any(|l| l.contains("--level=0 --raid-devices=3 --chunk=512")));
    approve(driver);
    assert_eq!(outcome(driver), (true, true));

    // Return, and confirm the preserved form.
    driver.press(Enter);
    assert_eq!(driver.session.active, Manager::Filesystem);
    assert_eq!(driver.session.filesystem.label, "hotcache");
    assert_eq!(driver.session.filesystem.mountpoint, "/srv/cache");
    let array = driver.inventory().array_named("cache").expect("the array exists").uuid.clone();
    assert_eq!(driver.session.filesystem.target, Some(FormatTarget::Existing(DeviceRef::Array(array.clone()))));

    // Review ext4 separately, then mount separately.
    driver.press(Char('f'));
    approve(driver);
    assert_eq!(outcome(driver), (true, false));
    driver.press(Enter);
    assert!(driver.inventory().mounts.iter().all(|m| m.target != "/srv/cache"), "formatting does not mount");
    driver.press(Char('m'));
    approve(driver);
    assert_eq!(outcome(driver), (true, false));
    driver.press(Enter);

    // The final graph has exactly one mount at /srv/cache, on the MD filesystem.
    let inventory = driver.inventory();
    let mounts: Vec<_> = inventory.mounts.iter().filter(|m| m.target == "/srv/cache").collect();
    assert_eq!(mounts.len(), 1);
    assert_eq!(mounts[0].source, BlockSource::Device(DeviceRef::Array(array.clone())));
    assert_eq!(inventory.device_signature(&DeviceRef::Array(array.clone())).unwrap().kind, SigKind::Ext4);
    // No individual slot is formatted.
    for slot in &inventory.array(&array).unwrap().slots {
        assert_eq!(inventory.device_signature(slot.device.as_ref().unwrap()).unwrap().kind, SigKind::LinuxRaidMember);
    }
    assert!(driver.session.return_stack.is_empty());
}

#[test]
fn acceptance_trace_from_three_blank_disks_to_a_mounted_cache() {
    let mut driver = Driver::new(Stage::Blank);
    let before = fingerprints(&driver, &UNTOUCHED);
    select_three_and_review(&mut driver);
    finish_cache_workflow(&mut driver);
    // The boot device and the other disks are unchanged.
    assert_eq!(fingerprints(&driver, &UNTOUCHED), before);
    // The result is the same graph the `mounted` stage holds.
    let expected = Stage::Mounted.inventory();
    let targets =
        |i: &dockhand_core::inventory::Inventory| i.mounts.iter().map(|m| m.target.clone()).collect::<Vec<_>>();
    assert_eq!(targets(driver.inventory()), targets(&expected));
    assert_eq!(driver.inventory().arrays.len(), 1);
}

#[test]
fn repeat_with_the_second_drive_replaced_mid_dialog() {
    let mut driver = Driver::new(Stage::Blank);
    select_three_and_review(&mut driver);
    driver.press(Enter);
    driver.press(Char('w'));
    let Some(Dialog::Review { plan, .. }) = driver.session.dialog.clone() else { panic!("expected the GPT review") };
    // The user swaps the second drive while the review is open.
    let old = driver.host.disk_id("nvme1n1").unwrap();
    driver.host.replace_disk("nvme1n1", "LAB-NV-X");
    driver.rescan();
    // The approval expired, nothing was written, and the replacement is unselected.
    assert!(driver.session.dialog.is_none(), "{:?}", driver.session.dialog);
    assert!(driver.session.status.as_ref().unwrap().contains("left the draft"));
    assert!(driver.host.writes().is_empty());
    let replacement = driver.host.disk_id("nvme1n1").unwrap();
    assert_ne!(replacement, old);
    assert!(!driver.session.partition.staged.contains(&replacement));
    assert!(!driver.session.partition.staged.contains(&old));
    assert_eq!(driver.session.partition.staged.len(), 2);
    assert!(!driver.session.md.checked.contains(&DeviceRef::Disk(replacement.clone())));
    let rows = driver.session.rows(driver.inventory());
    let row = rows.iter().find(|r| r.cells[0] == "nvme1n1").unwrap();
    assert_eq!(row.state, RowState::Free, "the replacement must remain unselected");
    // Even if the old plan were sent to the executor, it is refused.
    let execution = driver.host.apply(&plan);
    assert_eq!(execution.phase, Phase::Expired);
    assert!(driver.host.writes().is_empty());
}

#[test]
fn repeat_with_mdadm_missing_at_the_start() {
    let mut driver = Driver::new(Stage::MdadmMissing);
    select_three_and_review(&mut driver);
    let Some(Dialog::MissingTool { remedy, kept, .. }) = driver.session.dialog.clone() else {
        panic!("expected the missing-tool screen, found {:?}", driver.session.dialog)
    };
    assert_eq!(kept, "cache  •  RAID 0  •  3 members");
    let shown = remedy.displayed_command(driver.inventory().host.elevation).unwrap();
    assert_eq!(shown.line, "sudo apt install mdadm", "an ordinary user with sudo installed");
    // C sends the command to the clipboard and says so honestly.
    driver.press(Char('c'));
    assert_eq!(driver.clipboard, ["sudo apt install mdadm"]);
    assert_eq!(driver.session.status.as_deref(), Some("Sent to clipboard."));
    // Check again before installing: still missing, draft intact.
    driver.press(Char('r'));
    assert!(matches!(driver.session.dialog, Some(Dialog::MissingTool { .. })));
    // The user runs the command in another terminal, then checks again.
    driver.host.install_provider(dockhand_core::provider::Provider::Mdadm);
    driver.press(Char('r'));
    assert!(driver.session.dialog.is_none());
    assert!(driver.session.status.as_ref().unwrap().contains("mdadm is ready"));
    // The draft survived the install and the re-check, in the same manager.
    assert_eq!(driver.session.active, Manager::Mdadm);
    assert_eq!(driver.session.md.checked.len(), 3);
    assert!(driver.host.writes().is_empty(), "Dockhand never ran the install");
    driver.press(Char('w'));
    finish_cache_workflow(&mut driver);
}

#[test]
fn repeat_with_a_lookalike_nvme_boot_disk() {
    let mut driver = Driver::new(Stage::PveLookalikeBoot);
    let boot = driver.host.disk_id("nvme0n1").unwrap();
    for round in 0..3 {
        for manager in ['1', '3', '4'] {
            driver.press(Char(manager));
            let rows = driver.session.rows(driver.inventory());
            let boot_kname = driver.inventory().disk(&boot).unwrap().kname.clone();
            let at =
                rows.iter().position(|r| r.cells[0] == boot_kname).unwrap_or_else(|| panic!("boot row in {manager}"));
            assert!(
                matches!(&rows[at].state, RowState::Locked { word, .. } if word == "boot"),
                "round {round}: {:?}",
                rows[at]
            );
            // Try to select it anyway.
            *match manager {
                '1' => &mut driver.session.partition.cursor,
                '3' => &mut driver.session.md.cursor,
                _ => &mut driver.session.zfs.cursor,
            } = at;
            driver.press(Space);
            assert!(driver.session.status.as_ref().unwrap().contains(&boot_kname), "the refusal names the disk");
        }
        assert!(driver.session.partition.staged.is_empty());
        assert!(driver.session.md.checked.is_empty());
        assert!(driver.session.zfs.checked.is_empty());
        // The kernel renumbers the drives.
        driver.host.renumber_nvme();
        driver.rescan();
    }
    assert!(driver.host.writes().is_empty());
}
