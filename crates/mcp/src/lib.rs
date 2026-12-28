//! MCP over stdio: inspect and propose only. Shares the core planner and the
//! one plan renderer with the terminal. Spec section 10.
mod handles;
mod server;
mod tools;

pub use handles::Handles;
pub use server::{DockhandMcp, InventorySource, serve};
pub use tools::{
    CatalogArgs, DeviceKind, GenerationArgs, InspectArgs, IntentArg, InventoryListArgs, LayoutArgs, LevelArg,
    OperationArgs, PlanArgs, PoolLayoutArg, Tools,
};
