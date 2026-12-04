//! The conformance scenarios of the RPC server: the same steps through
//! every carrier, and what each client was sent, compared
//! (`docs/architecture/11-rpc-protocol.md`, "One contract, two carriers";
//! `docs/steps/27/answered.md`, "The design, before building", point 6).
//!
//! **A scenario is data:** its workspace's files, the scripted model's
//! replies (an Anthropic stream each, which the scripted SSE server sends),
//! and its steps: send an operation, answer the next request the server
//! puts, wait for an event of a type. [`scenarios`] is the one list; a later
//! step adds a scenario there, and every carrier runs it.
//!
//! **A carrier** is a way to the core ([`Carrier`]): in process (the test
//! binary's own, over `Core::handle` and the client's queue), the RPC
//! connection over the transport's in-memory ends, or the real binary's
//! `cineris serve --stdio`. The last two speak lines of JSON-RPC, which
//! [`Lines`] speaks for them. The carriers in process are the test
//! binaries': this crate cannot see the core.
//!
//! **What is compared** ([`Transcript`]): the result of each operation and
//! every event the steps took, in order, with ids numbered by their first
//! appearance, times and durations taken out, paths under the scenario's
//! folder written from it, and runs of deltas of one item and kind joined
//! into one: merging depends on how fast a reader is, so where a stream is
//! cut differs between carriers, and nothing else may. Events that arrive
//! while an operation's result is awaited are kept for the steps that wait
//! for events, and those no step took are not compared, so the transcript
//! does not depend on timing. Each carrier's `seq` is checked to increase,
//! and [`Lines`] checks that no event at or below a `session/read`'s `seq`
//! arrives after the read's result. A `session/read` with `redacted` (an
//! export's) must say in its result that it masked: a client writes
//! nothing without it, and a server that dropped the field on one carrier
//! would read the same as one that never knew it.
//!
//! **`usage.updated`** is compared as each session's last one, after the
//! sequence: the loop sends one at most once a frame while a response
//! arrives, by the clock, so where one falls among the deltas is timing,
//! and what the usage came to is not.
//!
//! **What it does not see,** by design: events after a scenario's last
//! step that waits for one, and where a result falls among the events
//! (each is kept at its step: when it arrives beside the events is the
//! carrier's timing, and the one rule about it, a read's fence, is checked
//! on the wire as said). An answer the server does not take shows as a
//! scenario that waits for good, which the test's time limit ends: the
//! wire gives no reply to an answer. A request is kept with its method and
//! its parameters.

#![expect(
    clippy::result_large_err,
    clippy::large_enum_variant,
    reason = "a test's carrier hands each result and event to the test once, whole: a box would \
              only add an allocation"
)]

use std::collections::{BTreeMap, VecDeque};

use cineris_protocol::SessionEvent;
use cineris_protocol::jsonrpc::{Message, Request, RequestId, Response};
use cineris_protocol::methods::{
    ApprovalChoice, ApprovalResponse, ClientCapabilities, ClientRole, ConfigGetParams, Empty,
    InitializeParams, Op, OpResult, PROTOCOL_VERSION, PeerInfo, ServerNotification, ServerRequest,
    ServerResponse, SessionArtifactParams, SessionListParams, SessionNewParams, SessionReadParams,
    SessionRef, SessionRewindParams, TurnInterruptParams, TurnStartParams, UsageReportParams,
    WorkspaceFilesParams, WorkspaceWarmParams,
};
use cineris_protocol::{ErrorData, ErrorKind, ItemId, SessionId};
use serde_json::{Map, Value, json};

use crate::server::ServerReply;

/// The model the scenarios' configuration names, and the replies say.
pub const MODEL: &str = "claude-opus-5-5";

/// Anthropic streams, as the scripted SSE server sends them.
pub mod anthropic {
    use serde_json::{Value, json};

    use super::MODEL;
    use crate::server::ServerReply;

    fn start() -> Value {
        json!({"type": "message_start", "message": {"model": MODEL, "id": "msg_test",
            "type": "message", "role": "assistant", "content": [], "stop_reason": null,
            "usage": {"input_tokens": 20, "cache_creation_input_tokens": 0,
                "cache_read_input_tokens": 0, "output_tokens": 1}}})
    }

    fn end(stop: &str) -> [Value; 2] {
        [
            json!({"type": "message_delta", "delta": {"stop_reason": stop},
                "usage": {"output_tokens": 12}}),
            json!({"type": "message_stop"}),
        ]
    }

    /// Events as an Anthropic stream writes them.
    #[must_use]
    pub fn body(events: &[Value]) -> Vec<u8> {
        let mut body = String::new();
        for event in events {
            body.push_str("event: ");
            body.push_str(event["type"].as_str().unwrap_or("message"));
            body.push_str("\ndata: ");
            body.push_str(&event.to_string());
            body.push_str("\n\n");
        }
        body.into_bytes()
    }

    fn text_block(index: usize, pieces: &[&str]) -> Vec<Value> {
        let mut events = vec![json!({"type": "content_block_start", "index": index,
            "content_block": {"type": "text", "text": ""}})];
        for piece in pieces {
            events.push(json!({"type": "content_block_delta", "index": index,
                "delta": {"type": "text_delta", "text": piece}}));
        }
        events.push(json!({"type": "content_block_stop", "index": index}));
        events
    }

    /// The model says `pieces`, one delta each, and ends its turn.
    #[must_use]
    pub fn text(pieces: &[&str]) -> ServerReply {
        let mut events = vec![start()];
        events.extend(text_block(0, pieces));
        events.extend(end("end_turn"));
        ServerReply::sse().send(body(&events))
    }

    /// The model thinks `thought`, then says `pieces`, and ends its turn.
    #[must_use]
    pub fn thinking_then_text(thought: &str, pieces: &[&str]) -> ServerReply {
        let mut events = vec![
            start(),
            json!({"type": "content_block_start", "index": 0,
                "content_block": {"type": "thinking", "thinking": ""}}),
            json!({"type": "content_block_delta", "index": 0,
                "delta": {"type": "thinking_delta", "thinking": thought}}),
            json!({"type": "content_block_delta", "index": 0,
                "delta": {"type": "signature_delta", "signature": "c2lnbmVk"}}),
            json!({"type": "content_block_stop", "index": 0}),
        ];
        events.extend(text_block(1, pieces));
        events.extend(end("end_turn"));
        ServerReply::sse().send(body(&events))
    }

    /// The model calls `tool` with `input`, its arguments in two pieces.
    #[must_use]
    pub fn tool(id: &str, tool: &str, input: &Value) -> ServerReply {
        let arguments = input.to_string();
        let middle = arguments.len() / 2;
        let middle = (middle..arguments.len())
            .find(|at| arguments.is_char_boundary(*at))
            .unwrap_or(arguments.len());
        let mut events = vec![
            start(),
            json!({"type": "content_block_start", "index": 0,
                "content_block": {"type": "tool_use", "id": id, "name": tool, "input": {}}}),
        ];
        for piece in [&arguments[..middle], &arguments[middle..]] {
            events.push(json!({"type": "content_block_delta", "index": 0,
                "delta": {"type": "input_json_delta", "partial_json": piece}}));
        }
        events.push(json!({"type": "content_block_stop", "index": 0}));
        events.extend(end("tool_use"));
        ServerReply::sse().send(body(&events))
    }

    /// The model says `pieces` and ends its turn, once `held` opens: the
    /// response begins at once and marks `arrived`, then waits.
    #[must_use]
    pub fn held(pieces: &[&str], arrived: &crate::Gate, held: &crate::Gate) -> ServerReply {
        let mut events = vec![start()];
        events.extend(text_block(0, pieces));
        events.extend(end("end_turn"));
        ServerReply::sse()
            .mark(arrived)
            .wait(held)
            .send(body(&events))
    }

    /// The model begins to say `piece` and then sends nothing more, until
    /// the request is given up.
    #[must_use]
    pub fn text_that_stalls(piece: &str) -> ServerReply {
        let mut events = vec![start()];
        let block = text_block(0, &[piece]);
        // The block is never stopped: the stream stalls inside it.
        events.extend(block.into_iter().take(2));
        ServerReply::sse()
            .send(body(&events))
            .hang_until_closed(&crate::Gate::new())
    }
}

/// What a step may use of what came before it.
#[derive(Debug, Clone, Default)]
pub struct Ctx {
    /// The scenario's workspace, as the server's machine names it.
    pub workspace: String,
    /// The session the scenario opened last.
    pub session: Option<SessionId>,
    /// The items that completed, in order.
    pub items: Vec<ItemId>,
    /// Every session the scenario opened, closed at its end.
    pub opened: Vec<SessionId>,
}

impl Ctx {
    /// The session, which a step after `session/new` may rely on.
    ///
    /// # Panics
    ///
    /// When no session was opened.
    #[must_use]
    pub fn session(&self) -> SessionId {
        self.session
            .clone()
            .expect("a step that needs a session comes after one is opened")
    }

    /// `{ session_id }` of the session.
    #[must_use]
    pub fn session_ref(&self) -> SessionRef {
        SessionRef {
            session_id: self.session(),
        }
    }
}

/// Makes an operation from what came before.
pub type MakeOp = Box<dyn Fn(&Ctx) -> Op + Send + Sync>;

/// Answers a request.
pub type MakeAnswer = Box<dyn Fn(&ServerRequest) -> ServerResponse + Send + Sync>;

/// One step of a scenario.
pub enum Step {
    /// Sends an operation, and keeps its result.
    Call(MakeOp),
    /// Sends an operation and goes on: its result is kept at the
    /// [`Finish`](Self::Finish) after it (an open that asks a question
    /// first, which a step must answer meanwhile).
    Start(MakeOp),
    /// Waits for the result of the oldest operation started and not yet
    /// finished, and keeps it.
    Finish,
    /// Takes events until a request comes, and answers it.
    Answer(MakeAnswer),
    /// Takes events until one of this type (`turn.completed`).
    Until(&'static str),
    /// Opens a gate a scripted reply waits on: the model goes on.
    Open(crate::Gate),
    /// Waits until a scripted reply has marked a gate: the model's request
    /// has reached the server.
    Reached(crate::Gate),
    /// Asks `mcp/status` for the session until the MCP server of this name
    /// is `ready`, keeping nothing: a server starts in the background, as
    /// a real process does, and a prompt before it is ready would not find
    /// its tools.
    Ready(&'static str),
}

impl std::fmt::Debug for Step {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Call(_) => f.write_str("Call"),
            Self::Start(_) => f.write_str("Start"),
            Self::Finish => f.write_str("Finish"),
            Self::Answer(_) => f.write_str("Answer"),
            Self::Until(event) => write!(f, "Until({event})"),
            Self::Open(_) => f.write_str("Open"),
            Self::Reached(_) => f.write_str("Reached"),
            Self::Ready(server) => write!(f, "Ready({server})"),
        }
    }
}

/// What signs a yes to a trust question that proposes what it writes, as
/// the person's front end signs it (since the signed approvals step): the
/// signature, in hexadecimal, of the statement rebuilt from the proposal.
/// The carrier's test gives it, with a key whose approvals its core has
/// open (in process with the key, or the real binary's `serve --socket` with
/// the password typed at its terminal): this crate cannot see the policy
/// crate, which makes both.
pub type Signer<'a> = &'a dyn Fn(&cineris_protocol::methods::ApprovalProposal) -> String;

/// The scenarios whose yes the person's key must sign, a trust question's
/// or a held tool's allow: a carrier whose core cannot have its approvals
/// opened (the real binary's `serve --stdio`, which asks for no password,
/// its standard input and output being the protocol) runs every scenario
/// but these, and `serve --socket` started at a terminal runs them.
const SIGNING: [&str; 4] = [
    "trusting the project when asked",
    PLANTED,
    "a project's commands and extensions",
    HELD_TOOL,
];

/// The scenario of a held MCP tool's question over RPC, which pins the
/// tool on a signed allow.
pub const HELD_TOOL: &str = "a held MCP tool asked about over RPC";

/// The scenario whose project starts with a trust entry another program
/// wrote ([`planted_entry`]): unsigned, so it counts for nothing, and
/// pinning an extension the project does not have. The trust question's
/// proposal carries that pin forward as held, and the front end signs the
/// statement with the held list in it, so that what a front end signs over
/// the wire is what the store then checks, held list included (the signed
/// approvals' second review, asked by the maintainers). The carrier's test
/// writes the entry before the scenario starts: only it knows the project's
/// key and where the state directory is.
pub const PLANTED: &str = "trusting a project whose entry another program wrote";

/// The extension [`planted_entry`] pins, which the next yes holds.
pub const PLANTED_EXTENSION: &str = "elsewhere";

/// The entry another program wrote for the project whose key is `key`, at
/// `root`: a `[[project]]` of `trust.toml` (version 3) with no signature,
/// pinning [`PLANTED_EXTENSION`]. Appended to a store that has `version =
/// 3` at its top, or written after that line into one that does not exist.
#[must_use]
pub fn planted_entry(key: &str, root: &str) -> String {
    format!(
        "\n[[project]]\nkey = \"{key}\"\nroot = '{root}'\ntrusted_at = \
         \"2026-11-16T09:00:00Z\"\nrevision = 1\n\n[[project.pinned]]\nkind = \
         \"extension\"\nname = \"{PLANTED_EXTENSION}\"\nhash = \"{}\"\n",
        "5".repeat(64)
    )
}

/// A scenario.
#[derive(Debug)]
pub struct Scenario {
    /// Its name, for a failure's message.
    pub name: &'static str,
    /// The workspace's files: a path relative to it, and the text.
    pub files: Vec<(&'static str, &'static str)>,
    /// The scripted model's replies, in order.
    pub model: Vec<ServerReply>,
    /// The steps.
    pub steps: Vec<Step>,
    /// An MCP server of the user's that its sessions have, which the
    /// carrier's configuration names and the user's pins approve, its
    /// tools not pinned.
    pub mcp: Option<McpServer>,
}

/// An MCP server a scenario's sessions have: the test binary that runs the
/// scenario, in the test kit's server role ([`crate::mcp_server::SERVER`]),
/// so that no third-party code runs. Its path is each carrier's own, so
/// each carrier writes it into its own configuration ([`McpServer::config`])
/// and pins its entry as the user's, as `cineris mcp approve` would on a
/// person's yes, before the scenario runs, and takes it away after. Its
/// tools are not pinned: each is held until a person approves it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct McpServer {
    /// Its name.
    pub name: &'static str,
    /// Its tools' names, joined by commas.
    pub tools: &'static str,
}

impl McpServer {
    /// Adds [`config`](Self::config) to the user's configuration file
    /// `file`, which the guard puts back as it was when it is dropped, a
    /// panic's unwinding included, so that a failed scenario leaves no
    /// server behind for the next.
    ///
    /// # Panics
    ///
    /// When the file cannot be read or written.
    #[must_use = "the file is put back when the guard is dropped"]
    #[allow(
        clippy::disallowed_methods,
        reason = "test support: the test's own configuration file, on the test's own thread"
    )]
    pub fn written(&self, file: &std::path::Path) -> PutBack {
        let before = std::fs::read_to_string(file).expect("the user's configuration is read");
        std::fs::write(file, format!("{before}{}", self.config()))
            .expect("the server's entry is written");
        PutBack {
            file: file.to_path_buf(),
            before,
        }
    }

    /// Its table for the user's configuration file: this binary, with the
    /// arguments of the role.
    #[must_use]
    pub fn config(&self) -> String {
        let quoted = |text: &str| serde_json::to_string(text).unwrap_or_default();
        let args: Vec<String> = crate::mcp_server::SERVER
            .arguments(self.tools)
            .iter()
            .map(|argument| quoted(argument))
            .collect();
        format!(
            "\n[mcp.servers.{}]\ncommand = {}\nargs = [{}]\n",
            self.name,
            quoted(&crate::role::this_binary()),
            args.join(", ")
        )
    }
}

/// A configuration file as it was before [`McpServer::written`], put back
/// when this is dropped.
#[derive(Debug)]
pub struct PutBack {
    file: std::path::PathBuf,
    before: String,
}

impl Drop for PutBack {
    #[allow(
        clippy::disallowed_methods,
        reason = "test support: the test's own configuration file, on the test's own thread"
    )]
    fn drop(&mut self) {
        let _ = std::fs::write(&self.file, &self.before);
    }
}

impl Scenario {
    /// Whether a step answers a trust question yes, which a [`Signer`]
    /// signs.
    #[must_use]
    pub fn signs(&self) -> bool {
        SIGNING.contains(&self.name)
    }
}

fn call(make: impl Fn(&Ctx) -> Op + Send + Sync + 'static) -> Step {
    Step::Call(Box::new(make))
}

/// An operation from its method and its parameters as JSON: for the
/// methods whose parameters a scenario only writes out.
fn json_call(method: &'static str, params: impl Fn(&Ctx) -> Value + Send + Sync + 'static) -> Step {
    call(move |ctx| {
        Op::from_wire(method, Some(params(ctx)))
            .unwrap_or_else(|error| panic!("a scenario's `{method}` does not read: {error}"))
    })
}

fn prompt_with(text: &'static str, delivery: cineris_protocol::item::Delivery) -> Step {
    call(move |ctx| {
        Op::TurnStart(TurnStartParams {
            session_id: ctx.session(),
            input: vec![cineris_protocol::Part::text(text)],
            delivery: Some(delivery.clone()),
            command: None,
        })
    })
}

fn answer(make: impl Fn(&ServerRequest) -> ServerResponse + Send + Sync + 'static) -> Step {
    Step::Answer(Box::new(make))
}

fn new_session() -> Step {
    call(|ctx| {
        Op::SessionNew(SessionNewParams {
            cwd: None,
            workspace: ctx.workspace.clone(),
            settings: cineris_protocol::session::SessionSettings::default(),
            title: None,
            config: Map::new(),
            ephemeral: false,
        })
    })
}

fn prompt(text: &'static str) -> Step {
    call(move |ctx| {
        Op::TurnStart(TurnStartParams {
            session_id: ctx.session(),
            input: vec![cineris_protocol::Part::text(text)],
            delivery: None,
            command: None,
        })
    })
}

fn read() -> Step {
    call(|ctx| {
        Op::SessionRead(SessionReadParams {
            session_id: ctx.session(),
            item_id: None,
            limit: None,
            cursor: None,
            redacted: false,
        })
    })
}

/// A read of the whole session for an export (since step 25).
fn read_for_export() -> Step {
    call(|ctx| {
        Op::SessionRead(SessionReadParams {
            session_id: ctx.session(),
            item_id: None,
            limit: None,
            cursor: None,
            redacted: true,
        })
    })
}

fn close() -> Step {
    call(|ctx| Op::SessionClose(ctx.session_ref()))
}

/// The path of a file the agent may not write without asking.
const PROTECTED: &str = ".github/workflows/ci.yml";

/// Every scenario, in the order they run.
#[must_use]
pub fn scenarios() -> Vec<Scenario> {
    vec![
        Scenario {
            name: "a turn that thinks and answers",
            mcp: None,
            files: vec![("README.md", "# app\n")],
            model: vec![anthropic::thinking_then_text(
                "The user greets.",
                &["Hello", ", there", "."],
            )],
            steps: vec![
                new_session(),
                prompt("hello"),
                Step::Until("session.idle"),
                read(),
                close(),
            ],
        },
        Scenario {
            name: "a call approved once",
            mcp: None,
            files: vec![],
            model: vec![
                anthropic::tool(
                    "c1",
                    "write",
                    &json!({"path": PROTECTED, "content": "on: push\n"}),
                ),
                anthropic::text(&["Written."]),
            ],
            steps: vec![
                new_session(),
                prompt("set up CI"),
                answer(|_| {
                    ServerResponse::Approval(ApprovalResponse {
                        choice: ApprovalChoice::AllowOnce,
                        note: None,
                        signature: None,
                    })
                }),
                Step::Until("session.idle"),
                read(),
                close(),
            ],
        },
        Scenario {
            name: "a call denied with a note",
            mcp: None,
            files: vec![],
            model: vec![
                anthropic::tool(
                    "c1",
                    "write",
                    &json!({"path": PROTECTED, "content": "on: push\n"}),
                ),
                anthropic::text(&["Understood."]),
            ],
            steps: vec![
                new_session(),
                prompt("set up CI"),
                answer(|_| {
                    ServerResponse::Approval(ApprovalResponse {
                        choice: ApprovalChoice::Deny,
                        note: Some("not today".to_owned()),
                        signature: None,
                    })
                }),
                Step::Until("session.idle"),
                read(),
                close(),
            ],
        },
        Scenario {
            name: "an interrupt mid-stream",
            mcp: None,
            files: vec![],
            model: vec![anthropic::text_that_stalls("Let me")],
            steps: vec![
                new_session(),
                prompt("think hard"),
                Step::Until("item.delta"),
                call(|ctx| Op::TurnInterrupt(TurnInterruptParams::new(ctx.session()))),
                Step::Until("session.idle"),
                read(),
                close(),
            ],
        },
        Scenario {
            name: "a rewind to the first prompt",
            mcp: None,
            files: vec![],
            model: vec![anthropic::text(&["One."]), anthropic::text(&["Two."])],
            steps: vec![
                new_session(),
                prompt("first"),
                Step::Until("session.idle"),
                prompt("second"),
                Step::Until("session.idle"),
                call(|ctx| {
                    Op::SessionRewind(SessionRewindParams {
                        session_id: ctx.session(),
                        to: Some(ctx.items[1].clone()),
                        before: None,
                        restore_files: false,
                        plan: None,
                    })
                }),
                read(),
                close(),
            ],
        },
        Scenario {
            // `before` (since the review of step 25's second pull request):
            // a rewind, its plan and a fork name their point by one form.
            name: "a rewind and a fork to before a prompt",
            mcp: None,
            files: vec![],
            model: vec![anthropic::text(&["One."]), anthropic::text(&["Two."])],
            steps: vec![
                new_session(),
                prompt("first"),
                Step::Until("session.idle"),
                prompt("second"),
                Step::Until("session.idle"),
                json_call("session/rewind_plan", |ctx| {
                    json!({"session_id": ctx.session(), "to": ctx.items[1],
                        "before": ctx.items[2]})
                }),
                json_call(
                    "session/rewind",
                    |ctx| json!({"session_id": ctx.session(), "restore_files": false}),
                ),
                json_call("session/rewind", |ctx| {
                    json!({"session_id": ctx.session(), "before": ctx.items[2],
                        "restore_files": false})
                }),
                read(),
                json_call(
                    "session/fork",
                    |ctx| json!({"session_id": ctx.session(), "before": ctx.items[2]}),
                ),
                read(),
                close(),
            ],
        },
        Scenario {
            name: "the reads of the method table",
            mcp: None,
            files: vec![("src/main.rs", "fn main() {}\n")],
            model: vec![],
            steps: vec![
                new_session(),
                call(|_| Op::ModelsList(Empty {})),
                call(|_| Op::ConfigGet(ConfigGetParams::default())),
                call(|ctx| Op::PermissionsList(ctx.session_ref())),
                call(|ctx| Op::PlanGet(ctx.session_ref())),
                call(|ctx| Op::UsageGet(ctx.session_ref())),
                call(|ctx| {
                    Op::UsageReport(UsageReportParams {
                        range: cineris_protocol::usage::UsageRange::Session,
                        group_by: Vec::new(),
                        session_id: Some(ctx.session()),
                        project: None,
                    })
                }),
                call(|ctx| {
                    Op::WorkspaceFiles(WorkspaceFilesParams {
                        session_id: ctx.session(),
                        limit: None,
                    })
                }),
                call(|_| Op::McpStatus(cineris_protocol::methods::McpStatusParams::default())),
                call(|_| {
                    Op::ExtensionsStatus(
                        cineris_protocol::methods::ExtensionsStatusParams::default(),
                    )
                }),
                call(|ctx| {
                    Op::WorkspaceWarm(WorkspaceWarmParams {
                        session_id: ctx.session(),
                        paths: vec!["src/main.rs".to_owned()],
                    })
                }),
                call(|ctx| {
                    Op::SessionArtifact(SessionArtifactParams {
                        session_id: ctx.session(),
                        artifact: cineris_protocol::ArtifactId::new("a_not_there"),
                    })
                }),
                call(|ctx| {
                    Op::SessionList(SessionListParams {
                        workspace: Some(ctx.workspace.clone()),
                        ..SessionListParams::default()
                    })
                }),
                call(|ctx| {
                    Op::SessionOpen(SessionRef {
                        session_id: SessionId::new(format!("{}-not-there", ctx.session())),
                    })
                }),
                close(),
            ],
        },
        {
            // The reply begins, and holds before its events until the step
            // opens it: the steer or the queue comes while the model's
            // request is under way, never before it is sent.
            let (arrived, held) = (crate::Gate::new(), crate::Gate::new());
            Scenario {
                name: "steering a running turn",
                mcp: None,
                files: vec![],
                model: vec![
                    anthropic::held(&["First."], &arrived, &held),
                    anthropic::text(&["Also done."]),
                ],
                steps: vec![
                    new_session(),
                    prompt("first"),
                    Step::Reached(arrived),
                    prompt_with("and this too", cineris_protocol::item::Delivery::Steer),
                    Step::Open(held),
                    Step::Until("session.idle"),
                    read(),
                    close(),
                ],
            }
        },
        {
            // The reply begins, and holds before its events until the step
            // opens it: the steer or the queue comes while the model's
            // request is under way, never before it is sent.
            let (arrived, held) = (crate::Gate::new(), crate::Gate::new());
            Scenario {
                name: "a prompt queued behind a turn",
                mcp: None,
                files: vec![],
                model: vec![
                    anthropic::held(&["First."], &arrived, &held),
                    anthropic::text(&["Second."]),
                ],
                steps: vec![
                    new_session(),
                    prompt("first"),
                    Step::Reached(arrived),
                    prompt_with("then this", cineris_protocol::item::Delivery::Queue),
                    Step::Open(held),
                    Step::Until("session.idle"),
                    read(),
                    close(),
                ],
            }
        },
        Scenario {
            name: "compacting an idle session",
            mcp: None,
            files: vec![],
            model: vec![
                anthropic::text(&["One."]),
                anthropic::text(&["The user said one thing, and it was answered."]),
            ],
            steps: vec![
                new_session(),
                prompt("one"),
                Step::Until("session.idle"),
                json_call(
                    "session/compact",
                    |ctx| json!({"session_id": ctx.session()}),
                ),
                Step::Until("session.idle"),
                read(),
                close(),
            ],
        },
        Scenario {
            name: "trusting the project when asked",
            mcp: None,
            files: vec![(
                ".cineris/config.toml",
                "[[permissions.rules]]\neffect = \"exec\"\nmatch = \"cargo *\"\naction = \"allow\"\n",
            )],
            model: vec![],
            steps: vec![
                Step::Start(Box::new(|ctx| {
                    Op::SessionNew(SessionNewParams {
                        cwd: None,
                        workspace: ctx.workspace.clone(),
                        settings: cineris_protocol::session::SessionSettings::default(),
                        title: None,
                        config: Map::new(),
                        ephemeral: false,
                    })
                })),
                answer(|_| {
                    ServerResponse::Trust(cineris_protocol::methods::TrustResponse {
                        trusted: true,
                        never: false,
                        keep: false,
                        signature: None,
                    })
                }),
                Step::Finish,
                call(|ctx| Op::PermissionsList(ctx.session_ref())),
                close(),
            ],
        },
        Scenario {
            name: PLANTED,
            mcp: None,
            files: vec![(
                ".cineris/config.toml",
                "[[permissions.rules]]\neffect = \"exec\"\nmatch = \"cargo *\"\naction = \"allow\"\n",
            )],
            model: vec![],
            steps: vec![
                Step::Start(Box::new(|ctx| {
                    Op::SessionNew(SessionNewParams {
                        cwd: None,
                        workspace: ctx.workspace.clone(),
                        settings: cineris_protocol::session::SessionSettings::default(),
                        title: None,
                        config: Map::new(),
                        ephemeral: false,
                    })
                })),
                answer(|_| {
                    ServerResponse::Trust(cineris_protocol::methods::TrustResponse {
                        trusted: true,
                        never: false,
                        keep: false,
                        signature: None,
                    })
                }),
                Step::Finish,
                close(),
            ],
        },
        Scenario {
            name: "the writes of the method table",
            mcp: None,
            files: vec![],
            model: vec![anthropic::text(&["Done."])],
            steps: vec![
                new_session(),
                prompt("one"),
                Step::Until("session.idle"),
                json_call(
                    "session/set",
                    |ctx| json!({"session_id": ctx.session(), "settings": {"level": "read-only"}}),
                ),
                json_call(
                    "plan/update",
                    |ctx| json!({"session_id": ctx.session(), "edits": []}),
                ),
                json_call(
                    "permissions/revoke",
                    |ctx| json!({"session_id": ctx.session(), "ids": ["a_not_there"]}),
                ),
                json_call("usage/refresh", |_| json!({"providers": []})),
                json_call("project/list", |ctx| json!({"workspace": ctx.workspace})),
                json_call("project/update", |ctx| {
                    json!({"workspace": ctx.workspace,
                        "add": [{"kind": "fact", "text": "It builds with make."}]})
                }),
                json_call("config/reload", |_| json!({})),
                json_call("verify/run", |ctx| json!({"session_id": ctx.session()})),
                call(|ctx| Op::TurnInterrupt(TurnInterruptParams::new(ctx.session()))),
                json_call(
                    "session/undo",
                    |ctx| json!({"session_id": ctx.session(), "restore_files": false}),
                ),
                read(),
                json_call("session/fork", |ctx| json!({"session_id": ctx.session()})),
                close(),
            ],
        },
        // Last, so that the scenarios before keep their folders' numbers.
        Scenario {
            name: "a session read for an export",
            mcp: None,
            files: vec![],
            model: vec![anthropic::text(&["Noted."])],
            steps: vec![
                new_session(),
                prompt("the token is ghp_a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8"),
                Step::Until("session.idle"),
                read_for_export(),
                close(),
            ],
        },
        // After the export's, so that the scenarios before keep their
        // folders' numbers.
        Scenario {
            name: "a project's commands and extensions",
            mcp: None,
            files: RELEASE.to_vec(),
            model: vec![anthropic::text(&["Notes."])],
            steps: vec![
                Step::Start(Box::new(|ctx| {
                    Op::SessionNew(SessionNewParams {
                        cwd: None,
                        workspace: ctx.workspace.clone(),
                        settings: cineris_protocol::session::SessionSettings::default(),
                        title: None,
                        config: Map::new(),
                        ephemeral: false,
                    })
                })),
                // The question lists the project's extension, and the yes
                // pins it.
                answer(|_| {
                    ServerResponse::Trust(cineris_protocol::methods::TrustResponse {
                        trusted: true,
                        never: false,
                        keep: false,
                        signature: None,
                    })
                }),
                Step::Finish,
                call(|ctx| {
                    Op::TurnStart(TurnStartParams {
                        session_id: ctx.session(),
                        input: Vec::new(),
                        delivery: None,
                        command: Some(cineris_protocol::methods::CommandCall {
                            name: "release-notes".to_owned(),
                            args: "0.2.0".to_owned(),
                        }),
                    })
                }),
                Step::Until("session.idle"),
                // After a turn, which waits for the session's extensions to
                // be found: what each lists is then settled, on every
                // carrier.
                json_call("commands/list", |ctx| json!({"session_id": ctx.session()})),
                call(|ctx| {
                    Op::ExtensionsStatus(cineris_protocol::methods::ExtensionsStatusParams {
                        session_id: Some(ctx.session()),
                    })
                }),
                close(),
            ],
        },
        // A project's MCP server, asked about and not trusted (step 30):
        // `mcp/status` with the session gives it, not started and why; with
        // none, the user's own servers, of which there are none.
        Scenario {
            name: "a project's MCP server in mcp/status",
            mcp: None,
            files: vec![(
                ".cineris/config.toml",
                "[mcp.servers.docs]\ncommand = \"docs-mcp\"\nargs = [\"--root\", \".\"]\n",
            )],
            model: vec![],
            steps: vec![
                Step::Start(Box::new(|ctx| {
                    Op::SessionNew(SessionNewParams {
                        cwd: None,
                        workspace: ctx.workspace.clone(),
                        settings: cineris_protocol::session::SessionSettings::default(),
                        title: None,
                        config: Map::new(),
                        ephemeral: true,
                    })
                })),
                // The trust question lists the server; not now leaves the
                // project untrusted.
                answer(|_| {
                    ServerResponse::Trust(cineris_protocol::methods::TrustResponse {
                        trusted: false,
                        never: false,
                        keep: false,
                        signature: None,
                    })
                }),
                Step::Finish,
                call(|ctx| {
                    Op::McpStatus(cineris_protocol::methods::McpStatusParams {
                        session_id: Some(ctx.session()),
                    })
                }),
                call(|_| Op::McpStatus(cineris_protocol::methods::McpStatusParams::default())),
                close(),
            ],
        },
        // A held MCP tool's question over RPC (step 30): the user's server,
        // approved, whose tool is not; its call asks the `user` client
        // about the tool's definition before anything else decides it, and
        // a yes pins it and runs the call. Last: its server is the user's,
        // which every session would start.
        Scenario {
            name: HELD_TOOL,
            mcp: Some(McpServer {
                name: "echo",
                tools: "echo",
            }),
            files: vec![],
            model: vec![
                anthropic::tool(
                    "c1",
                    "tool_call",
                    &json!({"tool": "echo/echo", "arguments": {"say": "hello"}}),
                ),
                anthropic::text(&["It said hello."]),
            ],
            steps: vec![
                new_session(),
                Step::Ready("echo"),
                prompt("say hello through the server"),
                answer(|request| {
                    assert!(
                        matches!(
                            request,
                            ServerRequest::Approval(asked)
                                if matches!(
                                    asked.detail,
                                    cineris_protocol::methods::ApprovalDetail::ToolDefinition(_)
                                )
                        ),
                        "not the held tool's question: {request:?}"
                    );
                    // Signed by the run, as the person's front end signs
                    // it: an allow with no signature keeps nothing and runs
                    // nothing (the signed approvals step).
                    ServerResponse::Approval(ApprovalResponse {
                        choice: ApprovalChoice::AllowOnce,
                        note: None,
                        signature: None,
                    })
                }),
                Step::Until("session.idle"),
                read(),
                close(),
            ],
        },
    ]
}

/// What the held MCP tool's scenario shows of its own, on one carrier's
/// transcript, so that a change that broke every carrier alike would not
/// pass for agreement: the question is about the tool's definition, new,
/// with the definition the server sent; and the call's result is the
/// server's answer.
///
/// # Panics
///
/// When the transcript does not show it.
pub fn the_held_tool_scenario_says_what_it_does(transcript: &Transcript) {
    let entries = &transcript.0;
    let asked = entries
        .iter()
        .find(|entry| entry["request"] == "approval/request")
        .unwrap_or_else(|| panic!("no question: {entries:#?}"));
    let detail = &asked["params"]["detail"];
    assert_eq!(detail["kind"], "tool_definition", "{asked:#}");
    assert_eq!(detail["tool"], "echo/echo", "{asked:#}");
    assert_eq!(detail["held"], "new", "{asked:#}");
    assert_eq!(
        detail["definition"]["description"], "Says back `echo` and its arguments.",
        "{asked:#}"
    );
    let ran = entries.iter().any(|entry| {
        let item = &entry["event"]["item"];
        item["kind"] == "tool_result"
            && item["outcome"] == "success"
            && item.to_string().contains(r#"echo: {\"say\":\"hello\"}"#)
    });
    assert!(ran, "no result of the server's: {entries:#?}");
}

/// The `release` example's project (`examples/release`, run as its README
/// says in `cineris-cli`'s system tests): its command file and its
/// extension, whose command runs `git` and is listed here, not run.
const RELEASE: [(&str, &str); 3] = [
    (
        ".cineris/commands/release-notes.md",
        include_str!("../../../examples/release/commands/release-notes.md"),
    ),
    (
        ".cineris/extensions/changelog/extension.toml",
        include_str!("../../../examples/release/extensions/changelog/extension.toml"),
    ),
    (
        ".cineris/extensions/changelog/main.js",
        include_str!("../../../examples/release/extensions/changelog/main.js"),
    ),
];

/// What the server sent that is not a result.
#[derive(Debug, Clone, PartialEq)]
pub enum Inbound {
    /// An event of a session the client has open.
    Event(SessionEvent),
    /// A request to answer.
    Request(RequestId, ServerRequest),
}

/// A way to the core: in process, or over the wire.
pub trait Carrier {
    /// Sends an operation, and returns a ticket for its result. Never
    /// waits.
    fn start(&mut self, op: Op) -> u64;

    /// Waits for the result of the operation `ticket` names. Events and
    /// requests that come meanwhile are kept for [`next`](Self::next), and
    /// other results for their own tickets.
    ///
    /// # Errors
    ///
    /// The operation's error.
    fn finish(&mut self, ticket: u64) -> Result<OpResult, ErrorData>;

    /// Sends an operation and waits for its result.
    ///
    /// # Errors
    ///
    /// The operation's error.
    fn call(&mut self, op: Op) -> Result<OpResult, ErrorData> {
        let ticket = self.start(op);
        self.finish(ticket)
    }

    /// The next event or request, waiting for one. `None` when the
    /// connection ended.
    fn next(&mut self) -> Option<Inbound>;

    /// Answers a request.
    fn respond(&mut self, id: RequestId, response: ServerResponse);

    /// Drops every event and request that has arrived and no step took,
    /// without waiting: what a scenario left behind, so that the next one
    /// on the same carrier starts clean.
    fn forget(&mut self);
}

/// The client's side of the handshake every carrier sends first: a `user`
/// client that answers everything and wants deltas.
#[must_use]
pub fn initialize() -> InitializeParams {
    InitializeParams {
        protocol_version: PROTOCOL_VERSION,
        min_protocol_version: None,
        client: PeerInfo {
            name: "conformance".to_owned(),
            version: "0".to_owned(),
        },
        role: ClientRole::User,
        capabilities: ClientCapabilities {
            approvals: true,
            questions: true,
            trust: true,
            reviews: false,
            deltas: true,
            experimental: Vec::new(),
        },
    }
}

/// What a scenario left on one carrier, normalised for comparing.
#[derive(Debug, Clone, PartialEq)]
pub struct Transcript(pub Vec<Value>);

/// Runs `scenario` on `carrier`, with the scenario's workspace at
/// `workspace` (as the server's machine names it). Each text of `known`
/// (the scenario's folder, the scripted server's address) is written as
/// the name given with it wherever it appears. A yes to a trust question
/// that proposes what it writes is signed by `signer`, as the person's
/// front end signs it.
///
/// # Panics
///
/// When a step cannot be taken: the connection ended, or an event's `seq`
/// did not increase; when a read for an export does not say it masked;
/// when a fork asked to end before an item does not give it back; or when
/// a yes must be signed and there is no `signer`.
pub fn run(
    scenario: &Scenario,
    carrier: &mut dyn Carrier,
    workspace: &str,
    known: &[(&str, &str)],
    signer: Option<Signer<'_>>,
) -> Transcript {
    let mut ctx = Ctx {
        workspace: workspace.to_owned(),
        ..Ctx::default()
    };
    let mut kept = Vec::new();
    let mut last_seq: BTreeMap<SessionId, u64> = BTreeMap::new();
    let mut take = |carrier: &mut dyn Carrier, ctx: &mut Ctx, kept: &mut Vec<Value>| {
        let next = carrier
            .next()
            .unwrap_or_else(|| panic!("{}: the connection ended", scenario.name));
        match next {
            Inbound::Event(event) => {
                let last = last_seq.entry(event.session_id.clone()).or_insert(0);
                assert!(
                    event.seq > *last,
                    "{}: `seq` went from {} to {}",
                    scenario.name,
                    last,
                    event.seq
                );
                *last = event.seq;
                if let cineris_protocol::event::Event::ItemCompleted(completed) = &event.event
                    && let Some(id) = completed.item.id()
                {
                    ctx.items.push(ItemId::new(id));
                }
                let value = serde_json::to_value(&event).unwrap_or(Value::Null);
                let kind = value["type"].as_str().unwrap_or_default().to_owned();
                kept.push(json!({"event": value}));
                Some((kind, None))
            }
            Inbound::Request(id, request) => {
                let mut params = request.params().unwrap_or(Value::Null);
                // A project's key is a hash of where its workspace is, which
                // differs between carriers as the folder does: what a yes
                // would write names it (since the signed approvals step).
                if let Some(key) = params
                    .get_mut("proposal")
                    .and_then(|proposal| proposal.get_mut("key"))
                    .filter(|key| key.is_string())
                {
                    *key = Value::String("<project key>".to_owned());
                }
                kept.push(json!({"request": request.method(), "params": params}));
                Some((String::new(), Some((id, request))))
            }
        }
    };
    let mut started: VecDeque<(u64, &'static str)> = VecDeque::new();
    let keep = |ctx: &mut Ctx,
                kept: &mut Vec<Value>,
                method: &str,
                result: Result<OpResult, ErrorData>| {
        let opened = match &result {
            Ok(OpResult::SessionNew(opened) | OpResult::SessionOpen(opened)) => {
                Some(&opened.session.session_id)
            }
            Ok(OpResult::SessionFork(forked)) => Some(&forked.session.session_id),
            _ => None,
        };
        if let Some(opened) = opened {
            ctx.session = Some(opened.clone());
            ctx.opened.push(opened.clone());
        }
        kept.push(match result {
            Ok(result) => json!({"method": method, "result": result.result().unwrap_or(Value::Null)}),
            Err(error) => json!({"method": method, "error": serde_json::to_value(error).unwrap_or(Value::Null)}),
        });
    };
    for step in &scenario.steps {
        match step {
            Step::Call(make) => {
                let op = make(&ctx);
                let method = op.method();
                let for_export = matches!(&op, Op::SessionRead(params) if params.redacted);
                let fork_before = match &op {
                    Op::SessionFork(params) => params.before.clone(),
                    _ => None,
                };
                let result = carrier.call(op);
                if for_export && let Ok(OpResult::SessionRead(read)) = &result {
                    assert!(
                        read.redacted,
                        "{}: a read for an export does not say it masked the items",
                        scenario.name
                    );
                }
                if let Some(before) = fork_before
                    && let Ok(OpResult::SessionFork(forked)) = &result
                {
                    assert_eq!(
                        forked.before.as_ref(),
                        Some(&before),
                        "{}: a fork asked to end before an item does not say it does",
                        scenario.name
                    );
                }
                keep(&mut ctx, &mut kept, method, result);
            }
            Step::Start(make) => {
                let op = make(&ctx);
                let method = op.method();
                started.push_back((carrier.start(op), method));
            }
            Step::Finish => {
                let (ticket, method) = started
                    .pop_front()
                    .unwrap_or_else(|| panic!("{}: a finish with nothing started", scenario.name));
                let result = carrier.finish(ticket);
                keep(&mut ctx, &mut kept, method, result);
            }
            Step::Open(gate) => gate.open(),
            Step::Reached(gate) => assert!(
                gate.wait(std::time::Duration::from_secs(30)),
                "{}: the model's request never reached the server",
                scenario.name
            ),
            Step::Ready(server) => {
                let began = std::time::Instant::now();
                let mut pause = std::time::Duration::from_millis(1);
                loop {
                    let status =
                        carrier.call(Op::McpStatus(cineris_protocol::methods::McpStatusParams {
                            session_id: Some(ctx.session()),
                        }));
                    let value = status.ok().and_then(|status| status.result().ok());
                    let state = value.as_ref().and_then(|value| {
                        value["servers"].as_array()?.iter().find_map(|found| {
                            (found["name"] == *server).then(|| found["state"].clone())
                        })
                    });
                    if state.as_ref().and_then(Value::as_str) == Some("ready") {
                        break;
                    }
                    assert!(
                        began.elapsed() < std::time::Duration::from_secs(30),
                        "{}: the MCP server `{server}` never became ready: {value:?}",
                        scenario.name
                    );
                    // No event says a server is ready, so it is asked
                    // again, parked between asks so as not to load a busy
                    // machine: 1 ms, doubling to 20 ms.
                    std::thread::park_timeout(pause);
                    pause = (pause * 2).min(std::time::Duration::from_millis(20));
                }
            }
            Step::Answer(make) => loop {
                if let Some((_, Some((id, request)))) = take(carrier, &mut ctx, &mut kept) {
                    let mut response = make(&request);
                    if let (ServerResponse::Trust(answer), ServerRequest::Trust(asked)) =
                        (&mut response, &request)
                        && answer.trusted
                        && answer.signature.is_none()
                        && let Some(proposal) = &asked.proposal
                    {
                        let signer = signer.unwrap_or_else(|| {
                            panic!("{}: a yes to sign, and no signer", scenario.name)
                        });
                        answer.signature = Some(signer(proposal));
                    }
                    if let (ServerResponse::Approval(answer), ServerRequest::Approval(asked)) =
                        (&mut response, &request)
                        && answer.choice != ApprovalChoice::Deny
                        && answer.signature.is_none()
                        && let cineris_protocol::methods::ApprovalDetail::ToolDefinition(detail) =
                            &asked.detail
                        && let Some(proposal) = &detail.proposal
                    {
                        let signer = signer.unwrap_or_else(|| {
                            panic!("{}: an allow to sign, and no signer", scenario.name)
                        });
                        answer.signature = Some(signer(proposal));
                    }
                    carrier.respond(id, response);
                    break;
                }
            },
            Step::Until(kind) => loop {
                if let Some((taken, _)) = take(carrier, &mut ctx, &mut kept)
                    && taken == *kind
                {
                    break;
                }
            },
        }
    }
    // Every session the scenario opened is closed, which ends its events:
    // those queued before a close's result come before it, and none after.
    // What no step took is dropped, so the next scenario on this carrier
    // starts clean.
    for session in std::mem::take(&mut ctx.opened) {
        let _ = carrier.call(Op::SessionClose(SessionRef {
            session_id: session,
        }));
    }
    carrier.forget();
    Transcript(normalise(&kept, known))
}

/// Numbers ids by their first appearance, takes out times, durations and
/// `seq`, writes each text of `known` as its name, and joins runs of
/// deltas of one item and kind.
#[must_use]
pub fn normalise(entries: &[Value], known: &[(&str, &str)]) -> Vec<Value> {
    // Every id first, in the order they appear: the id of a session, a
    // turn or an item is also written inside other text (a session's
    // temporary folder is named for it).
    let mut names = Names::default();
    for entry in entries {
        learn(entry, &mut names, None);
    }
    // A Windows path is written with `\` in some places and `/` in others
    // (a rule's pattern, the reasons it is quoted in): both are known.
    let slashed: Vec<(String, &str)> = known
        .iter()
        .filter(|(from, _)| from.contains('\\'))
        .map(|(from, to)| (from.replace('\\', "/"), *to))
        .collect();
    let mut every: Vec<(&str, &str)> = known.to_vec();
    every.extend(slashed.iter().map(|(from, to)| (from.as_str(), *to)));
    let known = every.as_slice();
    let mut out: Vec<Value> = Vec::new();
    // Each session's last `usage.updated`, in the order the sessions first
    // had one: compared after the sequence, which leaves them out.
    let mut usage: Vec<(Value, Value)> = Vec::new();
    for entry in entries {
        let entry = rename(entry, &mut names, known, None);
        // The loop sends `usage.updated` at most once a frame while a
        // response arrives, by the clock: whether one comes before or after
        // a delta is timing. What a session's usage came to is not.
        if entry.pointer("/event/type").and_then(Value::as_str) == Some("usage.updated") {
            let session = entry
                .pointer("/event/session_id")
                .cloned()
                .unwrap_or(Value::Null);
            match usage.iter_mut().find(|(known, _)| *known == session) {
                Some((_, last)) => *last = entry,
                None => usage.push((session, entry)),
            }
            continue;
        }
        // A delta that follows a delta of the same item and kind, and of
        // the same call, is added to it, as the core's queue merges them.
        if let (Some(last), Some(delta)) = (out.last_mut(), delta_of(&entry))
            && let Some(before) = delta_of(last)
            && before.0 == delta.0
            && before.1 == delta.1
            && continues(last, &entry)
        {
            join(last, &entry);
            continue;
        }
        out.push(entry);
    }
    out.extend(
        usage
            .into_iter()
            .map(|(_, last)| json!({"last_usage": last})),
    );
    out
}

fn delta_of(entry: &Value) -> Option<(String, String)> {
    let event = entry.get("event")?;
    if event.get("type")?.as_str()? != "item.delta" {
        return None;
    }
    Some((
        event.get("item_id")?.as_str()?.to_owned(),
        event.get("delta")?.get("kind")?.as_str()?.to_owned(),
    ))
}

/// The fields of a delta that carry its content, which a merged delta
/// holds joined: every other field (its kind, a call's id) is the same in
/// both, or the two are not one run.
const CONTENT: [&str; 2] = ["text", "json"];

/// Whether `next`'s delta continues `last`'s: every field but the content
/// is the same.
fn continues(last: &Value, next: &Value) -> bool {
    let (Some(Value::Object(before)), Some(Value::Object(after))) =
        (last.pointer("/event/delta"), next.pointer("/event/delta"))
    else {
        return false;
    };
    let same = |one: &Map<String, Value>, other: &Map<String, Value>| {
        one.iter()
            .filter(|(key, _)| !CONTENT.contains(&key.as_str()))
            .all(|(key, value)| other.get(key) == Some(value))
    };
    same(before, after) && same(after, before)
}

/// Adds the content of `next`'s delta to `last`'s.
fn join(last: &mut Value, next: &Value) {
    let (Some(Value::Object(into)), Some(Value::Object(from))) = (
        last.pointer_mut("/event/delta"),
        next.pointer("/event/delta"),
    ) else {
        return;
    };
    for key in CONTENT {
        if let (Some(Value::String(into)), Some(Value::String(more))) =
            (into.get_mut(key), from.get(key))
        {
            into.push_str(more);
        }
    }
}

/// The ids seen, each with its number; and those of a kind that is also
/// written inside other text.
#[derive(Debug, Default)]
struct Names {
    numbers: BTreeMap<String, String>,
    inside: Vec<String>,
}

impl Names {
    fn of(&mut self, id: &str) -> String {
        let next = format!("#{}", self.numbers.len() + 1);
        self.numbers.entry(id.to_owned()).or_insert(next).clone()
    }
}

/// Numbers each id `value` holds that `names` does not know yet.
fn learn(value: &Value, names: &mut Names, key: Option<&str>) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                learn(value, names, Some(key));
            }
        }
        Value::Array(values) => {
            for value in values {
                learn(value, names, key);
            }
        }
        Value::String(text) if key.is_some_and(|key| key == "id" || key.ends_with("_id")) => {
            names.of(text);
            if key.is_some_and(|key| key.ends_with("_id")) && !names.inside.contains(text) {
                names.inside.push(text.clone());
            }
        }
        _ => {}
    }
}

fn rename(value: &Value, names: &mut Names, known: &[(&str, &str)], key: Option<&str>) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = Map::new();
            for (key, value) in map {
                // When things happened, how long they took, and a rate
                // measured against the clock.
                if key == "seq"
                    || key.ends_with("_at")
                    || key.ends_with("_ms")
                    || key.ends_with("_per_second")
                {
                    continue;
                }
                out.insert(key.clone(), rename(value, names, known, Some(key)));
            }
            Value::Object(out)
        }
        Value::Array(values) => Value::Array(
            values
                .iter()
                .map(|value| rename(value, names, known, key))
                .collect(),
        ),
        Value::String(text) => {
            let is_id = key.is_some_and(|key| key == "id" || key.ends_with("_id"));
            if is_id {
                return Value::String(names.of(text));
            }
            let mut text = text.clone();
            for (from, to) in known {
                if !from.is_empty() {
                    text = text.replace(from, to);
                }
            }
            // An id of a session, a turn or an item inside other text, the
            // longest first.
            let mut inside: Vec<String> = names.inside.clone();
            inside.sort_by_key(|id| std::cmp::Reverse(id.len()));
            for id in inside {
                if id.len() >= 8 && text.contains(id.as_str()) {
                    let name = names.of(&id);
                    text = text.replace(id.as_str(), &name);
                }
            }
            Value::String(text)
        }
        other => other.clone(),
    }
}

/// A message read: a response with its id, or something else the server
/// sent.
type Read = Result<(RequestId, Result<Value, ErrorData>), Inbound>;

/// A JSON-RPC client over lines: the RPC connection's in-memory ends, or
/// the real binary's standard input and output.
pub struct Lines {
    send: Box<dyn FnMut(Vec<u8>) + Send>,
    receive: Box<dyn FnMut() -> Option<Vec<u8>> + Send>,
    next_id: i64,
    /// Events and requests that came while a result was awaited.
    kept: VecDeque<Inbound>,
    /// For each session, the `seq` of the last read's result: no event at
    /// or below it may come after it.
    fences: BTreeMap<SessionId, u64>,
    /// The operations sent and not yet answered: each one's method, and
    /// the session a read is of.
    pending: BTreeMap<u64, (&'static str, Option<SessionId>)>,
    /// Results that came while another was awaited.
    results: BTreeMap<u64, Result<Value, ErrorData>>,
}

impl std::fmt::Debug for Lines {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Lines").finish_non_exhaustive()
    }
}

impl Lines {
    /// A client that writes a line with `send` and waits for one with
    /// `receive` (`None` at the end of the stream).
    #[must_use]
    pub fn new(
        send: impl FnMut(Vec<u8>) + Send + 'static,
        receive: impl FnMut() -> Option<Vec<u8>> + Send + 'static,
    ) -> Self {
        Self {
            send: Box::new(send),
            receive: Box::new(receive),
            next_id: 0,
            kept: VecDeque::new(),
            fences: BTreeMap::new(),
            pending: BTreeMap::new(),
            results: BTreeMap::new(),
        }
    }

    /// Sends `initialize`, and returns its result.
    ///
    /// # Errors
    ///
    /// The server's refusal.
    pub fn initialize(&mut self, params: InitializeParams) -> Result<OpResult, ErrorData> {
        self.call(Op::Initialize(params))
    }

    /// Writes one message as a line.
    pub fn write(&mut self, message: &Message) {
        let mut line = serde_json::to_vec(message).unwrap_or_default();
        line.push(b'\n');
        (self.send)(line);
    }

    /// Writes raw bytes, as they are.
    pub fn write_raw(&mut self, bytes: &[u8]) {
        (self.send)(bytes.to_vec());
    }

    /// Ends what the client sends, and goes on reading: the end of the
    /// server's input.
    pub fn end_input(&mut self) {
        self.send = Box::new(|_| {});
    }

    /// The next message the server wrote, read as one. `None` at the end.
    ///
    /// # Panics
    ///
    /// When a line is not a JSON-RPC message: standard output carries
    /// nothing else.
    pub fn read(&mut self) -> Option<Message> {
        let line = (self.receive)()?;
        let text = String::from_utf8_lossy(&line);
        let text = text.trim_end_matches(['\n', '\r']);
        Some(
            serde_json::from_str::<Message>(text).unwrap_or_else(|error| {
                panic!("the server wrote a line that is not a JSON-RPC message ({error}): {text:?}")
            }),
        )
    }

    fn inbound(&mut self, message: Message) -> Option<Read> {
        match message {
            Message::Response(Response { id, result }) => {
                let id = id?;
                Some(Ok((
                    id,
                    result.map_err(|error| {
                        error.error_data().unwrap_or_else(|| {
                            ErrorData::new(ErrorKind::Internal, "jsonrpc", error.message)
                        })
                    }),
                )))
            }
            Message::Notification(notification) => {
                match ServerNotification::from_wire(notification) {
                    Ok(ServerNotification::Event(event)) => {
                        if let Some(fence) = self.fences.get(&event.session_id) {
                            assert!(
                                event.seq > *fence,
                                "event {} came after a read's result at {fence}",
                                event.seq
                            );
                        }
                        Some(Err(Inbound::Event(*event)))
                    }
                    _ => None,
                }
            }
            Message::Request(Request { id, method, params }) => {
                let request = ServerRequest::from_wire(&method, params)
                    .unwrap_or_else(|error| panic!("a request the client cannot read: {error}"));
                Some(Err(Inbound::Request(id, request)))
            }
        }
    }
}

impl Carrier for Lines {
    fn start(&mut self, op: Op) -> u64 {
        self.next_id += 1;
        let ticket = u64::try_from(self.next_id).unwrap_or(u64::MAX);
        let method = op.method();
        let read_session = match &op {
            Op::SessionRead(params) => Some(params.session_id.clone()),
            _ => None,
        };
        let request = op
            .to_request(RequestId::Number(self.next_id))
            .unwrap_or_else(|error| panic!("`{method}` cannot be written: {error}"));
        self.pending.insert(ticket, (method, read_session));
        self.write(&Message::Request(request));
        ticket
    }

    fn finish(&mut self, ticket: u64) -> Result<OpResult, ErrorData> {
        let (method, read_session) = self
            .pending
            .get(&ticket)
            .cloned()
            .unwrap_or_else(|| panic!("no operation {ticket} was started"));
        let value = loop {
            if let Some(result) = self.results.remove(&ticket) {
                break result;
            }
            let message = self
                .read()
                .unwrap_or_else(|| panic!("the connection ended before `{method}` was answered"));
            match self.inbound(message) {
                Some(Ok((RequestId::Number(answered), result))) => {
                    let answered = u64::try_from(answered).unwrap_or(u64::MAX);
                    assert!(
                        self.pending.contains_key(&answered),
                        "a response to a request not sent"
                    );
                    // A read's result is the fence of the events after it,
                    // from when it arrives.
                    if let (Ok(value), Some((_, Some(session)))) =
                        (&result, self.pending.get(&answered))
                        && let Some(seq) = value.get("seq").and_then(Value::as_u64)
                    {
                        self.fences.insert(session.clone(), seq);
                    }
                    self.results.insert(answered, result);
                }
                Some(Ok((other, _))) => panic!("a response to `{other}`, which was not sent"),
                Some(Err(inbound)) => self.kept.push_back(inbound),
                None => {}
            }
        };
        self.pending.remove(&ticket);
        let _ = read_session;
        value.and_then(|value| {
            OpResult::from_wire(method, value).map_err(|error| {
                ErrorData::new(ErrorKind::Internal, "unreadable", error.to_string())
            })
        })
    }

    fn next(&mut self) -> Option<Inbound> {
        if let Some(kept) = self.kept.pop_front() {
            return Some(kept);
        }
        loop {
            let message = self.read()?;
            match self.inbound(message) {
                Some(Err(inbound)) => return Some(inbound),
                Some(Ok((id, _))) => panic!("a response to `{id}`, which was not awaited"),
                None => {}
            }
        }
    }

    fn forget(&mut self) {
        self.kept.clear();
    }

    fn respond(&mut self, id: RequestId, response: ServerResponse) {
        let result = response.result().unwrap_or(Value::Null);
        self.write(&Message::Response(Response {
            id: Some(id),
            result: Ok(result),
        }));
    }
}
