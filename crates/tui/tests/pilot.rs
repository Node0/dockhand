//! Pilot tests: the real textual-rs widget, driven by key events, headless.
use crossterm::event::KeyCode;
use dockhand_providers::sim::{Driver, Stage};
use dockhand_tui::{ColorMode, DockhandScreen, Shared};
use std::cell::RefCell;
use std::rc::Rc;
use textual_rs::TestApp;

fn app(stage: Stage, width: u16, height: u16) -> (TestApp, Rc<RefCell<Driver>>) {
    let driver = Rc::new(RefCell::new(Driver::new(stage)));
    let shared: Shared = driver.clone();
    let app = TestApp::new(width, height, move || Box::new(DockhandScreen::new(shared, ColorMode::Plain)));
    (app, driver)
}

fn text(app: &TestApp) -> String {
    format!("{}", app.backend())
}

async fn press(app: &mut TestApp, keys: &[KeyCode]) {
    for key in keys {
        app.pilot().press(*key).await;
    }
}

const C: fn(char) -> KeyCode = KeyCode::Char;

#[tokio::test]
async fn tabs_never_write_and_each_manager_keeps_its_cursor() {
    let (mut app, driver) = app(Stage::Prepared, 120, 36);
    assert!(text(&app).contains("[1  Partition Manager]"));
    press(&mut app, &[C('3'), KeyCode::Down, KeyCode::Down]).await;
    assert!(text(&app).contains("[3  MDADM Manager]"));
    press(&mut app, &[C('4'), KeyCode::Down, C('2'), C('3')]).await;
    assert_eq!(driver.borrow().session.md.cursor, 2, "MDADM kept its own cursor");
    assert_eq!(driver.borrow().session.zfs.cursor, 1);
    assert!(driver.borrow().host.writes().is_empty());
}

#[tokio::test]
async fn dialog_keeps_focus_and_backtracking_preserves_the_form() {
    let (mut app, driver) = app(Stage::Prepared, 120, 36);
    press(&mut app, &[C('3'), C(' '), KeyCode::Down, C(' '), KeyCode::Down, C(' '), C('2'), C('e')]).await;
    app.pilot().type_text("hotcache").await;
    // Inside a text field, 1 to 4 are text, not tab keys.
    app.pilot().type_text("2").await;
    assert_eq!(driver.borrow().session.filesystem.label, "hotcache2");
    press(&mut app, &[KeyCode::Backspace, KeyCode::Enter]).await;
    app.pilot().type_text("/srv/cache").await;
    press(&mut app, &[KeyCode::Enter, C('f')]).await;
    assert!(text(&app).contains("Filesystem Manager / prerequisite"));
    // Keys that would change tabs do nothing while the dialog is open.
    press(&mut app, &[C('1')]).await;
    assert!(text(&app).contains("prerequisite"));
    // Esc backs out and the form is still there.
    press(&mut app, &[KeyCode::Esc]).await;
    let screen = text(&app);
    assert!(!screen.contains("prerequisite"));
    assert!(screen.contains("hotcache") && screen.contains("/srv/cache"));
    assert_eq!(driver.borrow().session.active, dockhand_core::remedy::Manager::Filesystem);
}

#[tokio::test]
async fn review_opens_on_the_summary_defaults_to_cancel_and_keeps_the_steps_one_key_away() {
    let (mut app, driver) = app(Stage::Blank, 80, 24);
    // Stage three disks and review at 80x24, where the summary needs more than one page.
    press(&mut app, &[C('n'), KeyCode::Down, C('n'), KeyCode::Down, C('n'), C('w')]).await;
    let screen = text(&app);
    assert!(screen.contains("simulation preview"));
    assert!(screen.contains("What changes") && screen.contains("blank disk"), "the summary comes first");
    assert!(!screen.contains("# [Dockhand] step"), "the step listing is not the first thing shown");
    assert!(screen.contains("page 1 of"));
    // Apply before the whole summary has been shown is refused.
    press(&mut app, &[KeyCode::Tab, KeyCode::Enter]).await;
    assert!(text(&app).contains("Read every page of the summary first"));
    assert!(driver.borrow().host.writes().is_empty());
    // D opens the exact steps and commands. Nothing can be applied from there.
    press(&mut app, &[C('d')]).await;
    let screen = text(&app);
    assert!(screen.contains("steps and commands") && screen.contains("# [Dockhand] step 1 of 6"));
    press(&mut app, &[KeyCode::Enter]).await;
    assert!(driver.borrow().host.writes().is_empty(), "Enter in the step view only returns to the summary");
    assert!(text(&app).contains("What changes") || text(&app).contains("page "));
    for _ in 0..12 {
        press(&mut app, &[KeyCode::PageDown]).await;
    }
    press(&mut app, &[KeyCode::Enter]).await;
    assert_eq!(driver.borrow().host.writes().len(), 6);
    assert!(text(&app).contains("Verified"));
}

#[tokio::test]
async fn dirty_quit_offers_discard_and_clean_quit_leaves() {
    let (mut app, driver) = app(Stage::Blank, 120, 36);
    press(&mut app, &[C('n'), C('q')]).await;
    assert!(text(&app).contains("unfinished draft"));
    assert!(!app.quit_requested());
    press(&mut app, &[KeyCode::Esc, C('u'), C('q')]).await;
    assert!(app.quit_requested(), "nothing staged any more, so Q quits");
    assert!(driver.borrow().host.writes().is_empty());
}

#[tokio::test]
async fn resizing_and_stale_drafts() {
    let (mut app, driver) = app(Stage::Blank, 120, 36);
    press(&mut app, &[C('n'), KeyCode::Down, C('n'), C('w')]).await;
    assert!(text(&app).contains("simulation preview"));
    app.resize(80, 24);
    assert!(text(&app).contains("simulation preview"), "the dialog survives a resize");
    app.resize(60, 16);
    assert!(text(&app).contains("needs at least 80 x 24"));
    app.resize(120, 36);
    // The second disk is swapped while the review is open; R rescans.
    driver.borrow_mut().host.replace_disk("nvme1n1", "LAB-NV-X");
    press(&mut app, &[C('r')]).await;
    let screen = text(&app);
    assert!(!screen.contains("simulation preview"), "the approval expired");
    assert!(screen.contains("left the draft"));
    assert_eq!(driver.borrow().session.partition.staged.len(), 1);
    assert!(driver.borrow().host.writes().is_empty());
}

#[tokio::test]
async fn help_is_contextual_and_any_key_closes_it() {
    let (mut app, _driver) = app(Stage::Blank, 120, 36);
    press(&mut app, &[C('4'), C('?')]).await;
    assert!(text(&app).contains("ZFS Manager / keys"));
    press(&mut app, &[C('x')]).await;
    assert!(!text(&app).contains("/ keys"));
}
