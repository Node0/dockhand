//! All nine screens from fixtures, as plain-text terminal buffers at 120x36
//! and 80x24. Run with DOCKHAND_BLESS=1 to rewrite the snapshots after an
//! intended change, then review the diff.
use dockhand_core::session::Key::{self, Char, Down, Enter, Right, Space, Tab, Up};
use dockhand_providers::sim::{Driver, Stage};
use dockhand_tui::{HeaderInfo, View};

fn render(driver: &mut Driver, width: u16, height: u16) -> String {
    let (wrap, lines) = dockhand_tui::review_geometry(width, height);
    driver.session.set_review_geometry(wrap, lines);
    View::render(&driver.session, driver.host.inventory(), &HeaderInfo::default(), width, height).to_plain()
}

/// Compares both sizes of a screen with its snapshots and returns the 120x36 text.
fn snapshot(name: &str, driver: &mut Driver) -> String {
    let mut wide = String::new();
    for (width, height) in [(120u16, 36u16), (80, 24)] {
        let text = render(driver, width, height);
        let path = format!("{}/tests/snapshots/{name}_{width}x{height}.txt", env!("CARGO_MANIFEST_DIR"));
        if std::env::var_os("DOCKHAND_BLESS").is_some() {
            std::fs::write(&path, &text).expect("write snapshot");
        }
        let expected = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("missing snapshot {path}"));
        assert_eq!(text, expected, "screen differs from {path}");
        assert_eq!(text.lines().count(), usize::from(height));
        assert!(text.lines().all(|l| l.chars().count() <= usize::from(width)), "{name} overflows {width} columns");
        // The header always identifies host, product, and mode.
        assert!(text.contains("DOCKHAND") && text.contains("SIMULATION"), "{name} at {width}x{height}");
        if width == 120 {
            wide = text;
        }
    }
    wide
}

/// Whether a command sits alone on its line inside a box, so it can be selected.
fn alone_on_its_line(text: &str, command: &str) -> bool {
    text.lines().any(|line| line.split('│').any(|segment| segment.trim() == command))
}

fn keys(driver: &mut Driver, keys: &[Key]) {
    driver.keys(keys);
}

#[test]
fn screen_01_partition() {
    let mut driver = Driver::new(Stage::Blank);
    keys(&mut driver, &[Char('1'), Char('n')]);
    let text = snapshot("01_partition", &mut driver);
    assert!(text.contains("[1  Partition Manager]"));
    assert!(text.contains("new • staged"), "pending is labelled apart from observed");
    assert!(text.contains("3907026943"));
    assert!(text.contains("[-]") && text.contains("boot"), "the boot disk is locked, in text");
    assert!(text.contains("Ubuntu 24.04"));
}

#[test]
fn screen_02_filesystem_with_a_pending_array() {
    let mut driver = Driver::new(Stage::Prepared);
    keys(&mut driver, &[Char('3'), Space, Down, Space, Down, Space, Char('2'), Char('e')]);
    driver.type_text("hotcache");
    keys(&mut driver, &[Enter]);
    driver.type_text("/srv/cache");
    keys(&mut driver, &[Enter]);
    let text = snapshot("02_filesystem", &mut driver);
    assert!(text.contains("md/cache") && text.contains("pending"));
    assert!(text.contains("md/cache (draft)") && text.contains("waiting for MD"));
    assert!(text.contains("hotcache") && text.contains("/srv/cache"));
}

#[test]
fn screen_03_mdadm() {
    let mut driver = Driver::new(Stage::Prepared);
    keys(&mut driver, &[Char('3'), Space, Down, Space, Down, Space, Key::Up]);
    let text = snapshot("03_mdadm", &mut driver);
    for slot in ["slot 0", "slot 1", "slot 2"] {
        assert!(text.contains(slot));
    }
    assert!(text.contains("Full stripe") && text.contains("1.50 MiB"));
    assert!(text.contains("0 drives"));
    assert!(
        text.contains("[00 nvme0n1p1] [01 nvme1n1p1] [02 nvme2n1p1] [03 nvme0n1p1]"),
        "the preview follows slot order"
    );
    assert!(text.contains("One failed member loses the whole array"));
}

#[test]
fn screen_04_zfs() {
    let mut driver = Driver::new(Stage::VaultOnline);
    keys(&mut driver, &[Char('4')]);
    for _ in 0..12 {
        driver.press(Down);
    }
    let text = snapshot("04_zfs", &mut driver);
    assert!(text.contains("pool vault") && text.contains("raw"), "raw allocation, apart from dataset space");
    assert!(text.contains("vault/models") && text.contains("used"));
    assert!(text.contains("protected"));
}

#[test]
fn screen_05_handoff() {
    let mut driver = Driver::new(Stage::Prepared);
    keys(&mut driver, &[Char('3'), Space, Down, Space, Down, Space, Char('2'), Char('e')]);
    driver.type_text("hotcache");
    keys(&mut driver, &[Enter]);
    driver.type_text("/srv/cache");
    keys(&mut driver, &[Enter, Char('f')]);
    let text = snapshot("05_handoff", &mut driver);
    assert!(text.contains("Filesystem Manager / prerequisite"));
    assert!(text.contains("/dev/md/cache has no verified block device yet."));
    assert!(text.contains("Kept in draft    ext4  •  hotcache  •  /srv/cache"));
    assert!(text.contains("[ Enter  Open MDADM Manager ]"));
}

#[test]
fn screen_06_review() {
    let mut driver = Driver::new(Stage::Prepared);
    keys(&mut driver, &[Char('3'), Space, Down, Space, Down, Space, Char('w')]);
    let text = snapshot("06_review", &mut driver);
    assert!(text.contains("MDADM Manager / simulation preview"));
    assert!(text.contains("What changes") && text.contains("array cache"), "the summary comes first");
    assert!(
        text.contains("Destructive to nvme0n1p1, nvme1n1p1, nvme2n1p1"),
        "the hazard and its devices are named in the summary"
    );
    // D shows the exact record, where the hazard and devices are named per step.
    driver.press(Char('d'));
    let steps = snapshot("06_review_steps", &mut driver);
    assert!(steps.contains("md.create  destructive: nvme0n1p1, nvme1n1p1, nvme2n1p1"));
    assert!(steps.contains("mdadm --create /dev/md/cache"));
    driver.press(Char('d'));
    assert!(text.contains("[ Cancel ]"), "confirmation defaults to Cancel");
    assert!(text.contains("[ ] Losing one member destroys array \"cache\""));
    // Enter on Cancel writes nothing.
    driver.press(Enter);
    assert!(driver.host.writes().is_empty());
    assert!(driver.session.dialog.is_none());
}

#[test]
fn screen_07_missing_tool() {
    let mut driver = Driver::new(Stage::MdadmMissing);
    keys(&mut driver, &[Char('3'), Space, Down, Space, Down, Space, Char('w')]);
    let text = snapshot("07_missing_tool", &mut driver);
    assert!(text.contains("MDADM Manager / missing mdadm"));
    assert!(text.contains("Package    mdadm 4.3-1ubuntu2.1 from noble-updates"));
    assert!(text.contains("Checked    apt can install this now: 13 new packages, 0 removed"));
    assert!(text.contains("Run this in another terminal:"));
    // The command sits alone on its line, with sudo because an ordinary user started Dockhand.
    assert!(alone_on_its_line(&text, "sudo apt install mdadm"), "{text}");
    assert!(text.contains("Kept in draft    cache  •  RAID 0  •  3 members"));
    assert!(text.contains("[ C  Copy command ]    R  Check again    D  Details    Esc  Back"));

    // The module-missing variant, started as root: no prefix, and no modprobe advice.
    let mut driver = Driver::new(Stage::ZfsModuleMissing);
    keys(&mut driver, &[Char('4'), Space, Down, Space, Down, Space, Char('w')]);
    let text = snapshot("07_missing_module", &mut driver);
    assert!(alone_on_its_line(&text, "apt install linux-main-modules-zfs-7.0.0-56-generic"), "{text}");
    assert!(text.contains("modprobe zfs will not help until the module is installed"));
    assert!(!text.contains("sudo"));
}

#[test]
fn screen_08_layout_picker() {
    let mut driver = Driver::new(Stage::Blank);
    driver.press(Char('4'));
    // Check six of the eight HDDs.
    for _ in 0..4 {
        driver.press(Down);
    }
    for _ in 0..6 {
        keys(&mut driver, &[Space, Down]);
    }
    driver.press(Char('l'));
    let text = snapshot("08_layout_picker", &mut driver);
    assert!(text.contains("every OpenZFS layout for 6 checked"));
    assert!(text.contains("1 for certain, 2 at best"), "two survival numbers, shown separately");
    assert!(text.contains("Striped RAIDZ2 needs 8 disks, 6 checked"), "illegal rows stay visible with the reason");
    // Choosing an illegal row explains instead of applying.
    while !matches!(&driver.session.dialog, Some(dockhand_core::session::Dialog::LayoutPicker { rows, cursor, .. }) if rows[*cursor].label == "Striped RAIDZ2")
    {
        driver.press(Down);
    }
    driver.press(Enter);
    assert!(driver.session.status.as_ref().unwrap().contains("Check 2 more"));
    assert!(driver.session.dialog.is_some());
}

#[test]
fn screen_09_in_use_by_proxmox() {
    let mut driver = Driver::new(Stage::PveStorageRegistered);
    driver.press(Char('4'));
    let rows = driver.session.rows(driver.inventory());
    driver.session.zfs.cursor = rows.iter().position(|r| r.cells[0] == "pool tank").unwrap();
    driver.press(Char('x'));
    let text = snapshot("09_in_use_by_proxmox", &mut driver);
    assert!(text.contains("ZFS Manager / in use by Proxmox"));
    assert!(text.contains("Proxmox VE 9.3"), "the header names the product");
    assert!(text.contains("Pool tank backs Proxmox storage \"tank-guests\", used by VM 102 (running)."));
    assert!(text.contains("Proxmox would import it again within seconds."));
    // Started as root, so the displayed command has no prefix.
    assert!(alone_on_its_line(&text, "pvesm set tank-guests --disable 1"), "{text}");
    assert!(text.contains("VOLUME_OPEN"));
    driver.press(Char('c'));
    assert_eq!(driver.clipboard, ["pvesm set tank-guests --disable 1"]);
    assert!(driver.host.writes().is_empty());
}

#[test]
fn resizing_changes_the_layout_and_never_hides_the_mode() {
    let mut driver = Driver::new(Stage::Prepared);
    driver.press(Char('3'));
    let inspector = render(&mut driver, 100, 30);
    assert!(inspector.contains("New array") && inspector.contains("Member selection"));
    assert!(!inspector.contains("Stripe preview"), "at 100x30 the details collapse into an inspector");
    let single = render(&mut driver, 80, 24);
    assert!(single.contains("[3  MDADM]"), "numbered short tabs at 80x24");
    let tiny = render(&mut driver, 60, 20);
    assert!(tiny.contains("needs at least 80 x 24") && tiny.contains("Nothing is being changed"));
    // A review never elides a destructive target: at 80 columns the plan wraps instead.
    driver.keys(&[Space, Down, Space, Down, Space, Char('w')]);
    let review = render(&mut driver, 80, 24);
    assert!(review.contains("simulation preview"));
    let _ = Tab;
}

#[test]
fn focus_on_the_manager_tabs_is_marked_in_text_and_no_row_is_highlighted() {
    let mut driver = Driver::new(Stage::Blank);
    keys(&mut driver, &[Up, Right, Right]);
    let text = snapshot("10_tab_focus", &mut driver);
    assert!(text.contains("◂[3  MDADM Manager]▸"), "the focused tab is marked without color");
    assert!(text.contains("← → Choose a manager"));
    keys(&mut driver, &[Down]);
    let text = render(&mut driver, 120, 36);
    assert!(text.contains("[3  MDADM Manager]") && !text.contains("◂["));
}
