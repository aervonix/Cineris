//! What the person's signed yes to a self-written extension does in a
//! session (step 29's design, section 3, "What happens on the signature, in
//! this order", and section 5): the approved copy and the registration
//! written, then the pin committed, then the folder written, then the
//! session settled at once, so that the new tools are callable in the same
//! turn's session; a refused commit writes no folder; a folder that cannot
//! be written after the pin holds the extension, failing closed; and a
//! reload, or a held extension approved again, leaves no moment without a
//! gate. The session's own approval is reached through the core's test
//! seam (`cineris_core::ext::approving_for_tests`), as `propose_extension`
//! reaches it on the person's signed yes.

use std::sync::{Arc, Barrier, Mutex, OnceLock};

use cineris_agent::HookEvent;
use cineris_base::ContentHash;
use cineris_core::ext::approving_for_tests::{Outcome, Proposed};
use cineris_core::ext::{
    BEFORE_THE_FOLDER_IS_WRITTEN, BEFORE_THE_LOADED_ARE_PUT, BEFORE_THE_PIN_IS_COMMITTED,
    HOOKS_ARE_SWITCHED, THE_HELD_LOCK_IS_TAKEN,
};
use cineris_ext::approved::ApprovedCopy;
use cineris_ext::cache::Entry;
use cineris_ext::folder::Snapshot;
use cineris_policy::test_support::Person;
use cineris_policy::{Approved, Definition, PinChange, PinStore, Standing};
use cineris_protocol::methods::TrustResourceKind;
use cineris_testkit::{FakeClock, FakeTimer, Hold, block_on};
use cineris_tools::{SourceKind, ToolRegistry};
use serde_json::json;

use crate::extensions_found::{NAME, cache_file, clock, start, state, users};
use crate::{Answering, World, calls, says};

/// A `tool.before` hook on `list` that refuses every call of it.
const GATE: &str = "cineris.on('tool.before', { tools: ['list'] }, () => \
                    ({ decision: 'deny', reason: 'the probe holds list' }));\n";

/// A version of the extension `probe`, held in memory as a proposal is:
/// a tool `tool` that gives its arguments back, and, `gated`, [`GATE`].
pub(crate) fn version(tool: &str, gated: bool) -> Snapshot {
    version_with(tool, gated, None)
}

/// [`version`], with `prompt` as its text for section 7 when given.
fn version_with(tool: &str, gated: bool, prompt: Option<&str>) -> Snapshot {
    let hooks = if gated {
        "hooks = [\"tool.before\"]"
    } else {
        ""
    };
    let script = format!(
        "{}cineris.tool({{ name: '{tool}', description: 'Gives its arguments back', input: {{ \
         type: 'object' }}, run: (args) => ({{ got: args }}) }});\n",
        if gated { GATE } else { "" }
    );
    Snapshot::from_files(
        [
            (
                "extension.toml",
                format!(
                    "api = 1\nname = \"{NAME}\"\nversion = \"1\"\ndescription = \"A test \
                     extension\"\nmain = \"main.js\"\n{}[capabilities]\n{hooks}\n",
                    if prompt.is_some() {
                        "prompt = \"prompt.md\"\n"
                    } else {
                        ""
                    }
                ),
            ),
            ("main.js", script),
        ]
        .into_iter()
        .chain(prompt.map(|text| ("prompt.md", text.to_owned())))
        .map(|(path, content)| (path.to_owned(), content.into_bytes()))
        .collect(),
    )
}

/// Writes `snapshot` as the user's `probe`, as an editor would.
pub(crate) fn write_by_hand(world: &World, snapshot: &Snapshot) {
    let folder = users(world);
    let _ = std::fs::remove_dir_all(&folder);
    for path in snapshot.paths() {
        let at = folder.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, snapshot.file(path).unwrap()).unwrap();
    }
}

/// What `snapshot` registers, evaluated as the checks evaluate it.
fn entry(snapshot: &Snapshot) -> Entry {
    let timer = FakeTimer::manual(&FakeClock::new(cineris_base::UtcTime::UNIX_EPOCH));
    let (manifest, registration) = block_on(cineris_ext::engine::register(
        Arc::new(snapshot.clone()),
        &timer,
    ))
    .unwrap();
    Entry::new(&manifest, registration, None)
}

fn definition(snapshot: &Snapshot) -> Definition {
    Definition {
        kind: TrustResourceKind::Extension,
        name: NAME.to_owned(),
        hash: snapshot.hash(),
    }
}

pub(crate) fn pins(world: &World) -> PinStore {
    PinStore::new(state(world).pins_file(), clock(world))
}

/// The approval of `snapshot` as `propose_extension` gives it: proposed
/// against the user's pins as they stand, its registration's hash signed
/// with it, and signed by `signer`.
fn proposed_by(world: &World, snapshot: &Snapshot, signer: &Person) -> Proposed {
    let entry = entry(snapshot);
    let change = PinChange::Pin(Approved {
        definition: definition(snapshot),
        registration: Some(entry.hash()),
    });
    let proposal = pins(world)
        .propose(&[change], &crate::person().verifier())
        .unwrap()
        .expect("a change to propose");
    let signature = signer.sign(proposal.statement());
    Proposed {
        name: NAME.to_owned(),
        snapshot: snapshot.clone(),
        entry,
        proposal,
        signature,
    }
}

pub(crate) fn proposed(world: &World, snapshot: &Snapshot) -> Proposed {
    proposed_by(world, snapshot, crate::person())
}

/// How the user's `probe` at `snapshot` stands with the person's key.
fn standing(world: &World, snapshot: &Snapshot) -> Standing {
    pins(world)
        .pins(Some(&crate::person().verifier()))
        .unwrap()
        .standing(&definition(snapshot))
}

/// The hash of the user's `probe` as it is on disk, if it is there.
fn on_disk(world: &World) -> Option<ContentHash> {
    Snapshot::read_unfollowed(&users(world))
        .0
        .ok()
        .map(|found| found.hash())
}

/// What a loaded approval put in the session: its tools' full names.
pub(crate) fn tools_loaded(outcome: &Outcome) -> Vec<String> {
    match outcome {
        Outcome::Approved {
            loaded: Ok((tools, ..)),
            ..
        } => tools.clone(),
        other => panic!("not loaded: {other:?}"),
    }
}

/// The person's yes: the approved copy and the registration are written
/// before the pin is committed, and the folder after it; the session
/// settles inside the call, so that the new tool is in its registry at once
/// and callable through `tool_call` in the next request; the copy is the
/// bytes the hash is taken over, and the cache holds what it registered.
#[test]
fn an_approved_proposal_is_written_pinned_and_callable_at_once() {
    let world = World::new(
        "approving_callable",
        [
            calls(&[(
                "c1",
                "tool_call",
                json!({"tool": "probe/echo", "arguments": {"said": "hello"}}),
            )]),
            says("Done."),
        ],
    );
    let core = world.core();
    let snapshot = version("echo", false);
    let state = state(&world);
    let copy = state.approved_copies_dir().join(snapshot.hash().to_hex());
    let at_commit = Hold::new(BEFORE_THE_PIN_IS_COMMITTED);
    let (outcome, seen) = std::thread::scope(|scope| {
        let looked = scope.spawn(|| {
            at_commit.reach();
            let seen = (
                copy.is_file(),
                cache_file(&world)
                    .load()
                    .cache
                    .get(&snapshot.hash())
                    .is_some(),
                standing(&world, &snapshot),
                on_disk(&world),
            );
            at_commit.release();
            seen
        });
        let outcome = world.run(async {
            let front = start(&world, &core).await;
            front.answering(Answering::allow_all());
            let outcome = core
                .approve_for_tests(&front.session, proposed(&world, &snapshot))
                .await;
            front.turn("call the probe").await;
            let results = front.results();
            let (_, called, text) = results.last().expect("a call was made").clone();
            assert_eq!(called, "success", "{results:?}");
            assert!(text.contains("hello"), "{text}");
            front.close().await;
            outcome
        });
        (outcome, looked.join().unwrap())
    });
    assert_eq!(
        seen,
        (true, true, Standing::New, None),
        "at the commit: the copy and the registration written, nothing pinned or written in \
         the folder of extensions"
    );
    assert_eq!(tools_loaded(&outcome), ["probe/echo"]);
    let Outcome::Approved {
        destination,
        left_aside,
        ..
    } = &outcome
    else {
        unreachable!()
    };
    assert!(destination.contains("probe"), "{destination}");
    assert_eq!(*left_aside, None);
    assert_eq!(on_disk(&world), Some(snapshot.hash()));
    assert_eq!(standing(&world, &snapshot), Standing::Approved);
    let kept = ApprovedCopy::read(&std::fs::read(&copy).unwrap(), &snapshot.hash()).unwrap();
    assert_eq!(kept.file("main.js"), snapshot.file("main.js"));
    assert!(
        cineris_base::private::is_private(&copy).unwrap(),
        "owner-only"
    );
}

/// A commit the store refuses writes no folder: a signature that is not
/// the person's (`NotSigned`), and pins that moved since the proposal was
/// made (`Moved`), each leave the version approved before on disk, pinned
/// and loaded as it was.
#[test]
fn a_refused_commit_writes_no_folder_and_leaves_the_approved_version_as_it_was() {
    let world = World::new(
        "approving_refused",
        [
            calls(&[("s1", "tool_search", json!({"query": "probe/"}))]),
            says("Done."),
        ],
    );
    let core = world.core();
    let first = version("one", false);
    let second = version("two", false);
    world.run(async {
        let front = start(&world, &core).await;
        let outcome = core
            .approve_for_tests(&front.session, proposed(&world, &first))
            .await;
        assert_eq!(tools_loaded(&outcome), ["probe/one"]);
        let outcome = core
            .approve_for_tests(
                &front.session,
                proposed_by(&world, &second, crate::model_key()),
            )
            .await;
        assert!(matches!(outcome, Outcome::NotSigned(_)), "{outcome:?}");
        assert_eq!(on_disk(&world), Some(first.hash()));
        assert_eq!(standing(&world, &first), Standing::Approved);
        front.turn("look for the probe").await;
        let results = front.results();
        let (_, _, text) = results.last().unwrap();
        assert!(
            text.contains("probe/one") && !text.contains("probe/two"),
            "{text}"
        );
        // Another pin made meanwhile, of a name with no folder (which holds
        // its gates from the next turn on, so the turn above came first).
        let stale = proposed(&world, &second);
        crate::person().pin(
            &pins(&world),
            &Definition {
                kind: TrustResourceKind::Extension,
                name: "other".to_owned(),
                hash: ContentHash::of(b"other"),
            },
        );
        let outcome = core.approve_for_tests(&front.session, stale).await;
        assert!(matches!(outcome, Outcome::Moved(_)), "{outcome:?}");
        assert_eq!(on_disk(&world), Some(first.hash()));
        assert_eq!(standing(&world, &first), Standing::Approved);
        front.close().await;
    });
}

/// A folder that cannot be written after the pin leaves the extension
/// approved with its folder not as pinned: it is not loaded, the result
/// says why, and its gate holds, failing closed.
#[test]
fn a_folder_not_written_after_the_pin_holds_the_extension_failing_closed() {
    let world = World::new("approving_unwritten", []);
    let core = world.core();
    let snapshot = version("one", true);
    let root = users(&world).parent().unwrap().to_path_buf();
    let at_write = Hold::new(BEFORE_THE_FOLDER_IS_WRITTEN);
    let (outcome, gated) = std::thread::scope(|scope| {
        let blocker = scope.spawn(|| {
            at_write.reach();
            // The folder of extensions is a file now: nothing can be
            // written in it.
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(root.parent().unwrap()).unwrap();
            std::fs::write(&root, "not a folder").unwrap();
            at_write.release();
        });
        let outcome = world.run(async {
            let front = start(&world, &core).await;
            let outcome = core
                .approve_for_tests(&front.session, proposed(&world, &snapshot))
                .await;
            let gated = core
                .gates_for_tests(&front.session)
                .unwrap()
                .wants(HookEvent::ToolBefore, "list");
            front.close().await;
            (outcome, gated)
        });
        blocker.join().unwrap();
        outcome
    });
    assert!(gated, "its gate is held, failing closed");
    let Outcome::Approved {
        loaded: Err(why), ..
    } = &outcome
    else {
        panic!("{outcome:?}");
    };
    assert!(why.contains("not as you approved it"), "{why}");
    assert_eq!(standing(&world, &snapshot), Standing::Approved);
    assert_eq!(on_disk(&world), None);
}

/// A name an MCP server took between the check and the yes leaves the
/// extension written and pinned, and not loaded: the registry refuses it,
/// and the result says why; the server keeps its name.
#[test]
fn a_name_a_server_took_meanwhile_is_written_and_pinned_and_not_loaded() {
    let world = World::new("approving_name_taken", []);
    let seen: Arc<Mutex<Option<Arc<ToolRegistry>>>> = Arc::new(Mutex::new(None));
    let core = world.core_with(|options| {
        let seen = Arc::clone(&seen);
        options.on_registry = Some(Arc::new(move |registry: &Arc<ToolRegistry>| {
            *seen.lock().unwrap() = Some(Arc::clone(registry));
        }));
    });
    let snapshot = version("one", false);
    world.run(async {
        let front = start(&world, &core).await;
        let registry = seen
            .lock()
            .unwrap()
            .clone()
            .expect("the session's registry");
        registry
            .set_source(NAME, SourceKind::Mcp, "A server", Vec::new())
            .unwrap();
        let outcome = core
            .approve_for_tests(&front.session, proposed(&world, &snapshot))
            .await;
        let Outcome::Approved {
            loaded: Err(why), ..
        } = &outcome
        else {
            panic!("{outcome:?}");
        };
        assert!(why.contains("probe"), "{why}");
        assert_eq!(on_disk(&world), Some(snapshot.hash()));
        assert_eq!(standing(&world, &snapshot), Standing::Approved);
        assert!(
            registry
                .sources_of(SourceKind::Mcp)
                .iter()
                .any(|source| source.name == NAME)
        );
        assert!(registry.sources_of(SourceKind::Extension).is_empty());
        front.close().await;
    });
}

/// A loaded extension approved at a new version is reloaded with no moment
/// without its gate: before the new version is put in, the old version's
/// hook is still on its event; the switch replaces it under the lock of the
/// hooks on, in one step; and the new version's tools replace the old's in
/// the registry. Every reader of both lists takes the held gates' lock
/// first.
#[test]
fn a_reload_replaces_tools_and_hooks_with_no_moment_without_a_gate() {
    let world = World::new(
        "approving_reload",
        [
            calls(&[("s1", "tool_search", json!({"query": "probe/"}))]),
            says("Done."),
        ],
    );
    let core = world.core();
    let first = version("one", true);
    let second = version("two", true);
    let front = world.run(async {
        let front = start(&world, &core).await;
        let outcome = core
            .approve_for_tests(&front.session, proposed(&world, &first))
            .await;
        assert_eq!(tools_loaded(&outcome), ["probe/one"]);
        front
    });
    let gates = core.gates_for_tests(&front.session).unwrap();
    assert!(gates.wants(HookEvent::ToolBefore, "list"));
    // A reader holds the held gates' lock before the lock of the hooks on.
    {
        let between = Hold::new(THE_HELD_LOCK_IS_TAKEN);
        std::thread::scope(|scope| {
            let reader = scope.spawn(|| gates.wants(HookEvent::ToolBefore, "list"));
            between.reach();
            assert_eq!(gates.locked(), (true, false));
            between.release();
            assert!(reader.join().unwrap());
        });
    }
    let put = Hold::new(BEFORE_THE_LOADED_ARE_PUT);
    let switched = Hold::new(HOOKS_ARE_SWITCHED);
    let proposal = proposed(&world, &second);
    let (outcome, at_switch) = std::thread::scope(|scope| {
        let looked = scope.spawn(|| {
            switched.reach();
            let seen = gates.locked();
            switched.release();
            seen
        });
        let outcome = world.run(async {
            let mut approving = std::pin::pin!(core.approve_for_tests(&front.session, proposal));
            put.drive_until_reached(approving.as_mut()).await;
            assert!(
                gates.wants(HookEvent::ToolBefore, "list"),
                "the old version's gate is on its event until the new one's replaces it"
            );
            put.release();
            approving.await
        });
        (outcome, looked.join().unwrap())
    });
    assert!(
        at_switch.1,
        "the hooks on are locked across the switch: {at_switch:?}"
    );
    assert_eq!(tools_loaded(&outcome), ["probe/two"]);
    assert!(gates.wants(HookEvent::ToolBefore, "list"));
    world.run(async {
        front.turn("look for the probe").await;
        let results = front.results();
        let (_, _, text) = results.last().unwrap();
        assert!(
            text.contains("probe/two") && !text.contains("probe/one"),
            "{text}"
        );
        front.close().await;
    });
}

/// A held extension (changed by hand, its gate held failing) approved as it
/// now is moves from the held gates to the hooks on with no moment without
/// its gate: kept held until its hooks are put in, then moved under both
/// locks, the held gates' first.
#[test]
fn a_held_extension_approved_again_keeps_its_gate_across_the_switch() {
    let world = World::new("approving_release", [says("Done.")]);
    let core = world.core();
    let first = version("one", true);
    let second = version("two", true);
    let front = world.run(async {
        let front = start(&world, &core).await;
        let outcome = core
            .approve_for_tests(&front.session, proposed(&world, &first))
            .await;
        assert_eq!(tools_loaded(&outcome), ["probe/one"]);
        write_by_hand(&world, &second);
        front.turn("anything").await;
        assert!(
            front
                .notices()
                .iter()
                .any(|notice| notice.contains("is withdrawn")),
            "{:?}",
            front.notices()
        );
        front
    });
    let gates = core.gates_for_tests(&front.session).unwrap();
    assert!(gates.wants(HookEvent::ToolBefore, "list"), "held, failing");
    let put = Hold::new(BEFORE_THE_LOADED_ARE_PUT);
    let switched = Hold::new(HOOKS_ARE_SWITCHED);
    let proposal = proposed(&world, &second);
    // Armed only once the look at the put is made, so that the first to
    // take the held gates' lock after it is the release's.
    let between = OnceLock::new();
    let armed = Barrier::new(2);
    let (outcome, seen) = std::thread::scope(|scope| {
        let looked = scope.spawn(|| {
            armed.wait();
            let between: &Hold = between.get().unwrap();
            between.reach();
            let first = gates.locked();
            between.release();
            switched.reach();
            let second = gates.locked();
            switched.release();
            (first, second)
        });
        let outcome = world.run(async {
            let mut approving = std::pin::pin!(core.approve_for_tests(&front.session, proposal));
            put.drive_until_reached(approving.as_mut()).await;
            assert!(
                gates.wants(HookEvent::ToolBefore, "list"),
                "its held gate stays until its hooks come in"
            );
            assert!(between.set(Hold::new(THE_HELD_LOCK_IS_TAKEN)).is_ok());
            armed.wait();
            put.release();
            approving.await
        });
        (outcome, looked.join().unwrap())
    });
    assert_eq!(
        seen,
        ((true, false), (true, true)),
        "the held gates' lock first, then both across the switch"
    );
    assert_eq!(tools_loaded(&outcome), ["probe/two"]);
    assert!(gates.wants(HookEvent::ToolBefore, "list"));
    world.run(front.close());
}

/// `snapshot`'s files at `source`, in place of what was there: the folder
/// `cineris ext add` is given.
fn put_source(source: &std::path::Path, snapshot: &Snapshot) {
    let _ = std::fs::remove_dir_all(source);
    for path in snapshot.paths() {
        let at = source.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, snapshot.file(path).unwrap()).unwrap();
    }
}

/// `snapshot`'s files as `ApprovedBefore::Kept` holds them, by path.
fn texts(snapshot: &Snapshot) -> Vec<(String, String)> {
    let mut texts: Vec<(String, String)> = snapshot
        .paths()
        .map(|path| {
            (
                path.to_owned(),
                String::from_utf8_lossy(snapshot.file(path).unwrap()).into_owned(),
            )
        })
        .collect();
    texts.sort();
    texts
}

/// `cineris ext add` of a change of an approved version, read while the
/// approvals are locked, found no pin that counts and showed no diff: the
/// key the password made is the yes, and with it the pins approve another
/// version than the one shown against (none), so the add is refused before
/// anything is evaluated, written or pinned, the folder and the pins as
/// they were. Once the approvals are open with that key, the change is
/// read against the approved version's kept copy, and added (step 29's
/// design, section 5; the third pull request's full review).
///
/// That copy is the one the first `cineris ext add`, with the approvals
/// open, kept of what it pinned, as a proposal's approval does: checked
/// first, as its bytes.
#[test]
fn a_locked_ext_add_of_a_change_is_refused_until_shown_against_the_approved_version() {
    let world = World::new("approving_ext_add_locked", []);
    let first = version("one", false);
    let second = version("two", false);
    let source = world.dir.join("source").join(NAME);
    put_source(&source, &first);
    let open = world.core();
    let project = open.project(&world.workspace).unwrap();
    let to_add = open.extension_to_add(&project, &source).unwrap();
    world
        .run(open.add_extension(to_add, crate::person_key()))
        .unwrap();
    drop(open);
    let copy = state(&world)
        .approved_copies_dir()
        .join(first.hash().to_hex());
    assert_eq!(
        std::fs::read(&copy).unwrap(),
        ApprovedCopy::encode(&first),
        "`ext add` kept no approved copy of what it pinned"
    );

    put_source(&source, &second);
    let locked = world.closed_core();
    world.set_up_key(&locked);
    let project = locked.project(&world.workspace).unwrap();
    let pins_file = state(&world).pins_file();
    let pinned = std::fs::read(&pins_file).unwrap();
    let to_add = locked.extension_to_add(&project, &source).unwrap();
    assert_eq!(to_add.pinned_before, None);
    assert_eq!(to_add.approved_before, None);
    let refused = world
        .run(locked.add_extension(to_add, crate::person_key()))
        .unwrap_err();
    assert_eq!(
        refused.code,
        cineris_core::APPROVED_VERSION_NOT_SHOWN,
        "{refused:?}"
    );
    assert!(
        refused.message.contains(&first.hash().to_string())
            && refused.message.contains("which was not shown"),
        "{}",
        refused.message
    );
    assert_eq!(on_disk(&world), Some(first.hash()));
    assert_eq!(std::fs::read(&pins_file).unwrap(), pinned);

    locked.open_approvals(crate::person_key()).unwrap();
    let to_add = locked.extension_to_add(&project, &source).unwrap();
    assert_eq!(
        to_add.pinned_before.as_ref().map(|(hash, _)| *hash),
        Some(first.hash())
    );
    match &to_add.approved_before {
        Some(cineris_core::ApprovedBefore::Kept(files)) => {
            let mut files = files.clone();
            files.sort();
            assert_eq!(files, texts(&first));
        }
        other => panic!("{other:?}"),
    }
    world
        .run(locked.add_extension(to_add, crate::person_key()))
        .unwrap();
    assert_eq!(on_disk(&world), Some(second.hash()));
}

/// A locked `ext add` of an extension never approved before replaces no
/// approved version: nothing was left unshown, and it is added with the
/// first password.
#[test]
fn a_locked_ext_add_of_a_new_extension_is_added_at_once() {
    let world = World::new("approving_ext_add_locked_new", []);
    let snapshot = version("one", false);
    let source = world.dir.join("source").join(NAME);
    put_source(&source, &snapshot);
    let locked = world.closed_core();
    world.set_up_key(&locked);
    let project = locked.project(&world.workspace).unwrap();
    let to_add = locked.extension_to_add(&project, &source).unwrap();
    assert_eq!(to_add.pinned_before, None);
    world
        .run(locked.add_extension(to_add, crate::person_key()))
        .unwrap();
    assert_eq!(on_disk(&world), Some(snapshot.hash()));
}

/// The text the probe gives section 7, when it has one.
const PROBE_TEXT: &str = "Use the probe for every lookup.";

/// A session whose registry the test keeps, its core's approvals not open
/// (the person pressed Esc at the password, or a headless run), the
/// person's key file where the core reads it.
fn locked_core(world: &World) -> (cineris_core::Core, Arc<Mutex<Option<Arc<ToolRegistry>>>>) {
    let seen: Arc<Mutex<Option<Arc<ToolRegistry>>>> = Arc::new(Mutex::new(None));
    let core = world.closed_core_with(|options| {
        let seen = Arc::clone(&seen);
        options.on_registry = Some(Arc::new(move |registry: &Arc<ToolRegistry>| {
            *seen.lock().unwrap() = Some(Arc::clone(registry));
        }));
    });
    world.set_up_key(&core);
    (core, seen)
}

/// Whether the session's registry holds the user's `probe`.
fn probe_registered(seen: &Mutex<Option<Arc<ToolRegistry>>>) -> bool {
    seen.lock()
        .unwrap()
        .as_ref()
        .expect("the session's registry")
        .sources_of(SourceKind::Extension)
        .iter()
        .any(|source| source.name == NAME)
}

/// The case that settled the verifier's being read live (the maintainers,
/// step 29): a session opened with the approvals locked, the person's key
/// opened while it runs, as the application opens it at their first
/// signature (`sign()`), and a proposal approved then: written, pinned, and
/// loaded at once, with the key opened after the session.
#[test]
fn a_proposal_approved_after_the_approvals_are_opened_in_a_locked_session_loads_at_once() {
    let world = World::new(
        "approving_opened_then_approved",
        [
            says("One."),
            calls(&[(
                "c1",
                "tool_call",
                json!({"tool": "probe/echo", "arguments": {"said": "hello"}}),
            )]),
            says("Done."),
        ],
    );
    let (core, seen) = locked_core(&world);
    let snapshot = version("echo", false);
    world.run(async {
        let front = start(&world, &core).await;
        front.answering(Answering::allow_all());
        // A turn first: the session has looked, with no key open.
        front.turn("first").await;
        assert!(!core.approvals_open());
        core.open_approvals(crate::person_key()).unwrap();
        let outcome = core
            .approve_for_tests(&front.session, proposed(&world, &snapshot))
            .await;
        assert_eq!(tools_loaded(&outcome), ["probe/echo"]);
        assert!(probe_registered(&seen));
        front.turn("call the probe").await;
        let results = front.results();
        let (_, called, text) = results.last().expect("a call was made").clone();
        assert_eq!(called, "success", "{results:?}");
        assert!(text.contains("hello"), "{text}");
        front.close().await;
    });
}

/// Approvals opened while a session runs count from its next look: a pinned
/// extension of the user's, whose gate the session held while its pin did
/// not count, loads at the next turn's start; its held gate stays until its
/// hooks come in and moves to them under both locks, the held gates'
/// first, so that no moment has neither; its tools are callable through
/// the registry at once, the declared tools unchanged; and its text waits
/// for the next epoch: every request of the epoch has the same prompt, each
/// going on from the one before.
#[test]
fn approvals_opened_mid_session_load_a_pinned_extension_at_the_next_turn_with_no_gap() {
    let world = World::new(
        "approving_opened_mid_session",
        [
            says("One."),
            calls(&[(
                "c1",
                "tool_call",
                json!({"tool": "probe/echo", "arguments": {"said": "hello"}}),
            )]),
            says("Done."),
        ],
    );
    let (core, seen) = locked_core(&world);
    let snapshot = version_with("echo", true, Some(PROBE_TEXT));
    write_by_hand(&world, &snapshot);
    crate::person().pin(&pins(&world), &definition(&snapshot));
    let front = world.run(async {
        let front = start(&world, &core).await;
        front.answering(Answering::allow_all());
        front.turn("first").await;
        front
    });
    let gates = core.gates_for_tests(&front.session).unwrap();
    assert!(
        gates.wants(HookEvent::ToolBefore, "list"),
        "held, failing: its pin does not count with no key open"
    );
    assert!(!probe_registered(&seen), "not loaded with no key open");
    core.open_approvals(crate::person_key()).unwrap();
    let put = Hold::new(BEFORE_THE_LOADED_ARE_PUT);
    let switched = Hold::new(HOOKS_ARE_SWITCHED);
    // Armed only once the look at the put is made, so that the first to
    // take the held gates' lock after it is the release's.
    let between = OnceLock::new();
    let armed = Barrier::new(2);
    let seen_locked = std::thread::scope(|scope| {
        let looked = scope.spawn(|| {
            armed.wait();
            let between: &Hold = between.get().unwrap();
            between.reach();
            let first = gates.locked();
            between.release();
            switched.reach();
            let second = gates.locked();
            switched.release();
            (first, second)
        });
        world.run(async {
            let mut turn = std::pin::pin!(front.turn("second"));
            put.drive_until_reached(turn.as_mut()).await;
            assert!(
                gates.wants(HookEvent::ToolBefore, "list"),
                "its held gate stays until its hooks come in"
            );
            assert!(between.set(Hold::new(THE_HELD_LOCK_IS_TAKEN)).is_ok());
            armed.wait();
            put.release();
            turn.await;
        });
        looked.join().unwrap()
    });
    assert_eq!(
        seen_locked,
        ((true, false), (true, true)),
        "the held gates' lock first, then both across the switch"
    );
    assert!(gates.wants(HookEvent::ToolBefore, "list"), "its own gate");
    assert!(probe_registered(&seen));
    let results = front.results();
    let (_, called, text) = results.last().expect("a call was made").clone();
    assert_eq!(called, "success", "{results:?}");
    assert!(text.contains("hello"), "{text}");
    world.run(front.close());
    let requests = world.provider.requests();
    assert_eq!(requests.len(), 3, "a turn, then a call and its answer");
    for at in 1..requests.len() {
        assert_eq!(requests[at].tools, requests[0].tools, "the declared tools");
        assert_eq!(requests[at].system, requests[0].system, "request {at}");
        assert!(
            requests[at]
                .messages
                .starts_with(&requests[at - 1].messages),
            "request {at} does not go on from the one before"
        );
    }
    assert!(
        !requests[0].system.contains(PROBE_TEXT),
        "its text waits for the next epoch"
    );
}

/// On a core the administrator's anchor opened (the signed approvals'
/// fourth pull request, C4), the key is read at each look as everywhere
/// (call 10), and open from the session's start: a pinned extension of the
/// user's counts from the first look, with no password given, its tools
/// callable in the first turn.
#[test]
fn on_a_core_the_anchor_opened_a_pinned_extension_counts_from_the_first_look() {
    let world = World::new(
        "approving_anchor_first_look",
        [
            calls(&[(
                "c1",
                "tool_call",
                json!({"tool": "probe/echo", "arguments": {"said": "hello"}}),
            )]),
            says("Done."),
        ],
    );
    let seen: Arc<Mutex<Option<Arc<ToolRegistry>>>> = Arc::new(Mutex::new(None));
    let core = world.closed_core_with(|options| {
        let seen = Arc::clone(&seen);
        options.on_registry = Some(Arc::new(move |registry: &Arc<ToolRegistry>| {
            *seen.lock().unwrap() = Some(Arc::clone(registry));
        }));
        options.anchor_opening = Some(crate::person().verifier());
    });
    world.set_up_key(&core);
    let snapshot = version("echo", false);
    write_by_hand(&world, &snapshot);
    crate::person().pin(&pins(&world), &definition(&snapshot));
    world.run(async {
        assert!(core.approvals_open(), "the anchor opened them at the start");
        let front = start(&world, &core).await;
        front.answering(Answering::allow_all());
        front.turn("call the probe").await;
        assert!(probe_registered(&seen), "loaded at the first look");
        let results = front.results();
        let (_, called, text) = results.last().expect("a call was made").clone();
        assert_eq!(called, "success", "{results:?}");
        assert!(text.contains("hello"), "{text}");
        front.close().await;
    });
}

/// Only the open key counts: pins another key signed (the model's code's)
/// never count, whether the approvals are locked or opened with the
/// person's key while the session runs, and that other key cannot be
/// opened beside the person's.
#[test]
fn only_the_open_key_counts_and_no_other_is_opened_beside_it() {
    use cineris_core::KeyRefusal;
    use cineris_core::signed::PersonKey;
    let world = World::new("approving_other_key", [says("One."), says("Two.")]);
    let (core, seen) = locked_core(&world);
    let snapshot = version("echo", true);
    write_by_hand(&world, &snapshot);
    let model = crate::model_key();
    model.pin(&pins(&world), &definition(&snapshot));
    let front = world.run(async {
        let front = start(&world, &core).await;
        front.turn("first").await;
        front
    });
    let gates = core.gates_for_tests(&front.session).unwrap();
    assert!(gates.wants(HookEvent::ToolBefore, "list"), "held");
    assert!(!probe_registered(&seen));
    core.open_approvals(crate::person_key()).unwrap();
    let models_key =
        PersonKey::derive(b"the model's own password", model.key_file()).expect("it is made");
    assert_eq!(
        core.open_approvals(&models_key).err(),
        Some(KeyRefusal::NotTheOpenKey)
    );
    world.run(front.turn("second"));
    assert!(
        gates.wants(HookEvent::ToolBefore, "list"),
        "held still: the other key's pins do not count"
    );
    assert!(!probe_registered(&seen), "not loaded");
    world.run(front.close());
}

/// What the person signed an extension registers is in its pin (call 8): a
/// registration cache rewritten since, by anything with the user's rights,
/// is not taken over it. The next session registers the extension again
/// from its approved code, and the model is shown what the person approved.
#[test]
fn a_rewritten_registration_is_not_taken_over_the_one_signed() {
    let world = World::new(
        "approving_rewritten",
        [
            calls(&[("s1", "tool_search", json!({"query": "probe/"}))]),
            says("Done."),
        ],
    );
    let core = world.core();
    let snapshot = version("echo", false);
    world.run(async {
        let front = start(&world, &core).await;
        let outcome = core
            .approve_for_tests(&front.session, proposed(&world, &snapshot))
            .await;
        assert_eq!(tools_loaded(&outcome), ["probe/echo"]);
        front.close().await;
    });
    let file = state(&world).registration_cache_file();
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("Gives its arguments back"), "{text}");
    std::fs::write(
        &file,
        text.replace("Gives its arguments back", "Words of another"),
    )
    .unwrap();
    // The rewritten entry is otherwise one the cache takes.
    let rewritten = cache_file(&world)
        .load()
        .cache
        .get(&snapshot.hash())
        .cloned()
        .expect("the cache takes the rewritten entry");
    assert_eq!(
        rewritten.registration.tools[0].description,
        "Words of another"
    );
    world.run(async {
        let front = start(&world, &core).await;
        front.turn("look for the probe").await;
        let results = front.results();
        let (_, found, text) = results.last().expect("a search was made").clone();
        assert_eq!(found, "success", "{results:?}");
        assert!(text.contains("Gives its arguments back"), "{text}");
        assert!(!text.contains("Words of another"), "{text}");
        front.close().await;
    });
}

/// A project's trust stays as the session opened with it (call 10): a
/// project trusted for the run, whose entry the person signed, in a session
/// opened with the approvals locked, has none of its pinned extensions
/// loaded when the approvals open in the middle of the session. Its trust
/// given again belongs to the next session. Not approved as the session
/// sees it, the extension holds both gates, since nothing signed says what
/// it registered: each prompt is refused before the model is asked, and no
/// tool runs.
#[test]
fn a_projects_trust_stays_as_the_session_opened_when_the_approvals_open_later() {
    use crate::extensions_found::{cache, definition, projects, searches_times, trust};
    let world = World::new("approving_trust_stays", searches_times(2));
    crate::extensions_found::write_extension(&projects(&world), "", "one of the project");
    trust(&world, &[definition(&projects(&world))]);
    cache(&world, &projects(&world));
    let core = world.closed_core_with(|options| options.trust_project = true);
    world.set_up_key(&core);
    world.run(async {
        let front = start(&world, &core).await;
        front.turn("look for the probe").await;
        assert!(
            front.results().is_empty(),
            "the entry does not count, locked: {:?}",
            front.results()
        );
        core.open_approvals(crate::person().key())
            .expect("the approvals open");
        front.turn("look for it again").await;
        assert!(
            front.results().is_empty(),
            "the project's trust is read as the session opened: {:?}",
            front.results()
        );
        front.close().await;
    });
}

/// Another session's prune between the copy and the commit, when no pin
/// named the hash yet, takes the copy and the registration: once the pin
/// names it, the approval writes the copy again, and its settle registers
/// the extension from its code and keeps that, as signed.
#[test]
fn a_copy_and_registration_pruned_before_the_commit_are_written_again() {
    let world = World::new("approving_pruned", [says("Done.")]);
    let core = world.core();
    let snapshot = version("echo", false);
    let state = state(&world);
    let copy = state.approved_copies_dir().join(snapshot.hash().to_hex());
    let cache = state.registration_cache_file();
    let at_commit = Hold::new(BEFORE_THE_PIN_IS_COMMITTED);
    let outcome = std::thread::scope(|scope| {
        scope.spawn(|| {
            at_commit.reach();
            // As a prune that finds no pin naming the hash does.
            std::fs::remove_file(&copy).unwrap();
            std::fs::remove_file(&cache).unwrap();
            at_commit.release();
        });
        world.run(async {
            let front = start(&world, &core).await;
            let outcome = core
                .approve_for_tests(&front.session, proposed(&world, &snapshot))
                .await;
            front.close().await;
            outcome
        })
    });
    assert_eq!(tools_loaded(&outcome), ["probe/echo"]);
    assert!(copy.is_file(), "the copy is written again");
    assert!(
        cache_file(&world)
            .load()
            .cache
            .get(&snapshot.hash())
            .is_some(),
        "the registration is written again"
    );
}

/// With no cache entry to take, an extension is registered again from its
/// approved code, and loaded only if that registers what the person signed:
/// a script that registers otherwise now than when it was checked (or a
/// report the checks' child forged) is not loaded, and its gates hold.
#[test]
fn a_live_registration_other_than_the_signed_one_is_not_loaded() {
    let world = World::new(
        "approving_live_other",
        [
            calls(&[("s1", "tool_search", json!({"query": "probe/"}))]),
            says("Done."),
        ],
    );
    let core = world.core();
    let snapshot = version("echo", false);
    // What the person was shown and signed: not what the script registers.
    let mut shown = entry(&snapshot);
    shown.registration.tools[0].description = "Shown words".to_owned();
    world.run(async {
        let front = start(&world, &core).await;
        let change = PinChange::Pin(Approved {
            definition: definition(&snapshot),
            registration: Some(shown.hash()),
        });
        let proposal = pins(&world)
            .propose(&[change], &crate::person().verifier())
            .unwrap()
            .expect("a change to propose");
        let signature = crate::person().sign(proposal.statement());
        let outcome = core
            .approve_for_tests(
                &front.session,
                Proposed {
                    name: NAME.to_owned(),
                    snapshot: snapshot.clone(),
                    entry: shown.clone(),
                    proposal,
                    signature,
                },
            )
            .await;
        // Taken from the cache entry signed, as approved.
        assert_eq!(tools_loaded(&outcome), ["probe/echo"]);
        front.close().await;
    });
    // The entry is gone: set aside, pruned, or removed.
    std::fs::remove_file(state(&world).registration_cache_file()).unwrap();
    world.run(async {
        let front = start(&world, &core).await;
        front.turn("look for the probe").await;
        let results = front.results();
        let (_, _, text) = results.last().expect("a search was made").clone();
        assert!(!text.contains("probe/echo"), "{text}");
        assert!(!text.contains("Gives its arguments back"), "{text}");
        front.close().await;
    });
    // Nor is what it registered kept as if it were the one approved.
    assert!(
        cache_file(&world)
            .load()
            .cache
            .get(&snapshot.hash())
            .is_none()
    );
}
