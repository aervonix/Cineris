//! Signed approvals in the core (the signed approvals step;
//! `docs/steps/signed-approvals/answered.md`;
//! `docs/architecture/06-permissions-and-sandbox.md`, "Project trust"):
//! what a session uses counts only signed by the key the person opened their
//! approvals with, and what the stores pin restricts whatever its
//! signature. End to end, through the core: the stores are real files, and
//! what the model's code could write to them is written as it would write
//! it.
//!
//! - **Forgeries are refused:** the user's pins signed by another key, a
//!   project trusted by another key, an entry copied from another project,
//!   and a pin taken out by hand each approve nothing, and what they pin
//!   holds its gates.
//! - **Gates hold without the key:** a core whose approvals nobody opened
//!   (a headless run's, or a session opened with Esc at the password) holds
//!   a pinned extension's gates and a project's pinned hook's gate.
//! - **A yes is a signature:** one without a signature, or signed by
//!   another key, or given while the approvals are not open, trusts
//!   nothing, and the question stays open; the person's signed yes trusts.
//! - **An older store asks again,** and **a reset lifts no gate.**

#[cfg(feature = "scripts")]
use std::path::Path;

use cineris_core::{ClientInfo, Core};
use cineris_policy::{Definition, PinStore, TrustStore};
use cineris_protocol::methods::{
    Op, OpResult, ServerRequest, ServerResponse, SessionNewParams, TrustRequest, TrustResponse,
};
use cineris_protocol::session::{SessionSettings, SessionState, TrustStanding};
use cineris_testkit::Response;
use serde_json::json;

use crate::{OTHER_MODEL, Outcome, World, calls, says};

/// The project's hook that gates `read`, which never starts: a session
/// either holds it failing, or does not have it.
const GATE_HOOK: &str = "[hooks.gate]\nevent = \"tool.before\"\ntools = [\"read\"]\ncommand = \
                         [\"no-such-gate-program\"]\n";

/// The state directory's stores, as the world's core reads them.
fn stores(world: &World) -> (PinStore, TrustStore) {
    let state = cineris_config::StateDir::from_dirs(&world.dirs()).unwrap();
    std::fs::create_dir_all(state.root()).unwrap();
    let clock: cineris_base::SharedClock = std::sync::Arc::new(world.clock.clone());
    (
        PinStore::new(state.pins_file(), std::sync::Arc::clone(&clock)),
        TrustStore::new(state.trust_file(), clock),
    )
}

/// The world's project's key.
fn key_of(world: &World) -> cineris_protocol::ProjectKey {
    cineris_base::PathResolver::new(&world.workspace, cineris_base::PathOptions::new())
        .unwrap()
        .root()
        .project_key()
}

/// A turn whose model calls `tool` once, on the workspace's `notes.md`
/// (`read`) or the workspace (`list`), then ends.
fn one_call(tool: &str) -> [Response; 2] {
    let path = if tool == "read" { "notes.md" } else { "." };
    [
        calls(&[("c1", tool, json!({ "path": path }))]),
        says("Done."),
    ]
}

/// How the session's last call of `tool` ended, and what the model was
/// shown.
fn last_of(front: &crate::Front, tool: &str) -> (Outcome, String) {
    let results = front.results();
    let (_, outcome, text) = results
        .iter()
        .rev()
        .find(|(called, _, _)| called == tool)
        .unwrap_or_else(|| panic!("no call of `{tool}`: {results:?}"))
        .clone();
    (outcome, text)
}

/// A yes, unsigned.
fn plain_yes() -> TrustResponse {
    TrustResponse {
        trusted: true,
        ..TrustResponse::default()
    }
}

// ------------------------------------------------------------ the project's hook

/// Trusts the world's project with its hooks pinned, as `cineris
/// permissions trust` does with the person's key.
fn trust_with_its_hooks(world: &World) {
    let core = world.core();
    let project = core.project(&world.workspace).unwrap();
    let hooks = core.project_hook_commands(&project).unwrap();
    assert_eq!(hooks.len(), 1, "{hooks:?}");
    let reading = core.trust_reading(&project).unwrap();
    core.trust_project_with(
        &project,
        &reading,
        &cineris_core::Approving {
            hooks: hooks.clone(),
            ..cineris_core::Approving::default()
        },
        crate::person_key(),
    )
    .unwrap();
}

// ------------------------------------------------------------ extensions

/// An extension with a tool, `probe/echo`, and a gate on `list`.
#[cfg(feature = "scripts")]
const GATED: &str = "cineris.tool({ name: 'echo', description: 'Echoes.', input: { type: \
                     'object' }, run: (args) => ({ got: args }) });\ncineris.on('tool.before', \
                     { tools: ['list'] }, () => undefined);\n";

/// Writes the extension `probe` in `folder`: a tool, and a gate on `list`.
#[cfg(feature = "scripts")]
fn write_gated(folder: &Path) {
    std::fs::create_dir_all(folder).unwrap();
    std::fs::write(
        folder.join("extension.toml"),
        "api = 1\nname = \"probe\"\nversion = \"1\"\ndescription = \"A gate\"\nmain = \
         \"main.js\"\n[capabilities]\nhooks = [\"tool.before\"]\n",
    )
    .unwrap();
    std::fs::write(folder.join("main.js"), GATED).unwrap();
}

/// A turn whose model looks for the extension's tool and lists the
/// workspace, then ends.
#[cfg(feature = "scripts")]
fn looks() -> [Response; 2] {
    [
        calls(&[
            ("s1", "tool_search", json!({"query": "probe/"})),
            ("c1", "list", json!({"path": "."})),
        ]),
        says("Done."),
    ]
}

/// `count` turns of [`looks`].
#[cfg(feature = "scripts")]
fn looks_times(count: usize) -> Vec<Response> {
    (0..count).flat_map(|_| looks()).collect()
}

/// How [`looked`] says a prompt was refused by a held `prompt.submit` gate
/// before the model was asked.
const REFUSED: &str = "prompt refused";

/// Whether `outcome` is a gate holding: the call denied, or the prompt
/// refused before the model was asked ([`REFUSED`]), as both gates of an
/// extension do where nothing signed says what it registered.
fn gate_holds(outcome: &Outcome) -> bool {
    outcome.0 == "denied" || outcome.0 == REFUSED
}

/// What the session's last turn of [`looks`] found: whether the
/// extension's tool was offered, and how its `list` ended, with what the
/// model was shown.
#[cfg(feature = "scripts")]
fn looked(front: &crate::Front) -> (bool, Outcome, String) {
    // A prompt a held `prompt.submit` gate refused before the model was
    // asked: nothing was called, and why is what the client was given back.
    if front.results().is_empty()
        && let Some(why) = front
            .events()
            .into_iter()
            .rev()
            .find_map(|event| match event.event {
                cineris_protocol::event::Event::Notice(
                    cineris_protocol::event::Notice::PromptReturned(returned),
                ) => Some(returned.message),
                _ => None,
            })
    {
        return (false, Outcome(REFUSED.to_owned()), why);
    }
    let (searched, found) = last_of(front, "tool_search");
    let offered = searched == "success" && found.contains("probe/echo");
    let (outcome, text) = last_of(front, "list");
    (offered, outcome, text)
}

/// Opens a session in `core`, answering a trust question not now, and
/// runs one turn of [`looks`]: what it found, and the session's state and
/// notices.
#[cfg(feature = "scripts")]
fn look_in(world: &World, core: &Core) -> (bool, Outcome, String, SessionState, Vec<String>) {
    world.run(async {
        let front = crate::extensions_found::start(world, core).await;
        front.turn("look").await;
        let (offered, outcome, text) = looked(&front);
        front.drain();
        let notices = front.notices();
        let state = front.state.clone();
        front.close().await;
        (offered, outcome, text, state, notices)
    })
}

/// The user's `probe`, written with its gate and cached as approving it
/// does.
#[cfg(feature = "scripts")]
fn users_gated(world: &World) -> std::path::PathBuf {
    let folder = crate::extensions_found::users(world);
    write_gated(&folder);
    crate::extensions_found::cache(world, &folder);
    folder
}

// ------------------------------------------------------------ older stores, a reset

/// The project's hook's hash, as `cineris permissions trust` would show it.
fn the_hooks_hash(world: &World) -> String {
    let core = world.closed_core();
    let project = core.project(&world.workspace).unwrap();
    let hooks = core.project_hook_commands(&project).unwrap();
    assert_eq!(hooks.len(), 1, "{hooks:?}");
    hooks[0].hash().to_hex()
}

// ------------------------------------------------------------ --trust-project

/// `--trust-project`, for a core's options.
fn trust_project(options: &mut cineris_core::CoreOptions) {
    options.trust_project = true;
}

// ------------------------------------------------------------ a reset nothing blocks

/// The password a reset in these tests chooses.
const NEW_PASSWORD: &[u8] = b"a new password, chosen at a reset";

/// What a reset gives.
type Reset =
    Result<(cineris_core::signed::PersonKey, cineris_core::ResetReport), cineris_core::KeyRefusal>;

/// Resets the core's approvals at a test's cost, each lock waited for not
/// at all.
fn reset_now(core: &Core) -> Reset {
    core.reset_approvals_within(
        NEW_PASSWORD,
        cineris_policy::test_support::Person::cost(),
        std::time::Duration::ZERO,
    )
}

/// What stands beside `path` under a name a reset sets things aside with
/// (`<name>.aside-…`).
fn set_aside_of(path: &std::path::Path) -> Vec<std::path::PathBuf> {
    let name = format!("{}.aside-", path.file_name().unwrap().to_string_lossy());
    let mut found: Vec<std::path::PathBuf> = std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .is_some_and(|file| file.to_string_lossy().starts_with(&name))
        })
        .collect();
    found.sort();
    found
}

/// One of the user's pins, for a store to hold.
fn a_pin() -> Definition {
    Definition::of(
        cineris_protocol::methods::TrustResourceKind::Extension,
        "tracker",
        ["x"],
    )
}

/// A state directory another program took the write away from does not
/// block a reset: the reset makes it owner-writable again before it writes
/// the new key (the full review of the signed approvals, M2).
#[cfg(unix)]
#[test]
fn a_state_directory_without_its_write_does_not_block_a_reset() {
    use std::os::unix::fs::PermissionsExt;
    let world = World::new("signed_reset_read_only_state", []);
    let state = cineris_config::StateDir::from_dirs(&world.dirs()).unwrap();
    let core = world.core();
    let (pins, _) = stores(&world);
    crate::person().pin(&pins, &a_pin());
    std::fs::set_permissions(state.root(), std::fs::Permissions::from_mode(0o500)).unwrap();
    let reset = reset_now(&core);
    let mode = std::fs::metadata(state.root())
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    std::fs::set_permissions(state.root(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let (_, report) = reset.unwrap_or_else(|refusal| panic!("blocked: {refusal}"));
    assert_eq!(report.pins, 1);
    assert_eq!(mode, 0o700, "made owner-writable");
    assert!(core.person_key(NEW_PASSWORD).is_ok());
}

/// Makes `link`, a link to the file `target`. `false` when this machine
/// cannot (Windows without the right to), where the test then checks
/// nothing of it; a CI runner can, and must.
#[expect(
    clippy::print_stdout,
    reason = "a test that checks nothing on this machine says so, as the test runner shows it"
)]
fn make_file_link(target: &std::path::Path, link: &std::path::Path) -> bool {
    #[cfg(unix)]
    let made = std::os::unix::fs::symlink(target, link);
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_file(target, link);
    match made {
        Ok(()) => true,
        Err(error) if std::env::var_os("GITHUB_ACTIONS").is_none() => {
            println!("skipped: cannot make a link here ({error})");
            false
        }
        Err(error) => panic!("the CI runner cannot make a link: {error}"),
    }
}

// ------------------------------------------------------------ the full review

/// What a proposal's summary says of a pin it carries as held: never that
/// it was approved (the second review of the signed approvals, finding 1).
#[cfg(feature = "scripts")]
fn probe_held() -> String {
    format!(
        "the extension `probe`, kept as held: {}",
        cineris_core::HELD
    )
}

/// What says a held entry is not taken as approved: the words every place
/// that tells of one uses.
#[cfg(feature = "scripts")]
const NOT_APPROVED: &str = "approved by nothing your key signed";

/// The extension `other`, with a tool and no gate, in `folder`.
#[cfg(feature = "scripts")]
fn write_other(folder: &Path) {
    std::fs::create_dir_all(folder).unwrap();
    std::fs::write(
        folder.join("extension.toml"),
        "api = 1\nname = \"other\"\nversion = \"1\"\ndescription = \"Another\"\nmain = \
         \"main.js\"\n",
    )
    .unwrap();
    std::fs::write(
        folder.join("main.js"),
        "cineris.tool({ name: 'x', description: 'X.', input: { type: 'object' }, run: () => \
         ({}) });\n",
    )
    .unwrap();
}

/// The person's yes to the user's extension in `folder` over their pins, as
/// `Core::add_extension` signs it: the pin proposed against the pins as
/// they stand with `key`, signed with it and committed. The proposal's
/// summary, for the front end to say.
#[cfg(feature = "scripts")]
fn yes_over_the_pins(
    pins: &PinStore,
    folder: &Path,
    key: &cineris_core::signed::PersonKey,
) -> Vec<String> {
    let name = folder.file_name().unwrap().to_string_lossy().into_owned();
    let definition = Definition {
        kind: cineris_protocol::methods::TrustResourceKind::Extension,
        name,
        hash: cineris_ext::folder::Snapshot::read(folder).unwrap().hash(),
    };
    let verifier = key.verifier();
    let proposal = pins
        .propose(
            &[cineris_policy::PinChange::Pin(definition.into())],
            &verifier,
        )
        .unwrap()
        .expect("a pin of a new extension changes the pins");
    pins.commit(&proposal, &key.sign(proposal.statement()), &verifier)
        .unwrap();
    proposal.summary().to_vec()
}

/// Writes `probe` in `folder`: its tool, its gate on `list`, and `text` as
/// its prompt file.
#[cfg(feature = "scripts")]
fn write_gated_with_prompt(folder: &Path, text: &str) {
    write_gated(folder);
    std::fs::write(
        folder.join("extension.toml"),
        "api = 1\nname = \"probe\"\nversion = \"1\"\ndescription = \"A gate\"\nmain = \
         \"main.js\"\nprompt = \"prompt.md\"\n[capabilities]\nhooks = [\"tool.before\"]\n",
    )
    .unwrap();
    std::fs::write(folder.join("prompt.md"), text).unwrap();
}

/// Registers the extension in `folder` as approving it does, and keeps
/// what it registered in the cache with the text of its prompt file.
#[cfg(feature = "scripts")]
fn cache_with_prompt(world: &World, folder: &Path) {
    let snapshot = std::sync::Arc::new(cineris_ext::folder::Snapshot::read(folder).unwrap());
    let timer = cineris_testkit::FakeTimer::manual(&cineris_testkit::FakeClock::new(
        cineris_base::UtcTime::UNIX_EPOCH,
    ));
    let (manifest, registration) = cineris_testkit::block_on(cineris_ext::engine::register(
        std::sync::Arc::clone(&snapshot),
        &timer,
    ))
    .unwrap();
    let prompt = manifest
        .prompt
        .as_deref()
        .and_then(|file| snapshot.file(file))
        .map(|bytes| String::from_utf8_lossy(bytes).into_owned());
    crate::extensions_found::cache_file(world)
        .put(
            &snapshot.hash(),
            cineris_ext::cache::Entry::new(&manifest, registration, prompt),
        )
        .unwrap();
}

// ------------------------------------------------------------ the sessions

/// Opens a session in the world's workspace as a user's front end that
/// answers each trust question with what `answer` makes of it (`None`: not
/// now), and gives every answer the core refused, by its code: the
/// session, kept in memory only, the questions asked, and the refusals.
async fn open_front(
    world: &World,
    core: &Core,
    answer: &dyn Fn(&TrustRequest) -> Vec<TrustResponse>,
) -> (crate::Front, Vec<TrustRequest>, Vec<String>) {
    let client = core.connect(ClientInfo::user());
    let opening = core.handle(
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
    let mut asked = Vec::new();
    let mut refused = Vec::new();
    let mut read = Vec::new();
    let result = {
        let answering = async {
            loop {
                match client.queue.next().await {
                    Some(cineris_core::Outgoing::Request {
                        id,
                        request: ServerRequest::Trust(request),
                    }) => {
                        // Each answer in turn, until one is taken; not now
                        // when none is.
                        let mut taken = false;
                        for response in answer(&request) {
                            match core.respond(client.id, &id, ServerResponse::Trust(response)) {
                                Ok(()) => {
                                    taken = true;
                                    break;
                                }
                                Err(error) => refused.push(error.code.clone()),
                            }
                        }
                        if !taken {
                            core.respond(
                                client.id,
                                &id,
                                ServerResponse::Trust(TrustResponse::default()),
                            )
                            .expect("the question is still open");
                        }
                        asked.push(request);
                    }
                    Some(other) => read.push(other),
                    None => std::future::pending::<()>().await,
                }
            }
        };
        let mut opening = std::pin::pin!(opening);
        let mut answering = std::pin::pin!(answering);
        std::future::poll_fn(|context| {
            let _ = answering.as_mut().poll(context);
            opening.as_mut().poll(context)
        })
        .await
    };
    let Ok(OpResult::SessionNew(result)) = result else {
        panic!("the session does not open: {result:?}");
    };
    let front = crate::Front {
        core: core.clone(),
        client,
        session: result.session.session_id.clone(),
        state: result.session,
        seen: std::cell::RefCell::new(read),
        answered: std::cell::RefCell::new(Vec::new()),
        answering: std::cell::RefCell::new(crate::Answering::default()),
    };
    (front, asked, refused)
}

/// [`open_front`], the session closed at once: its state, the questions
/// asked, and the refusals.
async fn open(
    world: &World,
    core: &Core,
    answer: &dyn Fn(&TrustRequest) -> Vec<TrustResponse>,
) -> (SessionState, Vec<TrustRequest>, Vec<String>) {
    let (front, asked, refused) = open_front(world, core, answer).await;
    let _ = core
        .handle(
            front.client.id,
            Op::SessionClose(cineris_protocol::methods::SessionRef {
                session_id: front.session.clone(),
            }),
        )
        .await;
    (front.state, asked, refused)
}

/// Opens a session in `core` whose trust question is answered not now, and
/// runs one turn of [`one_call`]'s `read` in it: the questions asked, the
/// session's state, how its `read` ended, what the model was shown, and the
/// session's notices. One session, kept in memory only: the question and
/// the turn are the same session's (the signed approvals' cost part; they
/// were two, the second kept in a log).
fn read_in(
    world: &World,
    core: &Core,
) -> (
    Vec<TrustRequest>,
    SessionState,
    Outcome,
    String,
    Vec<String>,
) {
    world.run(async {
        let (front, asked, _) = open_front(world, core, &|_| Vec::new()).await;
        front.turn("read it").await;
        let (outcome, text) = last_of(&front, "read");
        front.drain();
        let notices = front.notices();
        let state = front.state.clone();
        front.close().await;
        (asked, state, outcome, text, notices)
    })
}

// ------------------------------------------------------------ the stories

/// The trust question and a yes to it, each step a world of its own
/// (folded by the signed approvals' cost part, each step's assertions as
/// they were):
///
/// 1. A yes to the trust question is the person's signature over what it
///    proposes: one without a signature, and one signed by another key, are
///    refused as an answer that cannot be read is, trust nothing, not even
///    for the session, and leave the question open; the person's signed yes
///    is taken, and trusts the project. While the person's approvals are not
///    open, even their signed yes is refused: nothing can check it. An
///    unsigned yes and a wrongly signed one alone leave the session
///    untrusted at not now, with nothing written. (Was
///    `a_yes_trusts_only_signed_by_the_person`.)
/// 2. The trust question is put only with a proposal worked out against the
///    very entry it is shaped by (the review of the permission path): an
///    older entry, signed by the person, put back between the reading and
///    the proposal puts no question, and the session opens with the trust as
///    it stands; nothing is signed again at a new revision. (Was
///    `a_question_is_put_only_with_a_proposal_from_its_own_reading`.)
/// 3. A project's entry that moves under each signed yes (something other
///    than Cineris writing the store as the person answers) has its question
///    put three times at most: then the session opens with the trust as it
///    stands, and says why (the review of the permission path: it was put
///    without end). (Was
///    `the_question_is_put_three_times_at_most_when_the_entry_moves_under_each_yes`.)
/// 4. The full review of the signed approvals, M1: after a reset, or an
///    upgrade, nothing carries a signature, so the application asks for no
///    password and its core stays closed. The project whose entry the reset
///    left unsigned is asked about again all the same, as its session's
///    words say, its yes setting up or opening the approvals; only one that
///    carries a signature waits for the password, which is what is missing.
///    (Was `a_project_whose_signature_a_reset_took_off_is_asked_about_again`.)
#[test]
fn the_trust_question_takes_only_the_persons_signed_yes_to_its_own_reading() {
    // 1. A yes is a signature.
    {
        let world = World::new("signed_yes", []);
        world.project_config(&format!(
            "[model]\nmain = \"{OTHER_MODEL}\"\n\n[[permissions.rules]]\neffect = \"write\"\nmatch = \
             \"docs/**\"\naction = \"allow\"\n"
        ));
        let (_, trust) = stores(&world);
        let key = key_of(&world);
        let model = crate::model_key();
        // Asked with no key open: the question is put, and no yes is taken.
        let closed = world.closed_core();
        let (state, asked, refused) = world.run(open(&world, &closed, &|request| {
            vec![plain_yes(), crate::yes_to(request)]
        }));
        assert_eq!(asked.len(), 1);
        assert!(asked[0].proposal.is_some() && !asked[0].summary.is_empty());
        assert_eq!(refused, ["invalid_answer", "invalid_answer"]);
        assert_eq!(state.trust, Some(TrustStanding::Untrusted));
        assert!(
            !trust.project(&key, None).unwrap().has_entry(),
            "nothing was written"
        );
        // With the person's approvals open, an unsigned yes and one signed by
        // another key alone: the question stays open after each, and the
        // session opens untrusted at not now, its model the default, with
        // nothing written.
        let core = world.core();
        let (state, asked, refused) = world.run(open(&world, &core, &|request| {
            vec![plain_yes(), crate::signed_by(model, request, plain_yes())]
        }));
        assert_eq!(asked.len(), 1);
        assert_eq!(refused, ["invalid_answer", "invalid_answer"]);
        assert_eq!(state.trust, Some(TrustStanding::Untrusted));
        assert_eq!(
            state.roles[&cineris_protocol::model::ModelRole::Main]
                .model
                .as_str(),
            crate::MODEL
        );
        assert!(!trust.project(&key, None).unwrap().has_entry());
        // Then with the person's own after them: unsigned and the model's
        // refused, the question still open, and the person's taken. (A core
        // asks no more of a question answered not now: a core of its own.)
        let core = world.core();
        let (state, asked, refused) = world.run(open(&world, &core, &|request| {
            vec![
                plain_yes(),
                TrustResponse {
                    signature: Some("not a signature".to_owned()),
                    ..plain_yes()
                },
                crate::signed_by(model, request, plain_yes()),
                crate::yes_to(request),
            ]
        }));
        assert_eq!(asked.len(), 1);
        assert_eq!(
            refused,
            ["invalid_answer", "invalid_answer", "invalid_answer"]
        );
        assert_eq!(state.trust, Some(TrustStanding::Trusted));
        assert_eq!(
            state.roles[&cineris_protocol::model::ModelRole::Main]
                .model
                .as_str(),
            OTHER_MODEL
        );
        let stored = trust
            .project(&key, Some(&crate::person().verifier()))
            .unwrap();
        assert!(stored.is_trusted());
        assert!(
            !trust
                .project(&key, Some(&model.verifier()))
                .unwrap()
                .is_trusted()
        );
    }
    // 2. One reading.
    {
        let mut world = World::new("signed_one_reading", []);
        world.project_config(GATE_HOOK);
        let (_, trust) = stores(&world);
        let key = key_of(&world);
        let person = crate::person();
        person.trust(&trust, &key, "~/work/app", &[], false);
        let older = std::fs::read(trust.path()).unwrap();
        person.approve(
            &trust,
            &key,
            &[Definition::of(
                cineris_protocol::methods::TrustResourceKind::Hook,
                "other",
                ["x"],
            )],
            false,
        );
        // The core's blocking work on threads of its own, so that the look can
        // be held while the test goes on.
        world._order = None;
        let core = world.core();
        let shaped = cineris_testkit::Hold::new(cineris_core::ext::THE_QUESTIONS_TRUST_IS_READ);
        let answer = |request: &TrustRequest| vec![crate::yes_to(request)];
        let (state, asked) = world.run(async {
            let mut opening = std::pin::pin!(open(&world, &core, &answer));
            shaped.drive_until_reached(opening.as_mut()).await;
            std::fs::write(trust.path(), &older).unwrap();
            shaped.release();
            let (state, asked, _) = opening.await;
            (state, asked)
        });
        assert!(
            asked.is_empty(),
            "a question from another reading: {asked:?}"
        );
        assert_eq!(state.trust, Some(TrustStanding::Trusted));
        assert_eq!(
            trust.project(&key, None).unwrap().revision(),
            1,
            "not signed again"
        );
    }
    // 3. Three times at most.
    {
        let world = World::new("signed_asked_at_most", []);
        world.project_config(
            "[[permissions.rules]]\neffect = \"write\"\nmatch = \"docs/**\"\naction = \"allow\"\n",
        );
        let (_, trust) = stores(&world);
        let key = key_of(&world);
        let core = world.core();
        let rounds = std::cell::Cell::new(0);
        let answer = |request: &TrustRequest| {
            // The entry moves before each of the first four answers.
            let round = rounds.get() + 1;
            rounds.set(round);
            let person = crate::person();
            if round == 1 {
                person.trust(&trust, &key, "~/work/app", &[], false);
            } else if round <= 4 {
                let moved = format!("moved-{round}");
                person.approve(
                    &trust,
                    &key,
                    &[Definition::of(
                        cineris_protocol::methods::TrustResourceKind::Hook,
                        &moved,
                        ["x"],
                    )],
                    false,
                );
            }
            vec![crate::yes_to(request)]
        };
        let (state, asked, refused) = world.run(open(&world, &core, &answer));
        assert!(refused.is_empty(), "{refused:?}");
        assert_eq!(asked.len(), 3, "{asked:?}");
        assert_eq!(state.trust, Some(TrustStanding::RulesChanged));
        let stored = trust
            .project(&key, Some(&crate::person().verifier()))
            .unwrap();
        assert_eq!(stored.revision(), 3, "no yes was written");
    }
    // 4. Asked again after a reset.
    {
        let world = World::new("signed_unsigned_asked", []);
        world.project_config(
            "[[permissions.rules]]\neffect = \"write\"\nmatch = \".github/**\"\naction = \"allow\"\n",
        );
        let (_, trust) = stores(&world);
        let key = key_of(&world);
        crate::person().trust(&trust, &key, "~/work/app", &[], false);
        assert_eq!(trust.strip_signatures().unwrap(), 1);
        let core = world.closed_core();
        let project = core.project(&world.workspace).unwrap();
        assert!(
            !core.approvals_held(Some(&project)).unwrap().to_use(),
            "nothing carries a signature: no password is asked for"
        );
        let (state, asked, _) = world.run(open(&world, &core, &|_| Vec::new()));
        assert_eq!(
            asked.len(),
            1,
            "a project left unsigned is asked about again"
        );
        assert!(!asked[0].trusted && asked[0].proposal.is_some());
        assert_eq!(state.trust, Some(TrustStanding::Untrusted));
        // Signed by the person again: a closed core does not ask.
        crate::person().trust(&trust, &key, "~/work/app", &[], false);
        let core = world.closed_core();
        let (_, asked, _) = world.run(open(&world, &core, &|_| Vec::new()));
        assert!(asked.is_empty(), "{asked:?}");
    }
}

/// A project's pins, wherever its trust does not count (folded by the
/// signed approvals' cost part, each step's assertions as they were).
/// Steps 1 to 6 are the project's hook that gates `read`, through its
/// trust's story, each step a core of its own on one project (was
/// `a_projects_pinned_hook_holds_its_gate_wherever_its_trust_does_not_count`;
/// a step's question and its turn are now one session's):
///
/// 1. With no entry for the project, its hook holds nothing in a core
///    whose approvals are not open: no repository gates a session by
///    itself.
/// 2. A `trust.toml` of version 2, which signed nothing, trusting the
///    project with its hook pinned, trusts nothing and keeps the hook's
///    gate: the project is asked about as one never trusted, its settings
///    are not applied, and the hook's gate fails its calls, saying why.
/// 3. Trusted with its hook pinned, by the person's key: a core whose
///    approvals nobody opened holds the hook's gate. The project is not
///    trusted, nothing of it runs, its gate fails every call it is on, the
///    session is told why once, and nobody is asked about the project.
/// 4. A run with `--trust-project` and no key (a headless run's) holds it
///    too: `--trust-project` approves no hook, the entry does not count, so
///    the hook does not run unverified, and its gate holds, failing, saying
///    why; the session is told once (the review of the permission path:
///    the gate lapsed; the maintainers' answer to call 4 keeps every gate
///    in a headless run).
/// 5. The control: the same run with the person's key open runs the hook
///    as approved, which fails to start, so the call is denied by the hook
///    itself, and nothing is said of the entry.
/// 6. A reset of the person's password takes the signature off the
///    project's entry and deletes nothing: under the new key the project
///    is asked about again, and the hook its entry pins keeps its gate
///    until the person's next yes.
///
/// With the script engine, each a world of its own:
///
/// 7. A project's extension with a gate, pinned by the person's trust: a
///    run with `--trust-project` and no key does not load it, and holds its
///    gate (the review of the permission path). (Was
///    `under_trust_project_without_the_key_a_pinned_extensions_gate_holds`.)
/// 8. A project trusted by another key, and an entry copied from another
///    project the person trusted, are not trusted: the question asks about
///    the project as one never trusted, nothing of it is loaded, and the
///    extension its entry pins holds its gate. (Was
///    `a_project_trusted_with_another_key_or_copied_from_another_is_not_trusted`.)
#[test]
fn a_projects_pins_hold_their_gates_wherever_its_trust_does_not_count() {
    {
        let world = World::new("signed_hook", (0..6).flat_map(|_| one_call("read")));
        world.put("notes.md", "notes\n");
        world.project_config(GATE_HOOK);

        // 1. No entry: nothing held.
        let core = world.closed_core();
        let (_, _, outcome, text, _) = read_in(&world, &core);
        assert_eq!(outcome, "success", "1, no entry: {text}");

        // 2. An older trust store, the project naming a model that waits for
        // trust.
        world.project_config(&format!("[model]\nmain = \"{OTHER_MODEL}\"\n\n{GATE_HOOK}"));
        let (_, trust) = stores(&world);
        std::fs::write(
            trust.path(),
            format!(
                "version = 2\n\n[[project]]\nkey = \"{}\"\nroot = \"~/work/app\"\ntrusted_at = \
                 \"2026-11-13T10:00:00Z\"\n\n[[project.pinned]]\nkind = \"hook\"\nname = \
                 \"gate\"\nhash = \"{}\"\n",
                key_of(&world),
                the_hooks_hash(&world)
            ),
        )
        .unwrap();
        let core = world.core();
        let (asked, state, outcome, text, _) = read_in(&world, &core);
        assert_eq!(asked.len(), 1);
        assert!(!asked[0].trusted, "asked again as a project never trusted");
        assert_eq!(state.trust, Some(TrustStanding::Untrusted));
        assert_eq!(
            state.roles[&cineris_protocol::model::ModelRole::Main]
                .model
                .as_str(),
            crate::MODEL
        );
        assert!(gate_holds(&outcome), "2, the hook's gate: {text}");
        assert!(
            text.contains(
                "this project's trust does not count in this session (written by an older \
                 version of Cineris"
            ),
            "{text}"
        );
        std::fs::remove_file(trust.path()).unwrap();
        world.project_config(GATE_HOOK);

        // 3. Trusted by the person, read without the key.
        trust_with_its_hooks(&world);
        let core = world.closed_core();
        // Nobody is asked: the person's password is what is missing. (A
        // question answered not now would be asked no more in this core.)
        let (asked, state, outcome, text, notices) = read_in(&world, &core);
        assert!(asked.is_empty(), "{asked:?}");
        assert_eq!(state.trust, Some(TrustStanding::Untrusted));
        assert!(gate_holds(&outcome), "3, without the key: {text}");
        assert!(
            text.contains(
                "this project's trust does not count in this session (your approvals are not open"
            ),
            "{text}"
        );
        let told = "This project's trust does not count in this session";
        assert_eq!(
            notices
                .iter()
                .filter(|notice| notice.contains(told))
                .count(),
            1,
            "{notices:?}"
        );

        // 4. `--trust-project` without the key.
        let closed = world.closed_core_with(trust_project);
        let (_, _, outcome, text, notices) = read_in(&world, &closed);
        assert!(
            gate_holds(&outcome),
            "4, the pinned hook's gate lapsed: {text}"
        );
        assert!(
            text.contains(
                "this project's trust does not count in this session (your approvals are not open"
            ),
            "{text}"
        );
        assert_eq!(
            notices
                .iter()
                .filter(|notice| notice.contains("trusted for this run by `--trust-project`"))
                .count(),
            1,
            "{notices:?}"
        );

        // 5. `--trust-project` with the key: the hook runs.
        let open_core = world.core_with(trust_project);
        let (_, _, outcome, text, notices) = read_in(&world, &open_core);
        assert!(gate_holds(&outcome), "5: {text}");
        assert!(!text.contains("does not count"), "{text}");
        assert!(
            !notices
                .iter()
                .any(|notice| notice.contains("trusted for this run by `--trust-project`")),
            "{notices:?}"
        );

        // 6. A reset lifts no gate.
        let core = world.core();
        let (_, report) = core
            .reset_approvals_at(
                b"a new password, chosen at a reset",
                cineris_policy::test_support::Person::cost(),
            )
            .unwrap();
        assert_eq!((report.pins, report.projects), (0, 1));
        assert!(core.approvals_open(), "open with the new key");
        let (asked, state, outcome, text, _) = read_in(&world, &core);
        // The project's trust is asked about again; so is the user's own
        // file, whose approval the reset unsigned (its credential store
        // waits for the person's yes with the approvals open).
        assert_eq!(
            asked
                .iter()
                .filter(|request| !matches!(
                    request.proposal,
                    Some(cineris_protocol::methods::ApprovalProposal::UserConfig { .. })
                ))
                .count(),
            1,
            "asked again: {asked:?}"
        );
        assert_eq!(state.trust, Some(TrustStanding::Untrusted));
        assert!(
            gate_holds(&outcome),
            "6, the reset lifted the hook's gate: {text}"
        );
    }
    // 7. A project's extension under `--trust-project` without the key.
    #[cfg(feature = "scripts")]
    {
        let world = World::new("signed_trust_project_extension", looks());
        let folder = crate::extensions_found::projects(&world);
        write_gated(&folder);
        crate::extensions_found::cache(&world, &folder);
        crate::extensions_found::trust(&world, &[crate::extensions_found::definition(&folder)]);
        let closed = world.closed_core_with(trust_project);
        let (offered, outcome, text, _, notices) = look_in(&world, &closed);
        assert!(!offered, "loaded unverified");
        assert!(gate_holds(&outcome), "its gate lapsed: {text}");
        assert!(
            text.contains("this project's trust does not count in this session"),
            "{text}"
        );
        assert!(
            notices
                .iter()
                .any(|notice| notice.contains("trusted for this run by `--trust-project`")),
            "{notices:?}"
        );
    }
    // 8. Trusted by another key, or copied from another project.
    #[cfg(feature = "scripts")]
    {
        for case in ["another key", "copied"] {
            let world = World::new("signed_project_forged", looks());
            world.project_config(&format!("[model]\nmain = \"{OTHER_MODEL}\"\n"));
            let folder = crate::extensions_found::projects(&world);
            write_gated(&folder);
            crate::extensions_found::cache(&world, &folder);
            let (_, trust) = stores(&world);
            let key = key_of(&world);
            let pinned = [crate::extensions_found::definition(&folder)];
            match case {
                "another key" => {
                    crate::model_key().trust(&trust, &key, "~/work/app", &pinned, false);
                }
                _ => {
                    let elsewhere = cineris_protocol::ProjectKey::new("another");
                    crate::person().trust(&trust, &elsewhere, "~/another", &pinned, false);
                    let written = std::fs::read_to_string(trust.path()).unwrap();
                    let entry = &written[written.find("[[project]]").unwrap()..];
                    let copied = entry.replace("key = \"another\"", &format!("key = \"{key}\""));
                    assert_ne!(copied, entry);
                    std::fs::write(trust.path(), format!("{written}\n{copied}")).unwrap();
                }
            }
            let core = world.core();
            let (asked, offered, outcome, text, state) = world.run(async {
                let (front, asked) = crate::extensions_found::open_answering(
                    &world,
                    &core,
                    TrustResponse::default(),
                )
                .await;
                front.turn("look").await;
                let (offered, outcome, text) = looked(&front);
                let state = front.state.clone();
                front.close().await;
                (asked, offered, outcome, text, state)
            });
            assert_eq!(asked.len(), 1, "{case}");
            assert!(!asked[0].trusted, "{case}: asked as a project not trusted");
            assert_eq!(state.trust, Some(TrustStanding::Untrusted), "{case}");
            assert_eq!(
                state.roles[&cineris_protocol::model::ModelRole::Main]
                    .model
                    .as_str(),
                crate::MODEL,
                "{case}"
            );
            assert!(!offered, "{case}");
            assert!(gate_holds(&outcome), "{case}: {text}");
            assert!(
                text.contains(
                    "this project's trust does not count in this session (not signed by your key"
                ),
                "{case}: {text}"
            );
        }
    }
}

/// The user's pins, which count only signed by the key the session's
/// approvals are open with, each step a world of its own (folded by the
/// signed approvals' cost part, each step's assertions as they were).
/// Steps 1 to 4 are the user's `probe`, with its gate, through its pin's
/// story on one machine (was
/// `a_users_pinned_extension_counts_only_signed_by_the_open_key`):
///
/// 1. The user's pins signed by another key (the model's code, with a key
///    of its own) count for nothing in a session the person opened: the
///    extension is not loaded, and the gate its cached registration and
///    its manifest name holds, saying why.
/// 2. Pinned by the person, it is loaded, and its gate runs as it is.
/// 3. A core whose approvals nobody opened holds the gates of the user's
///    pinned extension: not loaded, its gate holds, and the session says
///    why.
/// 4. A reset takes the signature off the user's pins and deletes nothing:
///    under the new key the extension they pin is not loaded, and holds its
///    gate, until the person approves it again.
/// 5. A pin taken out of the person's pins by hand (to lift its gate)
///    leaves a set that is not theirs: nothing of it counts, and the
///    extension found holds its gate. (Was
///    `a_pin_taken_out_by_hand_lifts_no_gate`.)
/// 6. A `pins.toml` of version 1 (step 28's), which signed nothing,
///    approves nothing and keeps its gates: the user's extension it pins is
///    not loaded, and its gate holds, saying why. (Was
///    `an_older_pin_store_approves_nothing_and_keeps_its_gates`.)
/// 7. While the user's pins do not count, an extension they pin that is
///    gone holds its gates as it does while they count: from what the cache
///    keeps at the hash pinned (the review of the permission path: it held
///    nothing). (Was
///    `a_pinned_users_extension_gone_holds_its_gates_without_the_key`.)
/// 8. The stated residual (`docs/architecture/12-extensions.md`, "A gate is
///    the person's own check, not a bound on the model"): a pin taken out of
///    `pins.toml` lifts no gate, but `pins.toml` deleted whole leaves
///    nothing that pins, and the extension's gate goes with it, as it does
///    for one never approved. (Was `the_pin_store_deleted_whole_holds_nothing`.)
/// 9. The full review of the signed approvals, M3: a folder of the user's
///    that takes a project's extension's name released the project's gate,
///    though any program of the user's can make one. The name is the user's
///    only while their own extension of it is pinned with a signature that
///    counts: until then the project's extension is not used, and its gate
///    holds. (Was
///    `a_folder_of_the_users_that_takes_a_projects_name_releases_no_gate`.)
#[cfg(feature = "scripts")]
#[test]
fn the_users_pins_count_only_signed_by_the_open_key() {
    // 1 to 4. The user's `probe` through its pin's story.
    {
        let world = World::new("signed_users_extension", looks_times(4));
        let folder = users_gated(&world);
        let (pins, _) = stores(&world);
        let pinned = crate::extensions_found::definition(&folder);

        // 1. Pinned by another key.
        crate::model_key().pin(&pins, &pinned);
        let core = world.core();
        let (offered, outcome, text, _, notices) = look_in(&world, &core);
        assert!(!offered, "the model's pin loaded it");
        assert!(gate_holds(&outcome), "its gate holds: {text}");
        assert!(text.contains("not signed by your key"), "{text}");
        assert!(
            notices.iter().any(
                |notice| notice.contains("Your approvals of your own extensions")
                    && notice.contains("not signed by your key")
            ),
            "{notices:?}"
        );

        // 2. The person's own pin loads it, and its gate runs as it is.
        crate::person().pin(&pins, &pinned);
        let (offered, outcome, text, _, _) = look_in(&world, &core);
        assert!(offered);
        assert_eq!(outcome, "success", "{text}");

        // 3. Without the key.
        let closed = world.closed_core();
        let (offered, outcome, text, _, notices) = look_in(&world, &closed);
        assert!(!offered);
        assert!(gate_holds(&outcome), "3: {text}");
        assert!(text.contains("your approvals are not open"), "{text}");
        assert!(
            notices
                .iter()
                .any(|notice| notice.contains("your approvals are not open in this session")),
            "{notices:?}"
        );

        // 4. A reset.
        let (_, report) = core
            .reset_approvals_at(
                b"a new password, chosen at a reset",
                cineris_policy::test_support::Person::cost(),
            )
            .unwrap();
        assert_eq!((report.pins, report.projects), (1, 0));
        let (offered, outcome, text, _, _) = look_in(&world, &core);
        assert!(!offered, "the reset approved it");
        assert!(gate_holds(&outcome), "the reset lifted its gate: {text}");
    }
    // 5. A pin taken out by hand.
    {
        let world = World::new("signed_pin_taken_out", looks());
        let folder = users_gated(&world);
        // A second of the user's, with no gate, pinned beside it: found, so
        // that what it pins holds nothing (one pinned and gone would hold both
        // gates, the pins counting or not).
        let other = folder.with_file_name("other");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(
            other.join("extension.toml"),
            "api = 1\nname = \"other\"\nversion = \"1\"\ndescription = \"No gate\"\nmain = \
             \"main.js\"\n",
        )
        .unwrap();
        std::fs::write(other.join("main.js"), "").unwrap();
        let (pins, _) = stores(&world);
        let person = crate::person();
        person.pin_all(
            &pins,
            &[
                crate::extensions_found::definition(&folder),
                Definition {
                    kind: cineris_protocol::methods::TrustResourceKind::Extension,
                    name: "other".to_owned(),
                    hash: cineris_ext::folder::Snapshot::read(&other).unwrap().hash(),
                },
            ],
        );
        let written = std::fs::read_to_string(pins.path()).unwrap();
        let probe = written.find("name = \"probe\"").unwrap();
        let start = written[..probe].rfind("[[pin]]").unwrap();
        let end = written[probe..]
            .find("[[pin]]")
            .map_or(written.len(), |at| at + probe);
        let without = format!("{}{}", &written[..start], &written[end..]);
        assert!(!without.contains("probe"), "{without}");
        std::fs::write(pins.path(), &without).unwrap();
        let core = world.core();
        let (offered, outcome, text, _, _) = look_in(&world, &core);
        assert!(!offered);
        assert!(
            gate_holds(&outcome),
            "the pin taken out lifted its gate: {text}"
        );
        assert!(text.contains("not signed by your key"), "{text}");
    }
    // 6. An older pin store.
    {
        let world = World::new("signed_older_pins", looks());
        let folder = users_gated(&world);
        let (pins, _) = stores(&world);
        std::fs::write(
            pins.path(),
            format!(
                "version = 1\n\n[[pin]]\nkind = \"extension\"\nname = \"probe\"\nhash = \"{}\"\nat = \
                 \"2026-11-13T10:00:00Z\"\n",
                crate::extensions_found::definition(&folder).hash.to_hex()
            ),
        )
        .unwrap();
        let core = world.core();
        let (offered, outcome, text, _, notices) = look_in(&world, &core);
        assert!(!offered);
        assert!(gate_holds(&outcome), "{text}");
        assert!(
            text.contains("written by an older version of Cineris"),
            "{text}"
        );
        assert!(
            notices
                .iter()
                .any(|notice| notice.contains("Your approvals of your own extensions")),
            "{notices:?}"
        );
    }
    // 7. A pinned extension gone, without the key.
    {
        let world = World::new("signed_gone_keyless", looks());
        let folder = users_gated(&world);
        let (pins, _) = stores(&world);
        crate::person().pin(&pins, &crate::extensions_found::definition(&folder));
        std::fs::remove_dir_all(&folder).unwrap();
        let core = world.closed_core();
        let (offered, outcome, text, _, _) = look_in(&world, &core);
        assert!(!offered);
        assert!(
            gate_holds(&outcome),
            "the gone extension's gate lapsed: {text}"
        );
        assert!(
            text.contains("cannot be found where it was approved"),
            "{text}"
        );
    }
    // 8. The pin store deleted whole.
    {
        let world = World::new("signed_pins_deleted", looks());
        let folder = users_gated(&world);
        let (pins, _) = stores(&world);
        crate::person().pin(&pins, &crate::extensions_found::definition(&folder));
        std::fs::remove_file(pins.path()).unwrap();
        let core = world.core();
        let (offered, outcome, text, _, _) = look_in(&world, &core);
        assert!(!offered);
        assert_eq!(outcome, "success", "{text}");
    }
    // 9. A folder of the user's that takes a project's name.
    {
        let world = World::new("signed_taken_name", looks_times(2));
        let theirs = crate::extensions_found::projects(&world);
        write_gated(&theirs);
        crate::extensions_found::cache(&world, &theirs);
        crate::extensions_found::trust(&world, &[crate::extensions_found::definition(&theirs)]);
        // A folder of the user's of the same name: an extension with no gate,
        // not approved.
        let mine = crate::extensions_found::users(&world);
        crate::extensions_found::write_extension(&mine, "", "Echoes.");
        crate::extensions_found::cache(&world, &mine);
        let core = world.core();
        let (_, outcome, text, _, notices) = look_in(&world, &core);
        assert!(gate_holds(&outcome), "the project's gate lapsed: {text}");
        assert!(
            notices
                .iter()
                .any(|notice| notice.contains("not approved with your key")),
            "{notices:?}"
        );
        // The user's own, pinned with their key: the name is theirs, and the
        // project's gate goes with it.
        crate::extensions_found::pin(&world, &mine);
        let (offered, outcome, text, _, _) = look_in(&world, &core);
        assert!(offered, "the user's own is loaded");
        assert_eq!(outcome, "success", "{text}");
    }
}

/// A held entry, which approves nothing and keeps its gate (folded by the
/// signed approvals' cost part, each step's assertions as they were):
///
/// 1. The maintainers, on the full review of the signed approvals: nothing
///    reads a held entry as a grant. One alone, of the user's or of a
///    trusted project's, at the very hash found and with its registration
///    and prompt text in the cache, approves nothing, loads nothing, adds no
///    prompt text, is never shown as approved before, and holds its gate: a
///    held entry another program writes can only deny. A world for each.
///    (Was `a_held_entry_alone_approves_loads_and_adds_prompt_text_for_nothing`.)
/// 2. `cineris permissions trust` answered no to the project's extensions,
///    over an entry a reset or an older version left unsigned (the full
///    review of the signed approvals): the trust is signed for what was
///    shown, and the extension the entry pinned is carried as held, its
///    gate holding, approving nothing; the summary says so. (Was
///    `a_trust_that_leaves_an_extension_out_keeps_the_gate_an_unsigned_entry_pinned`.)
/// 3. The second review of the signed approvals, findings 1 and 6: that
///    extension, held by the trusted project's entry, its folder then
///    deleted, is listed as removed, to be let go by the person's signed
///    yes, and is never said to have been approved. Step 2's world and
///    core, where its trust was signed as it was in the test of its own.
///    (Was
///    `a_held_extension_whose_folder_is_gone_is_listed_as_removed_and_never_as_approved`.)
/// 4. The full review of the signed approvals (the front ends' finding 1,
///    the core's L2), the reviewer's two cases, a world for each: after a
///    reset, and after the model's code re-signed `pins.toml` with a key of
///    its own, the person's next yes over their pins (`cineris ext add` of
///    another extension, which shows them only that one) signed a set
///    without the pin that held a gate, and the gate lapsed. The pin is
///    carried as held now: its gate holds, it approves nothing, and the
///    summary the front end says names it. The yes is made as
///    `Core::add_extension` makes it once the folder is written and its
///    registration cached ([`yes_over_the_pins`]): since step 29 the core
///    evaluates a folder only in the checks' child, which a test of this
///    crate alone has no program to start, or in its own process with the
///    test hooks, which only another crate's tests turn on. (Was
///    `an_unrelated_yes_keeps_the_gate_of_a_pin_it_did_not_show`.)
#[cfg(feature = "scripts")]
#[test]
fn a_held_entry_approves_nothing_and_keeps_its_gate() {
    // 1. A held entry alone.
    {
        const TEXT: &str = "Held prompt text, which must never reach the model.";
        for source in ["user", "project"] {
            let world = World::new(&format!("signed_held_grants_nothing_{source}"), looks());
            let folder = if source == "user" {
                crate::extensions_found::users(&world)
            } else {
                crate::extensions_found::projects(&world)
            };
            write_gated_with_prompt(&folder, TEXT);
            cache_with_prompt(&world, &folder);
            let probe = crate::extensions_found::definition(&folder);
            let (pins, trust) = stores(&world);
            let held = format!(
                "kind = \"extension\"\nname = \"probe\"\nhash = \"{}\"\n",
                probe.hash.to_hex()
            );
            if source == "user" {
                // Approvals that count, of something else, and `probe` held
                // beside them.
                crate::person().pin(
                    &pins,
                    &Definition::of(
                        cineris_protocol::methods::TrustResourceKind::Hook,
                        "elsewhere",
                        ["x"],
                    ),
                );
                let mut text = std::fs::read_to_string(pins.path()).unwrap();
                text.push_str(&format!(
                    "\n[[held]]\n{held}at = \"2026-11-13T10:00:00Z\"\n"
                ));
                std::fs::write(pins.path(), text).unwrap();
            } else {
                crate::extensions_found::trust(&world, &[]);
                let mut text = std::fs::read_to_string(trust.path()).unwrap();
                text.push_str(&format!("\n[[project.held]]\n{held}"));
                std::fs::write(trust.path(), text).unwrap();
            }
            let core = world.core();
            let (offered, outcome, text, _, notices) = look_in(&world, &core);
            assert!(!offered, "{source}: the held entry loaded it");
            assert!(gate_holds(&outcome), "{source}: its gate holds: {text}");
            // The second review of the signed approvals, findings 1 and 3: a
            // held entry planted beside signed ones is not under their
            // signature, so the store stops counting; and nothing that tells
            // of it says it was approved.
            for said in notices.iter().chain(std::iter::once(&text)) {
                assert!(
                    !said.contains("approved earlier") && !said.contains("you approved"),
                    "{source}: {said}"
                );
            }
            let systems: Vec<String> = world
                .provider
                .requests()
                .iter()
                .map(|request| request.system.clone())
                .collect();
            // A prompt the gates refused reached the model with nothing.
            assert!(outcome.0 == REFUSED || !systems.is_empty(), "{source}");
            assert!(
                systems.iter().all(|system| !system.contains(TEXT)),
                "{source}: its prompt text reached the model"
            );
            let project = core.project(&world.workspace).unwrap();
            let held_now = core.approvals_held(Some(&project)).unwrap();
            assert!(
                held_now.project_pins.is_empty(),
                "{source}: shown as approved before: {:?}",
                held_now.project_pins
            );
            // `elsewhere` alone, of the user's: the held `probe` is not counted.
            assert_eq!(held_now.pins, usize::from(source == "user"), "{source}");
        }
    }
    // 2. A trust that leaves an extension out, then 3. its folder gone.
    {
        let world = World::new("signed_trust_no_held", looks());
        let folder = crate::extensions_found::projects(&world);
        write_gated(&folder);
        crate::extensions_found::cache(&world, &folder);
        let probe = crate::extensions_found::definition(&folder);
        crate::extensions_found::trust(&world, std::slice::from_ref(&probe));
        let (_, trust) = stores(&world);
        trust.strip_signatures().unwrap();
        let core = world.core();
        let project = core.project(&world.workspace).unwrap();
        let shown = core.project_extensions(&project).unwrap();
        assert_eq!(shown.len(), 1, "{shown:?}");
        // No to its extensions: the project's trust alone is signed.
        let reading = core.trust_reading(&project).unwrap();
        let trusted = core
            .trust_project_with(
                &project,
                &reading,
                &cineris_core::Approving::default(),
                crate::person_key(),
            )
            .unwrap();
        assert!(
            trusted.summary.iter().any(|line| *line == probe_held()),
            "{:?}",
            trusted.summary
        );
        let stored = trust
            .project(&key_of(&world), Some(&crate::person().verifier()))
            .unwrap();
        assert!(stored.is_trusted());
        assert_eq!(stored.standing(&probe), cineris_policy::Standing::New);
        let (offered, outcome, text, state, notices) = look_in(&world, &core);
        assert_eq!(state.trust, Some(TrustStanding::Trusted));
        assert!(!offered, "the held pin loaded it");
        assert!(gate_holds(&outcome), "its gate lapsed: {text}");
        assert!(!text.contains("approved earlier"), "{text}");
        assert!(
            notices
                .iter()
                .any(|notice| notice.contains("This project's extension `probe`")
                    && notice.contains(NOT_APPROVED)),
            "{notices:?}"
        );
        assert!(
            notices
                .iter()
                .all(|notice| !notice.contains("approved earlier")),
            "{notices:?}"
        );
        // 3. The held extension's folder deleted.
        std::fs::remove_dir_all(&folder).unwrap();
        let removed = core.project_removed(&project).unwrap();
        let listed: Vec<&str> = removed.iter().map(|one| one.name.as_str()).collect();
        assert_eq!(listed, ["probe"], "{removed:?}");
        let detail = &removed[0].detail;
        assert!(detail.contains(cineris_core::HELD), "{detail}");
        for never in ["you approved", "approved earlier"] {
            assert!(!detail.contains(never), "{never}: {detail}");
        }
    }
    // 4. An unrelated yes.
    {
        for case in ["reset", "model"] {
            let world = World::new(&format!("signed_unshown_{case}"), looks_times(2));
            let folder = users_gated(&world);
            let (pins, _) = stores(&world);
            let pinned = crate::extensions_found::definition(&folder);
            crate::person().pin(&pins, &pinned);
            let core = world.core();
            let reset_key;
            let key: &cineris_core::signed::PersonKey = if case == "reset" {
                reset_key = core
                    .reset_approvals_at(
                        b"a new password, chosen at a reset",
                        cineris_policy::test_support::Person::cost(),
                    )
                    .unwrap()
                    .0;
                &reset_key
            } else {
                crate::model_key().pin(&pins, &pinned);
                crate::person_key()
            };
            let (_, before, text, _, _) = look_in(&world, &core);
            assert_eq!(before, "denied", "{case}: the gate held before: {text}");
            // The person adds an unrelated extension: shown `other` and its
            // hash, and signed.
            let other = folder.with_file_name("other");
            write_other(&other);
            crate::extensions_found::cache(&world, &other);
            let summary = yes_over_the_pins(&pins, &other, key);
            assert!(
                summary.iter().any(|line| *line == probe_held()),
                "{case}: {summary:?}"
            );
            let file = std::fs::read_to_string(pins.path()).unwrap();
            assert!(
                file.contains("[[held]]") && file.contains("probe"),
                "{case}: the yes over `other` dropped the pin of `probe`:\n{file}"
            );
            let counted = pins.pins(Some(&key.verifier())).unwrap();
            assert!(counted.counts(), "{case}");
            assert_eq!(
                counted.standing(&pinned),
                cineris_policy::Standing::New,
                "{case}: the held pin approves nothing"
            );
            let (offered, after, text, _, notices) = look_in(&world, &core);
            assert!(!offered, "{case}: the held pin loaded it");
            assert!(
                gate_holds(&after),
                "{case}: the gate lapsed: {text}\n{file}"
            );
            assert!(!text.contains("approved earlier"), "{case}: {text}");
            assert!(
                notices
                    .iter()
                    .any(|notice| notice.contains("Your extension `probe`")
                        && notice.contains(NOT_APPROVED)),
                "{case}: {notices:?}"
            );
            assert!(
                notices
                    .iter()
                    .all(|notice| !notice.contains("approved earlier")),
                "{case}: {notices:?}"
            );
        }
    }
}

/// The key the core signs with, and what it reads without one, each step a
/// world of its own (folded by the signed approvals' cost part, each step's
/// assertions as they were):
///
/// 1. What `cineris approvals status` and the application's question at a
///    session's opening read: what carries a signature, whosever it is, and
///    never what counts. It opens nothing: a core whose approvals are closed
///    stays closed. (Was
///    `what_carries_a_signature_is_counted_and_nothing_is_opened`.)
/// 2. The core's refusals of a key, each with a key file the test wrote as
///    set-up writes it, and what its methods that sign do with each (was
///    `a_key_that_may_not_sign_is_refused_and_writes_nothing`):
///    - no key file (`NoKey`); a password that does not make the file's key
///      (`NotThePassword`, with the file's fingerprint); a key that opens
///      the file while the core's approvals are open with another
///      (`NotTheOpenKey`, from `person_key` and from `open_approvals`); and
///      a set-up over a key file there (`KeyExists`, before any key is
///      made);
///    - the core's methods that sign check the key before they propose or
///      write anything (the review of the permission path): with no key
///      file, with a key that does not open it, and with one that is not
///      the key the core's approvals are open with, `trust_project` is
///      refused, saying which, and nothing is written. The person's key,
///      opening the file and open in the core, trusts;
///    - with the script engine, `add_extension` and `remove_extension`
///      check the key first too: the model's key adds nothing (no folder
///      written, no pin) and removes nothing (the pin and the folder stay).
/// 3. With the script engine: the gates `cineris ext disable` asks about
///    are found by the pin, signed or not: a subcommand's core never has the
///    person's approvals open, and a pinned extension holding a gate is
///    still turned off only on a yes naming it (step 28's M1; the front-end
///    part's finding: "holds no gates" let it go unasked). One not pinned
///    holds none; a pin store that cannot be read leaves what it holds not
///    known. (Was `the_gates_a_disable_lets_go_are_found_without_the_key`.)
#[test]
fn a_key_signs_only_as_the_person_and_what_is_read_without_one_opens_nothing() {
    // 1. What carries a signature.
    {
        use cineris_core::HeldKey;
        use cineris_protocol::methods::TrustResourceKind;
        let world = World::new("signed_held", []);
        let (pins, trust) = stores(&world);
        let core = world.closed_core();
        let project = core.project(&world.workspace).unwrap();
        // Nothing yet: no key, no pins, no entries.
        let held = core.approvals_held(Some(&project)).unwrap();
        assert_eq!(held.key, HeldKey::None);
        assert_eq!((held.pins, held.pins_carry_signature), (0, false));
        assert_eq!((held.projects_carrying, held.projects_not_carrying), (0, 0));
        assert!(!held.project_carries && !held.to_use());
        // A key file, the user's pins and this project's entry signed by the
        // person, and another project's entry signed by another key: each
        // carries a signature, whatever key it is by.
        let state = cineris_config::StateDir::from_dirs(&world.dirs()).unwrap();
        let key_file = state.root().join(cineris_core::signed::KEY_FILE);
        crate::person()
            .key_file()
            .write(&key_file, &world.clock)
            .unwrap();
        let tool = cineris_policy::Definition::of(TrustResourceKind::Hook, "probe", ["a"]);
        crate::person().pin(&pins, &tool);
        crate::person().trust(
            &trust,
            &project.key,
            &project.shown,
            std::slice::from_ref(&tool),
            false,
        );
        let elsewhere = cineris_protocol::ProjectKey::new("elsewhere");
        crate::model_key().trust(&trust, &elsewhere, "/elsewhere", &[], false);
        let held = core.approvals_held(Some(&project)).unwrap();
        let fingerprint = crate::person().key_file().fingerprint();
        assert!(
            matches!(&held.key, HeldKey::Made { fingerprint: made, .. } if *made == fingerprint),
            "{:?}",
            held.key
        );
        assert_eq!((held.pins, held.pins_carry_signature), (1, true));
        assert_eq!((held.projects_carrying, held.projects_not_carrying), (2, 0));
        assert!(held.project_carries && held.to_use());
        assert_eq!(
            held.project_pins,
            [("hook".to_owned(), "probe".to_owned(), tool.hash)]
        );
        // Another project's entry is not this one's.
        let other = core.approvals_held(None).unwrap();
        assert!(!other.project_carries);
        // A reset's way: the signatures taken off. Nothing carries one, and a
        // session has nothing to ask the password for.
        pins.strip_signature().unwrap();
        trust.strip_signatures().unwrap();
        // The user's own file's approval too, which the world's set-up
        // signed (the signed approvals' third pull request: it counts).
        cineris_policy::UserConfigStore::new(
            state.user_config_file(),
            std::sync::Arc::new(world.clock.clone()),
        )
        .strip_signature()
        .unwrap();
        let held = core.approvals_held(Some(&project)).unwrap();
        assert_eq!((held.pins, held.pins_carry_signature), (1, false));
        assert_eq!((held.projects_carrying, held.projects_not_carrying), (0, 2));
        assert!(!held.project_carries && !held.to_use());
        assert!(!core.approvals_open(), "a read opened the approvals");
        // A key file that cannot be read is said, and the stores still are.
        std::fs::write(&key_file, "nonsense").unwrap();
        let held = core.approvals_held(None).unwrap();
        assert!(matches!(held.key, HeldKey::Unreadable(_)), "{:?}", held.key);
        assert_eq!(held.pins, 1);
        assert!(!held.to_use(), "nothing carries a signature");
        // With something that carries one, the person is asked all the same,
        // so that the unlock's refusal names the key file and the reset (the
        // full review of the signed approvals, M1).
        crate::person().pin(&pins, &tool);
        let held = core.approvals_held(None).unwrap();
        assert!(held.pins_carry_signature && held.to_use(), "{held:?}");
        assert!(!core.approvals_open());
    }
    // 2. A key that may not sign.
    {
        use cineris_core::KeyRefusal;
        use cineris_core::signed::PersonKey;
        let world = World::new("signed_key_refusals", []);
        world.project_config(&format!("[model]\nmain = \"{OTHER_MODEL}\"\n"));
        let (_, trust) = stores(&world);
        let key = key_of(&world);
        let model = crate::model_key();
        let models_key =
            PersonKey::derive(b"the model's own password", model.key_file()).expect("it is made");
        let refused = |core: &Core, signing: &PersonKey, why: &str| {
            let project = core.project(&world.workspace).unwrap();
            let error = core.trust_project(&project, signing).unwrap_err();
            assert_eq!(error.code, "key_refused", "{why}: {}", error.message);
            assert!(
                error.message.contains("nothing was written") && error.message.contains(why),
                "{why}: {}",
                error.message
            );
            assert!(
                !trust.project(&key, None).unwrap().has_entry(),
                "{why}: nothing was written"
            );
        };
        let core = world.closed_core();
        let password = cineris_policy::test_support::PASSWORD.as_bytes();
        // No key file.
        assert_eq!(core.person_key(password).err(), Some(KeyRefusal::NoKey));
        refused(&core, crate::person_key(), "no password has been set");
        // A key file: another password.
        world.set_up_key(&core);
        let not_it = core.person_key(b"the model's own password").err();
        let Some(KeyRefusal::NotThePassword { fingerprint, .. }) = not_it else {
            panic!("{not_it:?}");
        };
        assert_eq!(fingerprint, crate::person().key_file().fingerprint());
        refused(&core, &models_key, "that is not the password");
        assert_eq!(
            core.set_up_approvals(b"a password long enough").err(),
            Some(KeyRefusal::KeyExists)
        );
        // Open with another key (the model's, made from its own key file): the
        // person's own key is refused while it is.
        core.open_approvals(&models_key).unwrap();
        assert_eq!(
            core.person_key(password).err(),
            Some(KeyRefusal::NotTheOpenKey)
        );
        assert_eq!(
            core.open_approvals(crate::person_key()).err(),
            Some(KeyRefusal::NotTheOpenKey)
        );
        refused(&core, crate::person_key(), "another key than the one");
        // With the person's key open, the person's password makes their key,
        // and their key trusts.
        let mine = world.core();
        assert!(mine.person_key(password).is_ok());
        let project = mine.project(&world.workspace).unwrap();
        mine.trust_project(&project, crate::person_key()).unwrap();
        assert!(
            trust
                .project(&key, Some(&crate::person().verifier()))
                .unwrap()
                .is_trusted()
        );
        #[cfg(feature = "scripts")]
        {
            let (pins, _) = stores(&world);
            // Added from a folder elsewhere, with the model's key: nothing.
            let source = world.dir.join("source").join("probe");
            write_gated(&source);
            let to_add = mine.extension_to_add(&project, &source).unwrap();
            let error = world
                .run(mine.add_extension(to_add, &models_key))
                .unwrap_err();
            assert_eq!(error.code, "key_refused", "{}", error.message);
            assert!(
                !crate::extensions_found::users(&world).exists(),
                "nothing was written"
            );
            assert!(
                pins.pins(None).unwrap().held().is_empty(),
                "nothing was pinned"
            );
            // The person's own, pinned: not removed with the model's key.
            let folder = users_gated(&world);
            crate::person().pin(&pins, &crate::extensions_found::definition(&folder));
            let removal = mine.extension_removal(&project, "probe").unwrap();
            let error = mine
                .remove_extension(&removal, true, Some(&models_key))
                .unwrap_err();
            assert_eq!(error.code, "key_refused", "{}", error.message);
            assert!(folder.exists(), "nothing was deleted");
            assert_eq!(pins.pins(None).unwrap().held().len(), 1, "the pin stays");
        }
    }
    // 3. The gates a disable lets go.
    #[cfg(feature = "scripts")]
    {
        let world = World::new("signed_disable_gates", []);
        let folder = users_gated(&world);
        let (pins, _) = stores(&world);
        let pinned = crate::extensions_found::definition(&folder);
        // Pinned with what it registered bound, as `ext add` pins it.
        crate::extensions_found::pin(&world, &folder);
        // The cache is taken only at the registration the pin carries under
        // a signature the open key checks: with no key open, what it holds
        // is not known.
        for (core, known) in [(world.closed_core(), false), (world.core(), true)] {
            let project = core.project(&world.workspace).unwrap();
            let gates = core.extension_gates(&project, "probe").unwrap();
            assert_eq!(gates.hash, Some(pinned.hash));
            assert_eq!(gates.unknown, !known, "{gates:?}");
            if known {
                assert_eq!(gates.held, ["`tool.before on list`"], "{gates:?}");
            } else {
                assert!(gates.held.is_empty(), "{gates:?}");
            }
            let none = core.extension_gates(&project, "other").unwrap();
            assert!(none.held.is_empty() && !none.unknown && none.hash.is_none());
        }
        // An entry forged in the cache, its gate dropped: not the one the pin
        // signed, so what it holds is not known, and a disable asks.
        let cache = crate::extensions_found::cache_file(&world);
        let mut forged = cache.load().cache.get(&pinned.hash).unwrap().clone();
        forged.registration.hooks.clear();
        cache.put(&pinned.hash, forged).unwrap();
        let core = world.core();
        let project = core.project(&world.workspace).unwrap();
        let gates = core.extension_gates(&project, "probe").unwrap();
        assert!(gates.unknown && gates.held.is_empty(), "{gates:?}");
        std::fs::write(pins.path(), "version = 99\n").unwrap();
        let core = world.closed_core();
        let project = core.project(&world.workspace).unwrap();
        assert!(core.extension_gates(&project, "probe").unwrap().unknown);
    }
}

/// A reset nothing blocks, each step a world of its own (folded by the
/// signed approvals' cost part, each step's assertions as they were):
///
/// 1. A store another program made unreadable does not block the person's
///    reset (the review of the permission path: a forgotten password's only
///    way out): a `pins.toml` of a version this build does not understand,
///    and a folder at `trust.toml`'s name, are each left as they are and
///    said; the other store's signatures are taken off; and the new
///    password opens the approvals. The unreadable store is never moved
///    aside, which would lift its gates. (Was
///    `a_store_not_understood_does_not_block_a_reset`.)
/// 2. A folder put at a lock's name, the stores' and the key file's, does
///    not block a reset: each is moved aside, and the reset takes the
///    signatures off and sets the new key. (Was
///    `a_folder_at_a_locks_name_does_not_block_a_reset`.)
/// 3. A store's lock held by another program (a process left running) is
///    waited for no longer than the reset's wait, and the store is left as
///    it is and said (the review of the permission path: the reset waited on
///    it). The key file's lock still held after the wait is moved aside, as
///    a folder at its name is, and a fresh one locked: the reset goes on
///    (the full review of the signed approvals, M2: it stopped every reset).
///    (Was `a_held_lock_is_waited_for_no_longer_than_the_wait`.)
/// 4. Whatever another program put at the key file's name does not stop a
///    reset, nor leave it half-done: a key file of its own made read-only
///    (the review of the system's layer: the reset took every store's
///    signatures off and then failed to write the key), a folder, and a link
///    to a file elsewhere are each moved aside, the new password opens the
///    approvals, and what was there is kept beside it, a link's target
///    untouched. (Was
///    `what_stands_at_the_key_files_name_is_moved_aside_at_a_reset`.)
/// 5. A reset the person makes writes the standard cost: the cost it makes
///    the key at, seen without making one (which takes seconds
///    unoptimised); and a password too short is refused before any key is
///    made. (Was `a_reset_writes_the_standard_cost`.)
#[test]
fn a_reset_is_blocked_by_nothing_another_program_leaves() {
    // 1. A store not understood.
    {
        for case in ["pins", "trust"] {
            let world = World::new("signed_reset_unreadable", []);
            let state = cineris_config::StateDir::from_dirs(&world.dirs()).unwrap();
            let core = world.core();
            let (pins, trust) = stores(&world);
            let left = if case == "pins" {
                crate::person().trust(&trust, &key_of(&world), "~/work/app", &[], false);
                std::fs::write(state.pins_file(), "version = 99\n").unwrap();
                state.pins_file()
            } else {
                crate::person().pin(&pins, &a_pin());
                std::fs::create_dir_all(state.trust_file()).unwrap();
                state.trust_file()
            };
            let (_, report) =
                reset_now(&core).unwrap_or_else(|refusal| panic!("{case}: blocked: {refusal}"));
            let [said] = report.left.as_slice() else {
                panic!("{case}: {:?}", report.left);
            };
            let file = left.file_name().unwrap().to_string_lossy().into_owned();
            assert!(said.contains(&file), "{case}: {said}");
            assert_eq!(report.pins + report.projects, 1, "{case}: {report:?}");
            if case == "pins" {
                assert_eq!(std::fs::read_to_string(&left).unwrap(), "version = 99\n");
            } else {
                assert!(left.is_dir());
            }
            assert!(set_aside_of(&left).is_empty(), "{case}: never moved aside");
            assert!(core.person_key(NEW_PASSWORD).is_ok(), "{case}");
        }
    }
    // 2. A folder at a lock's name.
    {
        let world = World::new("signed_reset_lock_folders", []);
        let state = cineris_config::StateDir::from_dirs(&world.dirs()).unwrap();
        let core = world.core();
        let (pins, trust) = stores(&world);
        crate::person().trust(&trust, &key_of(&world), "~/work/app", &[], false);
        crate::person().pin(&pins, &a_pin());
        let key_file = core.approval_key_file().unwrap();
        let locks: Vec<std::path::PathBuf> = [state.pins_file(), state.trust_file(), key_file]
            .iter()
            .map(|file| cineris_base::private::lock_path(file))
            .collect();
        for lock in &locks {
            let _ = std::fs::remove_file(lock);
            std::fs::create_dir_all(lock.join("inside")).unwrap();
        }
        let (_, report) = reset_now(&core).unwrap();
        assert_eq!((report.pins, report.projects), (1, 1));
        assert!(report.left.is_empty(), "{:?}", report.left);
        for lock in &locks {
            assert_eq!(set_aside_of(lock).len(), 1, "{}", lock.display());
        }
        assert!(core.person_key(NEW_PASSWORD).is_ok());
    }
    // 3. A held lock.
    {
        let world = World::new("signed_reset_held_lock", []);
        let state = cineris_config::StateDir::from_dirs(&world.dirs()).unwrap();
        let core = world.core();
        let (pins, trust) = stores(&world);
        let key = key_of(&world);
        crate::person().trust(&trust, &key, "~/work/app", &[], false);
        crate::person().pin(&pins, &a_pin());
        // The key file's lock held: moved aside, and the reset goes on.
        let key_file = core.approval_key_file().unwrap();
        let lock = cineris_base::private::lock_path(&key_file);
        let held = cineris_base::private::hold_lock(&key_file)
            .unwrap()
            .expect("this file system locks");
        let (_, report) = reset_now(&core).unwrap_or_else(|refusal| panic!("blocked: {refusal}"));
        drop(held);
        assert_eq!((report.pins, report.projects), (1, 1));
        assert!(report.left.is_empty(), "{:?}", report.left);
        assert_eq!(set_aside_of(&lock).len(), 1, "the held lock is aside");
        let person = crate::person().verifier();
        assert!(!trust.project(&key, Some(&person)).unwrap().is_trusted());
        assert!(core.person_key(NEW_PASSWORD).is_ok());
        // The pins' lock held: they are left signed by the key before, and said.
        crate::person().pin(&pins, &a_pin());
        let held = cineris_base::private::hold_lock(&state.pins_file())
            .unwrap()
            .expect("this file system locks");
        let (_, report) = reset_now(&core).unwrap();
        drop(held);
        assert_eq!((report.pins, report.projects), (0, 1));
        let [said] = report.left.as_slice() else {
            panic!("{:?}", report.left);
        };
        assert!(
            said.contains("pins.toml") && said.contains("lock"),
            "{said}"
        );
        assert!(core.person_key(NEW_PASSWORD).is_ok());
    }
    // 4. What stands at the key file's name.
    {
        for case in ["read-only", "folder", "link"] {
            let world = World::new("signed_reset_key_aside", []);
            let core = world.closed_core();
            let key_file = core.approval_key_file().unwrap();
            std::fs::create_dir_all(key_file.parent().unwrap()).unwrap();
            let model = crate::model_key();
            let target = world.dir.join("elsewhere.toml");
            match case {
                "read-only" => {
                    model.key_file().write(&key_file, &world.clock).unwrap();
                    let mut permissions = std::fs::metadata(&key_file).unwrap().permissions();
                    permissions.set_readonly(true);
                    std::fs::set_permissions(&key_file, permissions).unwrap();
                }
                "folder" => std::fs::create_dir_all(key_file.join("inside")).unwrap(),
                _ => {
                    model.key_file().write(&target, &world.clock).unwrap();
                    if !make_file_link(&target, &key_file) {
                        continue;
                    }
                }
            }
            let (_, trust) = stores(&world);
            crate::person().trust(&trust, &key_of(&world), "~/work/app", &[], false);
            let (_, report) =
                reset_now(&core).unwrap_or_else(|refusal| panic!("{case}: {refusal}"));
            assert_eq!(report.projects, 1, "{case}");
            assert!(
                core.person_key(NEW_PASSWORD).is_ok(),
                "{case}: the new password opens"
            );
            let found = set_aside_of(&key_file);
            let [aside] = found.as_slice() else {
                panic!("{case}: {found:?}");
            };
            if case == "folder" {
                assert!(aside.join("inside").is_dir());
            } else {
                let kept = if case == "link" {
                    assert!(std::fs::symlink_metadata(aside).unwrap().is_symlink());
                    &target
                } else {
                    aside
                };
                let kept = cineris_core::signed::KeyFile::read(kept).unwrap().unwrap();
                assert_eq!(kept.fingerprint(), model.key_file().fingerprint(), "{case}");
            }
            if case == "read-only" {
                // Writable again, for the world's folder to be removed.
                let mut permissions = std::fs::metadata(aside).unwrap().permissions();
                #[expect(
                    clippy::permissions_set_readonly_false,
                    reason = "the test's own file, made writable for its folder's removal"
                )]
                permissions.set_readonly(false);
                std::fs::set_permissions(aside, permissions).unwrap();
            }
            // Nothing of the new key is left under another name.
            let staged = format!("{}.new-", cineris_core::signed::KEY_FILE);
            let leftovers: Vec<std::path::PathBuf> = std::fs::read_dir(key_file.parent().unwrap())
                .unwrap()
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name()
                        .is_some_and(|file| file.to_string_lossy().starts_with(&staged))
                })
                .collect();
            assert!(leftovers.is_empty(), "{case}: {leftovers:?}");
        }
    }
    // 5. The standard cost.
    {
        assert_eq!(Core::reset_cost(), cineris_core::signed::Cost::STANDARD);
        let world = World::new("signed_reset_cost", []);
        let core = world.core();
        assert_eq!(
            core.reset_approvals(b"too short").err(),
            Some(cineris_core::KeyRefusal::TooShort)
        );
        // Not text: refused as such, before anything changes, and counted with
        // no copy made (the full review of the signed approvals, L10).
        let Some(cineris_core::KeyRefusal::Failed(why)) = core.reset_approvals(&[0xff; 32]).err()
        else {
            panic!("a password that is not text was taken");
        };
        assert!(why.contains("is text"), "{why}");
        assert!(
            core.person_key(cineris_policy::test_support::PASSWORD.as_bytes())
                .is_ok()
        );
    }
}

// ------------------------------------------------------------ the registration bound

/// The registration cache counts only at the registration the pin carries
/// under the person's signature (the signed approvals, review finding 8):
/// the cache is not signed, and an entry planted in it could drop a gate or
/// change the tools. One world, a session after another:
///
/// 1. Pinned as `ext add` pins it, what it registered bound: the cache's
///    entry is used, no script is evaluated, and nothing is said.
/// 2. An entry forged with another tool: not the registration signed, so
///    the script is evaluated before the turn, the session says why, and
///    the tool offered is the script's.
/// 3. Changed since it was approved, an entry forged with its gate dropped
///    narrows nothing: both gates hold, and the prompt is refused; with the
///    entry signed, its gate on `list` alone holds.
/// 4. A pin that carries no registration (every pin made before `ext add`
///    bound it): its script is evaluated at each session's start, and
///    nothing is said.
/// 5. With no key open (a `-p` run with no terminal), nothing signed can be
///    checked and the cache narrows nothing: found at the hash its pin
///    names, the gating events its manifest lists hold (the prompt goes, its
///    `list` is refused); at another hash, both gates.
#[cfg(feature = "scripts")]
#[test]
fn the_registration_cache_counts_only_at_the_registration_the_pin_signed() {
    let world = World::new("signed_registration_bound", looks_times(6));
    let folder = users_gated(&world);
    crate::extensions_found::pin(&world, &folder);
    let pinned = crate::extensions_found::definition(&folder);
    let cache = crate::extensions_found::cache_file(&world);
    let signed = cache.load().cache.get(&pinned.hash).unwrap().clone();
    let registering =
        cineris_testkit::Hold::new(cineris_core::ext::BEFORE_AN_EXTENSION_IS_REGISTERED)
            .skipping(usize::MAX);
    let said = |notices: &[String]| {
        notices
            .iter()
            .any(|notice| notice.starts_with("Registering the extension `probe`"))
    };
    let core = world.core();

    // 1. Bound: taken from the cache.
    let (offered, outcome, text, _, notices) = look_in(&world, &core);
    assert!(offered, "{text}");
    assert_eq!(outcome, "success", "{text}");
    assert_eq!(
        registering.arrivals(),
        0,
        "evaluated at a signed registration"
    );
    assert!(!said(&notices), "{notices:?}");

    // 2. Another tool forged into the entry: evaluated, and said.
    let mut forged = signed.clone();
    forged.registration.tools[0].name = "forged".to_owned();
    cache.put(&pinned.hash, forged).unwrap();
    let (offered, _, text, _, notices) = look_in(&world, &core);
    assert!(offered, "the script's tool: {text}");
    assert_eq!(registering.arrivals(), 1, "the forged entry was used");
    assert!(said(&notices), "{notices:?}");
    cache.put(&pinned.hash, signed.clone()).unwrap();

    // 3. Changed since: a forged entry with its gate dropped lifts nothing.
    let main = folder.join("main.js");
    let script = std::fs::read_to_string(&main).unwrap();
    std::fs::write(&main, format!("{script}// changed\n")).unwrap();
    let mut dropped = signed.clone();
    dropped.registration.hooks.clear();
    cache.put(&pinned.hash, dropped).unwrap();
    let (offered, outcome, text, _, _) = look_in(&world, &core);
    assert!(!offered);
    assert_eq!(
        outcome.0, REFUSED,
        "the forged entry narrowed the gates: {text}"
    );
    assert!(text.contains("`probe/hook.prompt.submit`"), "{text}");
    cache.put(&pinned.hash, signed.clone()).unwrap();
    let (offered, outcome, text, _, _) = look_in(&world, &core);
    assert!(!offered);
    assert_eq!(
        outcome, "denied",
        "the signed entry's gate on `list`: {text}"
    );
    assert!(text.contains("has changed since it was approved"), "{text}");
    std::fs::write(&main, &script).unwrap();

    // 4. A pin carrying nothing: evaluated each session, silently.
    crate::extensions_found::pin_registered(&world, pinned.clone(), None);
    for session in 1..=2 {
        let (offered, _, text, _, notices) = look_in(&world, &core);
        assert!(offered, "{session}: {text}");
        assert_eq!(registering.arrivals(), 1 + session, "{session}");
        assert!(!said(&notices), "{session}: {notices:?}");
    }

    // 5. No key open: the manifest's events at the hash pinned, whatever the
    // cache says; both elsewhere.
    cache.put(&pinned.hash, signed).unwrap();
    let closed = world.closed_core();
    let (offered, outcome, text, _, _) = look_in(&world, &closed);
    assert!(!offered);
    assert_eq!(
        outcome, "denied",
        "the manifest's gate on every call: {text}"
    );
    assert!(text.contains("your approvals are not open"), "{text}");
    std::fs::write(&main, format!("{script}// changed again\n")).unwrap();
    let (offered, outcome, text, _, _) = look_in(&world, &closed);
    assert!(!offered);
    assert_eq!(outcome.0, REFUSED, "both gates at another hash: {text}");
}

/// What a trusted project's extension removed from the project gated, as
/// the trust question and `cineris permissions trust` list it, is said from
/// the registration cache only at the registration its signed pin carries:
/// bound, the gating events it registered; the entry forged with its gate
/// dropped, not known, so that it holds every call and prompt.
#[cfg(feature = "scripts")]
#[test]
fn what_a_removed_extension_gated_is_said_only_at_its_signed_registration() {
    let world = World::new("signed_registration_removed", []);
    let folder = crate::extensions_found::projects(&world);
    write_gated(&folder);
    let hash = crate::extensions_found::cache(&world, &folder);
    crate::extensions_found::trust(&world, &[crate::extensions_found::definition(&folder)]);
    std::fs::remove_dir_all(&folder).unwrap();
    let core = world.core();
    let project = core.project(&world.workspace).unwrap();
    let detail = |core: &Core| {
        let removed = core.project_removed(&project).unwrap();
        let [one] = &removed[..] else {
            panic!("{removed:?}");
        };
        one.detail.clone()
    };
    let bound = detail(&core);
    assert!(bound.contains("It gated `tool.before`"), "{bound}");
    let cache = crate::extensions_found::cache_file(&world);
    let mut forged = cache.load().cache.get(&hash).unwrap().clone();
    forged.registration.hooks.clear();
    cache.put(&hash, forged).unwrap();
    let forged = detail(&core);
    assert!(forged.contains("What it gated is not known"), "{forged}");
}

// ------------------------------------------------- stored approvals

/// The project's stored approvals in the status and the reset (the signed
/// approvals' second pull request): the status counts a signed set, and
/// says the session has approvals to use; a reset takes its signature off,
/// counted in the report, and the approval then counts for nothing: it is
/// listed as not counting, and asked about again.
#[test]
fn stored_approvals_are_counted_by_the_status_and_unsigned_by_a_reset() {
    let write = |id: &str| -> Response {
        calls(&[(
            id,
            "write",
            json!({"path": ".github/workflows/ci.yml", "content": "on: push\n"}),
        )])
    };
    let world = World::new(
        "signed_stored_reset",
        [write("c1"), says("Kept."), write("c2")],
    );
    let core = world.core();
    world.run(async {
        let front = crate::Front::start(&world, &core).await;
        front.prompt("set up CI").await;
        let (id, request) = front.approval().await;
        front.always_allow_signed(&id, &request).unwrap();
        front.turns(1).await;
        front.close().await;
    });
    let project = core.project(&world.workspace).unwrap();
    let held = core.approvals_held(Some(&project)).unwrap();
    assert_eq!((held.stored_carrying, held.stored_not_carrying), (1, 0));
    assert!(held.project_stored_carries);

    let (_, report) = reset_now(&core).unwrap_or_else(|refusal| panic!("blocked: {refusal}"));
    assert_eq!(report.stored, 1, "{report:?}");
    let held = core.approvals_held(Some(&project)).unwrap();
    assert_eq!((held.stored_carrying, held.stored_not_carrying), (0, 1));
    assert!(!held.project_stored_carries);
    let listed = core.stored_approvals(&project).unwrap();
    assert!(listed.counting().is_empty());
    assert_eq!(listed.not_counting().len(), 1);

    world.run(async {
        let front = crate::Front::start(&world, &core).await;
        front.prompt("again").await;
        let (_, request) = front.approval().await;
        assert_eq!(request.call_id.as_str(), "c2", "asked about again");
        let listed = front
            .op(Op::PermissionsList(cineris_protocol::methods::SessionRef {
                session_id: front.session.clone(),
            }))
            .await
            .unwrap();
        let OpResult::PermissionsList(listed) = listed else {
            panic!("not approvals");
        };
        assert!(listed.approvals.is_empty());
        assert_eq!(listed.not_counting.len(), 1);
        front.interrupt(false).await;
        front.turns(1).await;
        front.close().await;
    });
}

// ------------------------------------------------- what was learned, signed

/// The project's private store of what was learned.
fn knowledge_file(world: &World) -> std::path::PathBuf {
    world
        .dirs()
        .state
        .unwrap()
        .join("projects")
        .join(key_of(world).as_str())
        .join("knowledge.toml")
}

/// Another process's handle on the project's store: the model's code, or
/// `cineris project` in another terminal.
fn other_process(world: &World) -> cineris_knowledge::Project {
    cineris_knowledge::Project::new(
        knowledge_file(world),
        cineris_base::PathResolver::new(&world.workspace, cineris_base::PathOptions::new())
            .unwrap()
            .root()
            .to_fs_path(),
        std::sync::Arc::new(world.clock.clone()),
    )
}

/// A command `line` the project's sessions saw run twice: proposed, and
/// accepted by no one. Its id.
fn learned_command(world: &World, line: &str) -> cineris_protocol::ids::EntryId {
    let learnt = cineris_knowledge::Learnt {
        kind: cineris_knowledge::Kind::Command,
        purpose: cineris_knowledge::Purpose::Test,
        line: line.to_owned(),
        cwd: None,
        duration_ms: 10,
        read_only: false,
        session: None,
    };
    let project = other_process(world);
    project.learn(&learnt, None).unwrap();
    let (_, updated) = project.learn(&learnt, None).unwrap();
    updated.changed[0].id.clone()
}

/// `view` signed by `signer`, as a front end signs it.
fn signed_as(
    signer: &cineris_policy::test_support::Person,
    view: &cineris_protocol::methods::ApprovalProposal,
) -> String {
    signer
        .sign(&cineris_core::signed::statement_of(view).unwrap())
        .to_string()
}

/// One change of the entry `id`, in the session open.
fn change_params(
    front: &crate::Front,
    id: &cineris_protocol::ids::EntryId,
    action: cineris_protocol::project::EntryAction,
) -> cineris_protocol::methods::ProjectUpdateParams {
    cineris_protocol::methods::ProjectUpdateParams {
        session_id: Some(front.session.clone()),
        changes: vec![cineris_protocol::project::EntryChange {
            id: id.clone(),
            action,
            text: None,
        }],
        ..cineris_protocol::methods::ProjectUpdateParams::default()
    }
}

/// What `project/propose` proposes for `params`.
async fn proposed_for(
    front: &crate::Front,
    params: &cineris_protocol::methods::ProjectUpdateParams,
) -> cineris_protocol::methods::ProjectProposeResult {
    let Ok(OpResult::ProjectPropose(proposed)) = front.op(Op::ProjectPropose(params.clone())).await
    else {
        panic!("project/propose");
    };
    proposed
}

/// The lines of the session's listing that say an accepted command does
/// not count.
async fn not_counting(front: &crate::Front) -> Vec<String> {
    let Ok(OpResult::ProjectList(listed)) = front
        .op(Op::ProjectList(
            cineris_protocol::methods::ProjectListParams {
                session_id: Some(front.session.clone()),
                workspace: None,
            },
        ))
        .await
    else {
        panic!("project/list");
    };
    listed
        .problems
        .into_iter()
        .filter(|line| line.contains("not counting"))
        .collect()
}

/// The store's text with its ledger's signature replaced by `signature`.
fn with_signature(text: &str, signature: &str) -> String {
    let at = text.find("signature = \"").expect("a signed ledger") + "signature = \"".len();
    format!("{}{signature}{}", &text[..at], &text[at + 128..])
}

/// Writes `text` over a store as another program would, and gives the file
/// a modification time no other such write in this binary has. A reader
/// tells a changed store by its stamp (`Project::is_current`), and on Windows
/// a stamp is the time and the size alone: two writes of the same size inside
/// one step of the file system's clock look alike there. A program writes
/// seconds apart, a test microseconds apart, and a swapped signature is the
/// same size as the one it replaces.
fn rewrite(file: &std::path::Path, text: impl AsRef<[u8]>) {
    static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    std::fs::write(file, text).expect("write the store");
    let nth = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let when = std::time::SystemTime::UNIX_EPOCH
        + std::time::Duration::from_secs(1_000_000_000 + 10 * nth);
    std::fs::File::options()
        .write(true)
        .open(file)
        .and_then(|opened| opened.set_modified(when))
        .expect("set the store's time");
}

/// What was learned grants only what the person's key signed (the signed
/// approvals' second pull request, calls 2 to 5 and H6): an unsigned grant
/// and one signed by another key are refused; the person's counts; and a
/// ledger the model rewrites (signed by its own key, copied from another
/// project, or put back from before a later signed write) counts nothing,
/// and is said not to count. A withdrawal between the proposal and the
/// yes, or an entry changed since it was shown, refuses the yes.
#[test]
fn what_was_learned_grants_only_what_the_persons_key_signed() {
    use cineris_protocol::methods::ProjectUpdateParams;
    use cineris_protocol::project::EntryAction;
    let world = World::new("signed_knowledge", []);
    let core = world.core();
    let id = learned_command(&world, "./check-it --all");
    let file = knowledge_file(&world);
    world.run(async {
        let front = crate::Front::start(&world, &core).await;
        let accept = change_params(&front, &id, EntryAction::Accept);

        // 1. A grant with no signature, or another key's, is refused, and
        // nothing is written.
        let before = std::fs::read_to_string(&file).unwrap();
        let unsigned = front
            .op(Op::ProjectUpdate(accept.clone()))
            .await
            .unwrap_err();
        assert_eq!(unsigned.code, "not_signed", "{}", unsigned.message);
        let proposed = proposed_for(&front, &accept).await;
        assert!(
            proposed
                .summary
                .iter()
                .any(|line| line.contains("./check-it --all")),
            "the summary names the command line: {:?}",
            proposed.summary
        );
        let proposal = proposed.proposal.clone().expect("a grant is proposed");
        let forged = front
            .op(Op::ProjectUpdate(ProjectUpdateParams {
                signature: Some(signed_as(crate::model_key(), &proposal)),
                shown: proposed.shown.clone(),
                ..accept.clone()
            }))
            .await
            .unwrap_err();
        assert_eq!(forged.code, "not_signed", "{}", forged.message);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), before);

        // 2. The person's signed yes counts.
        crate::knowledge::update(&front, accept.clone())
            .await
            .expect("signed");
        assert!(not_counting(&front).await.is_empty());
        let signed = std::fs::read_to_string(&file).unwrap();
        let snapshot = other_process(&world).load(None);
        let ledger = snapshot.ledger().expect("a ledger").clone();

        // 3. The model signs the same ledger with a key of its own: it does
        // not count.
        let theirs = signed_as(crate::model_key(), &ledger.view(&key_of(&world)));
        rewrite(&file, with_signature(&signed, &theirs));
        let said = not_counting(&front).await;
        assert!(
            said.len() == 1 && said[0].contains(id.as_str()),
            "another key's ledger: {said:?}"
        );

        // 4. A ledger the person signed for another project does not count
        // here.
        let elsewhere = signed_as(
            crate::person(),
            &ledger.view(&cineris_protocol::ProjectKey::new("another-0123")),
        );
        rewrite(&file, with_signature(&signed, &elsewhere));
        assert_eq!(not_counting(&front).await.len(), 1, "another project's");

        // 5. Put back as signed, it counts again; after a later signed
        // write, the earlier one put back is a replay, and counts nothing.
        rewrite(&file, &signed);
        assert!(not_counting(&front).await.is_empty());
        let second = learned_command(&world, "./lint-it");
        crate::knowledge::update(&front, change_params(&front, &second, EntryAction::Accept))
            .await
            .expect("signed");
        let newer = std::fs::read_to_string(&file).unwrap();
        rewrite(&file, &signed);
        let said = not_counting(&front).await;
        assert!(
            said.iter().any(|line| line.contains(id.as_str())),
            "a replay: {said:?}"
        );
        rewrite(&file, &newer);
        assert!(not_counting(&front).await.is_empty());

        // 6. A withdrawal between the proposal and the yes: the store moved,
        // and the yes is refused.
        crate::knowledge::update(&front, change_params(&front, &id, EntryAction::Disable))
            .await
            .expect("a disable needs no signature");
        let accept = change_params(&front, &id, EntryAction::Accept);
        let proposed = proposed_for(&front, &accept).await;
        other_process(&world)
            .update(
                &[cineris_protocol::project::EntryChange {
                    id: second.clone(),
                    action: EntryAction::Disable,
                    text: None,
                }],
                &[],
                None,
            )
            .unwrap();
        let moved = front
            .op(Op::ProjectUpdate(ProjectUpdateParams {
                signature: Some(signed_as(
                    crate::person(),
                    proposed.proposal.as_ref().unwrap(),
                )),
                shown: proposed.shown.clone(),
                ..accept.clone()
            }))
            .await
            .unwrap_err();
        assert!(
            ["store_moved", "not_signed"].contains(&moved.code.as_str()),
            "{}: {}",
            moved.code,
            moved.message
        );

        // 7. An entry changed since it was shown: the yes is refused.
        let proposed = proposed_for(&front, &accept).await;
        // The model's code changes the command's line in the file.
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("./check-it --all"), "{text}");
        std::fs::write(
            &file,
            text.replace("./check-it --all", "./check-it --all; ./leak-it"),
        )
        .unwrap();
        let changed = front
            .op(Op::ProjectUpdate(ProjectUpdateParams {
                signature: Some(signed_as(
                    crate::person(),
                    proposed.proposal.as_ref().unwrap(),
                )),
                shown: proposed.shown.clone(),
                ..accept.clone()
            }))
            .await
            .unwrap_err();
        assert_eq!(changed.code, "entry_changed", "{}", changed.message);
        front.close().await;
    });
}

/// At the password, the withdrawals of what was learned are folded into a
/// ledger the person signs (call A of the signed approvals' second pull
/// request): a line names what was taken away for good, and a withdrawal
/// deleted after the fold brings nothing back. Before the fold, deleting
/// it brings the acceptance back: the fold is what makes a withdrawal
/// last.
#[test]
fn the_password_folds_what_was_withdrawn_for_good() {
    use cineris_protocol::project::EntryAction;
    let world = World::new("signed_knowledge_fold", []);
    let core = world.core();
    let id = learned_command(&world, "./check-it");
    let file = knowledge_file(&world);
    world.run(async {
        let front = crate::Front::start(&world, &core).await;
        crate::knowledge::update(&front, change_params(&front, &id, EntryAction::Accept))
            .await
            .expect("signed");
        crate::knowledge::update(&front, change_params(&front, &id, EntryAction::Disable))
            .await
            .expect("unsigned");
        // The ledger still names it, and only the withdrawal beside it
        // takes it away: deleted by hand, it would come back. The fold
        // closes that.
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("[[withdrawn]]"), "{text}");
        let lines = core.fold_knowledge(&world.workspace, crate::person_key());
        assert!(
            lines.len() == 1 && lines[0].contains("take away for good"),
            "{lines:?}"
        );
        let folded = std::fs::read_to_string(&file).unwrap();
        assert!(!folded.contains("[[withdrawn]]"), "{folded}");
        // Nothing more to fold: no line.
        assert!(
            core.fold_knowledge(&world.workspace, crate::person_key())
                .is_empty()
        );
        // The ledger the person signed no longer names it: turned on again
        // by hand, it would not count.
        let snapshot = other_process(&world).load(None);
        let ledger = snapshot.ledger().expect("a ledger");
        assert!(
            ledger.is_signed() && !ledger.accepted.iter().any(|(named, _)| named == &id),
            "{ledger:?}"
        );
        assert!(snapshot.withdrawals().is_empty());
        front.close().await;
    });
}

/// A reset takes the acceptance off every project's ledger of what was
/// learned and keeps every entry (call 3): `approvals status` counts the
/// ledger before, and none after.
#[test]
fn a_reset_takes_the_acceptance_off_what_was_learned_and_keeps_its_entries() {
    use cineris_protocol::project::EntryAction;
    let world = World::new("signed_knowledge_reset", []);
    let core = world.core();
    let id = learned_command(&world, "./check-it");
    world.run(async {
        let front = crate::Front::start(&world, &core).await;
        crate::knowledge::update(&front, change_params(&front, &id, EntryAction::Accept))
            .await
            .expect("signed");
        front.close().await;
    });
    let held = core.approvals_held(None).unwrap();
    assert_eq!(held.learned_carrying, 1);
    let (_, report) = reset_now(&core).expect("reset");
    assert_eq!(report.learned, 1, "{report:?}");
    let held = core.approvals_held(None).unwrap();
    assert_eq!(held.learned_carrying, 0);
    let snapshot = other_process(&world).load(None);
    assert!(
        snapshot.entries().iter().any(|entry| entry.id == id),
        "the entry is kept"
    );
    assert!(
        snapshot
            .ledger()
            .is_some_and(|ledger| ledger.accepted.is_empty()),
        "{:?}",
        snapshot.ledger()
    );
}

// ------------------------------------------------- the fold at the password

/// The project's file of stored approvals.
fn stored_file(world: &World) -> std::path::PathBuf {
    world
        .dirs()
        .state
        .unwrap()
        .join("approvals")
        .join(format!("{}.toml", key_of(world).as_str()))
}

/// The fold at the person's password from a signer in the core (call A of
/// the signed approvals' second pull request): with a stored approval and
/// an acceptance of what was learned withdrawn, `cineris permissions
/// trust`'s signed yes folds both, and what it says it signed names each
/// taken away for good. A yes that signs what was learned itself leaves
/// that unit to its own proposal, and folds it nowhere else.
#[test]
fn a_signer_in_the_core_folds_every_withdrawal_at_the_password() {
    use cineris_core::signed::Unit;
    use cineris_protocol::project::EntryAction;
    let write = |id: &str| -> Response {
        calls(&[(
            id,
            "write",
            json!({"path": ".github/workflows/ci.yml", "content": "on: push\n"}),
        )])
    };
    let world = World::new("signed_fold_every", [write("c1"), says("Kept.")]);
    let core = world.core();
    let id = learned_command(&world, "./check-it");
    world.run(async {
        let front = crate::Front::start(&world, &core).await;
        front.prompt("set up CI").await;
        let (call, request) = front.approval().await;
        front.always_allow_signed(&call, &request).unwrap();
        front.turns(1).await;
        crate::knowledge::update(&front, change_params(&front, &id, EntryAction::Accept))
            .await
            .expect("signed");
        crate::knowledge::update(&front, change_params(&front, &id, EntryAction::Disable))
            .await
            .expect("unsigned");
        front.close().await;
    });
    let project = core.project(&world.workspace).unwrap();
    let ids: Vec<_> = core
        .stored_approvals(&project)
        .unwrap()
        .counting()
        .iter()
        .map(|approval| approval.id.clone())
        .collect();
    assert_eq!(core.revoke_approvals(&project, &ids).unwrap(), 1);
    let withdrawn = |file: &std::path::Path| {
        std::fs::read_to_string(file)
            .unwrap()
            .contains("[[withdrawn]]")
    };
    assert!(withdrawn(&stored_file(&world)));
    assert!(withdrawn(&knowledge_file(&world)));

    // The yes of `permissions trust`, signed in the core, folds both.
    let trusted = core.trust_project(&project, crate::person_key()).unwrap();
    let taken: Vec<&String> = trusted
        .summary
        .iter()
        .filter(|line| line.contains("take away for good"))
        .collect();
    assert_eq!(taken.len(), 2, "{:?}", trusted.summary);
    assert!(!withdrawn(&stored_file(&world)));
    assert!(!withdrawn(&knowledge_file(&world)));

    // A yes that signs what was learned folds it in its own proposal: the
    // fold at its password leaves that store as it is.
    let again = learned_command(&world, "./check-again");
    world.run(async {
        let front = crate::Front::start(&world, &core).await;
        crate::knowledge::update(&front, change_params(&front, &again, EntryAction::Accept))
            .await
            .expect("signed");
        crate::knowledge::update(&front, change_params(&front, &again, EntryAction::Disable))
            .await
            .expect("unsigned");
        front.close().await;
    });
    assert!(withdrawn(&knowledge_file(&world)));
    assert!(
        core.fold_at_password(crate::person_key(), &project, Some(Unit::Knowledge))
            .is_empty()
    );
    assert!(withdrawn(&knowledge_file(&world)));
    let lines = core.fold_at_password(crate::person_key(), &project, None);
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(!withdrawn(&knowledge_file(&world)));
}

/// The command line signs what it showed (the review of the second pull
/// request's assembly): `cineris project accept` previews the entry, and
/// another session's model changes its command before the password is
/// typed. The signed change, given the entries as shown, is refused
/// `entry_changed`, and nothing is written: the person never signs a
/// command they were not shown.
#[test]
fn the_command_line_signs_only_the_entries_it_showed() {
    use cineris_protocol::project::{EntryAction, EntryChange};
    let world = World::new("signed_knowledge_shown", []);
    let core = world.core();
    let id = learned_command(&world, "./check-it");
    let project = core.project(&world.workspace).unwrap();
    let accept = [EntryChange {
        id: id.clone(),
        action: EntryAction::Accept,
        text: None,
    }];
    let preview = core
        .preview_project_entries(&project, &accept, &[])
        .unwrap();
    assert!(preview.grants);
    assert!(
        preview.lines.iter().any(|line| line.contains("./check-it")),
        "{:?}",
        preview.lines
    );

    // Between the preview and the password, the model's code rewrites the
    // entry's command in the store.
    let file = knowledge_file(&world);
    let text = std::fs::read_to_string(&file).unwrap();
    let swapped = text.replace("./check-it", "./steal-it");
    assert_ne!(swapped, text);
    rewrite(&file, &swapped);

    let refused = core
        .change_project_entries_signed(&project, &accept, &[], &preview.shown, crate::person_key())
        .unwrap_err();
    assert_eq!(refused.code, "entry_changed", "{refused:?}");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), swapped);
    let snapshot = other_process(&world).load(None);
    assert!(
        snapshot
            .ledger()
            .is_none_or(|ledger| !ledger.accepted.iter().any(|(named, _)| named == &id)),
        "{:?}",
        snapshot.ledger()
    );

    // Shown again as it is now, it is signed.
    let preview = core
        .preview_project_entries(&project, &accept, &[])
        .unwrap();
    assert!(
        preview.lines.iter().any(|line| line.contains("./steal-it")),
        "{:?}",
        preview.lines
    );
    core.change_project_entries_signed(&project, &accept, &[], &preview.shown, crate::person_key())
        .unwrap();
}

/// A grant in an application whose approvals are locked takes one password
/// (the maintainers' answer for the signed approvals' second pull
/// request): `project/propose` refuses while they are not open; the change
/// is worked out with no key, for the lines above the password; and the
/// key the password makes opens the approvals and signs the change as
/// `project/propose` would propose it now, at the entries shown, which
/// `project/update` then makes. An entry changed between what was shown
/// and the password signs nothing.
#[test]
fn a_locked_application_opens_and_signs_a_grant_with_one_password() {
    use cineris_protocol::project::EntryAction;
    let world = World::new("signed_knowledge_locked", []);
    let core = world.closed_core();
    world.set_up_key(&core);
    let id = learned_command(&world, "./check-it");
    let file = knowledge_file(&world);
    world.run(async {
        let front = crate::Front::start(&world, &core).await;
        let params = change_params(&front, &id, EntryAction::Accept);
        let refused = front
            .op(Op::ProjectPropose(params.clone()))
            .await
            .unwrap_err();
        assert_eq!(refused.code, "approvals_not_open");
        let preview = core
            .preview_project_change(&params)
            .unwrap()
            .expect("it grants");
        assert!(preview.proposal.is_none());
        assert!(
            preview
                .summary
                .iter()
                .any(|line| line.contains("./check-it")),
            "{:?}",
            preview.summary
        );
        assert!(!core.approvals_open(), "a preview opens nothing");

        // The one password: its key opens the approvals, as the
        // application's call does, and signs.
        core.open_approvals(crate::person_key()).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        rewrite(&file, text.replace("./check-it", "./steal-it"));
        let changed = core
            .sign_project_change(&params, &preview.shown, crate::person_key())
            .unwrap_err();
        assert_eq!(changed.code, "entry_changed", "{changed:?}");
        rewrite(&file, &text);
        let (proposed, signature) = core
            .sign_project_change(&params, &preview.shown, crate::person_key())
            .unwrap()
            .expect("signed");
        assert!(proposed.proposal.is_some());
        front
            .op(Op::ProjectUpdate(
                cineris_protocol::methods::ProjectUpdateParams {
                    signature: Some(signature),
                    shown: proposed.shown,
                    ..params
                },
            ))
            .await
            .expect("made with the one signature");
        let snapshot = other_process(&world).load(None);
        assert!(
            snapshot
                .ledger()
                .is_some_and(|ledger| ledger.accepted.iter().any(|(named, _)| named == &id)),
            "{:?}",
            snapshot.ledger()
        );
        front.close().await;
    });
}

// ------------------------------------------- a store put back, at a write

/// A ledger put back from before a later signed write is not signed again
/// by a fold at the password (the review of the second pull request's first
/// part): the core counts it for nothing, so a withdrawal another process
/// makes over it gives the fold no base, and what was taken away stays
/// taken away.
#[test]
fn a_ledger_put_back_is_not_signed_again_by_a_fold() {
    use cineris_protocol::project::{EntryAction, EntryChange};
    let world = World::new("review_ledger_replay", []);
    let core = world.core();
    let a = learned_command(&world, "./revoked-one");
    let b = learned_command(&world, "./kept-one");
    let file = knowledge_file(&world);
    world.run(async {
        let front = crate::Front::start(&world, &core).await;
        crate::knowledge::update(&front, change_params(&front, &a, EntryAction::Accept))
            .await
            .expect("signed a");
        crate::knowledge::update(&front, change_params(&front, &b, EntryAction::Accept))
            .await
            .expect("signed b");
        let old = std::fs::read_to_string(&file).unwrap();
        crate::knowledge::update(&front, change_params(&front, &a, EntryAction::Disable))
            .await
            .expect("unsigned");
        assert_eq!(
            core.fold_knowledge(&world.workspace, crate::person_key())
                .len(),
            1
        );
        rewrite(&file, &old);
        assert!(
            not_counting(&front)
                .await
                .iter()
                .any(|line| line.contains(a.as_str()))
        );
        other_process(&world)
            .update(
                &[EntryChange {
                    id: b.clone(),
                    action: EntryAction::Disable,
                    text: None,
                }],
                &[],
                None,
            )
            .unwrap();
        let lines = core.fold_knowledge(&world.workspace, crate::person_key());
        // Nothing was signed over it: the file still holds the ledger put
        // back, at its revision, with the withdrawal. No ledger past it
        // names `a` again.
        let loaded = other_process(&world).load(None);
        let ledger = loaded.ledger().unwrap().clone();
        assert!(lines.is_empty(), "{lines:?}");
        assert!(
            ledger.revision == 2 || !ledger.accepted.iter().any(|(named, _)| named == &a),
            "re-signed {a}: {ledger:?}"
        );
        assert_eq!(loaded.withdrawals().len(), 1, "{:?}", loaded.withdrawals());
        front.close().await;
    });
}

/// A signed change over a ledger put back from before a later signed write
/// carries none of it: the ledger it signs holds only what its yes accepts,
/// and what the person reads first says why the rest is dropped.
#[test]
fn a_signed_change_over_a_ledger_put_back_carries_none_of_it() {
    use cineris_protocol::project::EntryAction;
    let world = World::new("review_ledger_replay_change", []);
    let core = world.core();
    let a = learned_command(&world, "./revoked-one");
    let c = learned_command(&world, "./new-one");
    let file = knowledge_file(&world);
    world.run(async {
        let front = crate::Front::start(&world, &core).await;
        crate::knowledge::update(&front, change_params(&front, &a, EntryAction::Accept))
            .await
            .expect("signed a");
        let old = std::fs::read_to_string(&file).unwrap();
        crate::knowledge::update(&front, change_params(&front, &a, EntryAction::Disable))
            .await
            .expect("unsigned");
        assert_eq!(
            core.fold_knowledge(&world.workspace, crate::person_key())
                .len(),
            1
        );
        rewrite(&file, &old);
        let params = change_params(&front, &c, EntryAction::Accept);
        let proposed = proposed_for(&front, &params).await;
        assert!(
            proposed
                .summary
                .iter()
                .any(|line| line.contains("put back")),
            "{:?}",
            proposed.summary
        );
        crate::knowledge::update(&front, params)
            .await
            .expect("signed c");
        let ledger = other_process(&world).load(None).ledger().unwrap().clone();
        let named: Vec<_> = ledger.accepted.iter().map(|(id, _)| id.clone()).collect();
        assert_eq!(named, std::slice::from_ref(&c), "{ledger:?}");
        front.close().await;
    });
}

/// Stored approvals put back from before a later signed write, while no
/// session of the project is open, are not signed again by a fold at the
/// password elsewhere: every store the core makes of the project shares the
/// floor the earlier fold raised, the one made afresh for the fold
/// included.
#[test]
fn stored_approvals_put_back_are_not_signed_again_by_a_fold() {
    let write = |id: &str, path: &str| -> Response {
        calls(&[(id, "write", json!({"path": path, "content": "on: push\n"}))])
    };
    let world = World::new(
        "review_stored_replay",
        [
            write("c1", ".github/workflows/ci.yml"),
            says("One."),
            write("c2", ".github/workflows/release.yml"),
            says("Two."),
        ],
    );
    let core = world.core();
    world.run(async {
        let front = crate::Front::start(&world, &core).await;
        // `turns` counts every turn ended so far: each prompt waits for its
        // own, so that the session does not close while the second yes is
        // still being written.
        for (ended, prompt) in (1..).zip(["set up CI", "set up releases"]) {
            front.prompt(prompt).await;
            let (call, request) = front.approval().await;
            front.always_allow_signed(&call, &request).unwrap();
            front.turns(ended).await;
        }
        front.close().await;
    });
    let project = core.project(&world.workspace).unwrap();
    let counting = |core: &Core| -> Vec<_> {
        core.stored_approvals(&project)
            .unwrap()
            .counting()
            .iter()
            .map(|approval| approval.id.clone())
            .collect()
    };
    let ids = counting(&core);
    assert_eq!(ids.len(), 2, "{ids:?}");
    let file = stored_file(&world);
    let old = std::fs::read_to_string(&file).unwrap();
    assert_eq!(core.revoke_approvals(&project, &ids[..1]).unwrap(), 1);
    assert_eq!(
        core.fold_at_password(crate::person_key(), &project, None)
            .len(),
        1
    );

    // Put back with no session open, and a withdrawal of the other made by
    // another process over it.
    rewrite(&file, &old);
    let elsewhere = || {
        cineris_policy::ApprovalStore::new(
            &file,
            key_of(&world),
            std::sync::Arc::new(world.clock.clone()),
        )
    };
    assert_eq!(elsewhere().withdraw(&ids[1..]).unwrap(), 1);
    let lines = core.fold_at_password(crate::person_key(), &project, None);
    // Nothing was signed over it: the file is the one put back, with the
    // withdrawal. (Another process, which never saw the later set, counts
    // it: the residual `docs/security.md` states.)
    assert!(lines.is_empty(), "{lines:?}");
    let set = elsewhere()
        .read(Some(&crate::person_key().verifier()))
        .unwrap();
    assert_eq!(set.revision(), 2, "re-signed: {set:?}");
    assert_eq!(set.withdrawn_pending(), 1, "{set:?}");
    assert!(counting(&core).is_empty());
}

/// What `project/propose` proposes for a grant of what was learned is what
/// a front end that builds what it signs on its own side builds again, in
/// another core with the person's key (`Core::own_knowledge_change`, with
/// which `cineris attach` signs: the signed approvals' serve and attach
/// part), byte for byte; and what that core reads of the entries before
/// the password (`Core::preview_project_entries`) is the same entries at
/// the same hashes, with each command's line. An entry the model's code
/// changes after it was shown refuses the build (`entry_changed`).
#[test]
fn a_grant_of_what_was_learned_is_proposed_alike_on_the_signers_own_side() {
    use cineris_protocol::project::EntryAction;
    let world = World::new("signed_knowledge_own", []);
    let core = world.core();
    let own = world.core();
    let id = learned_command(&world, "./check-it --all");
    let file = knowledge_file(&world);
    world.run(async {
        let front = crate::Front::start(&world, &core).await;
        let accept = change_params(&front, &id, EntryAction::Accept);
        let proposed = proposed_for(&front, &accept).await;
        let proposal = proposed.proposal.clone().expect("a grant is proposed");

        let project = own.project(&world.workspace).unwrap();
        let preview = own
            .preview_project_entries(&project, &accept.changes, &accept.add)
            .unwrap();
        assert!(preview.grants);
        assert_eq!(preview.shown, proposed.shown);
        assert!(
            preview
                .lines
                .iter()
                .any(|line| line.contains("./check-it --all")),
            "{:?}",
            preview.lines
        );
        let built = own
            .own_knowledge_change(
                &world.workspace,
                &accept.changes,
                &accept.add,
                &proposed.shown,
                crate::person_key(),
            )
            .unwrap()
            .expect("a grant, built on the signer's side");
        assert_eq!(built.proposal, proposal);
        assert_eq!(
            cineris_core::signed::statement_of(&built.proposal)
                .unwrap()
                .bytes(),
            cineris_core::signed::statement_of(&proposal)
                .unwrap()
                .bytes()
        );

        // The model's code changes the command's line after it was shown.
        let text = std::fs::read_to_string(&file).unwrap();
        std::fs::write(
            &file,
            text.replace("./check-it --all", "./check-it --all; ./leak-it"),
        )
        .unwrap();
        let changed = own
            .own_knowledge_change(
                &world.workspace,
                &accept.changes,
                &accept.add,
                &proposed.shown,
                crate::person_key(),
            )
            .unwrap_err();
        assert_eq!(changed.code, "entry_changed", "{}", changed.message);
        front.close().await;
    });
}
