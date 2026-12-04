//! Tools exposed directly (`docs/architecture/13-mcp.md`, "How MCP tools
//! reach the model"; `docs/steps/30/answered.md`, point 5a): a source
//! registered as exposed has its approved tools declared to the model as
//! `<source>__<tool>`, beside the built-in tools, from the next context
//! epoch on.
//!
//! - **The name.** A source whose name holds [`SEPARATOR`] or ends in `_`,
//!   or a declared name that is not one every provider takes
//!   ([`is_declarable`]: over [`MAX_DIRECT_NAME`] characters, or a character
//!   other than a letter, a digit, `_` and `-`), cannot be declared: its
//!   tools stay reachable through `tool_search` and `tool_call`, and
//!   [`Exposed::refused`] says so. No two tools declare one name.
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

/// Whether `name` is a name every provider takes for a tool: 1 to
/// [`MAX_DIRECT_NAME`] characters of `A`-`Z`, `a`-`z`, `0`-`9`, `_` and
/// `-`. A request that declares any other name is refused whole by the
/// request builders (`cineris_llm::request::is_valid_tool_name`, the
/// providers' copy of this rule, which this crate cannot depend on), so one
/// such name would fail every request of its epoch.
#[must_use]
pub fn is_declarable(name: &str) -> bool {
    (1..=MAX_DIRECT_NAME).contains(&name.len())
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// Why no tool of `source` can be declared directly, if none can: its name
/// holds [`SEPARATOR`], ends in `_`, or holds a character no provider takes
/// in a tool's name.
///
/// A source's name that neither holds `__` nor ends in `_` makes the
/// declared name `source__tool` read back one way only: its first `__`
/// begins where the source's name ends. So no two tools declare one name,
/// and [`exposed_tool`] finds the tool by that first `__`. A source `a_`
/// with a tool `b` and a source `a` with a tool `_b` would both be `a___b`.
fn source_refused(source: &str) -> Option<String> {
    let why = if source.contains(SEPARATOR) {
        format!("its name holds `{SEPARATOR}`")
    } else if source.ends_with('_') {
        "its name ends in `_`, which would make its declared names read as another's".to_owned()
    } else if !is_declarable(source) {
        "its name holds a character a provider does not take in a tool's name (only letters, \
         digits, `_` and `-`)"
            .to_owned()
    } else {
        return None;
    };
    Some(format!(
        "The tools of `{source}` cannot be declared directly: {why}. They are reached through \
         `tool_search` and `tool_call`."
    ))
}

/// How many of a source's refused tools one line names.
const REFUSED_NAMED: usize = 3;

/// One line for the tools of `source` that cannot be declared, more than
/// one: how many, the first [`REFUSED_NAMED`] of them, and how many more.
fn refused_tools(source: &str, refused: &[(&str, String)]) -> String {
    let named: Vec<String> = refused
        .iter()
        .take(REFUSED_NAMED)
        .map(|(tool, _)| format!("`{tool}`"))
        .collect();
    let more = refused.len().saturating_sub(REFUSED_NAMED);
    let more = if more > 0 {
        format!(", … (+{more})")
    } else {
        String::new()
    };
    format!(
        "{} tools of `{source}` cannot be declared directly: their declared names are longer \
         than {MAX_DIRECT_NAME} characters or hold a character a provider does not take in a \
         tool's name (only letters, digits, `_` and `-`): {}{more}. They are reached through \
         `tool_search` and `tool_call`.",
        refused.len(),
        named.join(", ")
    )
}

/// The declared name of `source`'s tool `tool`, or why it cannot be one.
///
/// # Errors
///
/// When no tool of the source can be declared (`source_refused`), or the
/// declared name is not one every provider takes ([`is_declarable`]: past
/// [`MAX_DIRECT_NAME`] characters, or a character such as `.`): the line
/// for the person.
pub fn direct_name(source: &str, tool: &str) -> Result<String, String> {
    if let Some(why) = source_refused(source) {
        return Err(why);
    }
    let name = format!("{source}{SEPARATOR}{tool}");
    if name.len() > MAX_DIRECT_NAME {
        return Err(format!(
            "The tool `{source}/{tool}` cannot be declared directly: `{name}` is longer than \
             {MAX_DIRECT_NAME} characters. It is reached through `tool_search` and `tool_call`."
        ));
    }
    if !is_declarable(&name) {
        return Err(format!(
            "The tool `{source}/{tool}` cannot be declared directly: its name holds a character \
             a provider does not take in a tool's name (only letters, digits, `_` and `-`). It \
             is reached through `tool_search` and `tool_call`."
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
            // A source's name refuses every tool of it: one line.
            if let Some(why) = source_refused(source_name) {
                exposed.refused.push(why);
                continue;
            }
            let mut refused = Vec::new();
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
                    Err(why) => refused.push((tool_name.as_str(), why)),
                }
            }
            // One line a source, however many of its tools (a server may
            // list 512), told as each epoch begins.
            match refused.as_slice() {
                [] => {}
                [(_, why)] => exposed.refused.push(why.clone()),
                many => exposed.refused.push(refused_tools(source_name, many)),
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
    Some(Arc::new(ExposedTool {
        full: full_name(name)?,
        spec: declared(name.to_owned(), String::new(), json!({"type": "object"})),
        registry: Arc::clone(registry),
        call: ToolCall::new(Arc::clone(registry)),
    }))
}

/// The full name, `source/tool`, of the tool a declared name calls; `None`
/// for a name no source and tool would declare. The first `__` is where the
/// source's name ends (`source_refused`), so it is read back one way only.
fn full_name(name: &str) -> Option<String> {
    let (source, tool) = name.split_once(SEPARATOR)?;
    if source.is_empty() || tool.is_empty() || direct_name(source, tool).ok()? != name {
        return None;
    }
    Some(format!("{source}/{tool}"))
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
    /// shows them; a source's name holding `__` or ending in `_`, a name
    /// past 64 characters or with a character no provider takes, are
    /// refused and said; no name is declared twice; a declared name finds
    /// its tool, and none other.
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
        // A character no provider takes (the full review, H1).
        source("files", true, vec![tool("read.all", "", None)]);
        // A source ending in `_` would declare `a___b` as `a` with `_b`
        // does (H2): it is refused, and `a`'s `_b` is declared once.
        source("a_", true, vec![tool("b", "", None)]);
        source("a", true, vec![tool("_b", "", None)]);
        // Many names no provider takes are one line, not one each (the
        // second round of the full review, M1).
        source(
            "ns",
            true,
            (0..512)
                .map(|at| tool(&format!("t.{at:03}"), "", None))
                .collect(),
        );
        let exposed = registry.exposed();
        let names: Vec<&str> = exposed
            .specs
            .iter()
            .map(|spec| spec.name.as_str())
            .collect();
        assert_eq!(names, ["a___b", "docs__find"]);
        assert!(names.iter().all(|name| is_declarable(name)));
        let spec = &exposed.specs[1];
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
        let said = |what: &str| {
            exposed
                .refused
                .iter()
                .filter(|why| why.contains(what))
                .count()
        };
        assert_eq!(exposed.refused.len(), 5, "{:?}", exposed.refused);
        assert_eq!(said("512 tools of `ns`"), 1, "{:?}", exposed.refused);
        assert_eq!(said("`t.000`, `t.001`, `t.002`, … (+509)"), 1);
        assert_eq!(said(&format!("is longer than {MAX_DIRECT_NAME}")), 1);
        assert_eq!(said("`my__docs`"), 1, "once for the source");
        assert_eq!(said("`files/read.all`"), 1);
        assert_eq!(
            said("`a_` cannot be declared directly: its name ends in `_`"),
            1
        );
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
        // `a___b` is `a`'s `_b`; a name only a refused source would
        // declare is no tool's.
        assert_eq!(full_name("a___b").as_deref(), Some("a/_b"));
        assert!(exposed_tool(&registry, "a___b").is_some());
        assert!(exposed_tool(&registry, "files__read.all").is_none());
    }
}
