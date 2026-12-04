//! The interoperability check of the MCP client (`docs/testing-and-ci.md`,
//! "Not blocking"): `cineris-mcp`'s own client against a server we did not
//! write, `rmcp`'s, in both eras of the protocol.
//!
//! [`RmcpServer`] is an `rmcp` 3.12.0 server with a few tools, set to speak
//! the legacy revisions, the modern one or both ([`Speaks`]). Each
//! [`RmcpServer::spawn`] starts a "process" of it: an `rmcp` service on the
//! test's runtime, reading and writing lines over a pair of
//! `tokio::io::duplex` pipes, handed to the client as the [`ServerPipes`]
//! the harness hands it for a real process. Its [`ServerProcess`] exits when
//! the service ends; its `shutdown` closes the service's input, waits out
//! the grace, and then ends it as the staged kill would. Every line that
//! crosses the pipes is kept, in order ([`RmcpServer::exchange`]), so that a
//! failure shows the exchange that led to it.
//!
//! The server is written against `rmcp`'s handler trait, from its
//! documentation. None of `rmcp`'s client code is used or read: the client
//! under test is ours.

use std::borrow::Cow;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use cineris_base::{SharedTimer, Sleep, Timer};
use cineris_mcp::{
    Expose, Launch, LineError, Origin, Respawn, ServerDefinition, ServerPipes, ServerProcess,
};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    InputRequiredResult, ListToolsResult, PaginatedRequestParams, ProtocolVersion,
    ServerCapabilities, ServerConfig, SubscriptionFilter, Tool, ToolAnnotations,
};
use rmcp::service::{Peer, RequestContext, RoleServer, SubscriptionContext, SubscriptionSink};
use rmcp::{ErrorData, ServerHandler, ServiceExt};
use serde_json::{Value as Json, json};
use tokio::io::{
    AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf,
};
use tokio::sync::{mpsc, watch};
use tokio::task::AbortHandle;

/// The name the server gives itself.
pub const SERVER_NAME: &str = "rmcp-interop";

/// How many tools a page of the listing holds, so that a listing of more
/// is read in pages.
pub const PAGE: usize = 2;

/// The longest line the pipes carry, as the harness's pipes cap them.
pub const LINE_CAP: usize = 4 * 1024 * 1024;

/// What each duplex pipe buffers.
const PIPE: usize = 64 * 1024;

/// The modern revision alone.
static MODERN: [ProtocolVersion; 1] = [ProtocolVersion::V_2026_07_28];

/// The revisions a server is set to speak, through `rmcp`'s own setting
/// (`ServerHandler::supported_protocol_versions`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Speaks {
    /// `2025-11-25` and the revisions before it: the `initialize` handshake.
    Legacy,
    /// `2026-07-28` alone: no handshake, `server/discover`.
    Modern,
    /// Every revision `rmcp` knows, as it is set by default: dual-era.
    Both,
}

impl Speaks {
    fn versions(self) -> &'static [ProtocolVersion] {
        match self {
            Self::Legacy => ProtocolVersion::known_up_to(&ProtocolVersion::V_2025_11_25),
            Self::Modern => &MODERN,
            Self::Both => ProtocolVersion::KNOWN_VERSIONS,
        }
    }
}

/// The async runtime's timer, for the client: every test runs on tokio's
/// paused clock, so a wait takes no real time.
#[derive(Debug, Clone, Copy, Default)]
pub struct TokioTimer;

impl Timer for TokioTimer {
    fn sleep(&self, duration: Duration) -> Sleep {
        Box::pin(tokio::time::sleep(duration))
    }
}

/// [`TokioTimer`], shared.
#[must_use]
pub fn timer() -> SharedTimer {
    Arc::new(TokioTimer)
}

/// A local server's definition, as the configuration would give it, with
/// the default limits.
#[must_use]
pub fn definition() -> ServerDefinition {
    ServerDefinition {
        name: "interop".to_owned(),
        origin: Origin::User,
        launch: Launch::Local {
            program: "rmcp-interop".to_owned(),
            args: Vec::new(),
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

/// The tools the server starts with: five, so that a listing takes three
/// pages.
///
/// - `echo` gives back its `text`, as text and as a structured result
///   (with a title, an output schema and annotations, all kept as sent);
/// - `fail` is the tool's own error (`isError`);
/// - `hold` answers only when it is cancelled;
/// - `again` (modern only) asks for the call again once, with a state of
///   its own, and then gives the state back;
/// - `quiet` has no description.
#[must_use]
pub fn tools() -> Vec<Tool> {
    let object = |schema: Json| match schema {
        Json::Object(map) => Arc::new(map),
        _ => Arc::default(),
    };
    vec![
        Tool::new(
            "echo",
            "Gives back the text it is given.",
            object(json!({
                "type": "object",
                "properties": {"text": {"type": "string"}},
                "required": ["text"],
            })),
        )
        .with_title("Echo")
        .with_raw_output_schema(object(json!({
            "type": "object",
            "properties": {"text": {"type": "string"}, "length": {"type": "integer"}},
            "required": ["text", "length"],
        })))
        .with_annotations(ToolAnnotations::new().read_only(true)),
        Tool::new(
            "fail",
            "Fails as a tool fails.",
            object(json!({"type": "object"})),
        ),
        Tool::new(
            "hold",
            "Answers only when cancelled.",
            object(json!({"type": "object"})),
        ),
        Tool::new(
            "again",
            "Asks for the call again once.",
            object(json!({"type": "object"})),
        ),
        Tool::new_with_raw("quiet", None, object(json!({"type": "object"}))),
    ]
}

/// What the server's handlers have done, for a test to wait on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Events {
    /// Calls of `hold` that began.
    pub held: usize,
    /// Calls of `hold` whose cancellation the server saw.
    pub released: usize,
    /// Change streams opened (and acknowledged, which `rmcp` does first).
    pub streams: usize,
    /// Change streams the client cancelled.
    pub streams_cancelled: usize,
    /// Change streams the server ended itself.
    pub streams_ended: usize,
}

/// One line that crossed the pipes.
#[derive(Debug, Clone)]
struct Line {
    /// The process it belongs to, from 1.
    process: usize,
    /// Whether the client wrote it.
    from_client: bool,
    text: String,
}

struct Shared {
    speaks: Speaks,
    tools: Mutex<Vec<Tool>>,
    events: watch::Sender<Events>,
    /// Each process's session, once it began, for a legacy list change.
    peers: Mutex<Vec<Peer<RoleServer>>>,
    /// Each change stream, as it opened, for a modern list change.
    sinks: Mutex<Vec<SubscriptionSink>>,
    /// Bumped to make the server end its open change streams.
    end_streams: watch::Sender<u64>,
    lines: Mutex<Vec<Line>>,
    spawns: AtomicUsize,
    /// How each process ended, in order.
    exits: Mutex<Vec<String>>,
}

impl Shared {
    fn event(&self, change: impl FnOnce(&mut Events)) {
        self.events.send_modify(change);
    }

    fn log(&self, process: usize, from_client: bool, line: &[u8]) {
        lock(&self.lines).push(Line {
            process,
            from_client,
            text: String::from_utf8_lossy(line).into_owned(),
        });
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// An `rmcp` server, and the record of every process of it. Clones are one
/// server.
#[derive(Clone)]
pub struct RmcpServer {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for RmcpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RmcpServer")
            .field("speaks", &self.shared.speaks)
            .finish_non_exhaustive()
    }
}

impl RmcpServer {
    /// A server that speaks `speaks`, with [`tools`].
    #[must_use]
    pub fn new(speaks: Speaks) -> Self {
        Self {
            shared: Arc::new(Shared {
                speaks,
                tools: Mutex::new(tools()),
                events: watch::channel(Events::default()).0,
                peers: Mutex::new(Vec::new()),
                sinks: Mutex::new(Vec::new()),
                end_streams: watch::channel(0).0,
                lines: Mutex::new(Vec::new()),
                spawns: AtomicUsize::new(0),
                exits: Mutex::new(Vec::new()),
            }),
        }
    }

    /// Starts a process of it, on the current runtime.
    #[must_use]
    pub fn spawn(&self) -> ServerPipes {
        let number = self.shared.spawns.fetch_add(1, Ordering::AcqRel) + 1;
        let (client_end, server_end) = tokio::io::duplex(PIPE);
        let (client_read, client_write) = tokio::io::split(client_end);
        let (input, input_lines) = mpsc::channel(64);
        let (output, output_lines) = mpsc::channel(64);
        let close = watch::channel(false).0;
        let exited = watch::channel(None).0;
        let writer = tokio::spawn(write_input(
            input_lines,
            close.subscribe(),
            client_write,
            Arc::clone(&self.shared),
            number,
        ));
        let reader = tokio::spawn(read_output(
            client_read,
            output,
            Arc::clone(&self.shared),
            number,
        ));
        let service = tokio::spawn(serve(Arc::clone(&self.shared), server_end, exited.clone()));
        ServerPipes {
            input,
            output: output_lines,
            process: Box::new(Process {
                shared: Arc::clone(&self.shared),
                close,
                exited,
                tasks: [
                    writer.abort_handle(),
                    reader.abort_handle(),
                    service.abort_handle(),
                ],
            }),
        }
    }

    /// A closure that starts it again, for the client's start.
    #[must_use]
    pub fn respawn(&self) -> Respawn {
        let server = self.clone();
        cineris_mcp::respawn_with(move || Ok(server.spawn()))
    }

    /// How many processes of it were started.
    #[must_use]
    pub fn spawns(&self) -> usize {
        self.shared.spawns.load(Ordering::Acquire)
    }

    /// How each process that ended ended, in order.
    #[must_use]
    pub fn exits(&self) -> Vec<String> {
        lock(&self.shared.exits).clone()
    }

    /// What its handlers have done so far.
    #[must_use]
    pub fn events(&self) -> Events {
        *self.shared.events.borrow()
    }

    /// Completes when `ready` holds of what its handlers have done.
    pub async fn wait_until(&self, ready: impl Fn(&Events) -> bool) {
        let mut events = self.shared.events.subscribe();
        let _events = events.wait_for(|events| ready(events)).await;
    }

    /// Every message that crossed the pipes, in order: whether the client
    /// wrote it, and the message.
    #[must_use]
    pub fn messages(&self) -> Vec<(bool, Json)> {
        lock(&self.shared.lines)
            .iter()
            .filter_map(|line| {
                serde_json::from_str(&line.text)
                    .ok()
                    .map(|message| (line.from_client, message))
            })
            .collect()
    }

    /// The messages the client wrote, in order.
    #[must_use]
    pub fn from_client(&self) -> Vec<Json> {
        self.messages()
            .into_iter()
            .filter_map(|(from_client, message)| from_client.then_some(message))
            .collect()
    }

    /// The messages the server wrote, in order.
    #[must_use]
    pub fn from_server(&self) -> Vec<Json> {
        self.messages()
            .into_iter()
            .filter_map(|(from_client, message)| (!from_client).then_some(message))
            .collect()
    }

    /// The methods of the requests and notifications the client wrote, in
    /// order.
    #[must_use]
    pub fn client_methods(&self) -> Vec<String> {
        self.from_client()
            .iter()
            .filter_map(|message| message.get("method").and_then(Json::as_str))
            .map(str::to_owned)
            .collect()
    }

    /// The requests and notifications of `method` the client wrote.
    #[must_use]
    pub fn client_sent(&self, method: &str) -> Vec<Json> {
        self.from_client()
            .into_iter()
            .filter(|message| message.get("method").and_then(Json::as_str) == Some(method))
            .collect()
    }

    /// The exchange as it went, a line a message: the process, `->` for
    /// what the client wrote and `<-` for what the server wrote.
    #[must_use]
    pub fn exchange(&self) -> String {
        let mut shown = String::new();
        for line in lock(&self.shared.lines).iter() {
            let arrow = if line.from_client { "->" } else { "<-" };
            shown.push_str(&format!("  {} {arrow} {}\n", line.process, line.text));
        }
        shown
    }

    /// Replaces its tools; the clients are not told.
    pub fn set_tools(&self, tools: Vec<Tool>) {
        *lock(&self.shared.tools) = tools;
    }

    /// Tells the client its tools changed, as its era does: on the session
    /// of the last process (legacy), or on the last change stream opened
    /// (modern).
    ///
    /// # Errors
    ///
    /// When there is nothing to send it on, or `rmcp` refuses to send it.
    pub async fn notify_tools_changed(&self) -> Result<(), String> {
        let sink = lock(&self.shared.sinks).last().cloned();
        if let Some(sink) = sink {
            return sink
                .notify_tool_list_changed()
                .await
                .map_err(|error| format!("the change stream refused the notice: {error}"));
        }
        let peer = lock(&self.shared.peers).last().cloned();
        let Some(peer) = peer else {
            return Err("no session and no change stream to send the notice on".to_owned());
        };
        peer.notify_tool_list_changed()
            .await
            .map_err(|error| format!("the session refused the notice: {error}"))
    }

    /// Ends every change stream open now, as a server going away does: its
    /// `listen` handler returns, and `rmcp` answers the request.
    pub fn end_streams(&self) {
        self.shared.end_streams.send_modify(|count| *count += 1);
    }
}

/// Runs one process's service until it ends, and records how.
async fn serve(shared: Arc<Shared>, pipe: DuplexStream, exited: watch::Sender<Option<String>>) {
    let (read, write) = tokio::io::split(pipe);
    let handler = Handler {
        shared: Arc::clone(&shared),
    };
    let words = match handler.serve((read, write)).await {
        Ok(running) => {
            lock(&shared.peers).push(running.peer().clone());
            match running.waiting().await {
                Ok(reason) => format!("its service ended ({reason:?})"),
                Err(error) => format!("its service's task failed: {error}"),
            }
        }
        Err(error) => format!("it ended before a session began: {error}"),
    };
    lock(&shared.exits).push(words.clone());
    exited.send_if_modified(|exited| {
        if exited.is_some() {
            return false;
        }
        *exited = Some(words);
        true
    });
}

/// Writes the client's lines to the service, each with its line end, until
/// the client or the process closes the input; then closes the pipe.
async fn write_input(
    mut lines: mpsc::Receiver<Vec<u8>>,
    mut close: watch::Receiver<bool>,
    mut pipe: WriteHalf<DuplexStream>,
    shared: Arc<Shared>,
    process: usize,
) {
    loop {
        let line = tokio::select! {
            biased;
            line = lines.recv() => line,
            () = closed(&mut close) => None,
        };
        let Some(line) = line else { break };
        shared.log(process, true, &line);
        if pipe.write_all(&line).await.is_err() || pipe.write_all(b"\n").await.is_err() {
            break;
        }
    }
    let _closed = pipe.shutdown().await;
}

/// Completes when the process closes the service's input, or is gone.
async fn closed(close: &mut watch::Receiver<bool>) {
    let _closed = close.wait_for(|closed| *closed).await.is_ok();
}

/// Reads the service's lines for the client, each without its line end,
/// until the service closes its output or writes a line over the cap.
async fn read_output(
    pipe: ReadHalf<DuplexStream>,
    output: mpsc::Sender<Result<Vec<u8>, LineError>>,
    shared: Arc<Shared>,
    process: usize,
) {
    let mut reader = BufReader::new(pipe);
    loop {
        let mut line = Vec::new();
        let read = (&mut reader)
            .take(LINE_CAP as u64 + 1)
            .read_until(b'\n', &mut line)
            .await;
        match read {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if line.last() == Some(&b'\n') {
            line.pop();
            if line.last() == Some(&b'\r') {
                line.pop();
            }
        } else if line.len() > LINE_CAP {
            let _gone = output.send(Err(LineError::TooLong(LINE_CAP))).await;
            return;
        }
        shared.log(process, false, &line);
        if output.send(Ok(line)).await.is_err() {
            return;
        }
    }
}

/// A process of the server, as the client sees it.
struct Process {
    shared: Arc<Shared>,
    /// Closes the service's input.
    close: watch::Sender<bool>,
    exited: watch::Sender<Option<String>>,
    /// The writer, the reader and the service.
    tasks: [AbortHandle; 3],
}

impl Process {
    /// Ends it at once, as the staged kill ends a process tree.
    fn kill(&self) {
        for task in &self.tasks {
            task.abort();
        }
        let words = "ended by the staged kill".to_owned();
        lock(&self.shared.exits).push(words.clone());
        self.exited.send_if_modified(|exited| {
            if exited.is_some() {
                return false;
            }
            *exited = Some(words);
            true
        });
    }
}

impl ServerProcess for Process {
    fn stderr_tail(&self) -> String {
        String::new()
    }

    fn exited(&self) -> Pin<Box<dyn Future<Output = String> + Send + '_>> {
        Box::pin(async move {
            let mut exited = self.exited.subscribe();
            exited.wait_for(Option::is_some).await.map_or_else(
                |_| "gone".to_owned(),
                |words| words.clone().unwrap_or_default(),
            )
        })
    }

    fn shutdown(&self, grace: Duration) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            self.close.send_replace(true);
            let mut exited = self.exited.subscribe();
            let in_time = tokio::time::timeout(grace, exited.wait_for(Option::is_some))
                .await
                .is_ok();
            if !in_time {
                self.kill();
            }
        })
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // A process outlives nothing that held it: the client let it go.
        self.close.send_replace(true);
    }
}

/// The server's handlers.
#[derive(Clone)]
struct Handler {
    shared: Arc<Shared>,
}

impl ServerHandler for Handler {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(
            ServerCapabilities::builder()
                .enable_tools()
                .enable_tool_list_changed()
                .build(),
        )
        .with_server_info(Implementation::new(SERVER_NAME, "3.12.0"))
    }

    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        Cow::Borrowed(self.shared.speaks.versions())
    }

    async fn list_tools(
        &self,
        request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let tools = lock(&self.shared.tools).clone();
        let start = match request.and_then(|request| request.cursor) {
            None => 0,
            Some(cursor) => cursor
                .parse::<usize>()
                .ok()
                .filter(|start| *start <= tools.len())
                .ok_or_else(|| ErrorData::invalid_params("not a cursor of this server", None))?,
        };
        let end = (start + PAGE).min(tools.len());
        let mut page = ListToolsResult::with_all_items(tools[start..end].to_vec());
        if end < tools.len() {
            page.next_cursor = Some(end.to_string());
        }
        Ok(page)
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let text = |words: &str| vec![ContentBlock::text(words)];
        match request.name.as_ref() {
            "echo" => {
                let given = request
                    .arguments
                    .as_ref()
                    .and_then(|arguments| arguments.get("text"))
                    .and_then(Json::as_str);
                let Some(given) = given else {
                    return Ok(CallToolResult::error(text("echo needs a `text`")).into());
                };
                let mut result = CallToolResult::success(text(&format!("echo: {given}")));
                result.structured_content =
                    Some(json!({"text": given, "length": given.chars().count()}));
                Ok(result.into())
            }
            "fail" => Ok(CallToolResult::error(text("the tool failed, as it was asked to")).into()),
            "hold" => {
                self.shared.event(|events| events.held += 1);
                context.ct.cancelled().await;
                self.shared.event(|events| events.released += 1);
                Ok(CallToolResult::success(text("released")).into())
            }
            "again" => Ok(match request.request_state {
                None => InputRequiredResult::from_request_state("round-1").into(),
                Some(state) => CallToolResult::success(text(&format!("state: {state}"))).into(),
            }),
            other => Err(ErrorData::invalid_params(
                format!("there is no tool `{other}`"),
                None,
            )),
        }
    }

    fn accepted_subscription_filter(
        &self,
        _requested: &SubscriptionFilter,
    ) -> Option<SubscriptionFilter> {
        Some(SubscriptionFilter::builder().tools_list_changed().build())
    }

    async fn listen(&self, context: SubscriptionContext) -> Result<(), ErrorData> {
        let mut end = self.shared.end_streams.subscribe();
        let _seen = *end.borrow_and_update();
        lock(&self.shared.sinks).push(context.sink().clone());
        self.shared.event(|events| events.streams += 1);
        tokio::select! {
            () = context.cancelled() => {
                self.shared.event(|events| events.streams_cancelled += 1);
            }
            _ended = end.changed() => {
                self.shared.event(|events| events.streams_ended += 1);
            }
        }
        Ok(())
    }
}
