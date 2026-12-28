use crossterm::event::KeyCode;
use phase0_spike::{SpikeScreen, CSS};
use textual_rs::TestApp;

fn screen(app: &TestApp) -> String { format!("{}", app.backend()) }

#[tokio::test]
async fn tabs_table_modal_and_pilot_work_together() {
    let mut app = TestApp::new_styled(80, 24, CSS, || Box::new(SpikeScreen));
    assert!(screen(&app).contains("nvme0n1"), "{}", screen(&app));
    app.pilot().press(KeyCode::Char('m')).await;
    assert!(screen(&app).contains("MODAL OPEN"), "{}", screen(&app));
    app.pilot().press(KeyCode::Esc).await;
    assert!(!screen(&app).contains("MODAL OPEN"));
    // TestApp is synchronous: a timer tick needs settle_until to be seen.
    let seen = app.pilot().settle_until(|a| format!("{}", a.backend()).contains("ticks=2"),
        std::time::Duration::from_secs(3)).await;
    assert!(seen, "{}", screen(&app));
}
