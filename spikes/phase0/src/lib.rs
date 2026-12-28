//! Phase 0 spike: textual-rs tabs, table, modal, and a background update.
use std::cell::Cell;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::{buffer::Buffer, layout::Rect, style::Style};
use textual_rs::event::keybinding::KeyBinding;
use textual_rs::event::timer::TimerTick;
use textual_rs::widget::context::AppContext;
use textual_rs::widget::screen::ModalScreen;
use textual_rs::widget::{EventPropagation, WidgetId};
use textual_rs::{ColumnDef, DataTable, Label, TabbedContent, Widget};

pub const CSS: &str = r#"
SpikeScreen { layout-direction: vertical; background: #0c1521; color: #edf5ff; }
Ticker { height: 1; color: #5ae2ca; }
TabbedContent { flex-grow: 1; }
Dialog { width: 40; height: 5; margin: 8 20; background: #122031; }
ModalScreen { background: transparent; }
"#;

/// Counts timer ticks. Proves redraw during a background update.
pub struct Ticker {
    ticks: Cell<u32>,
    typed: Cell<u32>,
    id: Cell<Option<WidgetId>>,
}

static TICKER_KEYS: &[KeyBinding] = &[
    KeyBinding { key: KeyCode::Char('m'), modifiers: KeyModifiers::NONE, action: "modal", description: "Modal", show: true },
    KeyBinding { key: KeyCode::Char('q'), modifiers: KeyModifiers::NONE, action: "quit", description: "Quit", show: true },
];

impl Widget for Ticker {
    fn widget_type_name(&self) -> &'static str { "Ticker" }
    fn can_focus(&self) -> bool { true }
    fn on_mount(&self, id: WidgetId) { self.id.set(Some(id)); }
    fn on_mounted(&self, id: WidgetId, ctx: &AppContext) {
        ctx.set_interval(id, std::time::Duration::from_millis(200));
    }
    fn key_bindings(&self) -> &[KeyBinding] { TICKER_KEYS }
    fn on_action(&self, action: &str, ctx: &AppContext) {
        match action {
            "modal" => ctx.push_screen_deferred(Box::new(ModalScreen::new(Box::new(Dialog)))),
            "quit" => ctx.quit(),
            _ => {}
        }
    }
    fn on_event(&self, event: &dyn std::any::Any, _ctx: &AppContext) -> EventPropagation {
        if event.downcast_ref::<TimerTick>().is_some() {
            self.ticks.set(self.ticks.get() + 1);
            return EventPropagation::Stop;
        }
        if event.downcast_ref::<KeyEvent>().is_some() {
            self.typed.set(self.typed.get() + 1);
        }
        EventPropagation::Continue
    }
    fn render(&self, _ctx: &AppContext, area: Rect, buf: &mut Buffer) {
        let text = format!("ticks={} typed={}", self.ticks.get(), self.typed.get());
        buf.set_string(area.x, area.y, text, Style::default());
    }
}

pub struct Dialog;
static DIALOG_KEYS: &[KeyBinding] = &[KeyBinding {
    key: KeyCode::Esc, modifiers: KeyModifiers::NONE, action: "close", description: "Back", show: true,
}];
impl Widget for Dialog {
    fn widget_type_name(&self) -> &'static str { "Dialog" }
    fn can_focus(&self) -> bool { true }
    fn key_bindings(&self) -> &[KeyBinding] { DIALOG_KEYS }
    fn on_action(&self, action: &str, ctx: &AppContext) {
        if action == "close" { ctx.pop_screen_deferred(); }
    }
    fn render(&self, _ctx: &AppContext, area: Rect, buf: &mut Buffer) {
        buf.set_string(area.x + 1, area.y + 1, "MODAL OPEN  Esc Back", Style::default());
    }
}

pub struct SpikeScreen;
impl Widget for SpikeScreen {
    fn widget_type_name(&self) -> &'static str { "SpikeScreen" }
    fn compose(&self) -> Vec<Box<dyn Widget>> {
        let mut table = DataTable::new(vec![ColumnDef::new("DEVICE"), ColumnDef::new("SIZE")]);
        table.add_row(vec!["nvme0n1".into(), "1.82 TiB".into()]);
        table.add_row(vec!["nvme1n1".into(), "1.82 TiB".into()]);
        vec![
            Box::new(Ticker { ticks: Cell::new(0), typed: Cell::new(0), id: Cell::new(None) }),
            Box::new(TabbedContent::new(
                vec!["Partition".into(), "MDADM".into()],
                vec![Box::new(table), Box::new(Label::new("md pane"))],
            )),
        ]
    }
    fn render(&self, _: &AppContext, _: Rect, _: &mut Buffer) {}
}
