//! The rmcp server over stdio. Stdout carries only protocol messages;
//! diagnostics and narration go to stderr.
use crate::args::{CatalogArgs, GenerationArgs, InspectArgs, InventoryListArgs, LayoutArgs, OperationArgs, PlanArgs};
use crate::tools::Tools;
use dockhand_core::inventory::Inventory;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::{ServiceExt, tool, tool_router, transport::stdio};
use std::sync::Arc;

/// Where the server gets its inventory. Each call takes a fresh snapshot.
pub type InventorySource = Arc<dyn Fn() -> Result<Inventory, String> + Send + Sync>;

#[derive(Clone)]
pub struct DockhandMcp {
    source: InventorySource,
}

fn text(value: serde_json::Value) -> String {
    serde_json::to_string_pretty(&value).unwrap_or_else(|e| format!("{{\"error\":\"{e}\"}}"))
}

impl DockhandMcp {
    pub fn new(source: InventorySource) -> Self {
        Self { source }
    }

    fn with(&self, answer: impl FnOnce(&Inventory) -> serde_json::Value) -> String {
        match (self.source)() {
            Ok(inventory) => text(answer(&inventory)),
            // Fail closed, and say why.
            Err(why) => text(
                serde_json::json!({"outcome": "blocked", "error": format!("The inventory could not be read: {why}")}),
            ),
        }
    }
}

#[tool_router(server_handler)]
impl DockhandMcp {
    #[tool(
        description = "List disks, partitions, and arrays with opaque IDs, a summary, and capabilities. Returns the inventory generation that other tools require."
    )]
    async fn inventory_list(&self, Parameters(args): Parameters<InventoryListArgs>) -> String {
        self.with(|inventory| Tools::inventory_list(inventory, &args))
    }

    #[tool(
        description = "Inspect one device by opaque ID: relationships, usage, whether it is eligible for a new array or pool, and the reasons if not."
    )]
    async fn storage_inspect(&self, Parameters(args): Parameters<InspectArgs>) -> String {
        self.with(|inventory| Tools::storage_inspect(inventory, &args))
    }

    #[tool(description = "List Linux MD arrays with state, slots, and health computed from the members.")]
    async fn md_list(&self, Parameters(args): Parameters<GenerationArgs>) -> String {
        self.with(|inventory| Tools::md_list(inventory, &args))
    }

    #[tool(
        description = "List ZFS pools with state, topology, datasets, and any Proxmox storage or guests that use them."
    )]
    async fn zfs_list(&self, Parameters(args): Parameters<GenerationArgs>) -> String {
        self.with(|inventory| Tools::zfs_list(inventory, &args))
    }

    #[tool(description = "Each provider's state, versions, and the remedy with its grade when it is not ready.")]
    async fn provider_status(&self) -> String {
        self.with(Tools::provider_status)
    }

    #[tool(description = "Every operation Dockhand knows, with hazard, requirements, and status on this host.")]
    async fn catalog_list(&self, Parameters(args): Parameters<CatalogArgs>) -> String {
        text(Tools::catalog_list(&args))
    }

    #[tool(
        description = "Every layout for the given disks: usable bytes and both survival numbers, or the reason it is illegal."
    )]
    async fn layout_compare(&self, Parameters(args): Parameters<LayoutArgs>) -> String {
        self.with(|inventory| Tools::layout_compare(inventory, &args))
    }

    #[tool(
        description = "Preview a plan for a typed intent. Answers ready with the rendered plan, needs with remedies, or blocked with diagnostics. Never applies anything."
    )]
    async fn plan_preview(&self, Parameters(args): Parameters<PlanArgs>) -> String {
        self.with(|inventory| Tools::plan_preview(inventory, &args))
    }

    #[tool(description = "Read-only journal summary for an operation, or unavailable.")]
    async fn operation_status(&self, Parameters(args): Parameters<OperationArgs>) -> String {
        text(Tools::operation_status(&args))
    }
}

/// Serves MCP on stdin and stdout until the client disconnects.
pub fn serve(source: InventorySource) -> anyhow::Result<()> {
    tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(async {
        let service = DockhandMcp::new(source).serve(stdio()).await?;
        service.waiting().await?;
        Ok(())
    })
}
