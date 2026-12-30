//! Screens. A pure function from session and inventory to a grid of cells.
mod dialogs;
mod frame;
mod panes;

use crate::screen::{Screen, Tone};
use dockhand_core::inventory::Inventory;
use dockhand_core::session::Session;

/// What the header shows beside the host and product.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeaderInfo {
    /// Such as `fresh` or `12 s old`.
    pub freshness: String,
    /// Such as `read only` or `off`.
    pub mcp_policy: String,
    /// Whether a root reader is attached. Shown as text, not color.
    pub operations: Option<String>,
}

impl Default for HeaderInfo {
    fn default() -> Self {
        Self { freshness: "fresh".to_owned(), mcp_policy: "read only".to_owned(), operations: None }
    }
}

/// The three layouts of spec section 4, chosen from the terminal size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// 110 columns and 34 rows or more: list, details, and a lower panel.
    Wide,
    /// Down to 100x30: the details collapse into an inspector under the list.
    Inspector,
    /// Down to 80x24: a single scrolling pane and numbered short tabs.
    Single,
    /// Smaller than that: inspection and resizing only.
    TooSmall,
}

impl Layout {
    pub fn for_size(width: u16, height: u16) -> Layout {
        if width >= 110 && height >= 34 {
            Layout::Wide
        } else if width >= 100 && height >= 30 {
            Layout::Inspector
        } else if width >= 80 && height >= 24 {
            Layout::Single
        } else {
            Layout::TooSmall
        }
    }
}

pub struct View;

impl View {
    /// Draws the whole screen.
    pub fn render(session: &Session, inventory: &Inventory, header: &HeaderInfo, width: u16, height: u16) -> Screen {
        let mut screen = Screen::new(width, height);
        let layout = Layout::for_size(width, height);
        if layout == Layout::TooSmall {
            screen.put(0, 0, "Dockhand needs at least 80 x 24.", Tone::Warning);
            screen.put(0, 1, &format!("This terminal is {width} x {height}. Enlarge it to continue."), Tone::Text);
            screen.put(0, 2, "Nothing is being changed.", Tone::Muted);
            return screen;
        }
        let body_top = frame::header_and_tabs(&mut screen, session, inventory, header, layout);
        let body_bottom = frame::footer(&mut screen, session, inventory);
        panes::body(&mut screen, session, inventory, layout, body_top, body_bottom);
        if session.dialog.is_some() {
            dialogs::draw(&mut screen, session, inventory);
        }
        screen
    }
}
