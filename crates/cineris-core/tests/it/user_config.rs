//! The user's own configuration file pinned whole, as the core uses it (the
//! signed approvals' third pull request; `docs/architecture/06-permissions-
//! and-sandbox.md`, "The user's own grants"): what widens past the pin the
//! person signed waits and is asked about; a yes applies it; a narrowing
//! applies with no password; the pin is read again at every look; gates the
//! pin lacks make tools ask and prompts wait; and a reset takes the pin's
//! signature off.

use cineris_core::{ClientInfo, Core, OpError};
use cineris_policy::UserConfigStore;
use cineris_protocol::event::{Event, Notice, TurnOutcome};
use cineris_protocol::methods::{
    ApprovalChoice, ApprovalProposal, ConfigGetParams, ConfigReloadParams, Op, OpResult,
    ServerRequest, ServerResponse, SessionNewParams, TrustRequest, TrustResourceKind,
    TrustResponse,
};
use cineris_protocol::session::{SessionSettings, SessionState};
use cineris_protocol::{Part, SessionEvent};
use serde_json::{Value, json};

use crate::{Front, World, calls, says};

const ALLOW_CURL: &str =
    "[[permissions.rules]]\neffect = \"exec\"\nmatch = \"curl *\"\naction = \"allow\"\n";
const DENY_RM: &str =
    "[[permissions.rules]]\neffect = \"exec\"\nmatch = \"rm *\"\naction = \"deny\"\n";

/// Opens a session in the world's workspace as `info`, answering each
/// trust request with `answer`: the open's state and every request put.
async fn open(
    world: &World,
    core: &Core,
    info: ClientInfo,
    answer: impl Fn(&TrustRequest) -> TrustResponse,
) -> (Result<SessionState, OpError>, Vec<TrustRequest>) {
    let client = core.connect(info);
    let opening = core.handle(
        client.id,
        Op::SessionNew(SessionNewParams {
            cwd: None,
            workspace: world.workspace.to_str().unwrap().to_owned(),
            settings: SessionSettings::default(),
            title: None,
            config: serde_json::Map::new(),
            ephemeral: false,
        }),
    );
    let mut asked = Vec::new();
    let result = {
        let answering = async {
            loop {
                match client.queue.next().await {
                    Some(cineris_core::Outgoing::Request {
                        id,
                        request: ServerRequest::Trust(request),
                    }) => {
                        let response = answer(&request);
                        asked.push(request);
                        core.respond(client.id, &id, ServerResponse::Trust(response))
                            .expect("the question is open");
                    }
                    Some(_) => {}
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
    let state = result.map(|result| match result {
        OpResult::SessionNew(result) => result.session,
        other => panic!("not the result of session/new: {other:?}"),
    });
    (state, asked)
}

/// The questions about the user's own file among `asked`.
fn about_the_file(asked: &[TrustRequest]) -> Vec<&TrustRequest> {
    asked
        .iter()
        .filter(|request| matches!(request.proposal, Some(ApprovalProposal::UserConfig { .. })))
        .collect()
}

/// Not now.
fn not_now(_: &TrustRequest) -> TrustResponse {
    TrustResponse::default()
}

/// The session's `permissions.rules`, as `config/get` gives it.
async fn rules(front: &Front) -> String {
    let OpResult::ConfigGet(result) = front
        .op(Op::ConfigGet(ConfigGetParams {
            session_id: Some(front.session.clone()),
            keys: vec!["permissions.rules".to_owned()],
        }))
        .await
        .expect("config/get answers")
    else {
        panic!("not the result of config/get");
    };
    result
        .config
        .get("permissions.rules")
        .map(Value::to_string)
        .unwrap_or_default()
}

async fn reload(front: &Front) {
    front
        .op(Op::ConfigReload(ConfigReloadParams::default()))
        .await
        .expect("the reload answers");
}

/// Whether the store holds a pin the person's key verifies.
fn verified(world: &World) -> bool {
    let state = world.dirs().state.unwrap();
    UserConfigStore::new(
        state.join("user-config.toml"),
        std::sync::Arc::new(world.clock.clone()),
    )
    .verified(Some(&crate::person().verifier()))
    .is_ok()
}

/// A widening the pin lacks waits at the open, and is asked about: the
/// question is the trust request with a proposal of the unit
/// `user_config`, listing each change with its key, value, file and line,
/// and what was approved. Not now goes on as approved; a signed yes is
/// committed and the session opens with it, and is not asked again.
#[test]
fn an_open_with_a_widened_file_waits_and_a_yes_applies_it() {
    let world = World::new("user_config_open", []);
    world.user_config("");
    world.unapproved_user_config(ALLOW_CURL);
    let core = world.core();
    world.run(async {
        let (state, asked) = open(&world, &core, ClientInfo::user(), not_now).await;
        state.unwrap();
        let questions = about_the_file(&asked);
        assert_eq!(questions.len(), 1, "{asked:?}");
        let question = questions[0];
        assert!(!question.trusted);
        assert!(!question.unverified, "the signed approval verifies");
        assert!(question.workspace.ends_with("config.toml"), "{question:?}");
        assert_eq!(question.resources.len(), 1, "{question:?}");
        let resource = &question.resources[0];
        assert_eq!(resource.kind, TrustResourceKind::UserSetting);
        assert_eq!(resource.name, "permissions.rules");
        assert!(
            resource.detail.contains("curl")
                && resource.detail.contains("it waits for your yes")
                && resource.detail.contains("config.toml:"),
            "{}",
            resource.detail
        );
        assert!(!resource.detail.contains("trust"), "{}", resource.detail);
        // Not now: the session opens as approved, the rule left out.
        let front = Front::start(&world, &core).await;
        assert!(!rules(&front).await.contains("curl"));
        front.close().await;

        // A signed yes: committed, and the session opens with it.
        let (state, asked) = open(&world, &core, ClientInfo::user(), crate::yes_to).await;
        state.unwrap();
        assert_eq!(about_the_file(&asked).len(), 1, "{asked:?}");
        assert!(verified(&world));
        let front = Front::start(&world, &core).await;
        assert!(rules(&front).await.contains("curl"));
        front.close().await;
        // Nothing waits now: nobody is asked.
        let (state, asked) = open(&world, &core, ClientInfo::user(), crate::yes_to).await;
        state.unwrap();
        assert!(about_the_file(&asked).is_empty(), "{asked:?}");
    });
}

/// A yes not signed by the person's key is refused where it is given, and
/// the question stays open; `never` and `keep` mean nothing for the user's
/// own file and are refused too.
#[test]
fn a_yes_to_the_file_must_be_signed_and_neither_never_nor_keep_is_an_answer() {
    let world = World::new("user_config_unsigned", []);
    world.user_config("");
    world.unapproved_user_config(ALLOW_CURL);
    let core = world.core();
    world.run(async {
        let client = core.connect(ClientInfo::user());
        let opening = core.handle(
            client.id,
            Op::SessionNew(SessionNewParams {
                cwd: None,
                workspace: world.workspace.to_str().unwrap().to_owned(),
                settings: SessionSettings::default(),
                title: None,
                config: serde_json::Map::new(),
                ephemeral: false,
            }),
        );
        let answering = async {
            let Some(cineris_core::Outgoing::Request {
                id,
                request: ServerRequest::Trust(request),
            }) = client.queue.next().await
            else {
                panic!("not a question");
            };
            assert!(matches!(
                request.proposal,
                Some(ApprovalProposal::UserConfig { .. })
            ));
            for refused in [
                TrustResponse {
                    trusted: true,
                    ..TrustResponse::default()
                },
                crate::signed_by(
                    crate::model_key(),
                    &request,
                    TrustResponse {
                        trusted: true,
                        ..TrustResponse::default()
                    },
                ),
                TrustResponse {
                    never: true,
                    ..TrustResponse::default()
                },
                TrustResponse {
                    trusted: true,
                    keep: true,
                    ..crate::yes_to(&request)
                },
            ] {
                assert!(
                    core.respond(client.id, &id, ServerResponse::Trust(refused.clone()))
                        .is_err(),
                    "{refused:?}"
                );
            }
            core.respond(
                client.id,
                &id,
                ServerResponse::Trust(TrustResponse::default()),
            )
            .unwrap();
            loop {
                match client.queue.next().await {
                    Some(cineris_core::Outgoing::Request {
                        id,
                        request: ServerRequest::Trust(_),
                    }) => {
                        core.respond(
                            client.id,
                            &id,
                            ServerResponse::Trust(TrustResponse::default()),
                        )
                        .unwrap();
                    }
                    Some(_) => {}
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
        .unwrap();
        // Nothing was committed: the widening still waits.
        let front = Front::start(&world, &core).await;
        assert!(!rules(&front).await.contains("curl"));
        front.close().await;
    });
}

/// A narrowing applies with no password: nobody is asked, and the session
/// opens with the narrower file.
#[test]
fn a_narrowing_applies_with_no_password() {
    let world = World::new("user_config_narrowing", []);
    world.user_config(ALLOW_CURL);
    world.unapproved_user_config(DENY_RM);
    let core = world.core();
    world.run(async {
        let (state, asked) = open(&world, &core, ClientInfo::user(), not_now).await;
        state.unwrap();
        assert!(about_the_file(&asked).is_empty(), "{asked:?}");
        let front = Front::start(&world, &core).await;
        let rules = rules(&front).await;
        assert!(!rules.contains("curl") && rules.contains("rm *"), "{rules}");
        front.close().await;
    });
}

/// A widening edit made while the session runs waits at the next look, and
/// is asked about then, without holding the look up; a signed yes is
/// committed and the session looks again, with the rule in force.
#[test]
fn a_widening_edit_at_a_look_waits_and_is_asked_about() {
    let world = World::new("user_config_look", []);
    world.user_config("");
    let core = world.core();
    world.run(async {
        let front = Front::start(&world, &core).await;
        world.unapproved_user_config(ALLOW_CURL);
        reload(&front).await;
        assert!(!rules(&front).await.contains("curl"));
        front
            .until(|seen| {
                seen.iter().any(|outgoing| {
                    matches!(
                        outgoing,
                        cineris_core::Outgoing::Request {
                            request: ServerRequest::Trust(TrustRequest {
                                proposal: Some(ApprovalProposal::UserConfig { .. }),
                                ..
                            }),
                            ..
                        }
                    )
                })
            })
            .await;
        let (id, request) = front
            .seen
            .borrow()
            .iter()
            .find_map(|outgoing| match outgoing {
                cineris_core::Outgoing::Request {
                    id,
                    request: ServerRequest::Trust(request),
                } => Some((id.clone(), request.clone())),
                _ => None,
            })
            .unwrap();
        core.respond(
            front.client.id,
            &id,
            ServerResponse::Trust(crate::yes_to(&request)),
        )
        .unwrap();
        // The look that follows the yes says the rule is in force.
        front
            .until(|seen| {
                seen.iter().any(|outgoing| {
                    matches!(
                        outgoing,
                        cineris_core::Outgoing::Event(SessionEvent {
                            event: Event::ConfigChanged(changed),
                            ..
                        }) if changed.applied.iter().any(|key| key == "permissions.rules")
                    )
                })
            })
            .await;
        assert!(rules(&front).await.contains("curl"));
        assert!(verified(&world));
        front.close().await;
    });
}

/// The store is read again at every look, never kept from the open: a pin
/// signed elsewhere mid-session (another session's yes) is in force at the
/// next look, and one taken away is gone at the next.
#[test]
fn the_store_rewritten_mid_session_is_read_again() {
    let world = World::new("user_config_reread", []);
    world.user_config("");
    world.unapproved_user_config(ALLOW_CURL);
    let core = world.core();
    world.run(async {
        let front = Front::start(&world, &core).await;
        assert!(!rules(&front).await.contains("curl"));
        world.approve_user_config();
        reload(&front).await;
        assert!(rules(&front).await.contains("curl"));
        std::fs::remove_file(world.dirs().state.unwrap().join("user-config.toml")).unwrap();
        reload(&front).await;
        assert!(!rules(&front).await.contains("curl"));
        front.close().await;
    });
}

/// With the approvals closed (`serve --stdio` before anyone opens them),
/// there is no verified pin: the file is judged against the defaults, and
/// nobody is asked, for nothing could be signed.
#[test]
fn with_the_approvals_closed_the_file_is_judged_against_the_defaults() {
    let world = World::new("user_config_closed", []);
    world.user_config(ALLOW_CURL);
    let core = world.closed_core();
    world.run(async {
        let (state, asked) = open(&world, &core, ClientInfo::user(), not_now).await;
        state.unwrap();
        assert!(about_the_file(&asked).is_empty(), "{asked:?}");
        let front = Front::start(&world, &core).await;
        assert!(!rules(&front).await.contains("curl"));
        front.close().await;
    });
}

/// The open names what of the user's own file is held, each with where the
/// file sets it, and how it is approved (the owner's call B4 i): with no
/// approvals set up, `cineris config approve`, which sets them up and
/// approves.
#[test]
fn with_no_approvals_set_up_the_open_names_what_is_held_and_the_command() {
    let world = World::new("user_config_held_not_set_up", []);
    world.user_config(ALLOW_CURL);
    let core = world.closed_core();
    world.run(async {
        let front = Front::start(&world, &core).await;
        let said = front.told("You have no approvals set up").await;
        assert!(
            said.contains("`permissions.rules` (user: ")
                && said.contains("config.toml")
                && said.contains(cineris_core::NOT_SET_UP),
            "{said}"
        );
        assert!(!rules(&front).await.contains("curl"));
        front.close().await;
    });
}

/// With a key set up and the approvals not open in this core (no terminal),
/// the open says that none of the user's file's widenings is used here,
/// approved or not, names each, and says how a run is given what it needs
/// (the owner's call B4 ii). The file here is approved: nothing can check
/// the approval, so it is not used.
#[test]
fn with_the_approvals_not_open_the_open_says_none_is_used_approved_or_not() {
    let world = World::new("user_config_held_not_open", []);
    world.user_config(ALLOW_CURL);
    let core = world.closed_core();
    world.set_up_key(&core);
    world.run(async {
        let front = Front::start(&world, &core).await;
        let said = front.told("Your approvals are not open in this run").await;
        assert!(
            said.contains("approved or not")
                && said.contains("`permissions.rules` (user: ")
                && said.contains(cineris_core::NOT_OPEN),
            "{said}"
        );
        assert!(!rules(&front).await.contains("curl"));
        front.close().await;
    });
}

/// The user's `tool.before` gate the pin lacks: its code never runs, and
/// each tool it names asks, as if it had said so; a tool it does not name
/// runs as before. Headless, the ask is a refusal that names the hook.
#[test]
fn an_unpinned_tool_gate_makes_its_tools_ask() {
    let gate = "[hooks.guard]\nevent = \"tool.before\"\ncommand = [\"never-run\"]\ntools = \
                [\"read\"]\n";
    let world = World::new(
        "user_config_tool_gate",
        [
            calls(&[("c1", "read", json!({"path": "a.txt"}))]),
            says("Done."),
            calls(&[("c2", "read", json!({"path": "a.txt"}))]),
            says("Done."),
        ],
    );
    world.put("a.txt", "a\n");
    world.user_config("");
    world.unapproved_user_config(gate);
    let core = world.core();
    world.run(async {
        let front = Front::start(&world, &core).await;
        front
            .told("Your hook `guard` decides calls of `read`")
            .await;
        front.prompt("read it").await;
        let (id, request) = front.approval().await;
        assert_eq!(request.tool, "read");
        front.answer(&id, ApprovalChoice::AllowOnce).unwrap();
        front.turns(1).await;
        front.close().await;

        let headless = Front::start_as(
            &world,
            &core,
            ClientInfo::headless(),
            SessionSettings::default(),
        )
        .await
        .unwrap();
        let end = headless.turn("read it").await;
        assert_eq!(end.outcome, TurnOutcome::Completed);
        let results = headless.results();
        assert_eq!(results[0].1, "denied", "{results:?}");
        assert!(results[0].2.contains("guard"), "{}", results[0].2);
        headless.close().await;
    });
}

/// The user's `prompt.submit` gate the pin lacks: each prompt is given
/// back once, naming the hook, and the same prompt sent again goes without
/// it. Headless, sent once, the prompt is refused.
#[test]
fn an_unpinned_prompt_gate_makes_prompts_wait() {
    let gate = "[hooks.screen]\nevent = \"prompt.submit\"\ncommand = [\"never-run\"]\n";
    let world = World::new(
        "user_config_prompt_gate",
        [says("Hello."), says("never sent")],
    );
    world.user_config("");
    world.unapproved_user_config(gate);
    let core = world.core();
    world.run(async {
        let front = Front::start(&world, &core).await;
        front.told("Your hook `screen` decides prompts").await;
        let end = front.turn("hello").await;
        assert_eq!(end.outcome, TurnOutcome::Denied);
        let returned = front
            .events()
            .into_iter()
            .find_map(|event| match event.event {
                Event::Notice(Notice::PromptReturned(returned)) => Some(returned),
                _ => None,
            })
            .expect("the prompt given back");
        assert_eq!(returned.parts, [Part::text("hello")]);
        let end = front.turn("hello").await;
        assert_eq!(end.outcome, TurnOutcome::Completed);
        assert_eq!(front.last_text(), "Hello.");
        front.close().await;

        let headless = Front::start_as(
            &world,
            &core,
            ClientInfo::headless(),
            SessionSettings::default(),
        )
        .await
        .unwrap();
        let end = headless.turn("hello").await;
        assert_eq!(end.outcome, TurnOutcome::Denied);
        headless.close().await;
        assert_eq!(world.provider.remaining(), 1, "nothing sent headless");
    });
}

/// A reset takes the signature off the pin of the user's own file, as it
/// takes the other stores': what widens waits again, and the report says
/// so.
#[test]
fn a_reset_strips_the_pins_signature() {
    let world = World::new("user_config_reset", []);
    world.user_config(ALLOW_CURL);
    let core = world.core();
    assert!(verified(&world));
    let (_, report) = core
        .reset_approvals_within(
            b"a new password, chosen at a reset",
            cineris_policy::test_support::Person::cost(),
            std::time::Duration::ZERO,
        )
        .unwrap();
    assert!(report.user_config);
    assert!(!verified(&world));
    let stored =
        std::fs::read_to_string(world.dirs().state.unwrap().join("user-config.toml")).unwrap();
    assert!(stored.contains("curl"), "the content is kept: {stored}");
}

/// The person's approvals' store for the user's own file.
fn store(world: &World) -> UserConfigStore {
    UserConfigStore::new(
        world.dirs().state.unwrap().join("user-config.toml"),
        std::sync::Arc::new(world.clock.clone()),
    )
}

/// `config/get`'s value of `key` in `front`'s session, as JSON text; empty
/// for none.
async fn in_force(front: &Front, key: &str) -> String {
    let OpResult::ConfigGet(result) = front
        .op(Op::ConfigGet(ConfigGetParams {
            session_id: Some(front.session.clone()),
            keys: vec![key.to_owned()],
        }))
        .await
        .expect("config/get answers")
    else {
        panic!("not the result of config/get");
    };
    result
        .config
        .get(key)
        .map(ToString::to_string)
        .unwrap_or_default()
}

/// With the person's approvals open, a store that does not give a verified
/// pin (deleted, unsigned, another key's, unreadable) is no licence for
/// where a provider's key is sent: the file is judged against the defaults
/// whole, the destination waits, and it is listed in the question. Only a
/// run with nobody to approve takes it as written.
#[test]
fn with_the_approvals_open_a_store_that_does_not_check_holds_a_providers_destination() {
    const DESTINATION: &str = "[providers.anthropic]\nbase_url = \"https://elsewhere.example\"\n";
    for (case, spoil) in [
        ("deleted", None),
        (
            "unsigned",
            Some("version = 1\nrevision = 1\ncontent = \"{}\"\n"),
        ),
        ("unreadable", Some("version = 2\n")),
    ] {
        let world = World::new(&format!("user_config_open_no_pin_{case}"), []);
        world.unapproved_user_config(DESTINATION);
        let path = world.dirs().state.unwrap().join("user-config.toml");
        match spoil {
            None => std::fs::remove_file(&path).unwrap(),
            Some(text) => std::fs::write(&path, text).unwrap(),
        }
        let core = world.core();
        world.run(async {
            let (state, asked) = open(&world, &core, ClientInfo::user(), not_now).await;
            state.unwrap();
            let questions = about_the_file(&asked);
            assert_eq!(questions.len(), 1, "{case}: {asked:?}");
            assert!(
                questions[0].unverified,
                "{case}: no approval verifies, and the question says one may be lost"
            );
            assert!(
                questions[0]
                    .resources
                    .iter()
                    .any(|resource| resource.detail.contains("elsewhere.example")),
                "{case}: the destination is listed: {:?}",
                questions[0].resources
            );
            let front = Front::start(&world, &core).await;
            let url = in_force(&front, "providers.anthropic.base_url").await;
            front.close().await;
            assert!(
                !url.contains("elsewhere.example"),
                "{case}: in force: {url}"
            );
        });
    }
}

/// A store that is not the person's never stops an approval: one unsigned
/// at the last revision a file may hold, written by a command with the
/// user's rights, is overwritten by the person's yes at the open, at a
/// fresh revision, and the widening applies.
#[test]
fn a_forged_store_at_the_last_revision_is_overwritten_by_a_yes() {
    let world = World::new("user_config_forged_last_revision", []);
    world.unapproved_user_config(ALLOW_CURL);
    std::fs::write(
        world.dirs().state.unwrap().join("user-config.toml"),
        "version = 1\nrevision = 9223372036854775807\ncontent = \"{}\"\n",
    )
    .unwrap();
    let core = world.core();
    world.run(async {
        let (state, asked) = open(&world, &core, ClientInfo::user(), crate::yes_to).await;
        state.unwrap();
        assert_eq!(about_the_file(&asked).len(), 1, "{asked:?}");
        let approved = store(&world)
            .verified(Some(&crate::person().verifier()))
            .expect("the yes was kept");
        assert_eq!(approved.revision(), 1);
        let front = Front::start(&world, &core).await;
        assert!(rules(&front).await.contains("curl"));
        front.close().await;
    });
}

/// `config approve` (what `cineris config approve` and `cineris ext
/// disable` call) over a store this build does not read: what was shown
/// waiting is signed, and the store written anew. A store that cannot be
/// opened at all is an error that names it and says what to do, never
/// "nothing waits".
#[test]
fn config_approve_over_a_store_it_cannot_read_signs_a_new_one_or_says_why() {
    let world = World::new("user_config_unreadable_store", []);
    world.unapproved_user_config(ALLOW_CURL);
    let path = world.dirs().state.unwrap().join("user-config.toml");
    std::fs::write(&path, "version = 2\n").unwrap();
    let core = world.closed_core();
    world.set_up_key(&core);
    let waiting = core
        .user_config_waiting(&world.workspace)
        .expect("listed")
        .expect("the allow rule waits");
    let approved = core
        .approve_user_config(&world.workspace, Some(&waiting), &[], crate::person().key())
        .expect("answered");
    assert_eq!(
        approved,
        cineris_core::UserConfigApproved::Approved { revision: 1 }
    );
    assert!(verified(&world));

    // A folder at the store's name cannot be opened: said, with the file.
    world.unapproved_user_config(&format!(
        "{ALLOW_CURL}{DENY_RM}\n[shell]\nprogram = \"zsh\"\n"
    ));
    std::fs::remove_file(&path).unwrap();
    std::fs::create_dir(&path).unwrap();
    let waiting = core
        .user_config_waiting(&world.workspace)
        .expect("listed")
        .expect("the file waits");
    let failure = core
        .approve_user_config(&world.workspace, Some(&waiting), &[], crate::person().key())
        .expect_err("no yes can be kept");
    assert_eq!(failure.code, "approval_unreadable");
    assert!(
        failure.message.contains("user-config.toml")
            && failure.message.contains("move that file aside"),
        "{}",
        failure.message
    );
}

/// A reset moves an approval of the user's own file it cannot read aside,
/// as it does a lock: it pinned nothing, so nothing is lifted, and the next
/// yes writes a new one.
#[test]
fn a_reset_sets_aside_a_store_it_cannot_read() {
    let world = World::new("user_config_reset_unreadable", []);
    world.unapproved_user_config(ALLOW_CURL);
    let path = world.dirs().state.unwrap().join("user-config.toml");
    std::fs::write(&path, "version = 2\n").unwrap();
    let core = world.core();
    let (_, report) = core
        .reset_approvals_within(
            b"a new password, chosen at a reset",
            cineris_policy::test_support::Person::cost(),
            std::time::Duration::ZERO,
        )
        .unwrap();
    assert!(!path.exists(), "moved aside");
    let said = report.user_config_set_aside.expect("said");
    assert!(said.contains("moved aside"), "{said}");
    assert!(report.left.is_empty(), "{:?}", report.left);
}

/// Before the password, an approval that carries no signature is not taken
/// as the pin: the file is listed against the defaults, as the key will
/// list it, so the allow rule an unsigned store "approves" is shown as
/// waiting and the yes is not refused as changed.
#[test]
fn the_listing_before_the_password_takes_only_a_signed_approval() {
    let world = World::new("user_config_keyless_unsigned", []);
    world.user_config(ALLOW_CURL);
    let path = world.dirs().state.unwrap().join("user-config.toml");
    let unsigned: String = std::fs::read_to_string(&path)
        .unwrap()
        .lines()
        .filter(|line| !line.starts_with("signature"))
        .map(|line| format!("{line}\n"))
        .collect();
    std::fs::write(&path, unsigned).unwrap();
    let core = world.closed_core();
    world.set_up_key(&core);
    let waiting = core
        .user_config_waiting(&world.workspace)
        .expect("listed")
        .expect("the allow rule waits");
    assert!(
        waiting
            .resources
            .iter()
            .any(|resource| resource.detail.contains("curl")),
        "{:?}",
        waiting.resources
    );
    let approved = core
        .approve_user_config(&world.workspace, Some(&waiting), &[], crate::person().key())
        .expect("answered");
    assert!(
        matches!(approved, cineris_core::UserConfigApproved::Approved { .. }),
        "{approved:?}"
    );
}

/// When what waits, listed with the key, is not what was shown before the
/// password, nothing is signed, and the listing as it is now is given back
/// for the person to be asked once more; a yes to that one is kept.
#[test]
fn a_listing_that_changed_since_it_was_shown_is_given_back_to_ask_again() {
    let world = World::new("user_config_listing_differs", []);
    world.unapproved_user_config(ALLOW_CURL);
    let core = world.closed_core();
    world.set_up_key(&core);
    let shown = core
        .user_config_waiting(&world.workspace)
        .expect("listed")
        .expect("the allow rule waits");
    let path = world.dirs().state.unwrap().join("user-config.toml");
    let before = std::fs::read_to_string(&path).unwrap();
    world.unapproved_user_config(&format!("{ALLOW_CURL}\n[shell]\nprogram = \"zsh\"\n"));
    let approved = core
        .approve_user_config(&world.workspace, Some(&shown), &[], crate::person().key())
        .expect("answered");
    let cineris_core::UserConfigApproved::Differs(now) = approved else {
        panic!("not given back: {approved:?}");
    };
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        before,
        "nothing was signed"
    );
    assert!(
        now.resources
            .iter()
            .any(|resource| resource.detail.contains("zsh")),
        "{:?}",
        now.resources
    );
    let approved = core
        .approve_user_config(&world.workspace, Some(&now), &[], crate::person().key())
        .expect("answered");
    assert!(
        matches!(approved, cineris_core::UserConfigApproved::Approved { .. }),
        "{approved:?}"
    );
}

/// A yes signs every profile the file defines, so the question lists what
/// a profile the session does not run widens too: with the file's own
/// allow rule asked about, an allow rule in the user's profile `p`, with no
/// profile chosen, is listed under `profiles.p.permissions.rules`. (A file
/// whose only widening is in a profile not run asks nothing until it is
/// run: nothing in force waits.)
#[test]
fn the_question_lists_another_profiles_widening() {
    let world = World::new("user_config_other_profile", []);
    world.unapproved_user_config(&format!(
        "{ALLOW_CURL}\n[profiles.p]\n{}",
        ALLOW_CURL
            .replace("[[permissions.rules]]", "[[profiles.p.permissions.rules]]")
            .replace("curl", "wget")
    ));
    let core = world.core();
    world.run(async {
        let (state, asked) = open(&world, &core, ClientInfo::user(), not_now).await;
        state.unwrap();
        let questions = about_the_file(&asked);
        assert_eq!(questions.len(), 1, "{asked:?}");
        assert!(
            questions[0].resources.iter().any(|resource| {
                resource.name == "profiles.p.permissions.rules" && resource.detail.contains("wget")
            }),
            "{:?}",
            questions[0].resources
        );
    });
}

/// A server's clients are outside its process, and the question's proposal
/// carries the file's literal header values: none is sent it, at the open
/// or at a look. The session is told where the file can be approved.
#[test]
fn a_client_outside_the_process_is_never_sent_the_files_question() {
    let world = World::new("user_config_out_of_process", []);
    world.unapproved_user_config(ALLOW_CURL);
    let core = world.core_with(|options| options.clients_in_process = false);
    world.run(async {
        let (state, asked) = open(&world, &core, ClientInfo::user(), crate::yes_to).await;
        state.unwrap();
        assert!(about_the_file(&asked).is_empty(), "{asked:?}");
        let front = Front::start(&world, &core).await;
        front.told("`cineris config approve`").await;
        assert!(!rules(&front).await.contains("curl"));
        // A widening edit at a look: told again, never asked.
        world.unapproved_user_config(&format!(
            "{ALLOW_CURL}{DENY_RM}\n[shell]\nprogram = \"zsh\"\n"
        ));
        reload(&front).await;
        front
            .told("Your configuration file has changes that wait for your yes")
            .await;
        assert!(
            !front.seen.borrow().iter().any(|outgoing| matches!(
                outgoing,
                cineris_core::Outgoing::Request {
                    request: ServerRequest::Trust(TrustRequest {
                        proposal: Some(ApprovalProposal::UserConfig { .. }),
                        ..
                    }),
                    ..
                }
            )),
            "nothing of the file was sent"
        );
        front.close().await;
    });
}

/// What `cineris config approve` lists before the password, with no
/// approval kept yet, is what the password's key lists: where a provider's
/// key is sent included, so that the yes is not refused as changed.
#[test]
fn the_listing_before_the_password_is_the_one_after_it() {
    let world = World::new("user_config_keyless_listing_no_store", []);
    world.unapproved_user_config(
        "[providers.anthropic]\nbase_url = \"https://elsewhere.example\"\n",
    );
    std::fs::remove_file(world.dirs().state.unwrap().join("user-config.toml")).unwrap();
    let core = world.closed_core();
    world.set_up_key(&core);
    let waiting = core
        .user_config_waiting(&world.workspace)
        .expect("listed")
        .expect("the destination waits");
    assert!(
        waiting
            .resources
            .iter()
            .any(|resource| resource.detail.contains("elsewhere.example")),
        "{:?}",
        waiting.resources
    );
    let approved = core
        .approve_user_config(&world.workspace, Some(&waiting), &[], crate::person().key())
        .expect("answered");
    assert!(
        matches!(approved, cineris_core::UserConfigApproved::Approved { .. }),
        "{approved:?}"
    );
}

/// A yes signs the file's whole pinned part, so the question lists every
/// pinned value that is not what applies without it: with no verified pin
/// yet (the first approval), every one not at its default, where a
/// provider's key is sent included. A yes never signs what was not shown.
#[test]
fn the_first_yes_lists_every_pinned_value_it_signs() {
    let world = World::new("user_config_first_yes_lists_all", []);
    world.unapproved_user_config(&format!(
        "{ALLOW_CURL}\n[shell]\nprogram = \"zsh\"\n\n[http]\nproxy = \
         \"http://proxy.example:3128\"\n\n[providers.elsewhere]\nprotocol = \
         \"openai-chat\"\nbase_url = \"https://elsewhere.example/v1\"\nkey_env = \
         \"ANTHROPIC_API_KEY\"\n"
    ));
    std::fs::remove_file(world.dirs().state.unwrap().join("user-config.toml")).unwrap();
    let core = world.core();
    world.run(async {
        let (state, asked) = open(&world, &core, ClientInfo::user(), crate::yes_to).await;
        state.unwrap();
        let questions = about_the_file(&asked);
        assert_eq!(questions.len(), 1, "{asked:?}");
        let listed: Vec<String> = questions[0]
            .resources
            .iter()
            .map(|resource| format!("{} | {}", resource.name, resource.detail))
            .collect();
        let signed = store(&world)
            .verified(Some(&crate::person().verifier()))
            .expect("the yes was kept");
        // Each value the yes signed that is not a default is listed.
        for value in [
            "curl *",
            "zsh",
            "proxy.example",
            "elsewhere.example",
            "openai-chat",
            "ANTHROPIC_API_KEY",
        ] {
            assert!(signed.content().contains(value), "{value} was signed");
            assert!(
                listed.iter().any(|line| line.contains(value)),
                "`{value}` was signed and not listed: {listed:#?}"
            );
        }
    });
}
