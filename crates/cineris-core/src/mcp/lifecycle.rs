//! A session's MCP servers, started and kept (`docs/architecture/13-mcp.md`,
//! "Lifecycle"; `docs/steps/30/answered.md`, points 3.1, 3.7 and 5).
//!
//! - **What starts:** each server that stands approved as it is now
//!   ([`super::standing::server_standing`]), local or remote, and whose name it keeps
//!   ([`super::names`]): in the background, all at once, once the session
//!   is open. Nothing a session opens or a turn sends waits for one.
//! - **Its era** is kept by the hash of its entry ([`super::eras`]) and
//!   given to the next start, which then skips the probe.
//! - **Its tools,** once listed: admitted ([`cineris_mcp::admit_all`]),
//!   each judged against its pin, a held one held in the session's table
//!   and registered by its name alone, all registered as the server's
//!   source ([`cineris_mcp::register`]). What was left out is said once and
//!   kept for `mcp/status`.
//! - **Changes:** a server's notice that its tools changed lists them again,
//!   at most once a second, a burst one listing; the end of a listing's
//!   lifetime only marks them stale, listed again at the next turn's start
//!   (the specification asks a client not to poll by it).
//! - **A crash** leaves its tools registered: the next call starts it
//!   again, after a wait of 1, 2, 4 … 60 s on the session's timer since the
//!   last failure, and waits for it, up to its start's limit. A call before
//!   the wait is over is told when it may be tried. One that never started
//!   is tried again at a turn's start once its wait is over.
//! - **Leaving:** at each turn's start and each reload, which running
//!   servers no longer stand ([`super::standing::no_longer_standing`]) is
//!   asked of the stores as they are then; each named is stopped and its
//!   source taken out of the registry before the next request, which tells
//!   the model by section 6's notice.
//! - **A start after the first** reads the approvals again: a server that
//!   no longer stands leaves in place of starting.
//! - **What newly stands starts:** at each turn's start and each reload, a
//!   server of the configuration in force that the session has not
//!   started, and that stands approved as it is now (the stores read then,
//!   through [`PinsSource`]), is started as at the open: one `cineris mcp
//!   approve` approved beside the session, a project's whose entry a trust
//!   yes or `approve` pinned mid-session in a project the session trusts.
//!   The user's entries are those the session opened with (one added
//!   mid-session takes effect at the next session, as the configuration's
//!   reference says); a project's are read live, so one added mid-session
//!   starts at the next look once approved. One that left the session is
//!   not started again in it, and a session that opened untrusted stays
//!   so.
//! - **A server's own words** (its errors, why it stopped) are masked by
//!   the session's filter before `mcp/status` or a notice holds them.
//! - **The end:** every client shut down together, its input closed, its
//!   grace, then the staged kill; and every process another task is ending
//!   waited for, within the time the staged kill takes.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::task::Poll;
use std::time::Duration;

use cineris_base::{CancelToken, SharedClock, SharedTimer, in_code};
use cineris_config::StateDir;
use cineris_mcp::{
    CallOutput, Client, ClientError, ClientOptions, Content, HttpClient, Launch, McpTool, Respawn,
    ServerDefinition, ServerPipes, ServerProcess, SpawnError, Spawner, StdioClient, ToolCaller,
    ToolDefinition, admit_all, register, unregister,
};
use cineris_policy::{Definition, PinStore, ProjectTrust, TrustStore, UserPins};
use cineris_protocol::ids::ProjectKey;
use cineris_protocol::methods::{ComponentState, ComponentStatus};
use cineris_tools::{BoxFuture, Json, SourceKind, Tool, ToolRegistry};

use super::eras::Eras;
use super::held::HeldTools;
use super::names::Named;
use super::standing::{self, Leaving, Pins, Running, ServerStanding, ToolStanding};

/// The longest wait before a server that failed is started again.
pub(crate) const MOST_WAIT: Duration = Duration::from_secs(60);

/// The least time between two listings of one server's tools.
pub(crate) const LISTING_PACE: Duration = Duration::from_secs(1);

/// A local server's start, on the blocking pool, its checks passed and the
/// starts in flight counted, just before its process is started
/// ([`cineris_base::hook::point`]). Nothing without the `test-hooks`
/// feature.
pub const BEFORE_THE_SPAWN: &str =
    "mcp: a server's start has passed its checks, and its process is not started yet";

/// A local server's start, on the blocking pool, counted among the starts
/// in flight and not yet checked against its server's state
/// ([`cineris_base::hook::point`]). Nothing without the `test-hooks`
/// feature.
pub const START_COUNTED: &str =
    "mcp: a server's start is counted in flight, and has not yet checked that its server stands";

/// A local server's start whose process has started and whose pipes have
/// not reached it yet: the moment its server's leaving alone can end the
/// process. An awaited point ([`cineris_base::hook::await_point!`]).
/// Nothing without the `test-hooks` feature.
pub const SPAWNED: &str =
    "mcp: a server's process has started, and its start has not taken its pipes yet";

/// The session's close has set every server gone, and has not yet waited
/// for the starts in flight or ended any process. An awaited point
/// ([`cineris_base::hook::await_point!`]). Nothing without the
/// `test-hooks` feature.
pub const SHUTDOWN_PHASE_SET: &str =
    "mcp: the session's close has set every server gone, and waits for nothing yet";

/// The wait before a server that failed `failures` times in a row is
/// started again: 1, 2, 4 … 60 s.
pub(crate) fn backoff(failures: u32) -> Duration {
    let doubled = 1u64 << failures.saturating_sub(1).min(6);
    Duration::from_secs(doubled).min(MOST_WAIT)
}

/// Where a session's approvals are read from, afresh each time.
pub(crate) struct PinsSource {
    /// The state directory: `None`, and nothing is approved.
    pub(crate) state: Option<StateDir>,
    /// The clock the stores are read with.
    pub(crate) clock: SharedClock,
    /// The project's key in `trust.toml`.
    pub(crate) project: ProjectKey,
    /// Whether the session trusts the project now: lowered by a look that
    /// finds it no longer trusted, never raised again in the session.
    pub(crate) trusted: AtomicBool,
    /// What a yes to the trust question the store could not keep approved,
    /// for the session alone.
    pub(crate) for_the_run: Vec<Definition>,
    /// The core's opened approvals: the person's key, read once at the
    /// start of each read and never kept, that the stores are checked with
    /// (the signed approvals step). With none open, nothing of the user's
    /// pins or of the project's MCP is approved.
    pub(crate) person: Arc<crate::person::Opened>,
}

/// The approvals as they were read once.
pub(crate) struct PinsNow {
    user: Option<UserPins>,
    project: Option<ProjectTrust>,
    trusted: bool,
    for_the_run: Vec<Definition>,
}

impl PinsNow {
    /// What a server and its tools are judged against.
    pub(crate) fn pins(&self) -> Pins<'_> {
        Pins {
            user: self.user.as_ref(),
            trusted: self.trusted,
            project: self.project.as_ref(),
            for_the_run: &self.for_the_run,
        }
    }
}

impl PinsSource {
    /// The stores as they are now, checked with the person's key as their
    /// approvals are open now: approvals opened since the last read count
    /// in this one. Blocks.
    pub(crate) fn read(&self) -> PinsNow {
        let trusted = self.trusted.load(Ordering::SeqCst);
        let verifier = self.person.verifier();
        PinsNow {
            user: self.state.as_ref().and_then(|state| {
                super::stores::user_pins(
                    &PinStore::new(state.pins_file(), Arc::clone(&self.clock)),
                    verifier.as_ref(),
                )
            }),
            project: self.state.as_ref().filter(|_| trusted).and_then(|state| {
                super::stores::project_trust(
                    &TrustStore::new(state.trust_file(), Arc::clone(&self.clock)),
                    &self.project,
                    verifier.as_ref(),
                )
            }),
            trusted,
            for_the_run: self.for_the_run.clone(),
        }
    }
}

/// What a session's servers are started and judged with.
pub(crate) struct Parts {
    /// What starts a server's process, told when the project's trust is
    /// taken away.
    pub(crate) spawner: Arc<dyn Spawner>,
    /// The session's filter: a server's own words are masked by it before
    /// they reach `mcp/status` or a notice.
    pub(crate) filter: crate::provider::SharedFilter,
    /// The session's registry: held weakly, since its tools hold the
    /// servers.
    pub(crate) registry: Weak<ToolRegistry>,
    /// The session's held tools.
    pub(crate) held: Arc<HeldTools>,
    /// Where approvals are read from.
    pub(crate) pins: PinsSource,
    /// The cache of eras.
    pub(crate) eras: Eras,
    /// The session's timer: every wait of a server's is on it.
    pub(crate) timer: SharedTimer,
    /// Tells the person something, in the session's notices.
    pub(crate) tell: Arc<dyn Fn(String) + Send + Sync>,
    /// Ends with the session: every start and every watch stops.
    pub(crate) cancel: CancelToken,
    /// The client's own limits.
    pub(crate) client: ClientOptions,
    /// Servers a test handed in, beside the configuration's
    /// (`CoreOptions::mcp`).
    pub(crate) given: Vec<ServerDefinition>,
    /// What remote servers are connected with.
    pub(crate) remote: super::remote::Remote,
    /// The names the session's extensions take, as it opened: a server
    /// that newly stands keeps its name by them as one at the open does.
    pub(crate) names: super::names::ExtensionNames,
}

/// A connected server, local or remote, as the lifecycle keeps it.
pub(crate) trait Live: Client {
    /// As [`StdioClient::expired`].
    fn expired(&self) -> tokio::sync::watch::Receiver<u64>;
    /// The tools the client itself left out of its last listing, each
    /// with why.
    fn left_out(&self) -> Vec<(String, String)>;
}

impl Live for StdioClient {
    fn expired(&self) -> tokio::sync::watch::Receiver<u64> {
        StdioClient::expired(self)
    }

    fn left_out(&self) -> Vec<(String, String)> {
        Vec::new()
    }
}

impl Live for HttpClient {
    fn expired(&self) -> tokio::sync::watch::Receiver<u64> {
        HttpClient::expired(self)
    }

    fn left_out(&self) -> Vec<(String, String)> {
        HttpClient::left_out(self)
    }
}

/// One of a session's servers, as far as it got.
#[derive(Clone)]
enum Phase {
    /// Not started, or let go to be started again.
    Idle,
    /// Being started.
    Starting,
    /// Connected, its tools listed.
    Ready(Arc<dyn Live>),
    /// It failed to start, or stopped. Started again once `retry`.
    Down {
        why: String,
        retry: bool,
        wait: Duration,
        generation: u64,
    },
    /// It left the session, and is never started again in it.
    Gone(String),
}

/// One server of a session: what its tools call through.
pub(crate) struct Server {
    definition: ServerDefinition,
    /// Its entry's hash, which its era is kept by.
    key: String,
    /// It takes its name over from a project's extension.
    takes_over: bool,
    me: Weak<Server>,
    shared: Weak<Shared>,
    phase: tokio::sync::watch::Sender<Phase>,
    /// Failures in a row, since the last call that answered.
    failures: AtomicU32,
    /// The number of the last failure, so that only its own wait lets it
    /// be tried again.
    generation: AtomicU64,
    /// The number of the last start: what an older one finds comes to
    /// nothing.
    attempt: AtomicU64,
    /// Whether it was ever started in this session.
    started: AtomicBool,
    /// Whether it was last started in the workspace.
    in_workspace: AtomicBool,
    /// Its tools in the registry.
    tools: AtomicUsize,
    /// What was left out of its last listing, each in words.
    left_out: Mutex<Vec<String>>,
    /// Its listing's lifetime ended with no notice: listed again lazily.
    stale: AtomicBool,
    /// Held while a start's tools are registered, and while it leaves: a
    /// start that is no longer its own registers nothing.
    registering: Mutex<()>,
    /// Its last process, which a probe after a failed start waits to end.
    /// Set under `registering`, as the process starts.
    last: Mutex<Option<Arc<dyn ServerProcess>>>,
    /// The process of the start it left the workspace from, which the
    /// start in a folder of its own waits to end first (the review 30
    /// fixes): the two never run at once.
    predecessor: Mutex<Option<Arc<dyn ServerProcess>>>,
    /// Starts with a kept era that ran out of time, in a row.
    timeouts: AtomicU32,
    /// What a start races, local or remote, cancelled when it leaves: a
    /// start cut short opens no link, sends no listing, and its process is
    /// ended (a local start's, since the review 30 fixes).
    stop: Mutex<CancelToken>,
}

/// What ends the client's refusal of a server known to be modern that
/// answered as a legacy one (`cineris_mcp`'s `patiently`): the failures
/// that name the other era.
const ANSWERED_AS_LEGACY: &str = "so it is not sent `initialize`";

/// Whether the era kept for a server is to be forgotten after a start with
/// it failed with `failure`, this the `timeouts`-th time in a row it ran
/// out of time: a failure that names the other era; out of time, a kept
/// legacy era, or a kept modern one the second time in a row. Anything
/// else (a crash, a refusal) says nothing of its era.
fn forgets(kept: cineris_mcp::Era, failure: &ClientError, timeouts: u32) -> bool {
    match failure {
        ClientError::NotStarted(why) => why.ends_with(ANSWERED_AS_LEGACY),
        ClientError::TimedOut { .. } => kept == cineris_mcp::Era::Legacy || timeouts >= 2,
        _ => false,
    }
}

struct Shared {
    parts: Parts,
    /// The servers the session started, by name: those at its open, and
    /// each that newly stood at a look.
    servers: Mutex<BTreeMap<String, Arc<Server>>>,
    /// The status of each configured server that is not started.
    others: Mutex<Vec<ComponentStatus>>,
    /// Every process the session started that may not have ended: its end
    /// ends and waits for each, whatever let it go. A process joins it as
    /// it starts, under its server's `registering`.
    processes: Mutex<Vec<Arc<dyn ServerProcess>>>,
    /// The local starts between their count and their process's joining
    /// `processes` (or their refusal): the session's end, once it has set
    /// every server gone, waits for none to be left, so that a process
    /// started by a start that passed its checks just before is ended and
    /// waited for too (the review 30 fixes).
    starting: tokio::sync::watch::Sender<usize>,
    /// Every remote client a start connected: its end ends each that is
    /// still held, started or not.
    remotes: Mutex<Vec<std::sync::Weak<dyn Live>>>,
    /// The clients being ended in a task of their own: its end waits for
    /// each.
    closing: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

/// A server's process as the session keeps it: the same process, shared.
pub(crate) struct Kept(pub(crate) Arc<dyn ServerProcess>);

impl ServerProcess for Kept {
    fn stderr_tail(&self) -> String {
        self.0.stderr_tail()
    }

    fn exited(&self) -> BoxFuture<'_, String> {
        self.0.exited()
    }

    fn shutdown(&self, grace: Duration) -> BoxFuture<'_, ()> {
        self.0.shutdown(grace)
    }
}

/// One local start counted in [`Shared::starting`] while it lives.
struct Counted<'a>(&'a tokio::sync::watch::Sender<usize>);

impl<'a> Counted<'a> {
    fn new(starting: &'a tokio::sync::watch::Sender<usize>) -> Self {
        starting.send_modify(|count| *count += 1);
        Self(starting)
    }
}

impl Drop for Counted<'_> {
    fn drop(&mut self) {
        self.0.send_modify(|count| *count = count.saturating_sub(1));
    }
}

/// Ends `process` in a task of its own, with its grace, which the
/// session's end waits for: a process its start let go of before its client
/// had it.
fn retire(shared: &Shared, process: Arc<dyn ServerProcess>) {
    let grace = shared.parts.client.shutdown_grace;
    let ended = tokio::spawn(async move { process.shutdown(grace).await });
    let mut closing = shared
        .closing
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    closing.retain(|closed| !closed.is_finished());
    closing.push(ended);
}

/// Whether `process` has ended, asked without waiting.
fn has_ended(process: &dyn ServerProcess) -> bool {
    let mut exited = process.exited();
    exited
        .as_mut()
        .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
        .is_ready()
}

/// The longest a session's end waits for a process another task is ending:
/// its grace, the staged kill's two stages and the kill's own wait.
fn ending_bound(grace: Duration) -> Duration {
    grace + 2 * super::process::STAGE_GRACE + Duration::from_secs(5)
}

/// How long the session's close waits for the starts in flight, the first
/// share of [`ending_bound`]: a start stuck in a slow spawn does not hold
/// the close past it, and leaves the processes the rest.
const STARTS_WAIT: Duration = Duration::from_secs(2);

/// A session's MCP servers.
pub(crate) struct Servers {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for Servers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Servers")
            .field("servers", &self.shared.server_names())
            .finish_non_exhaustive()
    }
}

/// One status line.
pub(crate) fn status(
    name: &str,
    state: ComponentState,
    tools: usize,
    error: Option<String>,
) -> ComponentStatus {
    ComponentStatus {
        name: name.to_owned(),
        state,
        tools: u32::try_from(tools).unwrap_or(u32::MAX),
        error,
        source: None,
        standing: None,
        folder: None,
        hash: None,
        commands: Vec::new(),
        hooks: Vec::new(),
        gates: Vec::new(),
    }
}

/// What a session does with each configured server: those that start, the
/// status of those that do not, and what to tell.
#[derive(Debug, Default)]
pub(crate) struct Planned {
    /// The servers to start.
    pub(crate) start: Vec<Named>,
    /// The status of each that does not start.
    pub(crate) others: Vec<ComponentStatus>,
    /// What the person is told as the session opens.
    pub(crate) told: Vec<String>,
}

/// Which of `servers` start, judged with `pins` and with the extensions'
/// `names`; `refused`, those the configuration refused.
pub(crate) fn plan(
    servers: Vec<ServerDefinition>,
    refused: &[super::Refused],
    names: &super::names::ExtensionNames,
    pins: &Pins<'_>,
) -> Planned {
    let mut planned = Planned::default();
    for refused in refused {
        planned.told.push(refused.notice());
        planned.others.push(status(
            &refused.name,
            ComponentState::Failed,
            0,
            Some(refused.why.clone()),
        ));
    }
    let mut startable = Vec::new();
    for server in servers {
        let code = in_code(&server.name).into_owned();
        let standing = standing::server_standing(&server, pins);
        let (state, why) = match standing {
            ServerStanding::Approved => {
                startable.push(server);
                continue;
            }
            ServerStanding::TurnedOff => (ComponentState::Disabled, "its entry is turned off"),
            ServerStanding::NeedsApproval => (ComponentState::NeedsApproval, "it is not approved"),
            ServerStanding::Changed => (
                ComponentState::NeedsApproval,
                "its entry changed since it was approved",
            ),
            ServerStanding::Untrusted => (ComponentState::Disabled, "this project is not trusted"),
            ServerStanding::Unjudged => (
                ComponentState::Failed,
                "the store that would hold its approval could not be read",
            ),
        };
        let how = match standing {
            ServerStanding::NeedsApproval | ServerStanding::Changed => format!(
                "; `cineris mcp approve {}` shows it, to approve it",
                server.name
            ),
            _ => String::new(),
        };
        if standing != ServerStanding::TurnedOff {
            planned.told.push(format!(
                "The MCP server `{code}` is not started: {why}{how}."
            ));
        }
        planned
            .others
            .push(status(&server.name, state, 0, Some(format!("{why}{how}"))));
    }
    let decided = super::names::decide(startable, names);
    for (name, why) in decided.left_out {
        planned.others.push(status(
            &name,
            ComponentState::Disabled,
            0,
            Some(why.clone()),
        ));
        planned.told.push(why);
    }
    planned.start = decided.named;
    planned
}

/// The user's own servers as their entries and approvals stand, with no
/// session and no project (`mcp/status` with no session), the approvals
/// checked with the core's opened ones, `person`: none is started, and one
/// that would be is `ready`, with no tools counted. Blocks.
pub(crate) fn configured(
    loaded: &cineris_config::Loaded,
    state: Option<StateDir>,
    clock: SharedClock,
    person: Arc<crate::person::Opened>,
) -> Vec<ComponentStatus> {
    let found = super::definitions(loaded);
    let users: Vec<ServerDefinition> = found
        .servers
        .into_iter()
        .filter(|server| !server.origin.is_project())
        .collect();
    let refused: Vec<super::Refused> = found
        .refused
        .into_iter()
        .filter(|refused| !refused.origin.is_project())
        .collect();
    let pins = PinsSource {
        state,
        clock,
        project: ProjectKey::new(String::new()),
        trusted: AtomicBool::new(false),
        for_the_run: Vec::new(),
        person,
    }
    .read();
    let planned = plan(
        users,
        &refused,
        &super::names::ExtensionNames::default(),
        &pins.pins(),
    );
    let mut all = planned.others;
    all.extend(
        planned
            .start
            .iter()
            .map(|named| status(&named.server.name, ComponentState::Ready, 0, None)),
    );
    all.sort_by(|first, second| first.name.cmp(&second.name));
    all
}

/// Which of two futures is ready first.
enum Either<A, B> {
    Left(A),
    Right(B),
}

/// Waits for the first of `left` and `right`.
async fn either<A: Future, B: Future>(left: A, right: B) -> Either<A::Output, B::Output> {
    let mut left = std::pin::pin!(left);
    let mut right = std::pin::pin!(right);
    std::future::poll_fn(|context| {
        if let Poll::Ready(done) = left.as_mut().poll(context) {
            return Poll::Ready(Either::Left(done));
        }
        if let Poll::Ready(done) = right.as_mut().poll(context) {
            return Poll::Ready(Either::Right(done));
        }
        Poll::Pending
    })
    .await
}

impl Servers {
    /// The session's servers, `planned`, none started yet.
    pub(crate) fn new(parts: Parts, planned: Planned) -> Self {
        let shared = Arc::new_cyclic(|shared: &Weak<Shared>| {
            let servers = planned
                .start
                .into_iter()
                .map(|named| (named.server.name.clone(), Server::new(named, shared)))
                .collect();
            Shared {
                parts,
                servers: Mutex::new(servers),
                others: Mutex::new(planned.others),
                processes: Mutex::new(Vec::new()),
                starting: tokio::sync::watch::channel(0).0,
                remotes: Mutex::new(Vec::new()),
                closing: Mutex::new(Vec::new()),
            }
        });
        Self { shared }
    }

    /// Starts every server, each in a task of its own: nothing waits.
    pub(crate) fn start(&self) {
        for server in self.shared.all() {
            server.begin();
        }
    }

    /// Each server's state, those that do not start included, by name.
    pub(crate) fn status(&self) -> Vec<ComponentStatus> {
        let mut all: Vec<ComponentStatus> = self
            .shared
            .others
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        for server in self.shared.all() {
            let name = &server.definition.name;
            let tools = server.tools.load(Ordering::SeqCst);
            let left_out = server
                .left_out
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .join("; ");
            let (state, error) = match &*server.phase.borrow() {
                Phase::Idle | Phase::Starting => (ComponentState::Starting, None),
                Phase::Ready(_) => (
                    ComponentState::Ready,
                    (!left_out.is_empty()).then_some(left_out),
                ),
                Phase::Down { why, .. } => (ComponentState::Failed, Some(why.clone())),
                Phase::Gone(why) => (ComponentState::Disabled, Some(why.clone())),
            };
            all.push(status(name, state, tools, error));
        }
        all.sort_by(|first, second| first.name.cmp(&second.name));
        all
    }

    /// The look at a turn's start, and after a reload: with `now`, the
    /// servers the configuration in force defines, and `trusted`, whether
    /// the session still trusts the project. Stops each running server that
    /// no longer stands, its source out of the registry before the next
    /// request; starts what newly stands ([`Self::start_newly_standing`]);
    /// lists again what went stale; tries again what never started once its
    /// wait is over.
    pub(crate) async fn look(&self, now: Vec<ServerDefinition>, trusted: bool) {
        let shared = &self.shared;
        if !trusted {
            shared.parts.pins.trusted.store(false, Ordering::SeqCst);
            shared.parts.spawner.untrust();
        }
        let mut now = now;
        now.extend(shared.parts.given.iter().cloned());
        let running: Vec<Running> = shared
            .all()
            .iter()
            .filter(|server| server.started.load(Ordering::SeqCst) && !server.is_gone())
            .map(|server| {
                Running::of(
                    &server.definition,
                    server.in_workspace.load(Ordering::SeqCst),
                )
            })
            .collect();
        // The stores are read only when there is something to judge: a
        // server running, or one the session has not started (the
        // late-path review of part 7, L2).
        let unstarted = {
            let servers = shared
                .servers
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            now.iter().any(|server| !servers.contains_key(&server.name))
        };
        if !running.is_empty() || unstarted {
            let pins = shared.read_pins().await;
            for (name, leaving) in standing::no_longer_standing(&running, &now, &pins.pins()) {
                if let Some(server) = shared.get(&name) {
                    server.leave(shared, leaving);
                }
            }
            if unstarted {
                self.start_newly_standing(&now, &pins);
            }
        }
        for server in &shared.all() {
            let phase = server.phase.borrow().clone();
            match phase {
                Phase::Ready(client) if server.stale.swap(false, Ordering::SeqCst) => {
                    let (server, shared) = (Arc::clone(server), Arc::clone(shared));
                    let attempt = server.attempt.load(Ordering::SeqCst);
                    tokio::spawn(async move {
                        if let Err(why) = server.list(&shared, &client, attempt).await {
                            server.tell_unlisted(&shared, &why);
                        }
                    });
                }
                Phase::Down { retry: true, .. } if server.tools.load(Ordering::SeqCst) == 0 => {
                    server.begin();
                }
                _ => {}
            }
        }
    }

    /// Ends every server, together: its input closed, its grace, then the
    /// staged kill; then, within the time the staged kill takes, waits for
    /// every local start in flight to have started its process or given up,
    /// ends every process still running (a start cut short, one that passed
    /// its checks as the close began), and waits for each, and for every
    /// process another task is ending (a server that left or stopped).
    /// Nothing of a server outlives it.
    pub(crate) async fn shutdown(&self) {
        self.shared.parts.cancel.cancel();
        let clients: Vec<Arc<dyn Live>> = self
            .shared
            .all()
            .iter()
            .filter_map(|server| {
                match server
                    .phase
                    .send_replace(Phase::Gone("the session ended".to_owned()))
                {
                    Phase::Ready(client) => Some(client),
                    _ => None,
                }
            })
            .collect();
        let mut clients = clients;
        let remotes = std::mem::take(
            &mut *self
                .shared
                .remotes
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        for remote in remotes.iter().filter_map(std::sync::Weak::upgrade) {
            if !clients.iter().any(|client| Arc::ptr_eq(client, &remote)) {
                clients.push(remote);
            }
        }
        cineris_base::hook::await_point!(SHUTDOWN_PHASE_SET);
        let shared = &self.shared;
        let grace = shared.parts.client.shutdown_grace;
        crate::core::together(clients.iter().map(|client| client.shutdown())).await;
        let mut bound = std::pin::pin!(shared.parts.timer.sleep(ending_bound(grace)));
        // Every start counted before every server was set gone has started
        // its process, which is in the list then, or given up; one counted
        // after sees its server gone and starts nothing. A start that
        // outlasts its share of the bound ends its own process if it starts
        // one, seeing its server gone.
        let mut starting = shared.starting.subscribe();
        if *starting.borrow_and_update() != 0
            && let Either::Right(()) = either(
                async {
                    drop(starting.wait_for(|count| *count == 0).await);
                },
                shared.parts.timer.sleep(STARTS_WAIT),
            )
            .await
        {
            tracing::warn!(
                "an MCP server's start was still under way when its session ended; the session \
                 ends the processes it has, and the start ends any it starts"
            );
        }
        let ended = async {
            let processes: Vec<Arc<dyn ServerProcess>> = std::mem::take(
                &mut *shared
                    .processes
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner),
            );
            let closing = std::mem::take(
                &mut *shared
                    .closing
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner),
            );
            crate::core::together(processes.iter().map(|process| async move {
                if !has_ended(process.as_ref()) {
                    process.shutdown(grace).await;
                }
                let _ = process.exited().await;
            }))
            .await;
            crate::core::together(closing.into_iter().map(|closed| async move {
                let _ = closed.await;
            }))
            .await;
        };
        if let Either::Right(()) = either(ended, bound.as_mut()).await {
            tracing::warn!("an MCP server's process had not ended when its session did");
        }
    }
}

impl Servers {
    /// Starts each server of `now` that the session has not started and
    /// that stands approved by `pins`, read at this look, keeping its name
    /// by the extensions' as at the open: its status goes from why it was
    /// not started to `starting`, then `ready`, and its tools register held
    /// or not by their pins, as at the open. One whose name an extension
    /// takes is said once, as at the open.
    fn start_newly_standing(&self, now: &[ServerDefinition], pins: &PinsNow) {
        let shared = &self.shared;
        let pins = pins.pins();
        let candidates: Vec<ServerDefinition> = {
            let servers = shared
                .servers
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            now.iter()
                .filter(|server| !servers.contains_key(&server.name))
                .filter(|server| {
                    standing::server_standing(server, &pins) == ServerStanding::Approved
                })
                .cloned()
                .collect()
        };
        if candidates.is_empty() {
            return;
        }
        let decided = super::names::decide(candidates, &shared.parts.names);
        let mut begun = Vec::new();
        let mut told = Vec::new();
        {
            let mut servers = shared
                .servers
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let mut others = shared.others.lock().unwrap_or_else(PoisonError::into_inner);
            for (name, why) in decided.left_out {
                let said = others
                    .iter()
                    .any(|other| other.name == name && other.error.as_deref() == Some(&why));
                if !said {
                    others.retain(|other| other.name != name);
                    others.push(status(
                        &name,
                        ComponentState::Disabled,
                        0,
                        Some(why.clone()),
                    ));
                    told.push(why);
                }
            }
            for named in decided.named {
                let name = named.server.name.clone();
                if servers.contains_key(&name) {
                    continue;
                }
                let server = Server::new(named, &Arc::downgrade(shared));
                others.retain(|other| other.name != name);
                servers.insert(name, Arc::clone(&server));
                begun.push(server);
            }
        }
        for why in told {
            shared.tell(why);
        }
        for server in begun {
            shared.tell(format!(
                "The MCP server {} stands approved now, and is started.",
                server.name()
            ));
            server.begin();
        }
    }
}

impl Shared {
    /// Every server the session started, at this moment.
    fn all(&self) -> Vec<Arc<Server>> {
        self.servers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .cloned()
            .collect()
    }

    /// The server named `name`, if the session started one.
    fn get(&self, name: &str) -> Option<Arc<Server>> {
        self.servers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(name)
            .cloned()
    }

    fn server_names(&self) -> Vec<String> {
        self.servers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
            .cloned()
            .collect()
    }

    /// Ends `client` in a task of its own, which the session's end waits
    /// for.
    fn close(&self, client: Arc<dyn Live>) {
        let closed = tokio::spawn(async move { client.shutdown().await });
        let mut closing = self.closing.lock().unwrap_or_else(PoisonError::into_inner);
        closing.retain(|closed| !closed.is_finished());
        closing.push(closed);
    }

    /// The approvals as they are now, read on the blocking pool.
    async fn read_pins(self: &Arc<Self>) -> PinsNow {
        let shared = Arc::clone(self);
        let cancel = CancelToken::new();
        match cineris_tools::run_blocking(&cancel, move |_| shared.parts.pins.read()).await {
            Ok(pins) => pins,
            // Unread: nothing approved.
            Err(_) => PinsNow {
                user: None,
                project: None,
                trusted: false,
                for_the_run: Vec::new(),
            },
        }
    }

    /// `text` with what the session's filter knows masked: a server's own
    /// words, before they reach `mcp/status` or a notice.
    fn masked(&self, text: &str) -> String {
        self.parts
            .filter
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .redact(text)
            .into_owned()
    }

    /// Tells the person `message`, masked.
    fn tell(&self, message: String) {
        (self.parts.tell)(self.masked(&message));
    }

    /// Writes the cache of eras, on the blocking pool.
    async fn write_eras(self: &Arc<Self>) {
        let kept = Arc::clone(self);
        let cancel = CancelToken::new();
        let _ = cineris_tools::run_blocking(&cancel, move |_| {
            kept.parts.eras.write(&kept.parts.pins.clock);
        })
        .await;
    }
}

impl Server {
    /// `named`, not started yet, one of `shared`'s.
    fn new(named: Named, shared: &Weak<Shared>) -> Arc<Self> {
        let key = standing::server_definition(&named.server).hash.to_hex();
        Arc::new_cyclic(|me| Self {
            definition: named.server,
            key,
            takes_over: named.takes_over,
            me: me.clone(),
            shared: shared.clone(),
            phase: tokio::sync::watch::channel(Phase::Idle).0,
            failures: AtomicU32::new(0),
            generation: AtomicU64::new(0),
            attempt: AtomicU64::new(0),
            started: AtomicBool::new(false),
            in_workspace: AtomicBool::new(false),
            tools: AtomicUsize::new(0),
            left_out: Mutex::new(Vec::new()),
            stale: AtomicBool::new(false),
            registering: Mutex::new(()),
            last: Mutex::new(None),
            predecessor: Mutex::new(None),
            timeouts: AtomicU32::new(0),
            stop: Mutex::new(CancelToken::new()),
        })
    }

    fn me(&self) -> Option<Arc<Self>> {
        self.me.upgrade()
    }

    fn is_gone(&self) -> bool {
        matches!(*self.phase.borrow(), Phase::Gone(_))
    }

    /// Whether the start numbered `attempt` is still the server's own.
    fn still(&self, attempt: u64) -> bool {
        self.attempt.load(Ordering::SeqCst) == attempt && !self.is_gone()
    }

    fn name(&self) -> String {
        in_code(&self.definition.name).into_owned()
    }

    /// Whether it may still be started as the start that recorded where it
    /// runs: a project's server needs the project trusted, and one started
    /// in the workspace needs the spawner to still give it.
    fn may_start(&self, shared: &Shared) -> bool {
        let trusted = shared.parts.pins.trusted.load(Ordering::SeqCst);
        !(self.definition.origin.is_project() && !trusted)
            && !(self.in_workspace.load(Ordering::SeqCst) && !shared.parts.spawner.in_workspace())
    }

    /// Starts its process for the start numbered `attempt`, on the blocking
    /// pool, and keeps it until it has ended. Under its lock, the start is
    /// checked to be still its own and still allowed where it runs: a look
    /// that stops it meanwhile is never outrun by a process.
    async fn spawn(&self, shared: &Arc<Shared>, attempt: u64) -> Result<ServerPipes, SpawnError> {
        let Some(me) = self.me() else {
            return Err(SpawnError::Failed("the session ended".to_owned()));
        };
        let held = Arc::clone(shared);
        let cancel = CancelToken::new();
        let started = cineris_tools::run_blocking(&cancel, move |_| {
            // Counted before the checks: the session's end sets every
            // server gone, then waits for the count to come down, so a start
            // either sees it gone or has its process ended and waited for.
            let _counted = Counted::new(&held.starting);
            cineris_base::hook::point(START_COUNTED);
            let _registering = me
                .registering
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if !me.still(attempt) || !me.may_start(&held) {
                return Err(SpawnError::Refused(
                    "it no longer stands as it was started".to_owned(),
                ));
            }
            cineris_base::hook::point(BEFORE_THE_SPAWN);
            let pipes = held.parts.spawner.spawn(&me.definition)?;
            // Kept as it starts, under the lock: a start cut short before
            // its pipes reach it leaves a process its leaving or the
            // session's end still finds and ends.
            let process: Arc<dyn ServerProcess> = Arc::from(pipes.process);
            if me.is_gone() {
                // The session ended as it started, and its close waits for
                // this start no longer: the start ends what it started.
                retire(&held, process);
                return Err(SpawnError::Refused("the session ended".to_owned()));
            }
            {
                let mut processes = held
                    .processes
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                processes.retain(|kept| !has_ended(kept.as_ref()));
                processes.push(Arc::clone(&process));
            }
            *me.last.lock().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&process));
            Ok(ServerPipes {
                input: pipes.input,
                output: pipes.output,
                process: Box::new(Kept(process)),
            })
        })
        .await;
        cineris_base::hook::await_point!(SPAWNED);
        match started {
            Ok(started) => started,
            Err(_) => Err(SpawnError::Failed("its start was abandoned".to_owned())),
        }
    }

    /// Starts it in a task of its own, unless it is starting, running, gone
    /// or waiting out its time. Says whether a start began.
    fn begin(&self) -> bool {
        let mut go = false;
        self.phase.send_if_modified(|phase| {
            go = matches!(phase, Phase::Idle | Phase::Down { retry: true, .. });
            if go {
                *phase = Phase::Starting;
            }
            go
        });
        if go && let Some(me) = self.me() {
            let again = self.started.swap(true, Ordering::SeqCst);
            // Whether this start may have the workspace, noted now: a look
            // before it connects judges it as it will run.
            if let Some(shared) = self.shared.upgrade() {
                self.in_workspace
                    .store(shared.parts.spawner.in_workspace(), Ordering::SeqCst);
            }
            let attempt = self.attempt.fetch_add(1, Ordering::SeqCst) + 1;
            tokio::spawn(start(me, attempt, again));
        }
        go
    }

    /// Connects it, the start numbered `attempt`: its process, then the
    /// protocol, by the era kept. A start with a kept era that fails in a
    /// way that names the other era forgets it, waits for its process to
    /// end and probes at once, within the start's limit: a wrong era costs
    /// only a probe ([`forgets`]).
    async fn connect(&self, shared: &Arc<Shared>, attempt: u64) -> Result<Arc<dyn Live>, String> {
        if matches!(self.definition.launch, Launch::Remote { .. }) {
            return self.connect_remote(shared, attempt).await;
        }
        let definition = &self.definition;
        let limit = definition.start_timeout;
        let mut deadline = std::pin::pin!(shared.parts.timer.sleep(limit));
        // Started again in a folder of its own after it left the workspace:
        // the process that ran there has ended first, within this start's
        // limit.
        let predecessor = self
            .predecessor
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(predecessor) = predecessor
            && let Either::Right(()) = either(predecessor.exited(), deadline.as_mut()).await
        {
            // Its next start waits for it too: the two never run at once.
            *self
                .predecessor
                .lock()
                .unwrap_or_else(PoisonError::into_inner) = Some(predecessor);
            return Err(ClientError::TimedOut {
                what: "end its process in the workspace",
                limit,
            }
            .to_string());
        }
        let pipes = self
            .spawn(shared, attempt)
            .await
            .map_err(|failure| failure.to_string())?;
        // Started again on the blocking pool, as the first: held weakly,
        // since the client it is given is the session's.
        let respawn: Respawn = {
            let (me, shared) = (self.me.clone(), Arc::downgrade(shared));
            Arc::new(move || {
                let (me, shared) = (me.clone(), shared.clone());
                Box::pin(async move {
                    match (me.upgrade(), shared.upgrade()) {
                        (Some(me), Some(shared)) => me.spawn(&shared, attempt).await,
                        _ => Err(SpawnError::Failed("the session ended".to_owned())),
                    }
                })
            })
        };
        let (timer, options) = (&shared.parts.timer, &shared.parts.client);
        let kept = shared.parts.eras.of(&self.key);
        let first = match kept {
            Some(era) => {
                StdioClient::connect_known(
                    era,
                    definition,
                    pipes,
                    Arc::clone(&respawn),
                    Arc::clone(timer),
                    options.clone(),
                )
                .await
            }
            None => {
                StdioClient::connect(
                    definition,
                    pipes,
                    Arc::clone(&respawn),
                    Arc::clone(timer),
                    options.clone(),
                )
                .await
            }
        };
        let client = match (first, kept) {
            (Ok(client), _) => client,
            (Err(failure), Some(era)) => {
                let timeouts = if matches!(failure, ClientError::TimedOut { .. }) {
                    self.timeouts.fetch_add(1, Ordering::SeqCst) + 1
                } else {
                    self.timeouts.store(0, Ordering::SeqCst);
                    0
                };
                if !forgets(era, &failure, timeouts) {
                    return Err(failure.to_string());
                }
                self.timeouts.store(0, Ordering::SeqCst);
                if shared.parts.eras.forget(&self.key) {
                    shared.write_eras().await;
                }
                // Out of time, the next start probes.
                if timeouts > 0 {
                    return Err(failure.to_string());
                }
                // The process let go has ended first: a server that holds a
                // lock or a port would refuse the next.
                let last = self
                    .last
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone();
                if let Some(last) = last
                    && let Either::Right(()) = either(last.exited(), deadline.as_mut()).await
                {
                    return Err(ClientError::TimedOut {
                        what: "start",
                        limit,
                    }
                    .to_string());
                }
                let pipes = self
                    .spawn(shared, attempt)
                    .await
                    .map_err(|failure| failure.to_string())?;
                let probe = StdioClient::connect(
                    definition,
                    pipes,
                    respawn,
                    Arc::clone(timer),
                    options.clone(),
                );
                match either(probe, deadline.as_mut()).await {
                    Either::Left(probed) => probed.map_err(|failure| failure.to_string())?,
                    Either::Right(()) => {
                        return Err(ClientError::TimedOut {
                            what: "start",
                            limit,
                        }
                        .to_string());
                    }
                }
            }
            (Err(failure), None) => return Err(failure.to_string()),
        };
        self.timeouts.store(0, Ordering::SeqCst);
        if shared.parts.eras.note(&self.key, client.info().era) {
            shared.write_eras().await;
        }
        Ok(Arc::new(client))
    }

    /// Connects a remote server, the start numbered `attempt`: its headers
    /// resolved now, over HTTP, by the era kept. As a local server's start
    /// is checked as it spawns, it is checked to be still its own and still
    /// allowed before its link is opened. A kept era is forgotten by the
    /// same rule as a local server's ([`forgets`]); there is no process to
    /// wait for before the probe.
    async fn connect_remote(
        &self,
        shared: &Arc<Shared>,
        attempt: u64,
    ) -> Result<Arc<dyn Live>, String> {
        {
            let _registering = self
                .registering
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if !self.still(attempt) || !self.may_start(shared) {
                return Err("it no longer stands as it was started".to_owned());
            }
        }
        let connect = |era| {
            super::remote::connect(
                &self.definition,
                &shared.parts.remote,
                era,
                Arc::clone(&shared.parts.timer),
                shared.parts.client.clone(),
            )
        };
        let kept = shared.parts.eras.of(&self.key);
        let client = match (connect(kept).await, kept) {
            (Ok(client), _) => client,
            (Err(failure), Some(era)) => {
                let timeouts = if matches!(failure, ClientError::TimedOut { .. }) {
                    self.timeouts.fetch_add(1, Ordering::SeqCst) + 1
                } else {
                    self.timeouts.store(0, Ordering::SeqCst);
                    0
                };
                if !forgets(era, &failure, timeouts) {
                    return Err(failure.to_string());
                }
                self.timeouts.store(0, Ordering::SeqCst);
                if shared.parts.eras.forget(&self.key) {
                    shared.write_eras().await;
                }
                // The next start probes. Only running out of time forgets
                // it here: the HTTP client probes both eras itself, so its
                // failure never names the other era, and there is no probe
                // at once as a local server's.
                return Err(failure.to_string());
            }
            (Err(failure), None) => return Err(failure.to_string()),
        };
        self.timeouts.store(0, Ordering::SeqCst);
        if shared.parts.eras.note(&self.key, client.info().era) {
            shared.write_eras().await;
        }
        let client: Arc<dyn Live> = Arc::new(client);
        shared
            .remotes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Arc::downgrade(&client));
        Ok(client)
    }

    /// Lists its tools and registers them, each judged against its pin, in
    /// place of what it had: unless the start numbered `attempt` is no
    /// longer its own.
    async fn list(
        &self,
        shared: &Arc<Shared>,
        client: &Arc<dyn Live>,
        attempt: u64,
    ) -> Result<(), String> {
        let listed = client
            .list_tools(&shared.parts.cancel)
            .await
            .map_err(|failure| format!("its tools could not be listed: {failure}"))?;
        let pins = shared.read_pins().await;
        let Some(me) = self.me() else {
            return Err("the session ended".to_owned());
        };
        let caller: Arc<dyn ToolCaller> = me;
        let admitted = admit_all(&self.definition, &listed, &caller);
        let kept: Vec<ToolDefinition> = admitted
            .tools
            .iter()
            .filter_map(|tool| {
                listed
                    .iter()
                    .find(|definition| definition.name == tool.spec().name)
                    .cloned()
            })
            .collect();
        let judged = standing::tools(&self.definition, &kept, &pins.pins());
        // From the check that the start is still its own to the end of the
        // registration, nothing else registers or takes away its tools.
        let _registering = self
            .registering
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !self.still(attempt) {
            return Err("it was stopped".to_owned());
        }
        let Some(registry) = shared.parts.registry.upgrade() else {
            return Err("the session ended".to_owned());
        };
        let name = &self.definition.name;
        if self.takes_over
            && registry
                .sources_of(SourceKind::Extension)
                .iter()
                .any(|source| source.name == *name)
        {
            registry.remove_source(name, SourceKind::Extension);
            shared.tell(format!(
                "The project's extension `{}` gives way to your MCP server of its name: your \
                 sources go before a project's.",
                self.name()
            ));
        }
        // Registered as the session's table took each: one a person
        // approved since the stores were read is not held.
        let standings = shared
            .parts
            .held
            .judged(name, self.definition.origin, &judged);
        let tools: Vec<McpTool> = admitted
            .tools
            .into_iter()
            .zip(standings)
            .map(|(tool, standing)| match standing {
                ToolStanding::Held(hold) => tool.held(hold),
                ToolStanding::Approved => tool,
            })
            .collect();
        let count = tools.len();
        if let Err(failure) = register(&registry, &self.definition, tools) {
            shared.parts.held.unregistered(name);
            self.tools.store(0, Ordering::SeqCst);
            return Err(format!("its tools were not registered: {failure}"));
        }
        self.tools.store(count, Ordering::SeqCst);
        self.stale.store(false, Ordering::SeqCst);
        let left: Vec<String> = admitted
            .left_out
            .iter()
            .map(ToString::to_string)
            .chain(
                client
                    .left_out()
                    .into_iter()
                    .map(|(tool, why)| format!("`{}` is left out: {why}", in_code(&tool))),
            )
            .map(|left| shared.masked(&left))
            .collect();
        let before = std::mem::replace(
            &mut *self.left_out.lock().unwrap_or_else(PoisonError::into_inner),
            left.clone(),
        );
        if !left.is_empty() && left != before {
            shared.tell(format!(
                "Of the MCP server `{}`'s tools, {}.",
                self.name(),
                left.join("; ")
            ));
        }
        Ok(())
    }

    fn tell_unlisted(&self, shared: &Shared, why: &str) {
        shared.tell(format!(
            "The MCP server `{}`'s tools were not listed again, and stay as they were: {why}.",
            self.name()
        ));
    }

    /// It failed to start, or stopped, at the start numbered `attempt`:
    /// down, to be tried again after its wait, and said.
    fn failed(&self, shared: &Arc<Shared>, why: &str, stopped: bool, attempt: u64) {
        // What a server said of itself, masked before it is kept or told.
        let why = shared.masked(why);
        let (wait, generation) = {
            let _registering = self
                .registering
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if !self.still(attempt) {
                return;
            }
            let failures = self.failures.fetch_add(1, Ordering::SeqCst) + 1;
            let wait = backoff(failures);
            let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
            self.phase.send_replace(Phase::Down {
                why: why.clone(),
                retry: false,
                wait,
                generation,
            });
            (wait, generation)
        };
        let next = if self.tools.load(Ordering::SeqCst) > 0 {
            "Its tools stay, and the next call of one starts it again"
        } else {
            "It is started again at a turn's start"
        };
        shared.tell(format!(
            "The MCP server `{}` {}: {why}. {next}, {} s from now at the earliest.",
            self.name(),
            if stopped { "stopped" } else { "did not start" },
            wait.as_secs()
        ));
        let (me, timer, cancel) = (
            self.me.clone(),
            Arc::clone(&shared.parts.timer),
            shared.parts.cancel.clone(),
        );
        tokio::spawn(async move {
            if cancel.race(timer.sleep(wait)).await.is_none() {
                return;
            }
            if let Some(me) = me.upgrade() {
                me.phase.send_if_modified(|phase| match phase {
                    Phase::Down {
                        retry,
                        generation: now,
                        ..
                    } if *now == generation => {
                        *retry = true;
                        true
                    }
                    _ => false,
                });
            }
        });
    }

    /// It no longer stands, for `leaving`: stopped, its source out of the
    /// registry and its held tools forgotten, said. One that only loses the
    /// workspace is started again at once in a folder of its own.
    fn leave(&self, shared: &Arc<Shared>, leaving: Leaving) {
        let told = leaving.told(&self.definition.name);
        let again = leaving == Leaving::LeavesTheWorkspace;
        {
            let _registering = self
                .registering
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let before = self.phase.send_replace(if again {
                Phase::Idle
            } else {
                Phase::Gone(told.clone())
            });
            // An older start finds it is no longer its own.
            self.attempt.fetch_add(1, Ordering::SeqCst);
            self.stop
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .cancel();
            let last = self
                .last
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
                .filter(|last| !has_ended(last.as_ref()));
            if let Phase::Ready(client) = before {
                shared.close(client);
            } else if let Some(last) = &last {
                // A start in flight: its process is ended now, whether its
                // start, cut short, still holds it or never had it.
                retire(shared, Arc::clone(last));
            }
            // The start in a folder of its own comes after this process
            // has ended.
            if again {
                *self
                    .predecessor
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner) = last;
            }
            if let Some(registry) = shared.parts.registry.upgrade() {
                unregister(&registry, &self.definition.name);
            }
            shared.parts.held.unregistered(&self.definition.name);
            self.tools.store(0, Ordering::SeqCst);
        }
        shared.tell(told);
        if again {
            self.begin();
        }
    }

    /// Waits until it is ready, starting it when it is down and its wait is
    /// over, up to its start's limit.
    async fn ready(&self, cancel: &CancelToken) -> Result<Arc<dyn Live>, ClientError> {
        let Some(shared) = self.shared.upgrade() else {
            return Err(ClientError::Stopped("the session ended".to_owned()));
        };
        let limit = self.definition.start_timeout;
        let mut phases = self.phase.subscribe();
        let mut deadline = std::pin::pin!(shared.parts.timer.sleep(limit));
        loop {
            let phase = phases.borrow_and_update().clone();
            match phase {
                Phase::Ready(client) => return Ok(client),
                Phase::Gone(why) => return Err(ClientError::Stopped(why)),
                Phase::Down {
                    why,
                    retry: false,
                    wait,
                    ..
                } => {
                    return Err(ClientError::NotStarted(format!(
                        "{why}; it is started again at its next use once its wait of {} s is \
                         over",
                        wait.as_secs()
                    )));
                }
                Phase::Idle | Phase::Down { retry: true, .. } => {
                    self.begin();
                    continue;
                }
                Phase::Starting => {}
            }
            match cancel
                .race(either(phases.changed(), deadline.as_mut()))
                .await
            {
                None => return Err(ClientError::Cancelled),
                Some(Either::Left(Ok(()))) => {}
                Some(Either::Left(Err(_))) => {
                    return Err(ClientError::Stopped("the session ended".to_owned()));
                }
                Some(Either::Right(())) => {
                    return Err(ClientError::TimedOut {
                        what: "start",
                        limit,
                    });
                }
            }
        }
    }
}

impl ToolCaller for Server {
    fn call<'a>(
        &'a self,
        tool: &'a str,
        arguments: Json,
        cancel: &'a CancelToken,
    ) -> BoxFuture<'a, Result<CallOutput, ClientError>> {
        Box::pin(async move {
            let client = self.ready(cancel).await?;
            let answered = Client::call(client.as_ref(), tool, arguments, cancel).await;
            if answered.is_ok() {
                self.failures.store(0, Ordering::SeqCst);
            }
            // What the server returned is masked before the model has it:
            // a value it was given and echoes, or one of a known shape.
            let Some(shared) = self.shared.upgrade() else {
                return Err(ClientError::Stopped("the session ended".to_owned()));
            };
            let filter = shared
                .parts
                .filter
                .read()
                .unwrap_or_else(PoisonError::into_inner);
            let mask = |text: &mut String| {
                if let std::borrow::Cow::Owned(masked) = filter.redact(text) {
                    *text = masked;
                }
            };
            answered
                .map(|output| masked_output(output, &mask))
                .map_err(|failure| masked_error(failure, &mask))
        })
    }
}

/// `output` with every text of the server's masked by `mask`: each text
/// block (an error result's included), a link, a resource's text, each
/// block's media type, and every string value of its structured result.
fn masked_output(mut output: CallOutput, mask: &dyn Fn(&mut String)) -> CallOutput {
    for block in &mut output.content {
        match block {
            Content::Text(text) => mask(text),
            Content::Link { uri, name } => {
                mask(uri);
                mask(name);
            }
            Content::Resource {
                uri, mime, text, ..
            } => {
                mask(uri);
                if let Some(mime) = mime {
                    mask(mime);
                }
                if let Some(text) = text {
                    mask(text);
                }
            }
            Content::Image { mime, .. } | Content::Audio { mime, .. } => mask(mime),
        }
    }
    if let Some(structured) = &mut output.structured {
        masked_json(structured, mask);
    }
    output
}

/// Every string value in `value` masked by `mask`. A key is a name, not
/// where a value goes, and masking one could make two the same.
fn masked_json(value: &mut Json, mask: &dyn Fn(&mut String)) {
    match value {
        Json::String(text) => mask(text),
        Json::Array(items) => {
            for item in items {
                masked_json(item, mask);
            }
        }
        Json::Object(fields) => {
            for item in fields.values_mut() {
                masked_json(item, mask);
            }
        }
        _ => {}
    }
}

/// `failure` with the server's own words masked by `mask`.
fn masked_error(failure: ClientError, mask: &dyn Fn(&mut String)) -> ClientError {
    let masked = |mut text: String| {
        mask(&mut text);
        text
    };
    match failure {
        ClientError::NotStarted(text) => ClientError::NotStarted(masked(text)),
        ClientError::Stopped(text) => ClientError::Stopped(masked(text)),
        ClientError::Protocol(text) => ClientError::Protocol(masked(text)),
        ClientError::MayHaveRun(text) => ClientError::MayHaveRun(masked(text)),
        ClientError::Server { code, message } => ClientError::Server {
            code,
            message: masked(message),
        },
        other => other,
    }
}

/// Starts `server`, the start numbered `attempt`: connects it, lists and
/// registers its tools, and watches it. A start `again` (after a crash, a
/// failure, a call's) first reads the approvals as they are now: a server
/// that no longer stands leaves in place of starting.
async fn start(server: Arc<Server>, attempt: u64, again: bool) {
    let Some(shared) = server.shared.upgrade() else {
        return;
    };
    if again {
        let pins = shared.read_pins().await;
        let leaving = match standing::server_standing(&server.definition, &pins.pins()) {
            ServerStanding::Approved => None,
            ServerStanding::TurnedOff => Some(Leaving::TurnedOff),
            ServerStanding::Changed => Some(Leaving::Changed),
            ServerStanding::Untrusted => Some(Leaving::TrustLowered),
            ServerStanding::NeedsApproval | ServerStanding::Unjudged => Some(Leaving::Unapproved),
        };
        if let Some(leaving) = leaving {
            if server.still(attempt) {
                server.leave(&shared, leaving);
            }
            return;
        }
    }
    // Every start, local or remote, races a token its leaving cancels (a
    // local one too since the review 30 fixes, which found a local start
    // left running after its server was said to have stopped).
    let cancel = shared.parts.cancel.child();
    *server.stop.lock().unwrap_or_else(PoisonError::into_inner) = cancel.clone();
    let Some(connected) = cancel.race(server.connect(&shared, attempt)).await else {
        return;
    };
    let client = match connected {
        Ok(client) => client,
        Err(why) => {
            server.failed(&shared, &why, false, attempt);
            return;
        }
    };
    // Watched from before the listing, so that a change while it runs is
    // not missed.
    let changes = client.changes();
    let expired = client.expired();
    let listed = cancel.race(server.list(&shared, &client, attempt)).await;
    let ready = match listed {
        Some(Ok(())) => {
            let _registering = server
                .registering
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            server.still(attempt)
                && server.phase.send_if_modified(|phase| {
                    let own = matches!(phase, Phase::Starting);
                    if own {
                        *phase = Phase::Ready(Arc::clone(&client));
                    }
                    own
                })
        }
        Some(Err(why)) => {
            server.failed(&shared, &why, false, attempt);
            false
        }
        None => false,
    };
    if !ready {
        shared.close(client);
        return;
    }
    watch(server, shared, client, changes, expired, attempt).await;
}

/// Watches a ready server: lists its tools again on its notice, at most
/// once a second; marks them stale at the end of a listing's lifetime; and
/// takes its end as a stop.
async fn watch(
    server: Arc<Server>,
    shared: Arc<Shared>,
    client: Arc<dyn Live>,
    mut changes: tokio::sync::watch::Receiver<u64>,
    mut expired: tokio::sync::watch::Receiver<u64>,
    attempt: u64,
) {
    let cancel = shared.parts.cancel.clone();
    let (mut seen, mut lapsed) = (*changes.borrow(), *expired.borrow());
    let stopped = |why: ClientError| {
        shared.close(Arc::clone(&client));
        server.failed(&shared, &why.to_string(), true, attempt);
    };
    loop {
        // At most one listing a second: what comes meanwhile is one.
        match cancel
            .race(either(
                client.closed(),
                shared.parts.timer.sleep(LISTING_PACE),
            ))
            .await
        {
            None => return,
            Some(Either::Left(why)) => return stopped(why),
            Some(Either::Right(())) => {}
        }
        match cancel
            .race(either(client.closed(), changes.changed()))
            .await
        {
            None | Some(Either::Right(Err(_))) => return,
            Some(Either::Left(why)) => return stopped(why),
            Some(Either::Right(Ok(()))) => {}
        }
        if !server.still(attempt) {
            return;
        }
        let (now, lapsed_now) = (*changes.borrow_and_update(), *expired.borrow_and_update());
        let told = now.wrapping_sub(seen) > lapsed_now.wrapping_sub(lapsed);
        (seen, lapsed) = (now, lapsed_now);
        if !told {
            server.stale.store(true, Ordering::SeqCst);
            continue;
        }
        if let Some(Err(why)) = cancel.race(server.list(&shared, &client, attempt)).await {
            server.tell_unlisted(&shared, &why);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The wait doubles from a second, and stops at a minute.
    #[test]
    fn the_wait_doubles_to_a_minute() {
        let waits: Vec<u64> = (1..=9).map(|n| backoff(n).as_secs()).collect();
        assert_eq!(waits, [1, 2, 4, 8, 16, 32, 60, 60, 60]);
        assert_eq!(backoff(u32::MAX), MOST_WAIT);
    }
}
