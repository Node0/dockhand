//! The arrows are not captive to the list: Up from the top row reaches the
//! manager tabs, Left and Right choose a manager, Down returns to its list.

use dockhand_core::remedy::Manager;
use dockhand_core::session::Key;
use dockhand_providers::sim::{Driver, Stage};

fn press(driver: &mut Driver, keys: &[Key]) {
    for key in keys {
        driver.press(*key);
    }
}

#[test]
fn up_from_the_top_row_reaches_the_tabs_and_down_returns() {
    let mut driver = Driver::new(Stage::Blank);
    press(&mut driver, &[Key::Down, Key::Up]);
    assert!(!driver.session.tab_focus, "Up inside the list only moves the cursor");
    press(&mut driver, &[Key::Up]);
    assert!(driver.session.tab_focus);
    press(&mut driver, &[Key::Right, Key::Right]);
    assert_eq!(driver.session.active, Manager::Mdadm);
    press(&mut driver, &[Key::Down]);
    assert!(!driver.session.tab_focus);
    assert_eq!(driver.session.cursor(), 0, "Down from the tabs lands on the row the cursor was on");
}

#[test]
fn left_and_right_stop_at_the_ends_and_do_nothing_inside_the_list() {
    let mut driver = Driver::new(Stage::Blank);
    press(&mut driver, &[Key::Right]);
    assert_eq!(driver.session.active, Manager::Partition, "Right in the list does not change the manager");
    press(&mut driver, &[Key::Up, Key::Left]);
    assert_eq!(driver.session.active, Manager::Partition);
    press(&mut driver, &[Key::Right, Key::Right, Key::Right, Key::Right, Key::Right]);
    assert_eq!(driver.session.active, Manager::Zfs);
}

#[test]
fn nothing_is_selected_or_drafted_while_focus_is_on_the_tabs() {
    let mut driver = Driver::new(Stage::Prepared);
    press(&mut driver, &[Key::Char('3'), Key::Up, Key::Space, Key::Char('w')]);
    assert!(driver.session.tab_focus);
    assert!(driver.session.md.checked.is_empty(), "Space on the tabs must not check a row");
    assert!(driver.session.dialog.is_none(), "W on the tabs must not open a review");
    // Each manager keeps its own cursor, and Up on the tabs does not move it.
    press(&mut driver, &[Key::Down, Key::Down, Key::Char('4'), Key::Up, Key::Left, Key::Up]);
    assert_eq!(driver.session.active, Manager::Mdadm);
    assert_eq!(driver.session.cursor(), 1);
}
