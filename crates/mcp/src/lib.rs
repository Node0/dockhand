//! MCP over stdio: inspect and propose only. Shares the core planner and the
//! one plan renderer with the terminal. Spec section 10.
mod args;
mod handles;
mod server;
mod tools;

pub use args::{
    CatalogArgs, DeviceKind, GenerationArgs, InspectArgs, IntentArg, InventoryListArgs, LayoutArgs, LevelArg,
    OperationArgs, PlanArgs, PoolLayoutArg,
};
pub use handles::Handles;
pub use server::{DockhandMcp, InventorySource, serve};
pub use tools::Tools;
