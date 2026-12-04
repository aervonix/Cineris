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
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cineris_config::StateDir;
use cineris_core::mcp::Given;
use cineris_mcp::fake::{FakeServer, Gate, Reply};
use cineris_mcp::{
    Expose, Launch, Origin, ServerDefinition, ServerPipes, SpawnError, Spawner, ToolDefinition,
};
use cineris_policy::{Definition, PinStore, TrustStore};
use cineris_protocol::methods::{
    ComponentState, ComponentStatus, McpStatusParams, Op, OpResult, TrustResourceKind,
};
use cineris_tools::{SourceKind, ToolRegistry};
use serde_json::{Value, json};

use crate::{Answering, Front, World, calls, says};

/// Hands out each server's fake processes by its name: the next of its
/// queue, the last one again once the queue is down to it.
#[derive(Default)]
struct Spawned(Mutex<BTreeMap<String, VecDeque<FakeServer>>>);

impl Spawned {
    fn with(servers: &[(&str, &[&FakeServer])]) -> Arc<Self> {
        let spawned = Self::default();
        for (name, fakes) in servers {
            spawned.0.lock().unwrap().insert(
                (*name).to_owned(),
                fakes.iter().map(|fake| (*fake).clone()).collect(),
            );
        }
        Arc::new(spawned)
    }
}

impl Spawner for Spawned {
    fn spawn(&self, server: &ServerDefinition) -> Result<ServerPipes, SpawnError> {
        let mut all = self.0.lock().unwrap();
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

fn tool(name: &str) -> Value {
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

fn pin(world: &World, definitions: &[Definition]) {
    let store = PinStore::new(state(world).pins_file(), Arc::new(world.clock.clone()));
    for definition in definitions {
        store.pin(definition).unwrap();
    }
}

fn given(servers: Vec<ServerDefinition>, spawner: Arc<Spawned>) -> Given {
    Given {
        servers,
        tools: Vec::new(),
        spawner: Some(spawner),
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
async fn until(front: &Front, name: &str, state: ComponentState) -> ComponentStatus {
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
/// the next session's start skips the probe.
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
    let core = world.core_with(options);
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
}

/// A crash leaves the server's tools registered: a call before its wait is
/// over is told so; one after starts it again and waits for the start, up
/// to its limit, which here runs out; the next wait is twice as long, and a
/// call after it starts the server again and is answered.
#[test]
fn a_crash_is_started_again_at_the_next_call_after_its_wait() {
    let call = |id: &str| {
        calls(&[(
            id,
            "tool_call",
            json!({"tool": "docs/find", "arguments": {}}),
        )])
    };
    let world = World::new(
        "mcp_life_crash",
        [
            call("c1"),
            says("One."),
            call("c2"),
            says("Two."),
            call("c3"),
            says("Three."),
        ],
    );
    let answer = Reply::Result(json!({"content": [{"type": "text", "text": "found it"}]}));
    let first = FakeServer::legacy("2025-06-18").tools(vec![tool("find")]);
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
        first.crash("killed");
        let down = until(&front, "docs", ComponentState::Failed).await;
        assert_eq!(down.tools, 1, "its tools stay");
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
        front.close().await;
        let results: Vec<(String, String)> = front
            .results()
            .into_iter()
            .map(|(_, outcome, text)| (format!("{outcome:?}"), text))
            .collect();
        assert_eq!(results.len(), 3, "{results:?}");
        assert!(
            results[0].1.contains("once its wait of 1 s is over"),
            "{results:?}"
        );
        assert!(
            results[1].1.contains("10 s"),
            "the start's limit: {results:?}"
        );
        assert!(results[2].1.contains("found it"), "{results:?}");
        assert!(
            front
                .notices()
                .iter()
                .any(|notice| notice.contains("`docs` stopped") && notice.contains("1 s")),
            "{:?}",
            front.notices()
        );
    });
    assert_eq!((first.spawns(), slow.spawns(), last.spawns()), (1, 1, 1));
}

/// A burst of a server's notices is one listing, a second after the last,
/// and its new tool reaches the registry; the end of another's listing's
/// lifetime lists nothing until the next turn's start; and through it all
/// the declared tools and the prompt of every request are the first's, each
/// request going on from the one before.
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
    let (told, kept) = (
        local("told", Origin::User, "told-mcp", &[]),
        local("kept", Origin::User, "kept-mcp", &[]),
    );
    pin(&world, &[server_pin(&told), server_pin(&kept)]);
    let spawned = Spawned::with(&[("told", &[&legacy]), ("kept", &[&modern])]);
    let seen: Arc<Mutex<Option<Arc<ToolRegistry>>>> = Arc::default();
    let core = world.core_with(|options| {
        options.mcp = given(vec![told, kept], spawned);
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
        legacy.set_tools(vec![tool("a"), tool("b")]);
        for _ in 0..3 {
            legacy.notify_list_changed().await;
        }
        // Each server's pace: a second after its last listing.
        timer.advance(Duration::from_secs(1));
        until(&front, "told", ComponentState::Ready).await;
        settle(|| registry.entry("told/b").is_some()).await;
        assert_eq!(legacy.of("tools/list").len(), 2, "a burst is one listing");
        // The modern server's listing lives five seconds: its end lists
        // nothing until a turn starts.
        timer.advance(Duration::from_secs(4));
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
        front.turn("three").await;
        let mut sources: Vec<String> = registry
            .sources_of(SourceKind::Mcp)
            .into_iter()
            .map(|source| format!("{}:{}", source.name, source.tools))
            .collect();
        sources.sort();
        assert_eq!(sources, ["kept:1", "told:2"]);
        front.close().await;
    });
    let requests = world.provider.requests();
    assert_eq!(requests.len(), 3);
    for at in 1..3 {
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

/// A project's server whose entry changes is stopped, and its tools are out
/// of the registry before the next turn's request; when the project's trust
/// is taken away, the user's server that ran in the workspace is started
/// again in a folder of its own; and when its approval is taken away, it is
/// stopped at the next turn's start.
#[test]
fn a_server_that_no_longer_stands_is_stopped_before_the_next_request() {
    let world = World::new(
        "mcp_life_leave",
        [says("One."), says("Two."), says("Three.")],
    );
    let entry = |version: &str| {
        format!("[mcp.servers.proj]\ncommand = \"proj-mcp\"\nargs = [\"{version}\"]\n")
    };
    world.project_config(&entry("--v1"));
    let projects = local("proj", Origin::ProjectConfig, "proj-mcp", &["--v1"]);
    let key = crate::extensions_found::project_key(&world);
    let trust = TrustStore::new(state(&world).trust_file(), Arc::new(world.clock.clone()));
    trust
        .trust(&key, "~/work/app", &[server_pin(&projects)], false)
        .unwrap();
    let docs = local("docs", Origin::User, "docs-mcp", &[]);
    pin(&world, &[server_pin(&docs)]);
    let proj = FakeServer::legacy("2025-06-18").tools(vec![tool("p")]);
    let users = FakeServer::modern().tools(vec![tool("u")]);
    let spawned = Spawned::with(&[("proj", &[&proj]), ("docs", &[&users])]);
    let seen: Arc<Mutex<Option<Arc<ToolRegistry>>>> = Arc::default();
    let core = world.core_with(|options| {
        options.mcp = given(vec![docs], spawned);
        let seen = Arc::clone(&seen);
        options.on_registry = Some(Arc::new(move |registry: &Arc<ToolRegistry>| {
            *seen.lock().unwrap() = Some(Arc::clone(registry));
        }));
    });
    world.run(async {
        let front = Front::start(&world, &core).await;
        until(&front, "proj", ComponentState::Ready).await;
        until(&front, "docs", ComponentState::Ready).await;
        let registry = seen.lock().unwrap().clone().unwrap();
        assert!(registry.entry("proj/p").is_some());
        // The entry changes: the turn's start stops it.
        world.project_config(&entry("--v2"));
        front.turn("one").await;
        let gone = until(&front, "proj", ComponentState::Disabled).await;
        assert!(gone.error.unwrap().contains("entry changed"));
        assert!(registry.entry("proj/p").is_none());
        assert_eq!(proj.shutdowns().len(), 1, "stopped");
        // Trust taken away from outside: the user's server, which ran in
        // the workspace, is started again apart.
        assert!(trust.forget(&key).unwrap());
        front.turn("two").await;
        for _ in 0..20_000 {
            if users.spawns() == 2 {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(
            users.spawns(),
            2,
            "not started again: {:?} {:?}",
            front.notices(),
            statuses(&front).await
        );
        until(&front, "docs", ComponentState::Ready).await;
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
        PinStore::new(state(&world).pins_file(), Arc::new(world.clock.clone()))
            .unpin(&TrustResourceKind::McpServer, "docs")
            .unwrap();
        front.turn("three").await;
        let gone = until(&front, "docs", ComponentState::Disabled).await;
        assert!(gone.error.unwrap().contains("no longer approved"));
        assert!(registry.entry("docs/u").is_none());
        front.close().await;
    });
    let requests = world.provider.requests();
    assert!(
        !requests[0].system.contains("`proj/`")
            && requests[0]
                .messages
                .iter()
                .all(|message| !format!("{message:?}").contains("`proj/`")),
        "the changed server's tools reached the request"
    );
}
