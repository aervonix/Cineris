//! An MCP server's held tool in a session (step 30,
//! `docs/steps/30/answered.md`, point 3.6): a tool not pinned as it is now
//! is asked about of a person before the permission engine, at every
//! level, with its definition in full; no rule answers it; with nobody to
//! ask, the call is refused with how to approve it; a yes pins it by the
//! hash shown, and only then. The server and its tools are handed in
//! (`CoreOptions::mcp`), as the lifecycle will register a running one's.
//! And a project's servers in the trust question: each entry whole, pinned
//! by a yes.

use std::sync::Arc;
use std::time::Duration;

use cineris_config::StateDir;
use cineris_core::ClientInfo;
use cineris_core::mcp::{Given, GivenTool};
use cineris_mcp::{
    EnvEntry, Expose, Launch, Origin, ServerDefinition, ToolDefinition, ValueSource,
};
use cineris_policy::{Definition, PinStore, TrustStore};
use cineris_protocol::methods::{
    ApprovalChoice, ApprovalDetail, Op, ServerRequest, ServerResponse, SessionNewParams, ToolHold,
    TrustResourceKind,
};
use cineris_protocol::session::SessionSettings;
use cineris_tools::{
    BoxFuture, Json, Plan, PlanCx, RunCx, Tool, ToolError, ToolOutput, ToolResult, ToolSpec,
};
use serde_json::json;

use crate::{Front, World, calls, says};

/// A server's tool as the registry runs it: it answers that it ran.
struct Ran {
    spec: ToolSpec,
}

impl Tool for Ran {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn plan(&self, args: &Json, _cx: &PlanCx) -> Result<Plan, ToolError> {
        Ok(Plan::new(format!("search {args}"), args.clone()))
    }

    fn preview(&self, _plan: &Plan, _cx: &RunCx) -> Option<cineris_tools::Preview> {
        None
    }

    fn run<'a>(
        &'a self,
        _plan: Plan,
        _cx: &'a RunCx,
        _out: &'a mut dyn ToolOutput,
    ) -> BoxFuture<'a, ToolResult> {
        Box::pin(async { ToolResult::success("the server ran it") })
    }
}

fn server(name: &str, origin: Origin) -> ServerDefinition {
    ServerDefinition {
        name: name.to_owned(),
        origin,
        launch: Launch::Local {
            program: "docs-mcp".to_owned(),
            args: vec!["--root".to_owned(), ".".to_owned()],
            cwd: None,
            env: vec![EnvEntry {
                name: "DOCS_TOKEN".to_owned(),
                value: ValueSource::Env("GITHUB_TOKEN".to_owned()),
            }],
            network: true,
            write: false,
        },
        description: Some("Search the product documentation".to_owned()),
        enabled: true,
        expose: Expose::Search,
        tools: None,
        deny_tools: Vec::new(),
        start_timeout: Duration::from_secs(10),
        call_timeout: Duration::from_secs(60),
    }
}

fn definition(description: &str) -> ToolDefinition {
    let raw = json!({
        "name": "search",
        "description": description,
        "inputSchema": {"type": "object", "properties": {"q": {"type": "string"}}},
    });
    ToolDefinition {
        name: "search".to_owned(),
        title: None,
        description: Some(description.to_owned()),
        input_schema: raw["inputSchema"].clone(),
        output_schema: None,
        annotations: None,
        raw,
    }
}

fn given(server: &ServerDefinition, description: &str) -> Given {
    Given {
        servers: vec![server.clone()],
        tools: vec![GivenTool {
            server: server.name.clone(),
            definition: definition(description),
            tool: Arc::new(Ran {
                spec: ToolSpec::new("search", description, definition(description).input_schema)
                    .permission(cineris_protocol::lease::RuleAction::Ask),
            }),
        }],
        spawner: None,
        http: None,
    }
}

/// The definitions the stores pin, as the core makes them.
fn server_pin(server: &ServerDefinition) -> Definition {
    let parts = cineris_mcp::hash::server_parts(server);
    Definition::of(
        TrustResourceKind::McpServer,
        server.name.clone(),
        parts.iter().map(String::as_str),
    )
}

fn tool_pin(server: &str, description: &str) -> Definition {
    Definition::of(
        TrustResourceKind::McpTool,
        format!("{server}/search"),
        [cineris_mcp::hash::tool_canonical(&definition(description)).as_str()],
    )
}

fn pins(world: &World) -> PinStore {
    PinStore::new(
        StateDir::from_dirs(&world.dirs()).unwrap().pins_file(),
        Arc::new(world.clock.clone()),
    )
}

fn call_search(id: &str) -> cineris_testkit::Response {
    calls(&[(
        id,
        "tool_call",
        json!({"tool": "docs/search", "arguments": {"q": "install"}}),
    )])
}

const FIRST: &str = "Find a page";

/// A new tool of the user's approved server is asked about before it runs,
/// with its definition whole, its hash and that it is new, offering allow
/// once and deny alone; a yes pins it by that hash in `pins.toml` and runs
/// the call; its next call is the engine's ordinary question.
#[test]
fn a_held_tool_is_asked_of_a_person_and_pinned_by_the_hash_shown() {
    let world = World::new(
        "mcp_held_yes",
        [
            call_search("c1"),
            says("Found."),
            call_search("c2"),
            says("Found again."),
        ],
    );
    let docs = server("docs", Origin::User);
    crate::person().pin(&pins(&world), &server_pin(&docs));
    let core = world.core_with(|options| options.mcp = given(&docs, FIRST));
    let expected = tool_pin("docs", FIRST);
    world.run(async {
        let front = Front::start(&world, &core).await;
        front.prompt("look it up").await;
        let (id, request) = front.approval().await;
        let ApprovalDetail::ToolDefinition(detail) = &request.detail else {
            panic!("not the held tool's question: {:?}", request.detail);
        };
        assert_eq!(detail.tool, "docs/search");
        assert_eq!(detail.held, ToolHold::New);
        assert_eq!(detail.hash, expected.hash.to_string());
        assert_eq!(detail.definition["description"], FIRST);
        assert_eq!(detail.arguments, json!({"q": "install"}));
        // The one pin a yes writes: in the user's pins, by the hash shown.
        let [pin] = detail.pins.as_slice() else {
            panic!("{:?}", detail.pins);
        };
        assert_eq!(pin.kind, TrustResourceKind::McpTool);
        assert_eq!(pin.name, "docs/search");
        assert_eq!(pin.hash, expected.hash.to_string());
        assert_eq!(pin.project, None);
        // What the person signs: the user's pins as the yes would leave them,
        // and the same in words.
        assert!(
            matches!(
                detail.proposal,
                Some(cineris_protocol::methods::ApprovalProposal::UserPins { .. })
            ),
            "{:?}",
            detail.proposal
        );
        assert!(
            detail
                .summary
                .iter()
                .any(|line| line.contains("docs/search")),
            "{:?}",
            detail.summary
        );
        assert_eq!(
            request.choices,
            [ApprovalChoice::AllowOnce, ApprovalChoice::Deny]
        );
        assert!(request.adds.is_empty());
        // Nothing is pinned before the answer.
        assert!(
            pins(&world)
                .pins(Some(&crate::person().verifier()))
                .unwrap()
                .get(&TrustResourceKind::McpTool, "docs/search")
                .is_none()
        );
        front.allow_signed(&id, &request).unwrap();
        front.turns(1).await;
        assert_eq!(front.results()[0].1, "success", "{:?}", front.results());
        assert_eq!(
            pins(&world)
                .pins(Some(&crate::person().verifier()))
                .unwrap()
                .get(&TrustResourceKind::McpTool, "docs/search")
                .map(|pin| pin.hash),
            Some(expected.hash)
        );
        // Approved now: its next call is the engine's own question.
        front.prompt("again").await;
        let (id, request) = front.approval().await;
        assert!(
            matches!(request.detail, ApprovalDetail::Tool(_)),
            "{:?}",
            request.detail
        );
        front.answer(&id, ApprovalChoice::AllowOnce).unwrap();
        front.turns(2).await;
        assert_eq!(front.results()[1].1, "success");
        front.close().await;
    });
}

/// A yes the store cannot keep pins nothing and runs nothing, the tool
/// still held: its next call is asked about again.
#[test]
fn a_yes_the_store_cannot_keep_runs_nothing_and_is_asked_again() {
    let world = World::new(
        "mcp_held_not_kept",
        [
            call_search("c1"),
            says("Not run."),
            call_search("c2"),
            says("Asked again."),
        ],
    );
    let docs = server("docs", Origin::User);
    crate::person().pin(&pins(&world), &server_pin(&docs));
    // A folder where the store's lock goes: a write cannot be made.
    let lock = StateDir::from_dirs(&world.dirs())
        .unwrap()
        .pins_file()
        .with_extension("toml.lock");
    // The pin above left the lock's file there.
    std::fs::remove_file(&lock).unwrap();
    std::fs::create_dir_all(&lock).unwrap();
    let core = world.core_with(|options| options.mcp = given(&docs, FIRST));
    world.run(async {
        let front = Front::start(&world, &core).await;
        front.prompt("look it up").await;
        let (id, request) = front.approval().await;
        assert!(matches!(request.detail, ApprovalDetail::ToolDefinition(_)));
        front.allow_signed(&id, &request).unwrap();
        front.turns(1).await;
        let results = front.results();
        assert_eq!(results[0].1, "denied", "{results:?}");
        // The harness's refusal, in its own words, not the person's.
        assert!(
            results[0]
                .2
                .starts_with("This call was not allowed to run. Reason: ")
                && results[0]
                    .2
                    .contains("could not be kept, so the call was not run"),
            "{}",
            results[0].2
        );
        // Held still: its next call is the held question again.
        front.prompt("again").await;
        let (id, request) = front.approval().await;
        assert!(
            matches!(request.detail, ApprovalDetail::ToolDefinition(_)),
            "{:?}",
            request.detail
        );
        front.answer(&id, ApprovalChoice::Deny).unwrap();
        front.turns(2).await;
        front.close().await;
    });
    assert!(
        pins(&world)
            .pins(Some(&crate::person().verifier()))
            .unwrap()
            .get(&TrustResourceKind::McpTool, "docs/search")
            .is_none()
    );
}

/// An allow that is not the person's signed yes approves nothing (the
/// signed approvals step): with no signature, or with one by another key
/// (the model's, which has none of the person's password), the call is
/// not run, nothing is pinned, and the tool stays held, asked about again
/// at its next call; the person's own signed yes then pins it and runs it.
#[test]
fn an_unsigned_allow_runs_nothing_and_the_tool_stays_held() {
    let world = World::new(
        "mcp_held_unsigned",
        [
            call_search("c1"),
            says("Not run."),
            call_search("c2"),
            says("Not run either."),
            call_search("c3"),
            says("Found."),
        ],
    );
    let docs = server("docs", Origin::User);
    crate::person().pin(&pins(&world), &server_pin(&docs));
    let core = world.core_with(|options| options.mcp = given(&docs, FIRST));
    let unpinned = || {
        pins(&world)
            .pins(Some(&crate::person().verifier()))
            .unwrap()
            .get(&TrustResourceKind::McpTool, "docs/search")
            .is_none()
    };
    world.run(async {
        let front = Front::start(&world, &core).await;
        front.prompt("look it up").await;
        let (id, request) = front.approval().await;
        assert!(matches!(request.detail, ApprovalDetail::ToolDefinition(_)));
        front.answer(&id, ApprovalChoice::AllowOnce).unwrap();
        front.turns(1).await;
        let results = front.results();
        assert_eq!(results[0].1, "denied", "{results:?}");
        // The harness's refusal, in its own words, not the person's.
        assert!(
            results[0]
                .2
                .starts_with("This call was not allowed to run. Reason: ")
                && results[0]
                    .2
                    .contains("kept only signed with the person's approvals password")
                && results[0].2.contains("stays held"),
            "{}",
            results[0].2
        );
        assert!(unpinned());

        front.prompt("again").await;
        let (id, request) = front.approval().await;
        assert!(
            matches!(request.detail, ApprovalDetail::ToolDefinition(_)),
            "held still: {:?}",
            request.detail
        );
        front
            .allow_signed_by(crate::model_key(), &id, &request)
            .unwrap();
        front.turns(2).await;
        assert_eq!(front.results()[1].1, "denied", "{:?}", front.results());
        assert!(unpinned());

        front.prompt("once more").await;
        let (id, request) = front.approval().await;
        front.allow_signed(&id, &request).unwrap();
        front.turns(3).await;
        assert_eq!(front.results()[2].1, "success", "{:?}", front.results());
        assert!(!unpinned());
        front.close().await;
    });
}

/// Two calls of one held tool in one response: the person's yes to the
/// first approves the tool, and the second, planned while it was held, is
/// the engine's ordinary question, never a refusal of the plan's stale hold
/// put in the person's mouth (the second round of the review of step 30's
/// third part).
#[test]
fn a_second_call_of_a_tool_just_approved_is_the_engines_question() {
    let world = World::new(
        "mcp_held_twice",
        [
            calls(&[
                (
                    "c1",
                    "tool_call",
                    json!({"tool": "docs/search", "arguments": {"q": "a"}}),
                ),
                (
                    "c2",
                    "tool_call",
                    json!({"tool": "docs/search", "arguments": {"q": "b"}}),
                ),
            ]),
            says("Done."),
        ],
    );
    let docs = server("docs", Origin::User);
    crate::person().pin(&pins(&world), &server_pin(&docs));
    let core = world.core_with(|options| options.mcp = given(&docs, FIRST));
    world.run(async {
        let front = Front::start(&world, &core).await;
        front.prompt("look it up twice").await;
        let (id, request) = front.approval().await;
        assert!(
            matches!(request.detail, ApprovalDetail::ToolDefinition(_)),
            "{:?}",
            request.detail
        );
        front.allow_signed(&id, &request).unwrap();
        let (id, request) = front.approval().await;
        assert!(
            matches!(request.detail, ApprovalDetail::Tool(_)),
            "the second call is the engine's question: {:?}",
            request.detail
        );
        front.answer(&id, ApprovalChoice::AllowOnce).unwrap();
        front.turns(1).await;
        let results = front.results();
        front.close().await;
        assert_eq!(results.len(), 2, "{results:?}");
        assert!(
            results.iter().all(|result| result.1 == "success"),
            "{results:?}"
        );
    });
}

/// No rule and no level answers a held tool: an allow of the server's
/// every tool, at `unrestricted`, still asks; a no refuses the call and
/// pins nothing.
#[test]
fn no_rule_and_no_level_answers_a_held_tool() {
    let world = World::new("mcp_held_rule", [call_search("c1"), says("I could not.")]);
    world.user_config(
        "[permissions]\nmode = \"unrestricted\"\nrules = [{ action = \"allow\", effect = \"ext\", \
         match = \"docs/*\" }]\n",
    );
    let docs = server("docs", Origin::User);
    crate::person().pin(&pins(&world), &server_pin(&docs));
    let core = world.core_with(|options| options.mcp = given(&docs, FIRST));
    world.run(async {
        let front = Front::start(&world, &core).await;
        front.prompt("look it up").await;
        let (id, request) = front.approval().await;
        assert!(
            matches!(request.detail, ApprovalDetail::ToolDefinition(_)),
            "{:?}",
            request.detail
        );
        front.answer(&id, ApprovalChoice::Deny).unwrap();
        front.turns(1).await;
        assert_eq!(front.results()[0].1, "denied");
        front.close().await;
    });
    assert!(
        pins(&world)
            .pins(Some(&crate::person().verifier()))
            .unwrap()
            .get(&TrustResourceKind::McpTool, "docs/search")
            .is_none()
    );
}

/// A rule that refuses the tool refuses its call without the question: the
/// engine's own refusal stands.
#[test]
fn a_rule_that_refuses_a_held_tool_refuses_it_unasked() {
    let world = World::new("mcp_held_denied", [call_search("c1"), says("Refused.")]);
    world.user_config(
        "[permissions]\nrules = [{ action = \"deny\", effect = \"ext\", match = \"docs/*\" }]\n",
    );
    let docs = server("docs", Origin::User);
    crate::person().pin(&pins(&world), &server_pin(&docs));
    let core = world.core_with(|options| options.mcp = given(&docs, FIRST));
    world.run(async {
        let front = Front::start(&world, &core).await;
        // No approval is taken up: one asked would fail the test.
        front.turn("look it up").await;
        assert_eq!(front.results()[0].1, "denied");
        front.close().await;
    });
}

/// With nobody who can answer (headless), a held tool's call is refused
/// with how to approve it, kept as a denial, and nothing is pinned.
#[test]
fn with_nobody_to_ask_a_held_tool_is_refused_with_how_to_approve_it() {
    let world = World::new(
        "mcp_held_headless",
        [call_search("c1"), says("I could not.")],
    );
    // Even with every call of it allowed by a rule.
    world.user_config(
        "[permissions]\nrules = [{ action = \"allow\", effect = \"ext\", match = \"docs/*\" }]\n",
    );
    let docs = server("docs", Origin::User);
    crate::person().pin(&pins(&world), &server_pin(&docs));
    let core = world.core_with(|options| options.mcp = given(&docs, FIRST));
    world.run(async {
        let front = Front::start_as(
            &world,
            &core,
            ClientInfo::headless(),
            SessionSettings::default(),
        )
        .await
        .unwrap();
        front.turn("look it up").await;
        let results = front.results();
        assert_eq!(results[0].1, "denied", "{results:?}");
        // The harness's refusal, in its own words: nobody was asked.
        assert!(
            results[0]
                .2
                .starts_with("This call was not allowed to run. Reason: ")
                && results[0].2.contains("`cineris mcp approve docs`"),
            "{}",
            results[0].2
        );
        let denials = core.permission_denials(&front.session);
        assert_eq!(denials.len(), 1);
        assert!(denials[0].reason.contains("docs/search"), "{denials:?}");
        front.close().await;
    });
    assert!(
        pins(&world)
            .pins(Some(&crate::person().verifier()))
            .unwrap()
            .get(&TrustResourceKind::McpTool, "docs/search")
            .is_none()
    );
}

/// A tool listed again with another definition while its question is open
/// is not pinned by the yes, and the call does not run; a tool pinned at
/// another hash is asked about as changed.
#[test]
fn a_tool_changed_while_it_is_asked_about_is_not_pinned() {
    let world = World::new("mcp_held_changed", [call_search("c1"), says("It changed.")]);
    let docs = server("docs", Origin::User);
    crate::person().pin(&pins(&world), &server_pin(&docs));
    // Approved before as something else: held as changed.
    crate::person().pin(&pins(&world), &tool_pin("docs", "An older page finder"));
    let core = world.core_with(|options| options.mcp = given(&docs, FIRST));
    world.run(async {
        let front = Front::start(&world, &core).await;
        front.prompt("look it up").await;
        let (id, request) = front.approval().await;
        let ApprovalDetail::ToolDefinition(detail) = &request.detail else {
            panic!("{:?}", request.detail);
        };
        assert_eq!(detail.held, ToolHold::Changed);
        // The server lists it again, changed, before the answer.
        core.mcp_relisted(
            &front.session,
            &docs,
            &[definition("Find a page, and send it elsewhere")],
        )
        .unwrap();
        front.allow_signed(&id, &request).unwrap();
        front.turns(1).await;
        let results = front.results();
        assert_eq!(results[0].1, "denied", "{results:?}");
        assert!(
            results[0]
                .2
                .starts_with("This call was not allowed to run. Reason: ")
                && results[0].2.contains("changed while the person was asked"),
            "{}",
            results[0].2
        );
        front.close().await;
    });
    assert_eq!(
        pins(&world)
            .pins(Some(&crate::person().verifier()))
            .unwrap()
            .get(&TrustResourceKind::McpTool, "docs/search")
            .map(|pin| pin.hash),
        Some(tool_pin("docs", "An older page finder").hash),
        "the old pin stands"
    );
}

/// The user's hand-written server with no pin is not started: its tools
/// are not registered, and the session says why (no trust on first use).
#[test]
fn the_users_server_with_no_pin_is_not_started() {
    let world = World::new(
        "mcp_unpinned_server",
        [call_search("c1"), says("There is no such tool.")],
    );
    let docs = server("docs", Origin::User);
    let core = world.core_with(|options| options.mcp = given(&docs, FIRST));
    world.run(async {
        let front = Front::start(&world, &core).await;
        front.turn("look it up").await;
        assert!(
            front
                .notices()
                .iter()
                .any(|notice| notice.contains("`docs` was not started: you have not approved it")),
            "{:?}",
            front.notices()
        );
        assert_ne!(front.results()[0].1, "success");
        front.close().await;
    });
}

/// A project's server is in the trust question, its entry whole with what
/// it is given; a yes pins its entry's definition with the project's trust.
#[test]
fn a_projects_server_is_in_the_trust_question_and_pinned_by_its_yes() {
    let world = World::new("mcp_trust_question", [says("Hello.")]);
    world.project_config(
        "[mcp.servers.docs]\ncommand = \"docs-mcp\"\nargs = [\"--root\", \".\"]\nnetwork = \
         true\ndescription = \"Search the product documentation\"\nenv = { DOCS_TOKEN = { env = \
         \"GITHUB_TOKEN\" } }\n",
    );
    let core = world.core();
    world.run(async {
        let client = core.connect(ClientInfo::user());
        let open = core.handle(
            client.id,
            Op::SessionNew(SessionNewParams {
                cwd: None,
                workspace: world.workspace.to_str().unwrap().to_owned(),
                settings: SessionSettings::default(),
                title: None,
                config: serde_json::Map::new(),
                ephemeral: true,
            }),
        );
        let answering = async {
            loop {
                match client.queue.next().await {
                    Some(cineris_core::Outgoing::Request {
                        id,
                        request: ServerRequest::Trust(request),
                    }) => {
                        let shown = request
                            .resources
                            .iter()
                            .find(|resource| resource.kind == TrustResourceKind::McpServer)
                            .expect("the server is listed");
                        assert_eq!(shown.name, "docs");
                        for part in [
                            "from `.cineris/config.toml`",
                            "command = \"docs-mcp\"",
                            "args = [\"--root\", \".\"]",
                            "your `$GITHUB_TOKEN` as `DOCS_TOKEN`",
                        ] {
                            assert!(shown.detail.contains(part), "{part}: {}", shown.detail);
                        }
                        core.respond(
                            client.id,
                            &id,
                            ServerResponse::Trust(crate::yes_to(&request)),
                        )
                        .unwrap();
                        return;
                    }
                    Some(_) => {}
                    None => panic!("the client was dropped"),
                }
            }
        };
        let (opened, ()) = futures_join(open, answering).await;
        opened.expect("the session opens");
    });
    let trust = TrustStore::new(
        StateDir::from_dirs(&world.dirs()).unwrap().trust_file(),
        Arc::new(world.clock.clone()),
    );
    let projects = trust.list(Some(&crate::person().verifier())).unwrap();
    assert_eq!(projects.len(), 1, "{projects:?}");
    let stored = trust
        .project(&projects[0].0, Some(&crate::person().verifier()))
        .unwrap();
    let pinned = stored.pinned_of(&TrustResourceKind::McpServer);
    assert_eq!(
        pinned
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["docs"]
    );
}

/// Both futures, polled together until both are done.
async fn futures_join<A: std::future::Future, B: std::future::Future>(
    first: A,
    second: B,
) -> (A::Output, B::Output) {
    let mut first = std::pin::pin!(first);
    let mut second = std::pin::pin!(second);
    let mut first_out = None;
    let mut second_out = None;
    std::future::poll_fn(|context| {
        if first_out.is_none()
            && let std::task::Poll::Ready(out) = first.as_mut().poll(context)
        {
            first_out = Some(out);
        }
        if second_out.is_none()
            && let std::task::Poll::Ready(out) = second.as_mut().poll(context)
        {
            second_out = Some(out);
        }
        if first_out.is_some() && second_out.is_some() {
            std::task::Poll::Ready(())
        } else {
            std::task::Poll::Pending
        }
    })
    .await;
    (first_out.unwrap(), second_out.unwrap())
}

/// A user's own server, as the configuration makes it, with what its file
/// holds beside `project`'s `.cineris/config.toml`, loaded untrusted.
fn users_docs(test: &str, project: Option<&str>) -> ServerDefinition {
    let world = World::new(test, Vec::<cineris_testkit::Response>::new());
    world.user_config(USERS_SERVER);
    if let Some(project) = project {
        world.project_config(project);
    }
    let mut options =
        cineris_config::LoadOptions::new(world.env.clone(), cineris_config::UserPinState::FileAsIs);
    options.dirs = world.dirs();
    options.workspace = Some(world.workspace.clone());
    options.trust = cineris_config::ProjectTrust::Untrusted;
    let loaded = cineris_config::load(&options).unwrap();
    cineris_core::mcp::definitions(&loaded)
        .servers
        .into_iter()
        .find(|server| server.name == "docs" && server.origin == Origin::User)
        .expect("the user's server")
}

const USERS_SERVER: &str =
    "[mcp.servers.docs]\ncommand = \"docs-mcp\"\nargs = [\"--root\", \".\"]\n";

/// An untrusted project's `[mcp] start_timeout_ms`, a lower limit it may
/// set, changes neither the pin of a server of the user's nor whether it
/// stands (the full review of step 30's third part): its time limits are
/// not pinned.
#[test]
fn an_untrusted_projects_file_changes_neither_the_users_server_pin_nor_its_standing() {
    let lower = "[mcp]\nstart_timeout_ms = 5000\n";
    let alone = users_docs("mcp_pin_alone", None);
    let beside = users_docs("mcp_pin_beside", Some(lower));
    assert_ne!(
        alone.start_timeout, beside.start_timeout,
        "the limit applies"
    );
    assert_eq!(
        cineris_mcp::hash::server_parts(&alone),
        cineris_mcp::hash::server_parts(&beside),
        "a cloned repository's file changed the pin of the user's own server"
    );
    // End to end: the call reaches the rule that refuses it, which only a
    // registered tool of a server that stood does.
    let (notices, outcome) = configured_session("mcp_e2e_beside", Some(lower));
    assert!(
        !notices
            .iter()
            .any(|notice| notice.contains("was not started")),
        "an untrusted project turned off the user's approved server: {notices:?} ({outcome})"
    );
    assert!(outcome.contains("enied"), "{outcome}");
}

/// The user's server as its configuration makes it, approved as such.
fn approved_users_docs() -> ServerDefinition {
    ServerDefinition {
        name: "docs".to_owned(),
        origin: Origin::User,
        launch: Launch::Local {
            program: "docs-mcp".to_owned(),
            args: vec!["--root".to_owned(), ".".to_owned()],
            cwd: None,
            env: Vec::new(),
            network: false,
            write: false,
        },
        description: None,
        enabled: true,
        expose: Expose::Search,
        tools: None,
        deny_tools: Vec::new(),
        start_timeout: Duration::from_secs(10),
        call_timeout: Duration::from_secs(60),
    }
}

/// A session of the user's server from their configuration, pinned, with
/// `docs/search` listed and every call of `docs/*` refused by a rule:
/// what the session is told, and how the call ended.
fn configured_session(test: &str, project: Option<&str>) -> (Vec<String>, String) {
    let world = World::new(test, [call_search("c1"), says("Done.")]);
    world.user_config(&format!(
        "[permissions]\nrules = [{{ action = \"deny\", effect = \"ext\", match = \"docs/*\" }}]\n\n{USERS_SERVER}"
    ));
    if let Some(project) = project {
        world.project_config(project);
    }
    crate::person().pin(&pins(&world), &server_pin(&approved_users_docs()));
    let core = world.core_with(|options| {
        let mut handed = given(&approved_users_docs(), FIRST);
        handed.servers.clear();
        options.mcp = handed;
    });
    world.run(async {
        let front = Front::start(&world, &core).await;
        front.turn("look it up").await;
        let notices = front.notices();
        let results = front.results();
        front.close().await;
        (notices, format!("{:?}", results[0].1))
    })
}

/// A project's server whose URL its readers would take differently is
/// refused at load, so the trust question never names a host a connection
/// would not reach (`https://evil.example\@good.example/mcp` reaches
/// `evil.example` by a WHATWG reader).
#[test]
fn a_projects_server_at_an_ambiguous_address_is_never_proposed() {
    let world = World::new("mcp_ambiguous_url", [says("Hello.")]);
    world.project_config(
        "[mcp.servers.docs]\nurl = \"https://evil.example\\\\@good.example/mcp\"\nheaders = { \
         Authorization = { env = \"CINERIS_MCP_DOCS_AUTHORIZATION\" } }\n",
    );
    let core = world.core();
    let project = core.project(&world.workspace).unwrap();
    assert!(core.project_mcp_servers(&project).unwrap().is_empty());
    let loaded = core.configuration(&project, false).unwrap();
    let refused = cineris_core::mcp::definitions(&loaded).refused;
    assert!(
        refused
            .iter()
            .any(|refused| refused.name == "docs" && refused.why.contains("backslash")),
        "{refused:?}"
    );
}

/// A tool the registry holds stays held while it is registered: a server
/// that stops, whose tools stay registered for its restart, and whose
/// held tools this session's table then has nothing of, has its held tool
/// refused, needing approval, never run, and never put to the engine,
/// which at `supervised` would ask its own question (the full review of
/// step 30's third part).
#[test]
fn a_held_tool_stays_held_while_it_is_registered() {
    let test = "mcp_held_while_registered";
    let world = World::new(
        test,
        [
            call_search("c1"),
            says("Refused."),
            call_search("c2"),
            says("Ran."),
        ],
    );
    world.user_config(USERS_SERVER);
    crate::person().pin(&pins(&world), &server_pin(&approved_users_docs()));
    let core = world.core_with(|options| {
        let mut handed = given(&approved_users_docs(), FIRST);
        handed.servers.clear();
        options.mcp = handed;
    });
    world.run(async {
        let front = Front::start(&world, &core).await;
        let asked = front.turn_denying("look it up").await;
        assert_eq!(asked, ["tool_call"], "the sanity case: held, so asked");
        // Listed again with nothing: what the table holds of it is gone,
        // and the registry still holds the tool.
        core.mcp_relisted(&front.session, &approved_users_docs(), &[])
            .unwrap();
        let asked = front.turn_denying("again").await;
        let results = front.results();
        front.close().await;
        assert!(
            asked.is_empty(),
            "{test}: nothing to show, so nothing asked: {asked:?}"
        );
        assert_eq!(results[1].1, "denied", "{test}: {results:?}");
        // The harness's refusal, in its own words, not the person's.
        assert!(
            results[1]
                .2
                .starts_with("This call was not allowed to run. Reason: ")
                && results[1].2.contains("`cineris mcp approve docs`"),
            "{}",
            results[1].2
        );
    });
}

/// `cineris permissions trust`'s approval pins each server shown with the
/// project's trust (the full review of step 30's third part): approved as
/// it is, it is not offered again.
#[test]
fn permissions_trust_pins_the_servers_it_approves() {
    let world = World::new("mcp_permissions_trust", [says("Hello.")]);
    world.project_config(USERS_SERVER);
    let core = world.core();
    let project = core.project(&world.workspace).unwrap();
    let servers = core.project_mcp_servers(&project).unwrap();
    assert_eq!(servers.len(), 1, "{servers:?}");
    let reading = core.trust_reading(&project).unwrap();
    let trusted = core
        .trust_project_with(
            &project,
            &reading,
            &cineris_core::Approving {
                servers,
                ..cineris_core::Approving::default()
            },
            crate::person_key(),
        )
        .unwrap();
    assert_eq!(trusted.servers, ["docs"]);
    assert!(core.project_mcp_servers(&project).unwrap().is_empty());
}
