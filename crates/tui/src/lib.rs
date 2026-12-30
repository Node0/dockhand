//! Terminal interface. Sends keys to the session and renders what it holds:
//! spec section 4. The picture is built as plain data first, so the same code
//! feeds the terminal, the Pilot tests, and the text snapshots.
pub mod app;
pub mod screen;
pub mod theme;
pub mod view;

pub use app::{DockhandScreen, Frontend, Shared, review_geometry, run};
pub use theme::ColorMode;
pub use view::{HeaderInfo, Layout, View};
