//! The textual-rs side: one focused widget that turns keys into session keys
//! and paints the rendered grid. It holds no state of its own.
use crate::screen::Screen;
use crate::theme::ColorMode;
use crate::view::{HeaderInfo, View};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use dockhand_core::inventory::Inventory;
use dockhand_core::session::{Key, Session};
use ratatui::{buffer::Buffer, layout::Rect};
use std::cell::RefCell;
use std::rc::Rc;
use textual_rs::Widget;
use textual_rs::widget::context::AppContext;
use textual_rs::widget::{EventPropagation, WidgetId};

/// What the terminal needs from whatever sits behind it: the simulated host
/// for `dockhand demo`, the live read-only inventory otherwise.
pub trait Frontend {
    fn session(&self) -> &Session;
    fn session_mut(&mut self) -> &mut Session;
    fn inventory(&self) -> &Inventory;
    fn header(&self) -> HeaderInfo;
    /// Handles one key, carrying out its effect.
    fn press(&mut self, key: Key);
    fn wants_quit(&self) -> bool;
    /// Text waiting to be sent to the clipboard.
    fn take_clipboard(&mut self) -> Option<String>;
}

impl Frontend for dockhand_providers::sim::Driver {
    fn session(&self) -> &Session {
        &self.session
    }
    fn session_mut(&mut self) -> &mut Session {
        &mut self.session
    }
    fn inventory(&self) -> &Inventory {
        self.host.inventory()
    }
    fn header(&self) -> HeaderInfo {
        HeaderInfo::default()
    }
    fn press(&mut self, key: Key) {
        dockhand_providers::sim::Driver::press(self, key);
    }
    fn wants_quit(&self) -> bool {
        self.quit
    }
    fn take_clipboard(&mut self) -> Option<String> {
        self.clipboard.pop()
    }
}

pub type Shared = Rc<RefCell<dyn Frontend>>;

/// Maps a terminal key to a session key. Unmapped keys do nothing.
pub fn session_key(event: &KeyEvent) -> Option<Key> {
    if event.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) {
        return None;
    }
    Some(match event.code {
        KeyCode::Char(' ') => Key::Space,
        KeyCode::Char(c) => Key::Char(c),
        KeyCode::Enter => Key::Enter,
        KeyCode::Esc => Key::Esc,
        KeyCode::Tab => Key::Tab,
        KeyCode::BackTab => Key::BackTab,
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::Left => Key::Left,
        KeyCode::Right => Key::Right,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::PageUp => Key::PageUp,
        KeyCode::PageDown => Key::PageDown,
        _ => return None,
    })
}

/// How wide and how tall a review page is on a terminal of this size.
pub fn review_geometry(width: u16, height: u16) -> (usize, usize) {
    (usize::from(width.saturating_sub(10)).min(110), usize::from(height.saturating_sub(14)).max(6))
}

pub struct DockhandScreen {
    frontend: Shared,
    colors: ColorMode,
}

impl DockhandScreen {
    pub fn new(frontend: Shared, colors: ColorMode) -> Self {
        Self { frontend, colors }
    }

    /// The grid for a terminal of this size. Also sets how many plan lines a
    /// review page holds, so "every page visited" matches what was shown.
    pub fn grid(frontend: &Shared, width: u16, height: u16) -> Screen {
        let mut frontend = frontend.borrow_mut();
        let (wrap, lines) = review_geometry(width, height);
        frontend.session_mut().set_review_geometry(wrap, lines);
        let header = frontend.header();
        View::render(frontend.session(), frontend.inventory(), &header, width, height)
    }
}

impl Widget for DockhandScreen {
    fn widget_type_name(&self) -> &'static str {
        "DockhandScreen"
    }

    fn can_focus(&self) -> bool {
        true
    }

    fn on_mounted(&self, _id: WidgetId, _ctx: &AppContext) {}

    fn on_event(&self, event: &dyn std::any::Any, ctx: &AppContext) -> EventPropagation {
        let Some(key) = event.downcast_ref::<KeyEvent>().and_then(session_key) else {
            return EventPropagation::Continue;
        };
        let mut frontend = self.frontend.borrow_mut();
        frontend.press(key);
        if let Some(text) = frontend.take_clipboard() {
            // OSC 52. The terminal may ignore it, so the screen says "sent", not "copied".
            ctx.copy_to_clipboard(&text);
        }
        if frontend.wants_quit() {
            ctx.quit();
        }
        EventPropagation::Stop
    }

    fn render(&self, _ctx: &AppContext, area: Rect, buf: &mut Buffer) {
        let screen = Self::grid(&self.frontend, area.width, area.height);
        for y in 0..area.height {
            for x in 0..area.width {
                let cell = screen.cell(x, y);
                if let Some(target) = buf.cell_mut((area.x + x, area.y + y)) {
                    target.set_char(cell.ch);
                    target.set_style(self.colors.style(cell));
                }
            }
        }
    }
}

/// Runs the terminal until the user quits. The toolkit restores the terminal
/// on error or panic.
pub fn run(frontend: Shared, colors: ColorMode) -> anyhow::Result<()> {
    let css = "DockhandScreen { width: 100%; height: 100%; }";
    textual_rs::App::new(move || Box::new(DockhandScreen::new(frontend, colors))).with_css(css).run()
}
