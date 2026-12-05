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
