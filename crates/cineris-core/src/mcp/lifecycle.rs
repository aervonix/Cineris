//! A session's MCP servers, started and kept (`docs/architecture/13-mcp.md`,
//! "Lifecycle"; `docs/steps/30/answered.md`, points 3.1, 3.7 and 5).
//!
//! - **What starts:** each server that stands approved as it is now
//!   ([`super::standing::server_standing`]), local, and whose name it keeps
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
//! - **The end:** every client shut down together, its input closed, its
//!   grace, then the staged kill.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::task::Poll;
use std::time::Duration;

use cineris_base::{CancelToken, SharedClock, SharedTimer, in_code};
use cineris_config::StateDir;
use cineris_mcp::{
    CallOutput, Client, ClientError, ClientOptions, Launch, McpTool, Respawn, ServerDefinition,
    Spawner, StdioClient, ToolCaller, ToolDefinition, admit_all, register, unregister,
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
    /// The stores as they are now. Blocks.
    pub(crate) fn read(&self) -> PinsNow {
        let trusted = self.trusted.load(Ordering::SeqCst);
        PinsNow {
            user: self.state.as_ref().and_then(|state| {
                super::stores::user_pins(&PinStore::new(state.pins_file(), Arc::clone(&self.clock)))
            }),
            project: self.state.as_ref().filter(|_| trusted).and_then(|state| {
                super::stores::project_trust(
                    &TrustStore::new(state.trust_file(), Arc::clone(&self.clock)),
                    &self.project,
                )
            }),
            trusted,
            for_the_run: self.for_the_run.clone(),
        }
    }
}

/// What a session's servers are started and judged with.
pub(crate) struct Parts {
    /// What starts a server's process.
    pub(crate) spawner: Arc<dyn Spawner>,
    /// The harness's own spawner, told when the project's trust is taken
    /// away; `None` for a test's, whose servers are in no folder.
    pub(crate) own_spawner: Option<Arc<super::ServerSpawner>>,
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
}

/// One of a session's servers, as far as it got.
#[derive(Clone)]
enum Phase {
    /// Not started, or let go to be started again.
    Idle,
    /// Being started.
    Starting,
    /// Connected, its tools listed.
    Ready(Arc<StdioClient>),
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
}

struct Shared {
    parts: Parts,
    servers: BTreeMap<String, Arc<Server>>,
    others: Vec<ComponentStatus>,
}

/// A session's MCP servers.
pub(crate) struct Servers {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for Servers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Servers")
            .field("servers", &self.shared.servers.keys().collect::<Vec<_>>())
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
                if matches!(server.launch, Launch::Remote { .. }) {
                    let why = "this build does not connect to remote servers yet".to_owned();
                    planned
                        .told
                        .push(format!("The MCP server `{code}` is not started: {why}."));
                    planned.others.push(status(
                        &server.name,
                        ComponentState::Disabled,
                        0,
                        Some(why),
                    ));
                } else {
                    startable.push(server);
                }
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
/// session and no project (`mcp/status` with no session): none is started,
/// and one that would be is `ready`, with no tools counted. Blocks.
pub(crate) fn configured(
    loaded: &cineris_config::Loaded,
    state: Option<StateDir>,
    clock: SharedClock,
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
                .map(|named| {
                    let key = standing::server_definition(&named.server).hash.to_hex();
                    let server = Arc::new_cyclic(|me| Server {
                        definition: named.server.clone(),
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
                    });
                    (named.server.name, server)
                })
                .collect();
            Shared {
                parts,
                servers,
                others: planned.others,
            }
        });
        Self { shared }
    }

    /// Starts every server, each in a task of its own: nothing waits.
    pub(crate) fn start(&self) {
        for server in self.shared.servers.values() {
            server.begin();
        }
    }

    /// Each server's state, those that do not start included, by name.
    pub(crate) fn status(&self) -> Vec<ComponentStatus> {
        let mut all: Vec<ComponentStatus> = self.shared.others.clone();
        for (name, server) in &self.shared.servers {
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
    /// request; lists again what went stale; tries again what never started
    /// once its wait is over.
    pub(crate) async fn look(&self, now: Vec<ServerDefinition>, trusted: bool) {
        let shared = &self.shared;
        if shared.servers.is_empty() {
            return;
        }
        if !trusted {
            shared.parts.pins.trusted.store(false, Ordering::SeqCst);
            if let Some(spawner) = &shared.parts.own_spawner {
                spawner.untrust();
            }
        }
        let running: Vec<Running> = shared
            .servers
            .values()
            .filter(|server| server.started.load(Ordering::SeqCst) && !server.is_gone())
            .map(|server| {
                Running::of(
                    &server.definition,
                    server.in_workspace.load(Ordering::SeqCst),
                )
            })
            .collect();
        if !running.is_empty() {
            let mut now = now;
            now.extend(shared.parts.given.iter().cloned());
            let pins = shared.read_pins().await;
            for (name, leaving) in standing::no_longer_standing(&running, &now, &pins.pins()) {
                if let Some(server) = shared.servers.get(&name) {
                    server.leave(shared, leaving);
                }
            }
        }
        for server in shared.servers.values() {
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
    /// staged kill. Nothing of a server outlives it.
    pub(crate) async fn shutdown(&self) {
        self.shared.parts.cancel.cancel();
        let clients: Vec<Arc<StdioClient>> = self
            .shared
            .servers
            .values()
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
        crate::core::together(clients.iter().map(|client| client.shutdown())).await;
    }
}

impl Shared {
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

    fn tell(&self, message: String) {
        (self.parts.tell)(message);
    }
}

impl Server {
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
            self.started.store(true, Ordering::SeqCst);
            // Whether this start may have the workspace, noted now: a look
            // before it connects judges it as it will run.
            if let Some(shared) = self.shared.upgrade() {
                let in_workspace = shared.parts.own_spawner.as_ref().map_or_else(
                    || shared.parts.pins.trusted.load(Ordering::SeqCst),
                    |spawner| spawner.trusted(),
                );
                self.in_workspace.store(in_workspace, Ordering::SeqCst);
            }
            let attempt = self.attempt.fetch_add(1, Ordering::SeqCst) + 1;
            tokio::spawn(start(me, attempt));
        }
        go
    }

    /// Connects it: its process, then the protocol, by the era kept.
    async fn connect(&self, shared: &Arc<Shared>) -> Result<Arc<StdioClient>, String> {
        let definition = self.definition.clone();
        let spawner = Arc::clone(&shared.parts.spawner);
        let first = {
            let (spawner, definition) = (Arc::clone(&spawner), definition.clone());
            let cancel = CancelToken::new();
            cineris_tools::run_blocking(&cancel, move |_| spawner.spawn(&definition)).await
        };
        let pipes = match first {
            Ok(Ok(pipes)) => pipes,
            Ok(Err(failure)) => return Err(failure.to_string()),
            Err(_) => return Err("its start was abandoned".to_owned()),
        };
        let respawn: Respawn = {
            let definition = definition.clone();
            Arc::new(move || spawner.spawn(&definition))
        };
        let timer = Arc::clone(&shared.parts.timer);
        let options = shared.parts.client.clone();
        let client = match shared.parts.eras.of(&self.key) {
            Some(era) => {
                StdioClient::connect_known(era, &definition, pipes, respawn, timer, options).await
            }
            None => StdioClient::connect(&definition, pipes, respawn, timer, options).await,
        }
        .map_err(|failure| failure.to_string())?;
        if shared.parts.eras.note(&self.key, client.info().era) {
            let kept = Arc::clone(shared);
            let cancel = CancelToken::new();
            let _ = cineris_tools::run_blocking(&cancel, move |_| {
                kept.parts.eras.write(&kept.parts.pins.clock);
            })
            .await;
        }
        Ok(Arc::new(client))
    }

    /// Lists its tools and registers them, each judged against its pin, in
    /// place of what it had: unless the start numbered `attempt` is no
    /// longer its own.
    async fn list(
        &self,
        shared: &Arc<Shared>,
        client: &Arc<StdioClient>,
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
        let left: Vec<String> = admitted.left_out.iter().map(ToString::to_string).collect();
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
    fn failed(&self, shared: &Arc<Shared>, why: String, stopped: bool, attempt: u64) {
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
        let before = self.phase.send_replace(if again {
            Phase::Idle
        } else {
            Phase::Gone(told.clone())
        });
        // An older start finds it is no longer its own.
        self.attempt.fetch_add(1, Ordering::SeqCst);
        if let Phase::Ready(client) = before {
            tokio::spawn(async move { client.shutdown().await });
        }
        if let Some(registry) = shared.parts.registry.upgrade() {
            unregister(&registry, &self.definition.name);
        }
        shared.parts.held.unregistered(&self.definition.name);
        self.tools.store(0, Ordering::SeqCst);
        shared.tell(told);
        if again {
            self.begin();
        }
    }

    /// Waits until it is ready, starting it when it is down and its wait is
    /// over, up to its start's limit.
    async fn ready(&self, cancel: &CancelToken) -> Result<Arc<StdioClient>, ClientError> {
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
            answered
        })
    }
}

/// Starts `server`, the start numbered `attempt`: connects it, lists and
/// registers its tools, and watches it.
async fn start(server: Arc<Server>, attempt: u64) {
    let Some(shared) = server.shared.upgrade() else {
        return;
    };
    let cancel = shared.parts.cancel.clone();
    let Some(connected) = cancel.race(server.connect(&shared)).await else {
        return;
    };
    let client = match connected {
        Ok(client) => client,
        Err(why) => {
            server.failed(&shared, why, false, attempt);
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
            server.failed(&shared, why, false, attempt);
            false
        }
        None => false,
    };
    if !ready {
        client.shutdown().await;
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
    client: Arc<StdioClient>,
    mut changes: tokio::sync::watch::Receiver<u64>,
    mut expired: tokio::sync::watch::Receiver<u64>,
    attempt: u64,
) {
    let cancel = shared.parts.cancel.clone();
    let (mut seen, mut lapsed) = (*changes.borrow(), *expired.borrow());
    let stopped = |why: ClientError| {
        let client = Arc::clone(&client);
        tokio::spawn(async move { client.shutdown().await });
        server.failed(&shared, format!("{why}"), true, attempt);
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
