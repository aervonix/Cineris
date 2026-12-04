//! Tools exposed directly (`docs/architecture/13-mcp.md`, "How MCP tools
//! reach the model"; `docs/steps/30/answered.md`, point 5a): a source
//! registered as exposed has its approved tools declared to the model as
//! `<source>__<tool>`, beside the built-in tools, from the next context
//! epoch on.
//!
//! - **The name.** A source whose name holds [`SEPARATOR`], or a declared
//!   name over [`MAX_DIRECT_NAME`] characters (the longest name the
//!   providers take), cannot be declared: its tools stay reachable through
//!   `tool_search` and `tool_call`, and [`Exposed::refused`] says so.
//! - **What is declared** ([`ToolRegistry::exposed`]): each tool not held,
//!   with its description cut at [`MAX_DESCRIPTION_BYTES`] and its schema as
//!   a search shows it ([`shown_schema`]), asking by default and running
//!   alone, as `tool_call` does. A held tool is not declared.
//! - **A call** ([`exposed_tool`]): the declaration names a full name,
//!   `source/tool`, which is looked up when the call is planned, and the
//!   call is planned and run as `tool_call` plans and runs it: the same
//!   effect (`ext source/tool`), the same hold and the person's question,
//!   the same output policy. The list the model has is fixed for its epoch,
//!   so a tool held or changed since is planned with its hold, and one
//!   removed is refused as gone. A tool new during the epoch is not
//!   declared until the next.

use std::sync::Arc;

use cineris_base::text::truncate_bytes;
use cineris_protocol::lease::RuleAction;
use serde_json::json;

use super::{MAX_DESCRIPTION_BYTES, ToolCall, ToolRegistry, shown_schema};
use crate::context::{PlanCx, RunCx};
use crate::contract::{BoxFuture, ConcurrencyClass, Json, Plan, Tool, ToolOutput, ToolSpec};
use crate::result::{ToolError, ToolResult};

/// What joins a source's name and a tool's in a declared name.
pub const SEPARATOR: &str = "__";

/// The longest declared name, in characters (all ASCII).
pub const MAX_DIRECT_NAME: usize = 64;

/// The tools of the sources exposed directly, as an epoch would declare
/// them now.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Exposed {
    /// One spec a tool, in name order: `source__tool`.
    pub specs: Vec<ToolSpec>,
    /// A line for the person for each source or tool that asked to be
    /// declared and cannot be, saying why and how it is reached instead.
    pub refused: Vec<String>,
}

/// The declared name of `source`'s tool `tool`, or why it cannot be one.
///
/// # Errors
///
/// When the source's name holds [`SEPARATOR`], or the name would be longer
/// than [`MAX_DIRECT_NAME`]: the line for the person.
pub fn direct_name(source: &str, tool: &str) -> Result<String, String> {
    if source.contains(SEPARATOR) {
        return Err(format!(
            "The tools of `{source}` cannot be declared directly: its name holds `{SEPARATOR}`. \
             They are reached through `tool_search` and `tool_call`."
        ));
    }
    let name = format!("{source}{SEPARATOR}{tool}");
    if name.len() > MAX_DIRECT_NAME {
        return Err(format!(
            "The tool `{source}/{tool}` cannot be declared directly: `{name}` is longer than \
             {MAX_DIRECT_NAME} characters. It is reached through `tool_search` and `tool_call`."
        ));
    }
    Ok(name)
}

impl ToolRegistry {
    /// The tools of the sources exposed directly, as the next epoch would
    /// declare them: held tools left out, and what cannot be declared said.
    #[must_use]
    pub fn exposed(&self) -> Exposed {
        let mut exposed = Exposed::default();
        for (source_name, source) in self.read().iter() {
            if !source.direct {
                continue;
            }
            for (tool_name, entry) in &source.tools {
                if entry.hold.is_some() {
                    continue;
                }
                match direct_name(source_name, tool_name) {
                    Ok(name) => {
                        let spec = entry.tool.spec();
                        let description =
                            truncate_bytes(spec.description.trim(), MAX_DESCRIPTION_BYTES);
                        exposed.specs.push(declared(
                            name,
                            description.to_owned(),
                            shown_schema(&spec.parameters).into_owned(),
                        ));
                    }
                    Err(why) => {
                        exposed.refused.push(why);
                        // A source's name refuses every tool of it: once.
                        if source_name.contains(SEPARATOR) {
                            break;
                        }
                    }
                }
            }
        }
        exposed
            .specs
            .sort_by(|one, other| one.name.cmp(&other.name));
        exposed
    }
}

/// A declared tool's spec: it asks unless a rule allows its `ext` effect,
/// and runs alone, as `tool_call`'s calls of it do.
fn declared(name: String, description: String, parameters: Json) -> ToolSpec {
    ToolSpec::new(name, description, parameters)
        .permission(RuleAction::Ask)
        .concurrency(ConcurrencyClass::Exclusive)
}

/// The tool a declared name `name` calls, planned and run as `tool_call`
/// would plan and run `source/tool`; `None` for a name that is not of the
/// form `source__tool`. Whether the tool is still there is asked when a
/// call is planned.
#[must_use]
pub fn exposed_tool(registry: &Arc<ToolRegistry>, name: &str) -> Option<Arc<dyn Tool>> {
    let (source, tool) = name.split_once(SEPARATOR)?;
    if source.is_empty() || tool.is_empty() {
        return None;
    }
    Some(Arc::new(ExposedTool {
        spec: declared(name.to_owned(), String::new(), json!({"type": "object"})),
        full: format!("{source}/{tool}"),
        registry: Arc::clone(registry),
        call: ToolCall::new(Arc::clone(registry)),
    }))
}

/// A call of a tool declared directly.
struct ExposedTool {
    spec: ToolSpec,
    full: String,
    registry: Arc<ToolRegistry>,
    call: ToolCall,
}

impl Tool for ExposedTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn preview(&self, plan: &Plan, cx: &RunCx) -> Option<crate::Preview> {
        self.call.preview(plan, cx)
    }

    fn plan(&self, args: &Json, cx: &PlanCx) -> Result<Plan, ToolError> {
        if self.registry.entry(&self.full).is_none() {
            return Err(ToolError::UnknownTool(format!(
                "The tool `{}` is gone: its source no longer offers `{}`. Use `tool_search` to \
                 find what it offers now.",
                self.spec.name, self.full
            )));
        }
        self.call
            .plan(&json!({"tool": self.full, "arguments": args}), cx)
    }

    fn run<'a>(
        &'a self,
        plan: Plan,
        cx: &'a RunCx,
        out: &'a mut dyn ToolOutput,
    ) -> BoxFuture<'a, ToolResult> {
        self.call.run(plan, cx, out)
    }
}

impl std::fmt::Debug for ExposedTool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExposedTool")
            .field("name", &self.spec.name)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{DynamicTool, Hold, SourceKind};

    struct Named(ToolSpec);

    impl Tool for Named {
        fn spec(&self) -> &ToolSpec {
            &self.0
        }
        fn plan(&self, _: &Json, _: &PlanCx) -> Result<Plan, ToolError> {
            Ok(Plan::new("named", ()))
        }
        fn run<'a>(
            &'a self,
            _: Plan,
            _: &'a RunCx,
            _: &'a mut dyn ToolOutput,
        ) -> BoxFuture<'a, ToolResult> {
            Box::pin(async { ToolResult::success("ran") })
        }
        fn preview(&self, _: &Plan, _: &RunCx) -> Option<crate::Preview> {
            None
        }
    }

    fn tool(name: &str, description: &str, hold: Option<Hold>) -> DynamicTool {
        DynamicTool {
            tool: Arc::new(Named(ToolSpec::new(
                name,
                description,
                json!({"type": "object", "description": "x".repeat(3000)}),
            ))),
            hold,
        }
    }

    /// Only approved tools of exposed sources are declared, cut as a search
    /// shows them; a name holding `__` or past 64 characters is refused and
    /// said; a declared name finds its tool, and none other.
    #[test]
    fn exposed_declares_the_approved_tools_of_exposed_sources_and_refuses_the_names_it_cannot() {
        let registry = Arc::new(ToolRegistry::new());
        let long = "t".repeat(MAX_DIRECT_NAME);
        let source = |name: &str, direct: bool, tools: Vec<DynamicTool>| {
            registry
                .set_source_exposed(name, SourceKind::Mcp, "", tools, direct)
                .unwrap();
        };
        source(
            "docs",
            true,
            vec![
                tool("find", &"d".repeat(3000), None),
                tool("held", "new", Some(Hold::New)),
                tool(&long, "", None),
            ],
        );
        source(
            "my__docs",
            true,
            vec![tool("a", "", None), tool("b", "", None)],
        );
        source("quiet", false, vec![tool("find", "", None)]);
        let exposed = registry.exposed();
        let names: Vec<&str> = exposed
            .specs
            .iter()
            .map(|spec| spec.name.as_str())
            .collect();
        assert_eq!(names, ["docs__find"]);
        let spec = &exposed.specs[0];
        assert_eq!(spec.description.len(), MAX_DESCRIPTION_BYTES);
        assert_eq!(spec.parameters, *shown_schema(&spec.parameters));
        assert!(
            spec.parameters["description"]
                .as_str()
                .unwrap()
                .ends_with('…')
        );
        assert_eq!(spec.permission, RuleAction::Ask);
        assert_eq!(spec.concurrency, ConcurrencyClass::Exclusive);
        assert_eq!(exposed.refused.len(), 2, "{:?}", exposed.refused);
        assert!(exposed.refused[0].contains(&format!("longer than {MAX_DIRECT_NAME}")));
        assert!(exposed.refused[1].contains("`my__docs`"));
        assert!(
            exposed
                .refused
                .iter()
                .all(|why| why.contains("`tool_search`"))
        );
        // The pair still reaches them all.
        assert!(registry.get("my__docs/a").is_some());

        assert!(exposed_tool(&registry, "docs").is_none());
        assert!(exposed_tool(&registry, "docs__").is_none());
        let found = exposed_tool(&registry, "docs__find").unwrap();
        assert_eq!(found.spec().name, "docs__find");
    }
}
