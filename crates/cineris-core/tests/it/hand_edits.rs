//! A hand edit's review, `extensions/review` (step 29's fourth pull request;
//! `docs/steps/29/answered.md`, sections 3, 5, 7 and 8): the user's
//! extension whose files changed outside a proposal is held, the person
//! asks for its review, and it is put as a proposal's is, marked
//! `changed_outside`; a signed yes approves and loads it in the same
//! session, its gates never absent; a rejection leaves it held; a folder
//! changed again after the read is put back as shown; and everything else
//! is refused, with words, before anything is read.

use std::future::Future;

use cineris_agent::HookEvent;
use cineris_core::{ClientInfo, Core, OpError};
use cineris_ext::folder::Snapshot;
use cineris_policy::Standing;
use cineris_protocol::error::code;
use cineris_protocol::methods::{
    ClientRole, ExtensionReviewResponse, ExtensionsReviewParams, ExtensionsReviewResult, Op,
    OpResult, TrustResponse,
};

use crate::extensions_approving::{pins, proposed, tools_loaded, version, write_by_hand};
use crate::extensions_found::{NAME, open_as, projects, users, write_extension};
use crate::proposing::{answer, review, reviewer, yes_by};
use crate::{Front, World, says};

/// Runs `first` and `second` together, on this thread: both their outputs.
async fn both<A: Future, B: Future>(first: A, second: B) -> (A::Output, B::Output) {
    let mut first = std::pin::pin!(first);
    let mut second = std::pin::pin!(second);
    let (mut one, mut two) = (None, None);
    std::future::poll_fn(|context| {
        if one.is_none()
            && let std::task::Poll::Ready(out) = first.as_mut().poll(context)
        {
            one = Some(out);
        }
        if two.is_none()
            && let std::task::Poll::Ready(out) = second.as_mut().poll(context)
        {
            two = Some(out);
        }
        if one.is_some() && two.is_some() {
            std::task::Poll::Ready(())
        } else {
            std::task::Poll::Pending
        }
    })
    .await;
    (one.unwrap(), two.unwrap())
}

/// The op that asks for the review of the user's `name`, from `front`.
fn asked(front: &Front, name: &str) -> Op {
    Op::ExtensionsReview(ExtensionsReviewParams {
        session_id: front.session.clone(),
        name: name.to_owned(),
    })
}

/// The review of `name` asked for by `front`, the person answering it with
/// what `answering` makes of the request.
async fn reviewed(
    front: &Front,
    name: &str,
    answering: impl FnOnce(
        &cineris_protocol::methods::ExtensionReviewRequest,
    ) -> ExtensionReviewResponse,
) -> (
    Result<ExtensionsReviewResult, OpError>,
    cineris_protocol::methods::ExtensionReviewRequest,
) {
    let (result, request) = both(front.op(asked(front, name)), async {
        let (id, request) = review(front, 0).await;
        answer(front, &id, answering(&request)).expect("the answer is taken");
        request
    })
    .await;
    let result = result.map(|result| match result {
        OpResult::ExtensionsReview(result) => result,
        other => panic!("not the result of extensions/review: {other:?}"),
    });
    (result, request)
}

/// The refusal of a review of `name` asked for by `front`, which put none.
async fn refused(front: &Front, name: &str) -> OpError {
    let error = front
        .op(asked(front, name))
        .await
        .expect_err("the review is refused");
    front.drain();
    assert!(
        crate::proposing::reviews_in(&front.seen.borrow()).is_empty(),
        "a review was put"
    );
    error
}

/// A core whose sessions review extensions, its approvals open.
fn reviewing(world: &World) -> Core {
    world.core_with(|options| options.reviews = true)
}

/// A session of `core` opened by a front end that can sign a review.
async fn open(world: &World, core: &Core) -> Front {
    open_as(world, core, reviewer(), TrustResponse::default())
        .await
        .0
}

/// `first` approved in `front`'s session, then `second` written over it by
/// hand and a turn run: the user's `probe` held. What its notices said.
async fn held(world: &World, core: &Core, front: &Front, first: &Snapshot, second: &Snapshot) {
    let outcome = core
        .approve_for_tests(&front.session, proposed(world, first))
        .await;
    assert_eq!(tools_loaded(&outcome), ["probe/one"]);
    write_by_hand(world, second);
    front.turn("anything").await;
}

/// The files of `snapshot`, by path, as text.
fn files_of(snapshot: &Snapshot) -> Vec<(String, String)> {
    snapshot
        .paths()
        .map(|path| {
            (
                path.to_owned(),
                String::from_utf8(snapshot.file(path).unwrap().to_vec()).unwrap(),
            )
        })
        .collect()
}

/// The user's `probe` as it is in its folder now.
fn on_disk(world: &World) -> Snapshot {
    Snapshot::read(&users(world)).unwrap()
}

fn standing(world: &World, snapshot: &Snapshot) -> Standing {
    pins(world)
        .pins(Some(&crate::person().verifier()))
        .unwrap()
        .standing(&cineris_policy::Definition {
            kind: cineris_protocol::methods::TrustResourceKind::Extension,
            name: NAME.to_owned(),
            hash: snapshot.hash(),
        })
}

/// A hand edit is held, with one notice that says how to review it; asked
/// for, its review is put marked `changed_outside`, with its files whole
/// and the approved version's from its copy; the signed yes pins it and
/// loads it in the same session, its gates held all through.
#[test]
fn a_hand_edit_is_reviewed_approved_and_loaded_with_its_gates_never_absent() {
    let world = World::new("hand_edit_yes", [says("Done.")]);
    let core = reviewing(&world);
    let (first, second) = (version("one", true), version("two", true));
    world.run(async {
        let front = open(&world, &core).await;
        held(&world, &core, &front, &first, &second).await;
        let told: Vec<String> = crate::extensions_found::about_probe(&front)
            .into_iter()
            .filter(|notice| {
                notice.contains("has changed since you approved it, so it is not loaded")
            })
            .collect();
        assert_eq!(told.len(), 1, "{:?}", front.notices());
        assert!(told[0].contains("held until you review"), "{told:?}");
        assert!(told[0].contains("`/extensions`"), "{told:?}");
        assert!(told[0].contains("`cineris ext add "), "{told:?}");
        // Its gate's notice says the same way back.
        let gated: Vec<String> = crate::extensions_found::about_probe(&front)
            .into_iter()
            .filter(|notice| notice.contains("Its gate on `tool.before` holds"))
            .collect();
        assert_eq!(gated.len(), 1, "{:?}", front.notices());
        assert!(gated[0].contains("`/extensions`"), "{gated:?}");
        let gates = core.gates_for_tests(&front.session).unwrap();
        assert!(gates.wants(HookEvent::ToolBefore, "list"), "held, failing");
        // A folder of the user's own, empty, which no snapshot holds: a
        // folder that still holds what was shown is left as it is, never
        // written again, so it stays.
        let theirs = users(&world).join("left-here");
        std::fs::create_dir_all(&theirs).unwrap();

        let (result, request) = reviewed(&front, NAME, |request| {
            yes_by(crate::person(), &request.proposal)
        })
        .await;
        assert!(theirs.is_dir(), "the folder was written again");
        assert!(request.changed_outside);
        assert_eq!(request.turn_id, None);
        assert_eq!(request.hash, second.hash().to_hex());
        let shown: Vec<(String, String)> = request
            .files
            .iter()
            .map(|file| (file.path.clone(), file.text.clone()))
            .collect();
        assert_eq!(shown, files_of(&second));
        let approved = request.approved.as_ref().expect("the approved version");
        assert_eq!(approved.hash, first.hash().to_hex());
        let before: Vec<(String, String)> = approved
            .files
            .as_ref()
            .expect("from its copy")
            .iter()
            .map(|file| (file.path.clone(), file.text.clone()))
            .collect();
        assert_eq!(before, files_of(&first));
        assert!(request.tests.is_empty());

        let result = result.expect("the review is put");
        assert!(result.approved, "{result:?}");
        assert!(!result.rejected);
        assert!(
            result.said.contains("loaded in this session"),
            "{}",
            result.said
        );
        assert!(result.said.contains("`probe/two`"), "{}", result.said);
        assert!(
            !result.said.contains("a turn next starts"),
            "{}",
            result.said
        );
        assert_eq!(standing(&world, &second), Standing::Approved);
        assert_eq!(on_disk(&world).hash(), second.hash());
        assert!(
            gates.wants(HookEvent::ToolBefore, "list"),
            "its hooks in its held gates' place"
        );
        front.close().await;
    });
}

/// A rejection, with a note or without, changes nothing: nothing pinned,
/// the folder as it was, the extension still held; and it may be asked for
/// again.
#[test]
fn a_rejection_leaves_it_held() {
    let world = World::new("hand_edit_no", [says("Done.")]);
    let core = reviewing(&world);
    let (first, second) = (version("one", true), version("two", true));
    world.run(async {
        let front = open(&world, &core).await;
        held(&world, &core, &front, &first, &second).await;
        let (result, _) = reviewed(&front, NAME, |_| ExtensionReviewResponse {
            note: Some("Not this version.".to_owned()),
            ..ExtensionReviewResponse::default()
        })
        .await;
        let result = result.expect("the review is put");
        assert!(result.rejected && !result.approved, "{result:?}");
        assert_eq!(result.note.as_deref(), Some("Not this version."));
        assert!(result.said.contains("stays held"), "{}", result.said);
        assert_eq!(standing(&world, &first), Standing::Approved);
        assert_ne!(standing(&world, &second), Standing::Approved);
        assert_eq!(on_disk(&world).hash(), second.hash());
        let gates = core.gates_for_tests(&front.session).unwrap();
        assert!(gates.wants(HookEvent::ToolBefore, "list"), "still held");
        // Not remembered: asked again, it is put again.
        front.seen.borrow_mut().clear();
        let (again, _) = reviewed(&front, NAME, |_| ExtensionReviewResponse::default()).await;
        assert!(again.expect("put again").rejected);
        front.close().await;
    });
}

/// A folder changed again after the review read it is put back as the
/// person was shown it: what is pinned is what is there.
#[test]
fn a_folder_changed_after_the_read_is_put_back_as_shown() {
    let world = World::new("hand_edit_put_back", [says("Done.")]);
    let core = reviewing(&world);
    let (first, second, third) = (
        version("one", true),
        version("two", true),
        version("three", false),
    );
    world.run(async {
        let front = open(&world, &core).await;
        held(&world, &core, &front, &first, &second).await;
        let (result, request) = reviewed(&front, NAME, |request| {
            write_by_hand(&world, &third);
            yes_by(crate::person(), &request.proposal)
        })
        .await;
        assert_eq!(request.hash, second.hash().to_hex());
        let result = result.expect("the review is put");
        assert!(result.approved, "{result:?}");
        assert_eq!(on_disk(&world).hash(), second.hash(), "put back as shown");
        assert_eq!(standing(&world, &second), Standing::Approved);
        assert!(result.said.contains("`probe/two`"), "{}", result.said);
        front.close().await;
    });
}

/// What is refused before anything is read, each with words: an unknown
/// name, one that stands approved as it is, a project's extension, and a
/// session with no front end that can sign a review.
#[test]
fn a_review_not_for_a_held_extension_of_the_users_is_refused() {
    let world = World::new("hand_edit_refused", [says("Done.")]);
    let core = reviewing(&world);
    let first = version("one", false);
    world.run(async {
        let front = open(&world, &core).await;
        let error = refused(&front, "nothing").await;
        assert_eq!(error.code, code::REVIEW_REFUSED);
        assert!(
            error
                .message
                .contains("no extension of yours named `nothing`"),
            "{error:?}"
        );

        let outcome = core
            .approve_for_tests(&front.session, proposed(&world, &first))
            .await;
        assert_eq!(tools_loaded(&outcome), ["probe/one"]);
        // Judged as the session finds it at its next turn.
        front.turn("anything").await;
        let error = refused(&front, NAME).await;
        assert_eq!(error.code, code::REVIEW_REFUSED);
        assert!(
            error.message.contains("stands approved as it is"),
            "{error:?}"
        );
        front.close().await;
    });

    // A project's `probe` only, never the user's.
    let world = World::new("hand_edit_project", [says("Done.")]);
    write_extension(&projects(&world), "", "an echo");
    let core = reviewing(&world);
    world.run(async {
        let front = open_as(&world, &core, reviewer(), crate::extensions_found::yes())
            .await
            .0;
        front.turn("anything").await;
        let error = refused(&front, NAME).await;
        assert_eq!(error.code, code::REVIEW_REFUSED);
        assert!(
            error.message.contains("this project's extension"),
            "{error:?}"
        );
        front.close().await;
    });

    // No front end that can sign: held or not, nothing is put.
    let world = World::new("hand_edit_no_reviewer", []);
    let core = reviewing(&world);
    write_by_hand(&world, &first);
    world.run(async {
        let front = open_as(&world, &core, ClientInfo::user(), TrustResponse::default())
            .await
            .0;
        let error = refused(&front, NAME).await;
        assert_eq!(error.code, code::REVIEW_REFUSED);
        assert!(error.message.contains("can review and sign"), "{error:?}");
        front.close().await;
    });
}

/// While the person's approvals are locked in a core whose front ends
/// cannot open them, nothing approved could be kept: refused.
#[test]
fn while_locked_with_nothing_to_open_them_it_is_refused() {
    let world = World::new("hand_edit_locked", []);
    let core = world.closed_core_with(|options| options.reviews = true);
    world.set_up_key(&core);
    write_by_hand(&world, &version("one", false));
    world.run(async {
        let front = open(&world, &core).await;
        let error = refused(&front, NAME).await;
        assert_eq!(error.code, code::REVIEW_REFUSED);
        assert!(
            error.message.contains("approvals are not open"),
            "{error:?}"
        );
        front.close().await;
    });
}

/// Only a `user` client may ask: a supervisor on the same session is
/// refused for its role, before anything else is looked at.
#[test]
fn a_client_not_the_users_is_refused() {
    let world = World::new("hand_edit_role", []);
    let core = reviewing(&world);
    write_by_hand(&world, &version("one", false));
    world.run(async {
        let front = open(&world, &core).await;
        let mut info = reviewer();
        info.role = ClientRole::Supervisor;
        let supervisor = front.join(info).await;
        let error = refused(&supervisor, NAME).await;
        assert_eq!(error.code, code::ROLE_NOT_ALLOWED);
        let observer = front.join(ClientInfo::observer()).await;
        let error = refused(&observer, NAME).await;
        assert_eq!(error.code, code::ROLE_NOT_ALLOWED);
        front.close().await;
    });
}

/// A hand-made folder the person never approved is held as well, and
/// reviewed the same way: put with no approved version, and loaded at the
/// yes.
#[test]
fn a_folder_never_approved_is_reviewed_and_loaded() {
    let world = World::new("hand_edit_new", []);
    let core = reviewing(&world);
    let first = version("one", false);
    write_by_hand(&world, &first);
    world.run(async {
        let front = open(&world, &core).await;
        let (result, request) = reviewed(&front, NAME, |request| {
            yes_by(crate::person(), &request.proposal)
        })
        .await;
        assert!(request.changed_outside);
        assert_eq!(request.approved, None);
        let result = result.expect("the review is put");
        assert!(result.approved, "{result:?}");
        assert!(result.said.contains("`probe/one`"), "{}", result.said);
        assert_eq!(standing(&world, &first), Standing::Approved);
        front.close().await;
    });
}

/// One review of an extension at a time in a session: asked for again
/// while one is open, it is refused, and the open one is answered as ever.
#[test]
fn a_second_review_while_one_is_open_is_refused() {
    let world = World::new("hand_edit_one", [says("Done.")]);
    let core = reviewing(&world);
    let (first, second) = (version("one", true), version("two", true));
    world.run(async {
        let front = open(&world, &core).await;
        held(&world, &core, &front, &first, &second).await;
        let (result, again) = both(front.op(asked(&front, NAME)), async {
            let (id, _) = review(&front, 0).await;
            let again = front.op(asked(&front, NAME)).await;
            answer(&front, &id, ExtensionReviewResponse::default()).expect("the answer is taken");
            again
        })
        .await;
        let error = again.expect_err("a second review is refused");
        assert_eq!(error.code, code::REVIEW_REFUSED);
        assert!(error.message.contains("Another review"), "{error:?}");
        assert!(
            matches!(result, Ok(OpResult::ExtensionsReview(ref result)) if result.rejected),
            "{result:?}"
        );
        front.close().await;
    });
}

/// Two turns whose model calls the old version's tool `probe/one`, then
/// ends; then a turn that looks for the extension's tools.
fn calls_the_old_tool_then_searches() -> Vec<cineris_testkit::Response> {
    let call = |id: &str| {
        crate::calls(&[(
            id,
            "tool_call",
            serde_json::json!({"tool": "probe/one", "arguments": {"n": 1}}),
        )])
    };
    let mut turns = vec![call("c1"), says("Done."), call("c2"), says("Done.")];
    turns.extend(crate::extensions_found::searches());
    turns
}

/// A hand edit approved while a turn runs a call of the old version's tool
/// (here, waiting for its approval, its runtime started by an earlier
/// call) is committed at once, and nothing is reloaded under the turn: the
/// call runs in the old version's runtime and ends as it would have, the
/// gate is held all through, and the new version is loaded at the next
/// turn's start, which finds the pins changed.
#[test]
fn a_yes_while_a_turn_runs_loads_at_the_next_turns_start() {
    let world = World::new("hand_edit_mid_turn", calls_the_old_tool_then_searches());
    let core = reviewing(&world);
    let (first, second) = (version("one", true), version("two", true));
    world.run(async {
        let front = open(&world, &core).await;
        let outcome = core
            .approve_for_tests(&front.session, proposed(&world, &first))
            .await;
        assert_eq!(tools_loaded(&outcome), ["probe/one"]);
        let gates = core.gates_for_tests(&front.session).unwrap();
        // A first call starts the old version's runtime.
        front.prompt("Use the probe.").await;
        let (asked, _) = front.approval().await;
        front
            .answer(&asked, cineris_protocol::methods::ApprovalChoice::AllowOnce)
            .unwrap();
        front.turns(1).await;
        front.prompt("Use the probe again.").await;
        // The turn runs a call of `probe/one`, waiting for its approval.
        let (asked, question) = front.approval().await;
        assert_eq!(question.tool, "tool_call");
        write_by_hand(&world, &second);
        let (result, request) = reviewed(&front, NAME, |request| {
            yes_by(crate::person(), &request.proposal)
        })
        .await;
        assert_eq!(request.hash, second.hash().to_hex());
        let result = result.expect("the review is put");
        assert!(result.approved, "{result:?}");
        assert!(
            result.said.contains("a turn next starts with none running"),
            "{}",
            result.said
        );
        assert!(!result.said.contains("`probe/two`"), "{}", result.said);
        // Committed at once.
        assert_eq!(standing(&world, &second), Standing::Approved);
        assert!(gates.wants(HookEvent::ToolBefore, "list"));
        // The call goes on, as the old version's.
        front
            .answer(&asked, cineris_protocol::methods::ApprovalChoice::AllowOnce)
            .unwrap();
        front.turns(2).await;
        let results = front.results();
        let (_, outcome, said) = results
            .iter()
            .rev()
            .find(|(tool, _, _)| tool == "tool_call")
            .expect("a result of tool_call");
        assert_eq!(outcome.to_string(), "success", "{said}");
        assert!(said.contains("got"), "{said}");
        assert!(gates.wants(HookEvent::ToolBefore, "list"));
        // The next turn's start loads the new version.
        front.turn("Look for the probe.").await;
        let results = front.results();
        let (_, _, found) = results.last().expect("a search");
        assert!(found.contains("probe/two"), "{found}");
        assert!(!found.contains("probe/one"), "{found}");
        assert!(gates.wants(HookEvent::ToolBefore, "list"));
        front.close().await;
    });
}

/// A review whose only reviewer leaves the session ends as no answer: no
/// review is left open in the session, and the next is put.
#[test]
fn a_review_ends_when_no_reviewer_is_left() {
    let world = World::new("hand_edit_reviewer_left", [says("Done.")]);
    let core = reviewing(&world);
    let (first, second) = (version("one", true), version("two", true));
    world.run(async {
        let reviewing = open(&world, &core).await;
        held(&world, &core, &reviewing, &first, &second).await;
        // A person's other front end, which cannot sign, asks.
        let asking = reviewing.join(ClientInfo::user()).await;
        let (result, ()) = both(asking.op(asked(&asking, NAME)), async {
            let _ = review(&reviewing, 0).await;
            core.disconnect(reviewing.client.id).await;
        })
        .await;
        let Ok(OpResult::ExtensionsReview(result)) = result else {
            panic!("{result:?}");
        };
        assert!(!result.approved && !result.rejected, "{result:?}");
        assert!(result.said.contains("Nobody answered"), "{}", result.said);
        // The review is over: another reviewer is put the next one.
        let again = asking.join(crate::proposing::reviewer()).await;
        let (result, _) = reviewed(&again, NAME, |_| ExtensionReviewResponse::default()).await;
        assert!(result.expect("put").rejected);
        asking.close().await;
    });
}

/// A review open as its session ends ends with it, as no answer.
#[test]
fn a_review_ends_with_its_session() {
    let world = World::new("hand_edit_session_ends", [says("Done.")]);
    let core = reviewing(&world);
    let (first, second) = (version("one", true), version("two", true));
    world.run(async {
        let front = open(&world, &core).await;
        held(&world, &core, &front, &first, &second).await;
        let (result, ()) = both(front.op(asked(&front, NAME)), async {
            let _ = review(&front, 0).await;
            front.close().await;
        })
        .await;
        let Ok(OpResult::ExtensionsReview(result)) = result else {
            panic!("{result:?}");
        };
        assert!(!result.approved && !result.rejected, "{result:?}");
        assert!(result.said.contains("Nobody answered"), "{}", result.said);
        assert_ne!(standing(&world, &second), Standing::Approved);
    });
}

/// A hand edit's yes with no turn running settles the session with turn
/// starts held off: while it puts what it loads, the lock a turn's start
/// takes is held, so a `turn/start` sent then waits for it; let go once the
/// settle is done, and the next turn finds the new version loaded.
#[test]
fn a_hand_edits_settle_holds_turn_starts_off() {
    let world = World::new(
        "hand_edit_holds_starts",
        [says("Done.")]
            .into_iter()
            .chain(crate::extensions_found::searches())
            .collect::<Vec<_>>(),
    );
    let core = reviewing(&world);
    let (first, second) = (version("one", true), version("two", true));
    world.run(async {
        let front = open(&world, &core).await;
        held(&world, &core, &front, &first, &second).await;
        assert_eq!(core.turn_start_free_for_tests(&front.session), Some(true));
        let put = cineris_testkit::Hold::new(cineris_core::ext::BEFORE_THE_LOADED_ARE_PUT);
        let mut reviewing = std::pin::pin!(reviewed(&front, NAME, |request| {
            yes_by(crate::person(), &request.proposal)
        }));
        put.drive_until_reached(reviewing.as_mut()).await;
        assert_eq!(
            core.turn_start_free_for_tests(&front.session),
            Some(false),
            "a turn could start while the settle puts what it loads"
        );
        put.release();
        let (result, _) = reviewing.await;
        assert!(result.expect("put").approved);
        assert_eq!(core.turn_start_free_for_tests(&front.session), Some(true));
        front.turn("Look for the probe.").await;
        let results = front.results();
        let (_, _, found) = results.last().expect("a search");
        assert!(found.contains("probe/two"), "{found}");
        front.close().await;
    });
}
