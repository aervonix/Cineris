//! A session's tools as its loop is given them: its toolbox, and the tools
//! of the MCP servers exposed directly (`docs/architecture/13-mcp.md`, "How
//! MCP tools reach the model"; `docs/steps/30/answered.md`, point 5a).
//!
//! What an epoch declares of them is the registry's
//! ([`ToolRegistry::exposed`]): the approved tools of each server whose
//! entry says `expose = "direct"`, as `server__tool`. A call of one is
//! `tool_call`'s of `server/tool` ([`cineris_tools::registry::exposed_tool`]),
//! held to a stop a confined command made as every tool of the toolbox is.

use std::sync::Arc;

use cineris_tools::{Exposed, Tool, ToolRegistry, ToolSpec, Toolbox};

use crate::checkpoints::StopsWithTurn;
use crate::policy::EnginePolicy;

/// The tools a session's loop is given.
pub(crate) struct SessionTools {
    pub(crate) toolbox: Toolbox,
    pub(crate) registry: Arc<ToolRegistry>,
    pub(crate) policy: Arc<EnginePolicy>,
    /// `mcp.direct_share`.
    pub(crate) share: u64,
}

impl cineris_agent::ToolSet for SessionTools {
    fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.toolbox.get(name).cloned()
    }

    fn specs(&self) -> Vec<&ToolSpec> {
        self.toolbox.specs()
    }

    fn exposed(&self) -> Exposed {
        self.registry.exposed()
    }

    fn exposed_share(&self) -> u64 {
        self.share
    }

    fn exposed_tool(&self, name: &str) -> Option<Arc<dyn Tool>> {
        let tool = cineris_tools::registry::exposed_tool(&self.registry, name)?;
        Some(Arc::new(StopsWithTurn::new(tool, Arc::clone(&self.policy))))
    }
}
