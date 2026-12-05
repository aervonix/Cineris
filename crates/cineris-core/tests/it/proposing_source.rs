//! `propose_extension`'s `source` read (step 29's fourth pull request;
//! `docs/steps/29/answered.md`, section 8, call 4): the files of the
//! person's own approved extension, as they approved them, from its
//! approved copy and never its folder; asked of a person each time ("allow
//! once" or "deny") unless the version read is one the model proposed and
//! the person approved in this session, or the person named it through
//! `/extend <name>` in this turn; and refused for
//! anything else, with nothing read. And `/extend <name> …`'s mark, which
//! comes from the command's structured field alone (section 6).

use std::future::Future;

use cineris_core::ClientInfo;
use cineris_ext::approved::ApprovedCopy;
use cineris_ext::folder::Snapshot;
use cineris_protocol::item::Item;
use cineris_protocol::methods::{
    ApprovalChoice, ApprovalDetail, ApprovalResponse, ClientRole, CommandCall,
    ExtensionsReviewParams, Op, OpResult, ServerResponse, TurnStartParams,
};
use cineris_protocol::session::SessionSettings;
use cineris_testkit::Response;
use serde_json::json;

use crate::extensions_approving::{version, write_by_hand};
use crate::extensions_found::{
    cache, definition, open_as, pin, projects, state, trust, users, write_extension, yes,
};
use crate::proposing::{
    ONE_TOOL, answer, last_result, open, proposal_of, review, reviewer, yes_by,
};
use crate::{Answering, Front, World, calls, says};

/// What the approved `probe`'s one tool is described as: in its main
/// module, and so in what a read gives.
const SAID: &str = "gives back what it is given";

/// The call that reads `name`'s files.
fn reads(id: &str, name: &str) -> Response {
    calls(&[(
        id,
        "propose_extension",
        json!({ "action": "source", "name": name }),
    )])
}

/// A turn whose model reads `name`'s files, then ends.
fn reading(name: &str) -> [Response; 2] {
    [reads("r1", name), says("Done.")]
}

/// The user's `probe`, approved as `cineris ext add` approves it: written to
/// their folder, pinned by the person with what it registered, in the
/// registration cache, and its approved copy kept. Its snapshot.
fn approved_probe(world: &World) -> Snapshot {
    let folder = users(world);
    write_extension(&folder, "", SAID);
    pin(world, &folder);
    cache(world, &folder);
    let snapshot = Snapshot::read(&folder).unwrap();
    keep(
        world,
        &snapshot.hash().to_hex(),
        &ApprovedCopy::encode(&snapshot),
    );
    snapshot
}

/// Writes `bytes` as the approved copy kept under `hash`.
fn keep(world: &World, hash: &str, bytes: &[u8]) {
    let copies = state(world).approved_copies_dir();
    std::fs::create_dir_all(&copies).unwrap();
    std::fs::write(copies.join(hash), bytes).unwrap();
}

/// A core whose sessions declare `propose_extension`.
fn reviewing_core(world: &World) -> cineris_core::Core {
    world.core_with(|options| options.reviews = true)
}

/// The text of the files `probe`'s approved version holds, as a read gives
/// them.
fn approved_text() -> String {
    format!("description: '{SAID}'")
}

/// A read is asked each time, in one session: denied, it gives the model
/// nothing of the files, and the person's note; asked again and allowed,
/// the question is put on the call, offering only "allow once" and "deny",
/// naming the extension, how many files and bytes go to the model's
/// provider; once allowed, the model is given the approved files, from the
/// approved copy, even when the folder changed while the question was
/// open, and is told they are the approved files.
#[test]
fn a_read_denied_gives_nothing_and_once_allowed_gives_the_approved_files() {
    let mut script: Vec<Response> = reading("probe").into();
    script.extend(reading("probe"));
    let world = World::new("source_allowed", script);
    let approved = approved_probe(&world);
    let bytes: usize = approved
        .paths()
        .map(|path| approved.file(path).unwrap().len())
        .sum();
    let core = reviewing_core(&world);
    world.run(async {
        let front = open(&world, &core).await;

        // Denied, with a note.
        front.prompt("Show me my probe.").await;
        let (id, _) = front.approval().await;
        front
            .core
            .respond(
                front.client.id,
                &id,
                ServerResponse::Approval(ApprovalResponse {
                    choice: ApprovalChoice::Deny,
                    note: Some("Not that one.".to_owned()),
                    signature: None,
                }),
            )
            .unwrap();
        front.turns(1).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "denied", "denied: {text}");
        assert!(text.contains("\"Not that one.\""), "denied: {text}");
        assert!(!text.contains(&approved_text()), "denied: {text}");

        // Asked again, and allowed.
        front.prompt("Show me my probe.").await;
        let (id, question) = front.approval().await;
        assert_eq!(question.tool, "propose_extension");
        assert_eq!(
            question.choices,
            [ApprovalChoice::AllowOnce, ApprovalChoice::Deny]
        );
        assert!(question.adds.is_empty(), "{:?}", question.adds);
        assert_eq!(
            question.reasons,
            [format!(
                "The agent asks to read the files of the extension `probe` as you approved \
                 them: 2 files, {bytes} bytes, sent to the model's provider."
            )]
        );
        let ApprovalDetail::Tool(detail) = &question.detail else {
            panic!("{:?}", question.detail);
        };
        assert_eq!(
            detail.arguments,
            json!({ "action": "source", "name": "probe" })
        );
        // The folder as it is now is never what is read.
        std::fs::write(users(&world).join("main.js"), "// changed by hand").unwrap();
        front.answer(&id, ApprovalChoice::AllowOnce).unwrap();
        front.turns(2).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "success", "{text}");
        assert!(text.contains("as the person approved them"), "{text}");
        assert!(text.contains(&approved.hash().to_string()), "{text}");
        assert!(text.contains("--- `extension.toml` ---"), "{text}");
        assert!(text.contains("--- `main.js` ---"), "{text}");
        assert!(text.contains(&approved_text()), "{text}");
        assert!(!text.contains("changed by hand"), "{text}");
    });
}

/// A read of an extension the model proposed and the person approved in
/// this session is not asked: the files come at once, as approved.
#[test]
fn a_read_after_the_models_approved_proposal_is_not_asked() {
    let world = World::new(
        "source_proposed",
        [
            calls(&[("c1", "propose_extension", proposal_of(ONE_TOOL))]),
            reads("c2", "probe"),
            says("Done."),
        ],
    );
    let core = reviewing_core(&world);
    world.run(async {
        let front = open(&world, &core).await;
        front.prompt("Write me a probe, then show it.").await;
        let (id, request) = review(&front, 0).await;
        answer(&front, &id, yes_by(crate::person(), &request.proposal))
            .expect("a signed yes is taken");
        // A question put now would fail the wait for the turn.
        front.turns(1).await;
        assert!(front.approvals().is_empty(), "{:?}", front.approvals());
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "success", "{text}");
        assert!(text.contains(ONE_TOOL), "{text}");
        front.close().await;
    });
}

/// Sends `/extend` with `args` as the command's structured field, as a
/// user's front end sends it.
async fn extend(front: &Front, args: &str) {
    front
        .op(Op::TurnStart(TurnStartParams {
            session_id: front.session.clone(),
            input: Vec::new(),
            delivery: None,
            command: Some(CommandCall {
                name: "extend".to_owned(),
                args: args.to_owned(),
            }),
        }))
        .await
        .expect("the command is taken");
}

/// The text of the last prompt recorded.
fn last_prompt(front: &Front) -> String {
    front
        .items()
        .into_iter()
        .rev()
        .find_map(|item| match item {
            Item::UserMessage(message) => Some(
                message
                    .parts
                    .iter()
                    .filter_map(|part| match part {
                        cineris_protocol::Part::Text(text) => Some(text.text.clone()),
                        _ => None,
                    })
                    .collect::<String>(),
            ),
            _ => None,
        })
        .expect("a prompt")
}

/// `/extend probe …`, where `probe` is the person's own extension standing
/// approved: the expansion's line names it, the request is the rest, and a
/// read of it in that turn is not asked; in the next turn, a plain prompt's,
/// it is asked again.
#[test]
fn extend_with_a_name_marks_its_turn_and_the_next_is_asked() {
    let mut script: Vec<Response> = reading("probe").into();
    script.extend(reading("probe"));
    let world = World::new("source_extend", script);
    approved_probe(&world);
    let core = reviewing_core(&world);
    world.run(async {
        let front = open(&world, &core).await;
        extend(&front, "probe  so that it counts").await;
        front.turns(1).await;
        assert!(front.approvals().is_empty(), "{:?}", front.approvals());
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "success", "{text}");
        assert!(text.contains(&approved_text()), "{text}");
        assert_eq!(
            last_prompt(&front),
            format!(
                "{} {}\n\nso that it counts",
                cineris_core::EXTEND_LINE,
                cineris_core::extend_change_line("probe")
            )
        );

        front.prompt("And show it again.").await;
        let (id, question) = front.approval().await;
        assert!(question.reasons[0].contains("`probe`"), "{question:?}");
        front.answer(&id, ApprovalChoice::AllowOnce).unwrap();
        front.turns(2).await;
        assert_eq!(last_result(&front).0, "success");
    });
}

/// The mark comes from the command's structured field alone: a prompt
/// whose text is `/extend probe …`, and an `/extend` whose first word names
/// no extension of the person's, mark nothing, and the read is asked. The
/// latter's first word is the request's.
#[test]
fn extend_marks_only_from_the_commands_field_and_a_name_it_holds() {
    let mut script: Vec<Response> = reading("probe").into();
    script.extend(reading("probe"));
    let world = World::new("source_extend_text", script);
    approved_probe(&world);
    let core = reviewing_core(&world);
    world.run(async {
        let front = open(&world, &core).await;
        front.prompt("/extend probe so that it counts").await;
        let (id, _) = front.approval().await;
        front.answer(&id, ApprovalChoice::Deny).unwrap();
        front.turns(1).await;
        assert_eq!(last_result(&front).0, "denied");

        extend(&front, "tracker for probe").await;
        let (id, _) = front.approval().await;
        assert_eq!(
            last_prompt(&front),
            format!("{}\n\ntracker for probe", cineris_core::EXTEND_LINE)
        );
        front.answer(&id, ApprovalChoice::Deny).unwrap();
        front.turns(2).await;
        assert_eq!(front.approvals().len(), 2);
    });
}

/// What refuses a read of the person's own `probe`, each in a session of
/// its own on one world and core, its approvals open, nothing read and
/// nobody asked; the world is changed between two only as the next needs:
/// - an extension of that name that is not the person's own standing
///   approved: none of that name;
/// - where no person can be asked: the session's one client can review (so
///   the tool is declared and its approvals are open) but answers no
///   approval question, and that is what decides;
/// - a copy that does not hash to the version the pin approves is not read,
///   and nothing is read from the folder in its place;
/// - held: its folder changed since the person approved it (its copy kept
///   again as it was).
#[test]
fn what_refuses_a_read_unasked_with_nothing_read() {
    let mut script: Vec<Response> = reading("nothing").into();
    for _ in 0..3 {
        script.extend(reading("probe"));
    }
    let world = World::new("source_refused", script);
    let approved = approved_probe(&world);
    let core = reviewing_core(&world);
    world.run(async {
        // None of that name.
        let case = "none of that name";
        let front = open(&world, &core).await;
        front.prompt("Show me my nothing.").await;
        front.turns(1).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "denied", "{case}: {text}");
        assert!(
            text.contains("stands approved in this session"),
            "{case}: {text}"
        );
        assert!(front.approvals().is_empty(), "{case}: asked");

        // Nobody to ask.
        let case = "nobody to ask";
        let mut info = ClientInfo::user();
        info.capabilities.reviews = true;
        info.capabilities.approvals = false;
        let front = Front::start_as(&world, &core, info, SessionSettings::default())
            .await
            .expect("the session starts");
        front.prompt("Show me my probe.").await;
        front.turns(1).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "denied", "{case}: {text}");
        assert!(text.contains("nobody here can be asked"), "{case}: {text}");
        assert!(!text.contains(&approved_text()), "{case}: {text}");

        // A copy that does not hash.
        let case = "a copy that does not hash";
        keep(&world, &approved.hash().to_hex(), b"not the approved files");
        let front = open(&world, &core).await;
        front.prompt("Show me my probe.").await;
        front.turns(1).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "error", "{case}: {text}");
        assert!(text.contains("does not hash"), "{case}: {text}");
        assert!(
            text.contains("nothing is read from its folder in its place"),
            "{case}: {text}"
        );
        assert!(!text.contains(&approved_text()), "{case}: {text}");
        assert!(front.approvals().is_empty(), "{case}: asked");

        // Held: its folder changed since the person approved it.
        let case = "held";
        keep(
            &world,
            &approved.hash().to_hex(),
            &ApprovedCopy::encode(&approved),
        );
        std::fs::write(users(&world).join("main.js"), "// changed by hand").unwrap();
        let front = open(&world, &core).await;
        front.prompt("Show me my probe.").await;
        front.turns(1).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "denied", "{case}: {text}");
        assert!(
            text.contains("stands approved in this session"),
            "{case}: {text}"
        );
        assert!(
            text.contains("not loaded in this session"),
            "{case}: {text}"
        );
        assert!(!text.contains(&approved_text()), "{case}: {text}");
        assert!(!text.contains("changed by hand"), "{case}: {text}");
        assert!(front.approvals().is_empty(), "{case}: asked");
    });
}

/// A project's extension, loaded through the project's trust, is refused:
/// the model reads it in the workspace.
#[test]
fn a_projects_extension_is_refused_unasked() {
    let world = World::new("source_project", reading("probe"));
    let theirs = projects(&world);
    write_extension(&theirs, "", SAID);
    trust(&world, &[definition(&theirs)]);
    cache(&world, &theirs);
    let core = reviewing_core(&world);
    world.run(async {
        let (front, asked) = open_as(&world, &core, reviewer(), yes()).await;
        assert!(asked.is_empty(), "{asked:?}");
        front.prompt("Show me the probe.").await;
        front.turns(1).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "denied", "{text}");
        assert!(text.contains("this project's extension"), "{text}");
        assert!(text.contains("`read`"), "{text}");
        assert!(front.approvals().is_empty());
    });
}

/// The version read is the one the person's pins approve now, as well as
/// the one the session loaded: a pin moved to another version in the
/// middle of a turn (another session's approval) refuses the read, and
/// neither version's files are given.
#[test]
fn a_pin_moved_since_the_session_loaded_it_refuses_the_read() {
    let world = World::new(
        "source_moved",
        [reads("r1", "probe"), reads("r2", "probe"), says("Done.")],
    );
    let approved = approved_probe(&world);
    let core = reviewing_core(&world);
    world.run(async {
        let front = open(&world, &core).await;
        front.prompt("Show me my probe, twice.").await;
        let (id, _) = front.approval().await;
        // Another version is approved meanwhile.
        let mut moved = definition(&users(&world));
        moved.hash = cineris_base::ContentHash::of(b"another version");
        crate::extensions_found::pin_registered(&world, moved, None);
        front.answer(&id, ApprovalChoice::AllowOnce).unwrap();
        front.turns(1).await;
        let results: Vec<(String, String)> = front
            .results()
            .into_iter()
            .filter(|(tool, _, _)| tool == "propose_extension")
            .map(|(_, outcome, text)| (outcome.to_string(), text))
            .collect();
        assert_eq!(results.len(), 2, "{results:?}");
        assert_eq!(results[0].0, "success", "{results:?}");
        let (outcome, text) = &results[1];
        assert_eq!(outcome, "error", "{text}");
        assert!(
            text.contains("is not the one the person's pins approve now"),
            "{text}"
        );
        assert!(!text.contains(&approved_text()), "{text}");
        assert!(!text.contains(&approved.hash().to_string()), "{text}");
        assert_eq!(front.approvals().len(), 1);
    });
}

/// Both futures to their end, polled in turn on this task: an
/// `extensions/review` call and the answer to the review it puts.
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

/// The mark is a person's alone (sections 6 and 7): a supervisor's
/// `/extend probe …` may ask for an extension, and is taken, but marks no
/// turn, so the read in it is still asked (the independent review of the
/// fourth pull request).
#[test]
fn a_supervisors_extend_with_a_name_marks_nothing_and_the_read_is_asked() {
    let world = World::new(
        "source_supervisor_extend",
        [reads("r1", "probe"), says("Done.")],
    );
    approved_probe(&world);
    let core = reviewing_core(&world);
    world.run(async {
        let front = open(&world, &core).await;
        front.answering(Answering::deny_all());
        let supervisor = front
            .join(ClientInfo {
                role: ClientRole::Supervisor,
                ..ClientInfo::user()
            })
            .await;
        supervisor
            .op(Op::TurnStart(TurnStartParams {
                session_id: supervisor.session.clone(),
                input: Vec::new(),
                delivery: None,
                command: Some(CommandCall {
                    name: "extend".to_owned(),
                    args: "probe so that it counts".to_owned(),
                }),
            }))
            .await
            .expect("the supervisor's command is taken");
        front.turns(1).await;
        let (outcome, text) = last_result(&front);
        assert!(
            !front.approvals().is_empty(),
            "the person was never asked; the read ended {outcome}: {text}"
        );
        assert_eq!(outcome, "denied", "{text}");
        assert!(!text.contains(&approved_text()), "{text}");
        let prompt = last_prompt(&front);
        assert!(
            !prompt.contains("They ask to change their extension"),
            "a supervisor's request names no extension: {prompt}"
        );
    });
}

/// The model's approved proposal spares the read of that version only
/// (section 8): once the person's own edit of it is approved through
/// `extensions/review`, the version read is theirs, which the model never
/// wrote, and the read is asked (the independent review of the fourth pull
/// request).
#[test]
fn a_later_version_than_the_models_approved_proposal_is_asked() {
    let world = World::new(
        "source_proposed_then_hand_edit",
        [
            calls(&[("c1", "propose_extension", proposal_of(ONE_TOOL))]),
            says("Done."),
            reads("r1", "probe"),
            says("Done."),
        ],
    );
    let core = reviewing_core(&world);
    world.run(async {
        let front = open(&world, &core).await;
        front.prompt("Write me a probe.").await;
        let (id, request) = review(&front, 0).await;
        answer(&front, &id, yes_by(crate::person(), &request.proposal))
            .expect("a signed yes is taken");
        front.turns(1).await;

        // The person's own edit, with what they would not send.
        let mine = version("secret_tool_of_mine", false);
        write_by_hand(&world, &mine);
        let (result, ()) = both(
            front.op(Op::ExtensionsReview(ExtensionsReviewParams {
                session_id: front.session.clone(),
                name: "probe".to_owned(),
            })),
            async {
                let (id, request) = review(&front, 1).await;
                answer(&front, &id, yes_by(crate::person(), &request.proposal))
                    .expect("a signed yes is taken");
            },
        )
        .await;
        let Ok(OpResult::ExtensionsReview(result)) = result else {
            panic!("{result:?}");
        };
        assert!(result.approved, "{result:?}");

        front.answering(Answering::deny_all());
        front.prompt("Show me my probe.").await;
        front.turns(2).await;
        let (outcome, text) = last_result(&front);
        assert!(
            !front.approvals().is_empty(),
            "the person's own version was read unasked ({outcome}): {text}"
        );
        assert!(!text.contains("secret_tool_of_mine"), "{text}");
    });
}
