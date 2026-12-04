//! The tools a session offers its model, as the loop sees them.

use std::collections::BTreeSet;
use std::sync::{Arc, PoisonError, RwLock};

use cineris_tools::{Exposed, Tool, ToolSpec, Toolbox};

/// A set of tools, each known by the name in its spec.
///
/// The loop asks it for three things: the definitions to declare to the
/// model, the tools exposed directly as the next epoch would declare them,
/// and the tool a call names. It never names a tool itself.
pub trait ToolSet: Send + Sync {
    /// The tool with this name.
    fn get(&self, name: &str) -> Option<Arc<dyn Tool>>;

    /// The specs of every tool, sorted by name. The order is part of the
    /// request's cached prefix, so it is the same every time.
    fn specs(&self) -> Vec<&ToolSpec>;

    /// The tools of outside sources exposed directly, as an epoch that
    /// begins now declares them after [`specs`](Self::specs)
    /// (`docs/architecture/13-mcp.md`, "How MCP tools reach the model").
    /// None by default.
    fn exposed(&self) -> Exposed {
        Exposed::default()
    }

    /// The share of the model's context window, in percent, past which
    /// the definitions [`exposed`](Self::exposed) gives are warned of:
    /// `mcp.direct_share`.
    fn exposed_share(&self) -> u64 {
        5
    }

    /// The tool a name that an epoch declared from
    /// [`exposed`](Self::exposed) calls: asked only for a name the epoch in
    /// force declared, so that the list the model has is fixed for it.
    fn exposed_tool(&self, name: &str) -> Option<Arc<dyn Tool>> {
        let _ = name;
        None
    }
}

impl ToolSet for Toolbox {
    fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        Toolbox::get(self, name).cloned()
    }

    fn specs(&self) -> Vec<&ToolSpec> {
        Toolbox::specs(self)
    }
}

/// The names the epoch in force declared from [`ToolSet::exposed`]: what
/// the context sets as each epoch begins, and the round reads.
pub(crate) type ExposedNames = Arc<RwLock<BTreeSet<String>>>;

/// A session's tools as its rounds see them: the set it was given, and the
/// tools exposed directly that the epoch in force declared.
pub(crate) struct EpochTools {
    inner: Arc<dyn ToolSet>,
    declared: ExposedNames,
}

impl EpochTools {
    pub(crate) fn new(inner: Arc<dyn ToolSet>, declared: ExposedNames) -> Self {
        Self { inner, declared }
    }
}

impl ToolSet for EpochTools {
    fn get(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.inner.get(name).or_else(|| {
            self.declared
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .contains(name)
                .then(|| self.inner.exposed_tool(name))
                .flatten()
        })
    }

    fn specs(&self) -> Vec<&ToolSpec> {
        self.inner.specs()
    }

    fn exposed(&self) -> Exposed {
        self.inner.exposed()
    }

    fn exposed_share(&self) -> u64 {
        self.inner.exposed_share()
    }

    fn exposed_tool(&self, name: &str) -> Option<Arc<dyn Tool>> {
        self.inner.exposed_tool(name)
    }
}
