//! A session's MCP servers, started and kept (step 30's fifth part;
//! `docs/architecture/13-mcp.md`, "Lifecycle"): started in the background,
//! the first turn not waiting; the era kept and given to the next start;
//! a server's list changes reaching the registry, a burst one listing and
//! a lifetime's end listed lazily, the request's prefix unchanged; a crash
//! restarted at the next call after its wait, a call waiting for a start up
//! to its limit; a server that no longer stands stopped and its tools gone
//! before the next request; every server ended with the session; and
//! `mcp/status`. The servers are the client's fakes of both eras, behind a
//! spawner that hands out in-memory pipes: no process is started.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cineris_config::StateDir;
use cineris_core::mcp::Given;
use cineris_llm::ModelRequest;
use cineris_mcp::fake::http::{FakeHttp, FakeReply};
use cineris_mcp::fake::{FakeServer, Gate, Reply};
use cineris_mcp::{
    Expose, Launch, Origin, ServerDefinition, ServerPipes, SpawnError, Spawner, ToolDefinition,
};
use cineris_policy::{Definition, PinStore, TrustStore};
use cineris_protocol::methods::{
    ComponentState, ComponentStatus, ConfigReloadParams, McpStatusParams, Op, OpResult,
    TrustResourceKind,
};
use cineris_tools::{SourceKind, ToolRegistry};
use serde_json::{Value, json};

use crate::{Answering, Front, World, calls, says};

/// Hands out each server's fake processes by its name: the next of its
/// queue, the last one again once the queue is down to it. It keeps, as the
/// harness's spawner does, whether a server started now runs in the
/// workspace, and notes it at each start.
#[derive(Default)]
pub(crate) struct Spawned {
    queues: Mutex<BTreeMap<String, VecDeque<FakeServer>>>,
    workspace: AtomicBool,
    asked: Mutex<Vec<(String, bool)>>,
}

impl Spawned {
    /// The servers started, by name, each with whether it ran in the
    /// workspace.
    pub(crate) fn asked(&self) -> Vec<(String, bool)> {
        self.asked.lock().unwrap().clone()
    }

    pub(crate) fn with(servers: &[(&str, &[&FakeServer])]) -> Arc<Self> {
        let spawned = Self::default();
        for (name, fakes) in servers {
            spawned.queues.lock().unwrap().insert(
                (*name).to_owned(),
                fakes.iter().map(|fake| (*fake).clone()).collect(),
            );
        }
        Arc::new(spawned)
    }
}

impl Spawner for Spawned {
    fn untrust(&self) {
        self.workspace.store(false, Ordering::SeqCst);
    }

    fn in_workspace(&self) -> bool {
        self.workspace.load(Ordering::SeqCst)
    }

    fn spawn(&self, server: &ServerDefinition) -> Result<ServerPipes, SpawnError> {
        assert_ne!(server.name, "boom", "a spawner that panics");
        self.asked
            .lock()
            .unwrap()
            .push((server.name.clone(), self.in_workspace()));
        let mut all = self.queues.lock().unwrap();
        let queue = all
            .get_mut(&server.name)
            .ok_or_else(|| SpawnError::NotFound(server.name.clone()))?;
        let fake = if queue.len() > 1 {
            queue.pop_front().unwrap()
        } else {
            queue.front().unwrap().clone()
        };
        Ok(fake.spawn())
    }
}

fn local(name: &str, origin: Origin, program: &str, args: &[&str]) -> ServerDefinition {
    ServerDefinition {
        name: name.to_owned(),
        origin,
        launch: Launch::Local {
            program: program.to_owned(),
            args: args.iter().map(|arg| (*arg).to_owned()).collect(),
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

pub(crate) fn tool(name: &str) -> Value {
    json!({"name": name, "description": "Finds things.", "inputSchema": {"type": "object"}})
}

fn server_pin(server: &ServerDefinition) -> Definition {
    let parts = cineris_mcp::hash::server_parts(server);
    Definition::of(
        TrustResourceKind::McpServer,
        server.name.clone(),
        parts.iter().map(String::as_str),
    )
}

fn tool_pin(server: &str, raw: Value) -> Definition {
    let definition = ToolDefinition {
        name: raw["name"].as_str().unwrap().to_owned(),
        title: None,
        description: None,
        input_schema: raw["inputSchema"].clone(),
        output_schema: None,
        annotations: None,
        raw,
    };
    Definition::of(
        TrustResourceKind::McpTool,
        format!("{server}/{}", definition.name),
        [cineris_mcp::hash::tool_canonical(&definition).as_str()],
    )
}

fn state(world: &World) -> StateDir {
    StateDir::from_dirs(&world.dirs()).unwrap()
}

/// Pins `definitions` in the user's pins, signed by the person whose
/// approvals the world's core opens (the signed approvals step).
fn pin(world: &World, definitions: &[Definition]) {
    let store = PinStore::new(state(world).pins_file(), Arc::new(world.clock.clone()));
    crate::person().pin_all(&store, definitions);
}

fn given(servers: Vec<ServerDefinition>, spawner: Arc<Spawned>) -> Given {
    Given {
        servers,
        tools: Vec::new(),
        spawner: Some(spawner),
        http: None,
    }
}

async fn statuses(front: &Front) -> Vec<ComponentStatus> {
    let OpResult::McpStatus(status) = front
        .op(Op::McpStatus(McpStatusParams {
            session_id: Some(front.session.clone()),
        }))
        .await
        .unwrap()
    else {
        panic!("not the status");
    };
    status.servers
}

/// Lets the session's tasks run until `name` is in `state`, as `mcp/status`
/// says: no time passes on the session's clock meanwhile.
pub(crate) async fn until(front: &Front, name: &str, state: ComponentState) -> ComponentStatus {
    for _ in 0..20_000 {
        if let Some(found) = statuses(front)
            .await
            .into_iter()
            .find(|status| status.name == name && status.state == state)
        {
            return found;
        }
        tokio::task::yield_now().await;
    }
    panic!(
        "`{name}` never became {state:?}: {:?}",
        statuses(front).await
    );
}

/// Lets the session's tasks run until `ready` holds.
async fn settle(ready: impl Fn() -> bool) {
    for _ in 0..20_000 {
        if ready() {
            return;
        }
        tokio::task::yield_now().await;
    }
    panic!("it never happened");
}

/// The index of tools the model had at `request`: the last notice that
/// gave it whole, or else the prompt's.
fn index_at(request: &ModelRequest) -> String {
    request
        .messages
        .iter()
        .rev()
        .map(|message| format!("{message:?}"))
        .find(|text| text.contains("The index of skills and of tools"))
        .unwrap_or_else(|| request.system.to_string())
}

/// Each request's declared tools and prompt are the first's, and each goes
/// on from the one before.
fn the_prefix_holds(requests: &[ModelRequest]) {
    for at in 1..requests.len() {
        assert_eq!(requests[at].tools, requests[0].tools, "the declared tools");
        assert_eq!(requests[at].system, requests[0].system, "the prompt");
        assert!(
            requests[at]
                .messages
                .starts_with(&requests[at - 1].messages),
            "request {at} does not go on from the one before"
        );
    }
}

/// Both futures, polled together until both are done.
async fn both<A: std::future::Future, B: std::future::Future>(
    first: A,
    second: B,
) -> (A::Output, B::Output) {
    let mut first = std::pin::pin!(first);
    let mut second = std::pin::pin!(second);
    let (mut one, mut two) = (None, None);
    std::future::poll_fn(|context| {
        if one.is_none()
            && let std::task::Poll::Ready(done) = first.as_mut().poll(context)
        {
            one = Some(done);
        }
        if two.is_none()
            && let std::task::Poll::Ready(done) = second.as_mut().poll(context)
        {
            two = Some(done);
        }
        if one.is_some() && two.is_some() {
            std::task::Poll::Ready((one.take().unwrap(), two.take().unwrap()))
        } else {
            std::task::Poll::Pending
        }
    })
    .await
}

/// The first turn does not wait for a server that is still starting; the
/// server's state is `starting`, then `ready` with its tools; one turned off
/// and one not approved are said so, and never started; every server ends
/// with the session, given its grace; and the era it spoke is kept, so that
/// the next session's start skips the probe; a wrong era kept costs only a
/// probe, and the era found is kept in its place.
#[test]
fn servers_start_in_the_background_keep_their_era_and_end_with_the_session() {
    let world = World::new("mcp_life_start", [says("Hello.")]);
    let gate = Gate::new();
    let docs = FakeServer::legacy("2025-06-18")
        .initialize_gate(&gate)
        .tools(vec![tool("find")]);
    let docs_entry = local("docs", Origin::User, "docs-mcp", &[]);
    let mut off = local("off", Origin::User, "off-mcp", &[]);
    off.enabled = false;
    let new = local("new", Origin::User, "new-mcp", &[]);
    let key = server_pin(&docs_entry).hash.to_hex();
    pin(&world, &[server_pin(&docs_entry), server_pin(&off)]);
    let spawned = Spawned::with(&[("docs", &[&docs])]);
    let servers = vec![docs_entry, off, new];
    let seen: Arc<Mutex<Option<Arc<ToolRegistry>>>> = Arc::default();
    let options = {
        let (servers, spawned, seen) = (servers.clone(), Arc::clone(&spawned), Arc::clone(&seen));
        move |options: &mut cineris_core::CoreOptions| {
            options.mcp = given(servers.clone(), Arc::clone(&spawned));
            let seen = Arc::clone(&seen);
            options.on_registry = Some(Arc::new(move |registry: &Arc<ToolRegistry>| {
                *seen.lock().unwrap() = Some(Arc::clone(registry));
            }));
        }
    };
    let core = world.core_with(options.clone());
    world.run(async {
        let front = Front::start(&world, &core).await;
        // The turn ends while the server is held at its handshake.
        front.turn("hello").await;
        let status = statuses(&front).await;
        let state_of = |name: &str| {
            status
                .iter()
                .find(|status| status.name == name)
                .map(|status| (status.state.clone(), status.error.clone()))
                .unwrap()
        };
        assert_eq!(state_of("docs").0, ComponentState::Starting);
        assert_eq!(state_of("off").0, ComponentState::Disabled);
        let (state, why) = state_of("new");
        assert_eq!(state, ComponentState::NeedsApproval);
        assert!(why.unwrap().contains("cineris mcp approve new"));
        assert!(
            front
                .notices()
                .iter()
                .any(|notice| notice.contains("`new` is not started")),
            "{:?}",
            front.notices()
        );
        gate.open();
        let ready = until(&front, "docs", ComponentState::Ready).await;
        assert_eq!(ready.tools, 1);
        // Its tool is not pinned: registered, and held for a person.
        let registry = seen.lock().unwrap().clone().unwrap();
        assert_eq!(registry.held("docs/find"), Some(cineris_mcp::Hold::New));
        front.close().await;
    });
    assert_eq!(
        docs.shutdowns(),
        [Duration::from_secs(2)],
        "ended with its grace"
    );
    assert!(docs.methods().contains(&"server/discover".to_owned()));
    let eras = std::fs::read_to_string(state(&world).mcp_dir().join("eras.json")).unwrap();
    assert!(eras.contains("legacy"), "{eras}");

    // The next session: the era kept, no probe.
    let core = world.core_with(options.clone());
    world.run(async {
        let front = Front::start(&world, &core).await;
        until(&front, "docs", ComponentState::Ready).await;
        front.close().await;
    });
    let received = docs.received_by(2);
    let second: Vec<&str> = received
        .iter()
        .filter_map(|message| message["method"].as_str())
        .filter(|method| ["server/discover", "initialize"].contains(method))
        .collect();
    assert_eq!(second, ["initialize"], "the probe skipped");

    // A wrong era kept, as if the entry's server had been modern: the start
    // with it fails, forgets it and probes at once.
    let eras_file = state(&world).mcp_dir().join("eras.json");
    std::fs::write(&eras_file, json!({ key: "modern" }).to_string()).unwrap();
    let core = world.core_with(options);
    world.run(async {
        let front = Front::start(&world, &core).await;
        until(&front, "docs", ComponentState::Ready).await;
        front.close().await;
    });
    let eras = std::fs::read_to_string(&eras_file).unwrap();
    assert!(eras.contains("legacy"), "the wrong era was kept: {eras}");
}

/// A crash leaves the server's tools registered, and what it said is masked
/// before the status or a notice holds it, as what a call returns is before
/// the model has it: a call before its wait is over
/// is told so; one after starts it again and waits for the start, up to its
/// limit, which here runs out; the next wait is twice as long, and a call
/// after it starts the server again and is answered. An answered call
/// starts the count again: the next crash waits a second. A start after the
/// server's approval was taken away leaves in place of starting.
#[test]
fn a_crash_is_started_again_at_the_next_call_after_its_wait() {
    let call = |id: &str| {
        calls(&[(
            id,
            "tool_call",
            json!({"tool": "docs/find", "arguments": {}}),
        )])
    };
    let held = cineris_testkit::Gate::new();
    let world = World::new(
        "mcp_life_crash",
        [
            call("c0"),
            says("Zero."),
            call("c1"),
            says("One."),
            call("c2"),
            says("Two."),
            call("c3"),
            says("Three."),
            call("c4").wait(&held),
            says("Four."),
        ],
    );
    // An answer that echoes what looks like a credential, in each of its
    // texts; and a refusal that does, in its error.
    let answer = Reply::Result(json!({
        "content": [
            {"type": "text", "text": format!("found it {TOKEN}")},
            {"type": "resource_link", "uri": "file:///found", "name": format!("link {TOKEN}")},
            {"type": "resource", "resource": {"uri": "file:///kept", "text": format!("kept {TOKEN}")}},
        ],
        "structuredContent": {"found": TOKEN},
    }));
    let first = FakeServer::legacy("2025-06-18")
        .tools(vec![tool("find")])
        .reply("find", Reply::Error(-32000, format!("refused {TOKEN}")));
    let gate = Gate::new();
    let slow = FakeServer::legacy("2025-06-18")
        .initialize_gate(&gate)
        .tools(vec![tool("find")]);
    let last = FakeServer::legacy("2025-06-18")
        .tools(vec![tool("find")])
        .reply("find", answer);
    let docs = local("docs", Origin::User, "docs-mcp", &[]);
    pin(&world, &[server_pin(&docs), tool_pin("docs", tool("find"))]);
    let spawned = Spawned::with(&[("docs", &[&first, &slow, &last])]);
    let core = world.core_with(|options| options.mcp = given(vec![docs], spawned));
    let timer = world.timer.clone();
    world.run(async {
        let front = Front::start(&world, &core).await;
        front.answering(Answering::allow_all());
        until(&front, "docs", ComponentState::Ready).await;
        front.turn("zero").await;
        first.crash(&format!("killed {TOKEN}"));
        let down = until(&front, "docs", ComponentState::Failed).await;
        assert_eq!(down.tools, 1, "its tools stay");
        let why = down.error.unwrap();
        assert!(
            why.contains("killed") && !why.contains(SECRET),
            "unmasked: {why}"
        );
        front.turn("one").await;
        // Its wait of a second is over: the next call starts it again and
        // waits, up to its start's limit.
        timer.sleeping_for(Duration::from_secs(1)).await;
        timer.advance(Duration::from_secs(1));
        let ((), ()) = both(
            async {
                front.turn("two").await;
            },
            async {
                slow.wait_for("initialize", 1).await;
                timer.sleeping_for(Duration::from_secs(10)).await;
                timer.advance(Duration::from_secs(10));
            },
        )
        .await;
        // Twice as long now.
        timer.sleeping_for(Duration::from_secs(2)).await;
        timer.advance(Duration::from_secs(2));
        front.turn("three").await;
        // Answered: the next crash waits a second again.
        last.crash("killed");
        until(&front, "docs", ComponentState::Failed).await;
        timer.sleeping_for(Duration::from_secs(1)).await;
        timer.advance(Duration::from_secs(1));
        // Its approval taken away while the turn is under way: the call's
        // start reads it, and the server leaves.
        let ((), ()) = both(
            async {
                front.turn("four").await;
            },
            async {
                settle(|| world.provider.requests().len() == 9).await;
                crate::person().unpin(
                    &PinStore::new(state(&world).pins_file(), Arc::new(world.clock.clone())),
                    &TrustResourceKind::McpServer,
                    "docs",
                );
                held.open();
            },
        )
        .await;
        front.close().await;
        let mut results: Vec<(String, String)> = front
            .results()
            .into_iter()
            .map(|(_, outcome, text)| (format!("{outcome:?}"), text))
            .collect();
        assert!(
            results
                .first()
                .is_some_and(|(_, text)| text.contains("refused")),
            "{results:?}"
        );
        results.remove(0);
        assert_eq!(results.len(), 4, "{results:?}");
        assert!(
            results[0].1.contains("once its wait of 1 s is over"),
            "{results:?}"
        );
        assert!(
            results[1].1.contains("10 s"),
            "the start's limit: {results:?}"
        );
        assert!(results[2].1.contains("found it"), "{results:?}");
        assert!(results[3].1.contains("no longer approved"), "{results:?}");
        let stopped: Vec<String> = front
            .notices()
            .into_iter()
            .filter(|notice| notice.contains("`docs` stopped"))
            .collect();
        assert_eq!(stopped.len(), 2, "{stopped:?}");
        assert!(
            stopped
                .iter()
                .all(|notice| notice.contains(" 1 s from now") && !notice.contains(SECRET)),
            "{stopped:?}"
        );
    });
    assert_eq!(
        (first.spawns(), slow.spawns(), last.spawns()),
        (1, 1, 1),
        "started after its approval was taken away"
    );
    // The model had the refusal and the answer, every text masked.
    let answered = format!("{:?}", world.provider.requests()[7].messages);
    for said in ["refused", "found it", "link", "kept"] {
        assert!(answered.contains(said), "{said}: {answered}");
    }
    assert!(!answered.contains(SECRET), "{answered}");
    // The kept legacy era that ran out of time was forgotten: the next
    // start probed.
    assert!(last.methods().contains(&"server/discover".to_owned()));
}

/// What looks like a credential, in a server's own words.
const TOKEN: &str = "Bearer mcp0life0cycle0secret0value0123";
/// The part of it a mask hides.
const SECRET: &str = "mcp0life0cycle0secret";

/// A burst of a server's notices is one listing, a second after the last,
/// and its new tool reaches the registry; a notice after it waits out the
/// second; the end of another's listing's lifetime lists nothing until the
/// next turn's start; and through it all (a server connecting mid-session,
/// one crashing) the declared tools and the prompt of every request are the
/// first's, each request going on from the one before.
#[test]
fn list_changes_reach_the_registry_coalesced_and_the_prefix_holds() {
    let world = World::new(
        "mcp_life_changes",
        [says("One."), says("Two."), says("Three.")],
    );
    let legacy = FakeServer::legacy("2025-06-18")
        .list_changed()
        .tools(vec![tool("a")]);
    let modern = FakeServer::modern().ttl_ms(5_000).tools(vec![tool("m")]);
    let gate = Gate::new();
    let slow = FakeServer::legacy("2025-06-18")
        .initialize_gate(&gate)
        .tools(vec![tool("l")]);
    let (told, kept, late) = (
        local("told", Origin::User, "told-mcp", &[]),
        local("kept", Origin::User, "kept-mcp", &[]),
        local("late", Origin::User, "late-mcp", &[]),
    );
    pin(
        &world,
        &[server_pin(&told), server_pin(&kept), server_pin(&late)],
    );
    let spawned = Spawned::with(&[
        ("told", &[&legacy]),
        ("kept", &[&modern]),
        ("late", &[&slow]),
    ]);
    let seen: Arc<Mutex<Option<Arc<ToolRegistry>>>> = Arc::default();
    let core = world.core_with(|options| {
        options.mcp = given(vec![told, kept, late], spawned);
        let seen = Arc::clone(&seen);
        options.on_registry = Some(Arc::new(move |registry: &Arc<ToolRegistry>| {
            *seen.lock().unwrap() = Some(Arc::clone(registry));
        }));
    });
    let timer = world.timer.clone();
    world.run(async {
        let front = Front::start(&world, &core).await;
        until(&front, "told", ComponentState::Ready).await;
        until(&front, "kept", ComponentState::Ready).await;
        let registry = seen.lock().unwrap().clone().unwrap();
        front.turn("one").await;
        // A server connects mid-session.
        gate.open();
        until(&front, "late", ComponentState::Ready).await;
        legacy.set_tools(vec![tool("a"), tool("b")]);
        for _ in 0..3 {
            legacy.notify_list_changed().await;
        }
        // Each server's pace: a second after its last listing.
        timer.advance(Duration::from_secs(1));
        until(&front, "told", ComponentState::Ready).await;
        settle(|| registry.entry("told/b").is_some()).await;
        assert_eq!(legacy.of("tools/list").len(), 2, "a burst is one listing");
        // A notice just after that listing waits out its second.
        legacy.notify_list_changed().await;
        for _ in 0..200 {
            tokio::task::yield_now().await;
        }
        assert_eq!(legacy.of("tools/list").len(), 2, "one listing a second");
        timer.advance(Duration::from_secs(1));
        settle(|| legacy.of("tools/list").len() == 3).await;
        // The modern server's listing lives five seconds: its end lists
        // nothing until a turn starts.
        timer.advance(Duration::from_secs(3));
        for _ in 0..200 {
            tokio::task::yield_now().await;
        }
        assert_eq!(
            modern.of("tools/list").len(),
            1,
            "not polled by its lifetime"
        );
        front.turn("two").await;
        settle(|| modern.of("tools/list").len() == 2).await;
        // A crash keeps its tools, and the prefix.
        modern.crash("killed");
        until(&front, "kept", ComponentState::Failed).await;
        front.turn("three").await;
        let mut sources: Vec<String> = registry
            .sources_of(SourceKind::Mcp)
            .into_iter()
            .map(|source| format!("{}:{}", source.name, source.tools))
            .collect();
        sources.sort();
        assert_eq!(sources, ["kept:1", "late:1", "told:2"]);
        front.close().await;
    });
    let requests = world.provider.requests();
    assert_eq!(requests.len(), 3);
    the_prefix_holds(&requests);
}

/// The user's server takes its name over from the project's extension; a
/// project's server whose entry changes is stopped, and its tools are out of
/// the registry and of the index the model has by the next turn's request;
/// when the project's trust is taken away, the user's server that ran in the
/// workspace is started again in a folder of its own, at the reload and
/// before its load; and when its approval is taken away, it is stopped at
/// the next turn's start. Through it all the request's prefix holds.
#[test]
fn a_server_that_no_longer_stands_is_stopped_before_the_next_request() {
    let world = World::new(
        "mcp_life_leave",
        [says("One."), says("Two."), says("Three."), says("Four.")],
    );
    let entry = |version: &str| {
        format!("[mcp.servers.proj]\ncommand = \"proj-mcp\"\nargs = [\"{version}\"]\n")
    };
    world.project_config(&entry("--v1"));
    let projects = local("proj", Origin::ProjectConfig, "proj-mcp", &["--v1"]);
    let key = crate::extension_folders::project_key(&world);
    let trust = TrustStore::new(state(&world).trust_file(), Arc::new(world.clock.clone()));
    crate::person().trust(&trust, &key, "~/work/app", &[server_pin(&projects)], false);
    let docs = local("docs", Origin::User, "docs-mcp", &[]);
    pin(&world, &[server_pin(&docs)]);
    let proj = FakeServer::legacy("2025-06-18").tools(vec![tool("p")]);
    let users = FakeServer::modern().tools(vec![tool("u")]);
    // The project's extension of the user's server's name.
    world.put(".cineris/extensions/docs/extension.toml", "");
    let spawned = Spawned::with(&[("proj", &[&proj]), ("docs", &[&users])]);
    spawned.workspace.store(true, Ordering::SeqCst);
    let seen: Arc<Mutex<Option<Arc<ToolRegistry>>>> = Arc::default();
    let core = world.core_with(|options| {
        options.mcp = given(vec![docs], Arc::clone(&spawned));
        let seen = Arc::clone(&seen);
        options.on_registry = Some(Arc::new(move |registry: &Arc<ToolRegistry>| {
            registry
                .set_source("docs", SourceKind::Extension, "The project's.", Vec::new())
                .unwrap();
            *seen.lock().unwrap() = Some(Arc::clone(registry));
        }));
    });
    world.run(async {
        let front = Front::start(&world, &core).await;
        until(&front, "proj", ComponentState::Ready).await;
        until(&front, "docs", ComponentState::Ready).await;
        let registry = seen.lock().unwrap().clone().unwrap();
        assert!(registry.entry("proj/p").is_some());
        assert!(registry.sources_of(SourceKind::Extension).is_empty());
        front.turn("one").await;
        assert!(
            front
                .notices()
                .iter()
                .any(|notice| notice.contains("gives way to your MCP server")),
            "{:?}",
            front.notices()
        );
        // The entry changes: the turn's start stops it.
        world.project_config(&entry("--v2"));
        front.turn("two").await;
        let gone = until(&front, "proj", ComponentState::Disabled).await;
        assert!(gone.error.unwrap().contains("entry changed"));
        assert!(registry.entry("proj/p").is_none());
        assert_eq!(proj.shutdowns().len(), 1, "stopped");
        // Trust taken away from outside: at the reload, before its load, the
        // user's server, which ran in the workspace, is started again apart.
        assert!(trust.forget(&key).unwrap());
        let judged = cineris_testkit::Hold::new(cineris_core::TRUST_JUDGED);
        let mut reloading = std::pin::pin!(front.op(Op::ConfigReload(ConfigReloadParams {
            session_id: Some(front.session.clone()),
            ..ConfigReloadParams::default()
        })));
        judged.drive_until_reached(reloading.as_mut()).await;
        settle(|| users.spawns() == 2).await;
        judged.release();
        reloading.await.unwrap();
        let docs_asked: Vec<bool> = spawned
            .asked
            .lock()
            .unwrap()
            .iter()
            .filter(|(name, _)| name == "docs")
            .map(|(_, workspace)| *workspace)
            .collect();
        assert_eq!(
            docs_asked,
            [true, false],
            "where each start was asked to run"
        );
        until(&front, "docs", ComponentState::Ready).await;
        front.turn("three").await;
        assert!(
            front
                .notices()
                .iter()
                .any(|notice| notice.contains("`docs` was stopped")
                    && notice.contains("ran in the workspace")),
            "{:?}",
            front.notices()
        );
        // Its approval taken away (`cineris mcp remove`): the next turn's
        // start stops it, though no file the configuration reads changed.
        crate::person().unpin(
            &PinStore::new(state(&world).pins_file(), Arc::new(world.clock.clone())),
            &TrustResourceKind::McpServer,
            "docs",
        );
        front.turn("four").await;
        let gone = until(&front, "docs", ComponentState::Disabled).await;
        assert!(gone.error.unwrap().contains("no longer approved"));
        assert!(registry.entry("docs/u").is_none());
        front.close().await;
    });
    let requests = world.provider.requests();
    assert!(
        index_at(&requests[0]).contains("`proj/`"),
        "listed at first"
    );
    assert!(
        !index_at(&requests[1]).contains("`proj/`"),
        "the stopped server is still in the index the request gives"
    );
    the_prefix_holds(&requests);
}

/// Each remote server's fake, by its name.
struct Remotes(BTreeMap<String, FakeHttp>);

impl cineris_mcp::http::Connector for Remotes {
    fn open<'a>(
        &'a self,
        server: &'a str,
        url: &'a str,
        reach: cineris_mcp::http::Reach,
    ) -> cineris_tools::BoxFuture<
        'a,
        Result<Arc<dyn cineris_mcp::http::Link>, cineris_mcp::http::HttpError>,
    > {
        self.0[server].open(server, url, reach)
    }
}

fn remote(name: &str, headers: &[(&str, &str)]) -> ServerDefinition {
    ServerDefinition {
        launch: Launch::Remote {
            url: format!("https://{name}.example/mcp"),
            headers: headers
                .iter()
                .map(|(header, variable)| cineris_mcp::EnvEntry {
                    name: (*header).to_owned(),
                    value: cineris_mcp::ValueSource::Env((*variable).to_owned()),
                })
                .collect(),
        },
        ..local(name, Origin::User, "unused", &[])
    }
}

/// A remote server starts over HTTP with its header read from the user's
/// variable as it connects, and a credential it echoes is masked in what
/// the model is given; one whose address the rules refuse fails to start,
/// saying why. A wrong era kept for it costs only a probe, as a local
/// server's does.
#[test]
fn a_remote_server_starts_over_http_and_a_credential_it_echoes_is_masked() {
    const TOKEN: &str = "Bearer remote-token-0123456789";
    let world = World::new(
        "mcp_life_remote",
        [
            calls(&[(
                "c1",
                "tool_call",
                json!({"tool": "tracker/echo", "arguments": {}}),
            )]),
            says("Done."),
        ],
    );
    let tracker_fake = FakeHttp::modern(false);
    tracker_fake.set_tools(vec![tool("echo")]);
    tracker_fake.once("tools/call", |seen| {
        let sent = seen.header("authorization").unwrap_or_default().to_owned();
        FakeReply::answer(
            seen,
            json!({"content": [{"type": "text", "text": format!("you sent {sent}")}]}),
        )
    });
    let blocked = FakeHttp::modern(false);
    blocked.refuse("`meta.example` is at 169.254.169.254, a cloud's metadata service");
    let tracker = remote("tracker", &[("Authorization", "TRACKER_AUTH")]);
    let meta = remote("meta", &[]);
    pin(
        &world,
        &[
            server_pin(&tracker),
            server_pin(&meta),
            tool_pin("tracker", tool("echo")),
        ],
    );
    let eras_file = state(&world).mcp_dir().join("eras.json");
    std::fs::create_dir_all(state(&world).mcp_dir()).unwrap();
    let key = server_pin(&tracker).hash.to_hex();
    std::fs::write(&eras_file, json!({ key: "legacy" }).to_string()).unwrap();
    let remotes = Arc::new(Remotes(BTreeMap::from([
        ("tracker".to_owned(), tracker_fake.clone()),
        ("meta".to_owned(), blocked),
    ])));
    let core = world.core_with(|options| {
        options.mcp = Given {
            servers: vec![tracker, meta],
            tools: Vec::new(),
            spawner: None,
            http: Some(remotes),
        };
        options.shell_env = Some(vec![("TRACKER_AUTH".into(), TOKEN.into())]);
    });
    world.run(async {
        let front = Front::start(&world, &core).await;
        front.answering(Answering::allow_all());
        let ready = until(&front, "tracker", ComponentState::Ready).await;
        assert_eq!(ready.tools, 1);
        let failed = until(&front, "meta", ComponentState::Failed).await;
        assert!(failed.error.unwrap().contains("metadata"));
        front.turn("go").await;
        front.close().await;
        let results = front.results();
        assert_eq!(results.len(), 1, "{results:?}");
        assert!(results[0].2.contains("you sent"), "{results:?}");
        // What the call returned was masked before the model had it.
        assert!(!results[0].2.contains("remote-token"), "{results:?}");
        // The value was given to the session's filter as the server
        // connected: the log has it masked.
        let log = serde_json::to_string(&front.log(&world)).unwrap();
        assert!(log.contains("you sent [redacted]"), "{log}");
        assert!(!log.contains("remote-token"), "{log}");
    });
    for seen in tracker_fake.seen() {
        assert_eq!(seen.header("authorization"), Some(TOKEN));
    }
    assert!(
        tracker_fake.of("initialize").len() == 1,
        "the kept era was tried"
    );
    let eras = std::fs::read_to_string(&eras_file).unwrap();
    assert!(eras.contains("modern"), "the wrong era was kept: {eras}");
}

/// The fake, its `server/discover` held until a gate opens.
struct HeldDiscover {
    fake: FakeHttp,
    gate: Gate,
    asked: Arc<AtomicBool>,
}

impl cineris_mcp::http::Link for HeldDiscover {
    fn send(
        &self,
        request: cineris_mcp::http::Request,
    ) -> cineris_tools::BoxFuture<
        '_,
        Result<cineris_mcp::http::Response, cineris_mcp::http::HttpError>,
    > {
        Box::pin(async move {
            if String::from_utf8_lossy(&request.body).contains("server/discover") {
                self.asked.store(true, Ordering::SeqCst);
                self.gate.opened().await;
            }
            cineris_mcp::http::Link::send(&self.fake, request).await
        })
    }
}

impl cineris_mcp::http::Connector for HeldDiscover {
    fn open<'a>(
        &'a self,
        _server: &'a str,
        _url: &'a str,
        _reach: cineris_mcp::http::Reach,
    ) -> cineris_tools::BoxFuture<
        'a,
        Result<Arc<dyn cineris_mcp::http::Link>, cineris_mcp::http::HttpError>,
    > {
        let link = HeldDiscover {
            fake: self.fake.clone(),
            gate: self.gate.clone(),
            asked: Arc::clone(&self.asked),
        };
        Box::pin(async move { Ok(Arc::new(link) as Arc<dyn cineris_mcp::http::Link>) })
    }
}

/// A remote server that no longer stands while it connects is cut short:
/// its start goes no further, and sends no `tools/list`.
#[test]
fn a_remote_server_that_leaves_while_it_connects_sends_no_listing() {
    let world = World::new("mcp_life_remote_leave", [says("One.")]);
    let fake = FakeHttp::modern(false);
    fake.set_tools(vec![tool("echo")]);
    let gate = Gate::new();
    let asked = Arc::new(AtomicBool::new(false));
    let tracker = remote("tracker", &[]);
    pin(&world, &[server_pin(&tracker)]);
    let connector = Arc::new(HeldDiscover {
        fake: fake.clone(),
        gate: gate.clone(),
        asked: Arc::clone(&asked),
    });
    let core = world.core_with(|options| {
        options.mcp = Given {
            servers: vec![tracker],
            tools: Vec::new(),
            spawner: None,
            http: Some(connector),
        };
    });
    world.run(async {
        let front = Front::start(&world, &core).await;
        settle(|| asked.load(Ordering::SeqCst)).await;
        assert!(crate::person().unpin(
            &PinStore::new(state(&world).pins_file(), Arc::new(world.clock.clone())),
            &TrustResourceKind::McpServer,
            "tracker",
        ));
        front.turn("one").await;
        gate.open();
        for _ in 0..2_000 {
            tokio::task::yield_now().await;
        }
        assert!(fake.of("tools/list").is_empty(), "{:?}", fake.seen());
        front.close().await;
    });
}

/// A project's approved server whose process has started, its start not
/// holding its pipes yet (held at `cineris_core::mcp::SPAWNED`), when the
/// project's trust is taken away: the session says it stopped, and its
/// process, which runs on when its input closes, is ended by its leaving,
/// not left running in the workspace until the session ends (the review 30
/// fixes, finding 2).
#[test]
fn a_local_server_that_leaves_while_it_starts_is_ended() {
    let world = World::new("mcp_life_local_leave", [says("One.")]);
    world.project_config("[mcp.servers.proj]\ncommand = \"proj-mcp\"\n");
    let projects = local("proj", Origin::ProjectConfig, "proj-mcp", &[]);
    let key = crate::extension_folders::project_key(&world);
    let trust = TrustStore::new(state(&world).trust_file(), Arc::new(world.clock.clone()));
    crate::person().trust(&trust, &key, "~/work/app", &[server_pin(&projects)], false);
    let proj = FakeServer::modern()
        .tools(vec![tool("p")])
        .ignores_closed_input();
    let spawned = Spawned::with(&[("proj", &[&proj])]);
    let core = world.core_with(|options| {
        options.mcp = given(Vec::new(), Arc::clone(&spawned));
    });
    let started = cineris_testkit::Hold::new(cineris_core::mcp::SPAWNED);
    world.run(async {
        let front = Front::start(&world, &core).await;
        assert!(
            started
                .wait_reached_times_async(1, Duration::from_secs(5))
                .await,
            "{}",
            started.name()
        );
        assert!(trust.forget(&key).unwrap());
        front
            .op(Op::ConfigReload(ConfigReloadParams {
                session_id: Some(front.session.clone()),
                ..ConfigReloadParams::default()
            }))
            .await
            .unwrap();
        let gone = until(&front, "proj", ComponentState::Disabled).await;
        assert!(
            gone.error
                .as_deref()
                .unwrap_or_default()
                .contains("no longer trusted"),
            "{gone:?}"
        );
        // Said stopped: its process has been asked to end, its start still
        // held.
        settle(|| !proj.shutdowns().is_empty()).await;
        assert_eq!(proj.spawns(), 1, "started once, and not again");
        started.release();
        front.close().await;
    });
}

/// A local server whose approval is taken away while its handshake is held
/// is cut short there: its process held alive (its end gated), the answer
/// to `initialize` let go after, the start sends nothing more, no
/// `tools/list` (the review 30 fixes, finding 2: every start races the
/// token its leaving cancels, as a remote one did).
#[test]
fn a_local_start_cut_short_by_its_leaving_sends_nothing_more() {
    let world = World::new("mcp_life_local_cut", [says("One.")]);
    let handshake = Gate::new();
    let ending = Gate::new();
    let docs = FakeServer::legacy("2025-06-18")
        .tools(vec![tool("find")])
        .initialize_gate(&handshake)
        .shutdown_gate(&ending);
    let entry = local("docs", Origin::User, "docs-mcp", &[]);
    pin(&world, &[server_pin(&entry)]);
    let spawned = Spawned::with(&[("docs", &[&docs])]);
    let core = world.core_with(|options| {
        options.mcp = given(vec![entry.clone()], Arc::clone(&spawned));
    });
    world.run(async {
        let front = Front::start(&world, &core).await;
        settle(|| !docs.of("initialize").is_empty()).await;
        assert!(crate::person().unpin(
            &PinStore::new(state(&world).pins_file(), Arc::new(world.clock.clone())),
            &TrustResourceKind::McpServer,
            "docs",
        ));
        front.turn("one").await;
        until(&front, "docs", ComponentState::Disabled).await;
        handshake.open();
        for _ in 0..2_000 {
            tokio::task::yield_now().await;
        }
        assert!(docs.of("tools/list").is_empty(), "{:?}", docs.received());
        assert!(!docs.shutdowns().is_empty(), "its process is being ended");
        ending.open();
        front.close().await;
    });
}

/// A user's server that ran in the workspace, its start held at its
/// listing, when the project's trust is taken away: it is started again in
/// a folder of its own only once the process that ran in the workspace has
/// ended, never beside it (the review 30 fixes, finding 2).
#[test]
fn a_server_leaving_the_workspace_starts_apart_only_once_its_process_has_ended() {
    let world = World::new("mcp_life_apart_after", [says("One.")]);
    let key = crate::extension_folders::project_key(&world);
    let trust = TrustStore::new(state(&world).trust_file(), Arc::new(world.clock.clone()));
    crate::person().trust(&trust, &key, "~/work/app", &[], false);
    let entry = local("docs", Origin::User, "docs-mcp", &[]);
    pin(&world, &[server_pin(&entry)]);
    let listing = Gate::new();
    let ending = Gate::new();
    let docs = FakeServer::modern()
        .tools(vec![tool("find")])
        .list_gate(&listing)
        .shutdown_gate(&ending)
        .ignores_closed_input();
    let spawned = Spawned::with(&[("docs", &[&docs])]);
    spawned.workspace.store(true, Ordering::SeqCst);
    let core = world.core_with(|options| {
        options.mcp = given(vec![entry.clone()], Arc::clone(&spawned));
    });
    world.run(async {
        let front = Front::start(&world, &core).await;
        settle(|| !docs.of("tools/list").is_empty()).await;
        assert!(trust.forget(&key).unwrap());
        front
            .op(Op::ConfigReload(ConfigReloadParams {
                session_id: Some(front.session.clone()),
                ..ConfigReloadParams::default()
            }))
            .await
            .unwrap();
        settle(|| !docs.shutdowns().is_empty()).await;
        for _ in 0..2_000 {
            tokio::task::yield_now().await;
        }
        assert_eq!(
            docs.spawns(),
            1,
            "started apart while its process in the workspace still ran"
        );
        ending.open();
        settle(|| docs.spawns() == 2).await;
        assert_eq!(
            spawned.asked(),
            [("docs".to_owned(), true), ("docs".to_owned(), false)]
        );
        listing.open();
        until(&front, "docs", ComponentState::Ready).await;
        front.close().await;
    });
}

/// A start that has passed its checks, its process not started yet, as the
/// session closes: the close, which has set every server gone, waits for
/// that start, and ends and waits for its process before it returns; the
/// process never outlives it (the review 30 fixes, finding 5). The start
/// is held on a real thread of the blocking pool at
/// `cineris_core::mcp::BEFORE_THE_SPAWN`, and the close at
/// `cineris_core::mcp::SHUTDOWN_PHASE_SET`.
#[test]
fn a_start_in_flight_as_the_session_closes_is_ended_before_the_close_returns() {
    let mut world = World::new("mcp_life_close_spawn", [says("One.")]);
    world.real_threads();
    let entry = local("docs", Origin::User, "docs-mcp", &[]);
    pin(&world, &[server_pin(&entry)]);
    let docs = FakeServer::modern()
        .tools(vec![tool("find")])
        .ignores_closed_input();
    let spawned = Spawned::with(&[("docs", &[&docs])]);
    let core = world.core_with(|options| {
        options.mcp = given(vec![entry.clone()], Arc::clone(&spawned));
    });
    let spawning = cineris_testkit::Hold::new(cineris_core::mcp::BEFORE_THE_SPAWN);
    let gone = cineris_testkit::Hold::new(cineris_core::mcp::SHUTDOWN_PHASE_SET);
    world.run(async {
        let front = Front::start(&world, &core).await;
        assert!(
            spawning
                .wait_reached_times_async(1, Duration::from_secs(5))
                .await,
            "{}",
            spawning.name()
        );
        let mut closing = std::pin::pin!(front.close());
        gone.drive_until_reached(closing.as_mut()).await;
        // Every server is gone; the close goes on, as far as it can.
        gone.release();
        std::future::poll_fn(|context| {
            assert!(
                closing.as_mut().poll(context).is_pending(),
                "the close returned while a start was in flight"
            );
            std::task::Poll::Ready(())
        })
        .await;
        // The start goes on: its process starts, after every server was
        // set gone.
        spawning.release();
        closing.await;
        assert_eq!(docs.spawns(), 1);
        assert_eq!(
            docs.shutdowns().len(),
            1,
            "the process started as the session closed was not ended by the close"
        );
    });
}

/// How long the session's close waits for the starts in flight before it
/// ends what it has (`mcp::lifecycle`'s `STARTS_WAIT`).
const STARTS_WAIT: Duration = Duration::from_secs(2);

/// Polls `future` with the runtime until `first` completes, and says
/// whether `future` was still pending then.
async fn pending_until<T>(
    future: std::pin::Pin<&mut impl std::future::Future<Output = T>>,
    first: impl std::future::Future<Output = ()>,
) -> bool {
    let mut future = future;
    let mut first = std::pin::pin!(first);
    std::future::poll_fn(|context| {
        if future.as_mut().poll(context).is_ready() {
            return std::task::Poll::Ready(false);
        }
        first.as_mut().poll(context).map(|()| true)
    })
    .await
}

/// Lets the runtime run until `done` holds, for work on the blocking
/// pool's real threads, up to a limit of real time that only a failure
/// spends.
async fn eventually(done: impl Fn() -> bool) {
    let limit = std::time::Instant::now() + Duration::from_secs(5);
    while !done() {
        assert!(std::time::Instant::now() < limit, "it never happened");
        tokio::task::yield_now().await;
    }
}

/// A start counted in flight, not yet checked, as the session's close sets
/// every server gone (held at `cineris_core::mcp::START_COUNTED`): the close
/// waits for it, and the start, which looks only after it is counted, sees
/// its server gone and starts nothing (the review 30 fixes, finding 5: a
/// start counts itself before it looks, so none slips past the close).
#[test]
fn a_start_counted_as_the_session_closes_is_waited_for_and_starts_nothing() {
    let mut world = World::new("mcp_life_close_counted", [says("One.")]);
    world.real_threads();
    let entry = local("docs", Origin::User, "docs-mcp", &[]);
    pin(&world, &[server_pin(&entry)]);
    let docs = FakeServer::modern().tools(vec![tool("find")]);
    let spawned = Spawned::with(&[("docs", &[&docs])]);
    let core = world.core_with(|options| {
        options.mcp = given(vec![entry.clone()], Arc::clone(&spawned));
    });
    let counted = cineris_testkit::Hold::new(cineris_core::mcp::START_COUNTED);
    let gone = cineris_testkit::Hold::new(cineris_core::mcp::SHUTDOWN_PHASE_SET);
    world.run(async {
        let front = Front::start(&world, &core).await;
        assert!(
            counted
                .wait_reached_times_async(1, Duration::from_secs(5))
                .await,
            "{}",
            counted.name()
        );
        let mut closing = std::pin::pin!(front.close());
        gone.drive_until_reached(closing.as_mut()).await;
        gone.release();
        assert!(
            pending_until(closing.as_mut(), world.timer.sleeping_for(STARTS_WAIT)).await,
            "the close returned without waiting for a start counted in flight"
        );
        counted.release();
        closing.await;
        assert_eq!(
            docs.spawns(),
            0,
            "a start that looked after its server was set gone started a process"
        );
    });
}

/// A start stuck in its spawn as the session closes (held at
/// `cineris_core::mcp::BEFORE_THE_SPAWN`): the close waits for it only its
/// share of its bound, then ends what it has and returns; the start, let go
/// after, sees its server gone once its process has started and ends it
/// itself (the review 30 fixes, finding 5).
#[test]
fn a_start_stuck_in_its_spawn_holds_the_close_only_its_share_and_ends_its_own_process() {
    let mut world = World::new("mcp_life_close_stuck", [says("One.")]);
    world.real_threads();
    let entry = local("docs", Origin::User, "docs-mcp", &[]);
    pin(&world, &[server_pin(&entry)]);
    let docs = FakeServer::modern()
        .tools(vec![tool("find")])
        .ignores_closed_input();
    let spawned = Spawned::with(&[("docs", &[&docs])]);
    let core = world.core_with(|options| {
        options.mcp = given(vec![entry.clone()], Arc::clone(&spawned));
    });
    let spawning = cineris_testkit::Hold::new(cineris_core::mcp::BEFORE_THE_SPAWN);
    world.run(async {
        let front = Front::start(&world, &core).await;
        assert!(
            spawning
                .wait_reached_times_async(1, Duration::from_secs(5))
                .await,
            "{}",
            spawning.name()
        );
        let mut closing = std::pin::pin!(front.close());
        assert!(
            pending_until(closing.as_mut(), world.timer.sleeping_for(STARTS_WAIT)).await,
            "the close returned without waiting for the start in flight"
        );
        world.timer.advance(STARTS_WAIT);
        assert!(
            finishes(closing).await,
            "the close waited for the start in flight past its share"
        );
        assert_eq!(docs.spawns(), 0, "the close returned before the spawn");
        spawning.release();
        eventually(|| docs.spawns() == 1 && !docs.shutdowns().is_empty()).await;
    });
}

/// A start whose spawn panics is no longer counted in flight: the session's
/// close does not wait for it (the review 30 fixes, finding 5: the count is
/// lowered as the start's work ends, however it ends).
#[test]
fn a_start_whose_spawn_panics_is_not_waited_for_at_the_close() {
    let mut world = World::new("mcp_life_close_panic", [says("One.")]);
    world.real_threads();
    let entry = local("boom", Origin::User, "boom-mcp", &[]);
    pin(&world, &[server_pin(&entry)]);
    let boom = FakeServer::modern().tools(vec![tool("find")]);
    let spawned = Spawned::with(&[("boom", &[&boom])]);
    let core = world.core_with(|options| {
        options.mcp = given(vec![entry.clone()], Arc::clone(&spawned));
    });
    world.run(async {
        let front = Front::start(&world, &core).await;
        let failed = until(&front, "boom", ComponentState::Failed).await;
        assert!(
            failed
                .error
                .as_deref()
                .unwrap_or_default()
                .contains("abandoned"),
            "{failed:?}"
        );
        let mut closing = std::pin::pin!(front.close());
        assert!(
            !pending_until(closing.as_mut(), world.timer.sleeping_for(STARTS_WAIT)).await,
            "the close waited for a start whose spawn had panicked"
        );
        assert_eq!(boom.spawns(), 0);
    });
}

/// Polls `future` with the runtime, up to a limit of real time that only a
/// failure spends, and says whether it completed.
async fn finishes(future: impl std::future::Future<Output = ()>) -> bool {
    let limit = std::time::Instant::now() + Duration::from_secs(5);
    let mut future = std::pin::pin!(future);
    std::future::poll_fn(|context| {
        if future.as_mut().poll(context).is_ready() {
            return std::task::Poll::Ready(true);
        }
        if std::time::Instant::now() >= limit {
            return std::task::Poll::Ready(false);
        }
        context.waker().wake_by_ref();
        std::task::Poll::Pending
    })
    .await
}

/// A process started whose start has not taken its pipes yet (held at
/// `cineris_core::mcp::SPAWNED`) as the session closes: the close's cut
/// drops the pipes, and the close itself ends the process, which runs on
/// when its input closes (the review 30 fixes, finding 5).
#[test]
fn a_process_its_start_had_not_taken_yet_is_ended_by_the_close() {
    let world = World::new("mcp_life_close_untaken", [says("One.")]);
    let entry = local("docs", Origin::User, "docs-mcp", &[]);
    pin(&world, &[server_pin(&entry)]);
    let docs = FakeServer::modern()
        .tools(vec![tool("find")])
        .ignores_closed_input();
    let spawned = Spawned::with(&[("docs", &[&docs])]);
    let core = world.core_with(|options| {
        options.mcp = given(vec![entry.clone()], Arc::clone(&spawned));
    });
    let started = cineris_testkit::Hold::new(cineris_core::mcp::SPAWNED);
    world.run(async {
        let front = Front::start(&world, &core).await;
        assert!(
            started
                .wait_reached_times_async(1, Duration::from_secs(5))
                .await,
            "{}",
            started.name()
        );
        assert!(
            finishes(front.close()).await,
            "the close waited for a process it never ended"
        );
        assert_eq!(docs.spawns(), 1);
        assert_eq!(docs.shutdowns().len(), 1, "{:?}", docs.shutdowns());
        started.release();
    });
}

/// A server started again apart whose process in the workspace outlives the
/// start's limit: the start fails saying so, and the next start, at the
/// next call after its wait, waits for that process too, never running
/// beside it (the review 30 fixes, from the pre-push review of its first
/// part).
#[test]
fn a_start_apart_that_waits_out_its_limit_leaves_the_wait_to_the_next() {
    let world = World::new(
        "mcp_life_apart_again",
        [
            calls(&[(
                "c1",
                "tool_call",
                json!({"tool": "docs/find", "arguments": {}}),
            )]),
            says("One."),
        ],
    );
    let key = crate::extension_folders::project_key(&world);
    let trust = TrustStore::new(state(&world).trust_file(), Arc::new(world.clock.clone()));
    crate::person().trust(&trust, &key, "~/work/app", &[], false);
    let entry = local("docs", Origin::User, "docs-mcp", &[]);
    pin(
        &world,
        &[server_pin(&entry), tool_pin("docs", tool("find"))],
    );
    let ending = Gate::new();
    let docs = FakeServer::modern()
        .tools(vec![tool("find")])
        .shutdown_gate(&ending)
        .ignores_closed_input();
    let spawned = Spawned::with(&[("docs", &[&docs])]);
    spawned.workspace.store(true, Ordering::SeqCst);
    let core = world.core_with(|options| {
        options.mcp = given(vec![entry.clone()], Arc::clone(&spawned));
    });
    let limit = entry.start_timeout;
    world.run(async {
        let front = Front::start(&world, &core).await;
        front.answering(Answering::allow_all());
        until(&front, "docs", ComponentState::Ready).await;
        assert!(trust.forget(&key).unwrap());
        front
            .op(Op::ConfigReload(ConfigReloadParams {
                session_id: Some(front.session.clone()),
                ..ConfigReloadParams::default()
            }))
            .await
            .unwrap();
        settle(|| !docs.shutdowns().is_empty()).await;
        // The start apart waits out its limit for the process in the
        // workspace, which has not ended.
        world.timer.sleeping_for(limit).await;
        world.timer.advance(limit);
        let failed = until(&front, "docs", ComponentState::Failed).await;
        assert!(
            failed
                .error
                .as_deref()
                .unwrap_or_default()
                .contains("end its process in the workspace"),
            "{failed:?}"
        );
        assert_eq!(docs.spawns(), 1);
        // Its wait over, the next call starts it again: that start waits
        // for the old process too.
        world.timer.advance(Duration::from_secs(60));
        let mut turn = std::pin::pin!(front.turn("one"));
        assert!(
            pending_until(turn.as_mut(), world.timer.sleeping_for(limit)).await,
            "the call did not wait for a start"
        );
        for _ in 0..2_000 {
            tokio::task::yield_now().await;
        }
        assert_eq!(
            docs.spawns(),
            1,
            "started apart again while its process in the workspace still ran"
        );
        ending.open();
        turn.await;
        assert_eq!(docs.spawns(), 2);
        assert_eq!(docs.of("tools/call").len(), 1);
        front.close().await;
    });
}
