//! Typed IDs, inventory graph, operation catalog, drafts, layout planner, safety
//! decisions, and plan rendering. Independent of widgets, subprocesses, and
//! JSON-RPC: spec section 9.
pub mod catalog;
pub mod diagnostic;
pub mod geometry;
pub mod host;
pub mod ids;
pub mod inventory;
pub mod layout;
pub mod lifecycle;
pub mod narrate;
pub mod plan;
pub mod planner;
pub mod provider;
pub mod pve;
pub mod remedy;
pub mod rootreq;
pub mod session;
