//! The built-in tools' argument schemas, as a request body carries them.
//!
//! The tools read their schemas from JSON text, where they were built with
//! `json!` before. A tool's definition is in every request, inside the
//! prefix a provider caches, so the change must not move a byte of it. The
//! schemas `json!` built were captured, as `serde_json` writes them, in
//! `cineris-tools/fixtures/schemas/` (and `cineris-tools`' own tests hold
//! each schema to its capture). Here each real tool is declared through
//! each request builder, and the body must carry the capture as it is: the
//! builders write a schema with a writer of their own, and in the order
//! the value holds its keys.

use std::sync::Arc;

use cineris_base::{FakeClock, SharedClock};
use cineris_llm::{Catalog, ModelRequest, Protocol, ProviderInfo, ToolSchemaStyle};
use cineris_protocol::model::ModelRole;
use cineris_protocol::{ModelId, ProviderId};
use cineris_tools::{
    EditTool, Editing, ListTool, MemoryCheckpoints, MemoryProposals, OutlineTool, PlanBoard,
    PlanTool, ReadTool, RememberTool, SearchTool, Tool, ToolCall, ToolRegistry, ToolSearch,
    WriteTool,
};

/// Each tool whose schema is read from text, with its capture.
fn tools() -> Vec<(Box<dyn Tool>, &'static str)> {
    let clock: SharedClock = Arc::new(FakeClock::default());
    let editing = Editing::new(Arc::new(MemoryCheckpoints::new()), clock);
    let registry = Arc::new(ToolRegistry::new());
    vec![
        (
            Box::new(RememberTool::new(Arc::new(MemoryProposals::new()))),
            include_str!("../../../cineris-tools/fixtures/schemas/remember.json"),
        ),
        (
            Box::new(SearchTool::new()),
            include_str!("../../../cineris-tools/fixtures/schemas/search.json"),
        ),
        (
            Box::new(EditTool::new(editing.clone())),
            include_str!("../../../cineris-tools/fixtures/schemas/edit.json"),
        ),
        (
            Box::new(PlanTool::new(Arc::new(PlanBoard::new()))),
            include_str!("../../../cineris-tools/fixtures/schemas/plan.json"),
        ),
        (
            Box::new(ListTool::new()),
            include_str!("../../../cineris-tools/fixtures/schemas/list.json"),
        ),
        (
            Box::new(WriteTool::new(editing)),
            include_str!("../../../cineris-tools/fixtures/schemas/write.json"),
        ),
        (
            Box::new(ReadTool::new()),
            include_str!("../../../cineris-tools/fixtures/schemas/read.json"),
        ),
        (
            Box::new(OutlineTool::new()),
            include_str!("../../../cineris-tools/fixtures/schemas/outline.json"),
        ),
        (
            Box::new(ToolSearch::new(Arc::clone(&registry))),
            include_str!("../../../cineris-tools/fixtures/schemas/tool_search.json"),
        ),
        (
            Box::new(ToolCall::new(registry)),
            include_str!("../../../cineris-tools/fixtures/schemas/tool_call.json"),
        ),
    ]
}

/// The body a request declaring `tool` alone has, built by `protocol` for
/// the catalog's `model` of `provider`, the schema sent whole (not
/// strict, which sends a reduction of the same value).
fn body(
    protocol: &dyn Protocol,
    info: &ProviderInfo,
    model: (&str, &str),
    tool: &dyn Tool,
) -> String {
    let catalog = Catalog::builtin().unwrap();
    let entry = catalog
        .get(&ProviderId::new(model.0), &ModelId::new(model.1))
        .unwrap();
    let mut request = ModelRequest::new(Arc::clone(entry), ModelRole::Main);
    request.variants.tool_schema = ToolSchemaStyle::Loose;
    request.tools = vec![cineris_agent::context::definition(tool.spec())];
    let built = protocol.build(&request, info).unwrap();
    String::from_utf8(built.body).unwrap()
}

#[test]
fn each_request_body_carries_the_schemas_json_built_byte_for_byte() {
    let anthropic = cineris_llm::anthropic::provider();
    let deepseek = cineris_llm::openai_chat::providers::builtin("deepseek")
        .unwrap()
        .info;
    for (tool, captured) in tools() {
        let captured = captured.strip_suffix('\n').unwrap_or(captured);
        let name = &tool.spec().name;
        let sent = body(
            &cineris_llm::anthropic::AnthropicMessages,
            &anthropic,
            ("anthropic", "claude-haiku-5-5"),
            tool.as_ref(),
        );
        assert!(
            sent.contains(&format!("\"input_schema\":{captured}")),
            "{name}: the Anthropic body carries the schema captured: {sent}"
        );
        let sent = body(
            &cineris_llm::openai_chat::OpenAiChat,
            &deepseek,
            ("deepseek", "deepseek-flash"),
            tool.as_ref(),
        );
        assert!(
            sent.contains(&format!("\"parameters\":{captured}")),
            "{name}: the OpenAI-style body carries the schema captured: {sent}"
        );
    }
}
