//! `propose_extension` and `extension/review` (step 29's second pull
//! request; `docs/steps/29/answered.md`, sections 1, 3, 6 and 7): who is
//! asked, what refuses a proposal before any check, how a yes is checked,
//! and what a signed yes hands the approval. The approval itself is a
//! recorder here (`Core::approve_with`): what it writes is the session's
//! approval's own tests'. The last test runs the whole of it end to end
//! with the session's own approval, up to a call of the new tool.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use cineris_core::ext::approvals_recording::{Recorder, Then};
use cineris_core::{ClientInfo, Core, OpError, Outgoing};
use cineris_ext::approved::ApprovedCopy;
use cineris_ext::folder::Snapshot;
use cineris_policy::{PinStore, Standing};
use cineris_protocol::jsonrpc::RequestId;
use cineris_protocol::lease::{Level, RuleAction};
use cineris_protocol::methods::{
    ApprovalChoice, ApprovalProposal, ClientRole, Empty, ExtensionReviewRequest,
    ExtensionReviewResponse, ReviewApproved, ReviewFile, ReviewThere, ReviewThereFolder,
    ServerRequest, ServerResponse,
};
use cineris_protocol::session::SessionSettings;
use cineris_testkit::Response;
use serde_json::{Value, json};

use crate::{Front, World, calls, says, settle};

/// The extension every test proposes: one tool.
pub(crate) const NAME: &str = "probe";

pub(crate) const MANIFEST: &str =
    "api = 1\nname = \"probe\"\nversion = \"0.1.0\"\nmain = \"main.js\"\n";

pub(crate) const ONE_TOOL: &str =
    "cineris.tool({ name: 't', description: 'a tool', run: () => 1 });";

/// The arguments of a proposal of [`NAME`] whose main module is `script`.
pub(crate) fn proposal_of(script: &str) -> Value {
    json!({
        "name": NAME,
        "files": [
            { "path": "extension.toml", "text": MANIFEST },
            { "path": "main.js", "text": script },
        ],
        "tests": [
            { "name": "it answers", "target": { "tool": "t" }, "expect": { "result": 1 } },
        ],
    })
}

/// A proposal that fails every check it could meet: a path no proposal
/// may have, and a script that does not parse. A refusal that comes before
/// any check is not for either.
fn unfit() -> Value {
    json!({
        "name": NAME,
        "files": [
            { "path": "extension.toml", "text": MANIFEST },
            { "path": "main.js", "text": "this is not ( javascript" },
            { "path": "short~1.js", "text": "" },
        ],
    })
}

/// A turn whose model proposes `arguments`, then ends.
fn proposing(id: &str, arguments: Value) -> [Response; 2] {
    [
        calls(&[(id, "propose_extension", arguments)]),
        says("Done."),
    ]
}

/// A person's front end that can sign a review.
pub(crate) fn reviewer() -> ClientInfo {
    let mut info = ClientInfo::user();
    info.capabilities.reviews = true;
    info
}

/// A core whose sessions declare `propose_extension`, handing each signed
/// yes to `recorder`.
fn reviewing_core(world: &World, recorder: &Arc<Recorder>) -> Core {
    let core = world.core_with(|options| options.reviews = true);
    core.approve_with(Arc::clone(recorder));
    core
}

/// A session of `core` opened by a front end that can sign.
pub(crate) async fn open(world: &World, core: &Core) -> Front {
    Front::start_as(world, core, reviewer(), SessionSettings::default())
        .await
        .expect("the session starts")
}

pub(crate) fn reviews_in(seen: &[Outgoing]) -> Vec<(RequestId, ExtensionReviewRequest)> {
    seen.iter()
        .filter_map(|outgoing| match outgoing {
            Outgoing::Request {
                id,
                request: ServerRequest::ExtensionReview(request),
            } => Some((id.clone(), request.clone())),
            _ => None,
        })
        .collect()
}

/// The `n`th review the front was put, from 0, once it has come.
pub(crate) async fn review(front: &Front, n: usize) -> (RequestId, ExtensionReviewRequest) {
    front.until(|seen| reviews_in(seen).len() > n).await;
    reviews_in(&front.seen.borrow())[n].clone()
}

/// A yes to a review, signed by `signer` over its proposal, which it has.
pub(crate) fn yes_by(
    signer: &cineris_policy::test_support::Person,
    proposal: &Option<ApprovalProposal>,
) -> ExtensionReviewResponse {
    signed_yes(
        signer,
        proposal.as_ref().expect("the review has a proposal"),
    )
}

/// A yes signed by `signer` over `proposal`.
pub(crate) fn signed_yes(
    signer: &cineris_policy::test_support::Person,
    proposal: &ApprovalProposal,
) -> ExtensionReviewResponse {
    let statement = cineris_core::signed::statement_of(proposal).expect("it can be signed");
    ExtensionReviewResponse {
        approved: true,
        signature: Some(signer.sign(&statement).to_string()),
        note: None,
        failed: None,
    }
}

/// A front end's answer without the person's: it could not complete the
/// review, for `why`.
fn failed(why: &str) -> ExtensionReviewResponse {
    ExtensionReviewResponse {
        failed: Some(why.to_owned()),
        ..ExtensionReviewResponse::default()
    }
}

pub(crate) fn answer(
    front: &Front,
    id: &RequestId,
    response: ExtensionReviewResponse,
) -> Result<(), OpError> {
    front.core.respond(
        front.client.id,
        id,
        ServerResponse::ExtensionReview(response),
    )
}

/// The last result of `propose_extension`: how it ended, and its text.
pub(crate) fn last_result(front: &Front) -> (String, String) {
    let (_, outcome, text) = front
        .results()
        .into_iter()
        .rev()
        .find(|(tool, _, _)| tool == "propose_extension")
        .expect("a result of propose_extension");
    (outcome.to_string(), text)
}

/// Every file under `root`, by path, with its bytes: nothing when it is
/// not there.
fn tree(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut left = vec![root.to_path_buf()];
    while let Some(at) = left.pop() {
        let Ok(entries) = std::fs::read_dir(&at) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                left.push(path);
            } else {
                files.insert(path.clone(), std::fs::read(&path).unwrap_or_default());
            }
        }
    }
    files
}

/// What "nothing before approval" looks at (section 1): both roots of
/// extensions, and the state directory (the stores, the registration
/// cache, the approved copies), its statistics aside.
fn on_disk(world: &World) -> BTreeMap<PathBuf, Vec<u8>> {
    let dirs = world.dirs();
    let state = cineris_config::StateDir::from_dirs(&dirs).unwrap();
    let mut all = tree(&dirs.config.clone().unwrap().join("extensions"));
    all.extend(tree(&world.workspace.join(".cineris").join("extensions")));
    all.extend(
        tree(state.root())
            .into_iter()
            .filter(|(path, _)| !path.starts_with(state.stats_dir())),
    );
    all
}

/// A proposal that passed its checks and was put to the person carries
/// the files whole, their hash, the user's pins to sign, what it
/// registered and its tests; the person's signed yes is handed to the
/// approval with exactly that snapshot, entry, proposal and signature, and
/// the model is told where it was written and how to call its tools.
#[test]
fn a_signed_yes_hands_the_approval_exactly_what_was_shown() {
    let world = World::new("propose_yes", proposing("c1", proposal_of(ONE_TOOL)));
    let recorder = Recorder::answering([Then::Approved {
        destination: "~/.config/cineris/extensions/probe".to_owned(),
        tools: vec!["probe/t".to_owned()],
    }]);
    let core = reviewing_core(&world, &recorder);
    world.run(async {
        let front = open(&world, &core).await;
        front.prompt("Write me a probe.").await;
        let (id, request) = review(&front, 0).await;
        assert_eq!(request.name, NAME);
        assert_eq!(request.session_id, front.session);
        let files: Vec<(&str, &str)> = request
            .files
            .iter()
            .map(|file| (file.path.as_str(), file.text.as_str()))
            .collect();
        assert_eq!(files, [("extension.toml", MANIFEST), ("main.js", ONE_TOOL)]);
        assert_eq!(request.registered.tools.len(), 1);
        assert_eq!(request.registered.tools[0].name, "t");
        assert_eq!(request.registered.tools[0].description, "a tool");
        assert_eq!(request.tests.len(), 1);
        assert!(request.tests[0].passed);
        let Some(ApprovalProposal::UserPins { pins, .. }) = &request.proposal else {
            panic!("not the user's pins: {:?}", request.proposal);
        };
        assert!(
            pins.iter().any(|pin| pin.name == NAME
                && pin.hash == request.hash
                && pin.registration.is_some()),
            "{pins:?}"
        );
        let yes = yes_by(crate::person(), &request.proposal);
        answer(&front, &id, yes.clone()).expect("a signed yes is taken");
        front.turns(1).await;

        let given = recorder.given();
        assert_eq!(given.len(), 1);
        let given = &given[0];
        assert_eq!(given.name, NAME);
        assert_eq!(given.snapshot.hash().to_hex(), request.hash);
        assert_eq!(
            given.snapshot.file("main.js"),
            Some(ONE_TOOL.as_bytes()),
            "the snapshot shown is the one handed on"
        );
        assert_eq!(given.entry.name, NAME);
        assert_eq!(given.entry.registration.tools[0].name, "t");
        assert_eq!(Some(given.proposal.clone()), request.proposal);
        assert_eq!(Some(given.signature.clone()), yes.signature);
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "success", "{text}");
        assert!(
            text.contains("~/.config/cineris/extensions/probe"),
            "{text}"
        );
        assert!(text.contains("`probe/t`"), "{text}");
        assert!(text.contains("tool_call"), "{text}");
    });
}

/// The version of `probe` the user has before the model proposes one: its
/// tool answers 0.
const OLDER: &str = "cineris.tool({ name: 't', description: 'a tool', run: () => 0 });";

/// Writes the user's `probe` at [`OLDER`] by hand, as it would be after an
/// approval or an `ext add`, and gives its snapshot.
fn users_older(world: &World) -> Snapshot {
    let folder = crate::extensions_found::users(world);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("extension.toml"), MANIFEST).unwrap();
    std::fs::write(folder.join("main.js"), OLDER).unwrap();
    Snapshot::read(&folder).unwrap()
}

/// The first review a session of `world` is put for its model's proposal,
/// which the person then rejects.
fn first_review(world: &World) -> ExtensionReviewRequest {
    let recorder = Recorder::answering([]);
    let core = reviewing_core(world, &recorder);
    world.run(async {
        let front = open(world, &core).await;
        front.prompt("Write me a probe.").await;
        let (id, request) = review(&front, 0).await;
        answer(&front, &id, ExtensionReviewResponse::default()).unwrap();
        front.turns(1).await;
        request
    })
}

fn files_of(files: &[ReviewFile]) -> Vec<(&str, &str)> {
    files
        .iter()
        .map(|file| (file.path.as_str(), file.text.as_str()))
        .collect()
}

/// A review names the folder a yes writes, under `~`, and what is there
/// now, which a yes replaces (section 3): nothing for a new name, read
/// afresh when the pins moved under a yes and the person is asked again;
/// and a hand-made folder the user never approved, by its hash, with no
/// approved version.
#[test]
fn a_review_says_what_a_yes_replaces_at_the_destination() {
    // A new name: nothing there, and nothing approved. Asked again after
    // the pins moved, what is there is read again.
    let world = World::new("propose_there_new", proposing("c1", proposal_of(ONE_TOOL)));
    let recorder = Recorder::answering([Then::Moved]);
    let core = reviewing_core(&world, &recorder);
    world.run(async {
        let front = open(&world, &core).await;
        front.prompt("Write me a probe.").await;
        let (id, request) = review(&front, 0).await;
        assert_eq!(
            request.destination,
            crate::extensions_found::users_shown(&world)
        );
        assert_eq!(request.there, ReviewThere::Nothing(Empty {}));
        assert_eq!(request.approved, None);
        let meanwhile = users_older(&world);
        answer(&front, &id, yes_by(crate::person(), &request.proposal)).unwrap();
        let (again, asked_again) = review(&front, 1).await;
        assert_eq!(
            asked_again.there,
            ReviewThere::Folder(ReviewThereFolder {
                hash: meanwhile.hash().to_hex()
            }),
            "what is there was not read again"
        );
        answer(&front, &again, ExtensionReviewResponse::default()).unwrap();
        front.turns(1).await;
    });

    // A folder the user made by hand and never approved: replaced, and
    // shown by its hash; nothing is approved of the name.
    let world = World::new(
        "propose_there_by_hand",
        proposing("c1", proposal_of(ONE_TOOL)),
    );
    let by_hand = users_older(&world);
    let request = first_review(&world);
    assert_eq!(
        request.there,
        ReviewThere::Folder(ReviewThereFolder {
            hash: by_hand.hash().to_hex()
        })
    );
    assert_eq!(request.approved, None);
}

/// A link at the destination is named as one: a yes unlinks it, and it
/// is not followed.
#[cfg(unix)]
#[test]
fn a_link_at_the_destination_is_named_as_a_link() {
    let world = World::new("propose_there_link", proposing("c1", proposal_of(ONE_TOOL)));
    let at = crate::extensions_found::users(&world);
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    let elsewhere = world.dir.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join("extension.toml"), MANIFEST).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &at).unwrap();
    let request = first_review(&world);
    assert_eq!(request.there, ReviewThere::Link(Empty {}));
}

/// A change of an approved extension carries the version the user's pins
/// approve, by the pin's hash, with its files from its approved copy, so
/// that the change can be shown as a diff (sections 3 and 5); with no copy
/// kept, the approved version is named and its files are not.
#[test]
fn a_change_carries_the_approved_version_from_its_copy() {
    let world = World::new(
        "propose_approved_kept",
        proposing("c1", proposal_of(ONE_TOOL)),
    );
    let approved = users_older(&world);
    crate::extensions_found::pin(&world, &crate::extensions_found::users(&world));
    let state = crate::extensions_found::state(&world);
    std::fs::create_dir_all(state.approved_copies_dir()).unwrap();
    std::fs::write(
        state.approved_copies_dir().join(approved.hash().to_hex()),
        ApprovedCopy::encode(&approved),
    )
    .unwrap();
    let request = first_review(&world);
    assert_eq!(
        request.there,
        ReviewThere::Folder(ReviewThereFolder {
            hash: approved.hash().to_hex()
        })
    );
    let shown = request.approved.expect("the approved version");
    assert_eq!(shown.hash, approved.hash().to_hex());
    assert_eq!(
        files_of(&shown.files.expect("the approved version's files")),
        [("extension.toml", MANIFEST), ("main.js", OLDER)]
    );
    assert_ne!(shown.hash, request.hash, "the proposal is a change");

    // Its copy gone: the version is named, its files are not.
    let world = World::new(
        "propose_approved_gone",
        proposing("c1", proposal_of(ONE_TOOL)),
    );
    let approved = users_older(&world);
    crate::extensions_found::pin(&world, &crate::extensions_found::users(&world));
    let request = first_review(&world);
    assert_eq!(
        request.approved,
        Some(ReviewApproved {
            hash: approved.hash().to_hex(),
            files: None,
        })
    );
}

/// The answers to an open review that are refused, each checked in turn on
/// the one review, which none of them settles:
/// - only the session's `user` clients that declared `reviews` are put a
///   review: a user's client that did not, an observer and a supervisor are
///   put nothing, and an answer from any of them is refused;
/// - a yes with no signature, one that is not one, one by another key, or
///   one over another proposal than the one asked is refused.
///
/// None approves anything, and the review stays open for the person's own
/// yes, which is taken.
#[test]
fn the_answers_a_review_refuses_leave_it_open() {
    let world = World::new(
        "propose_refused_answers",
        proposing("c1", proposal_of(ONE_TOOL)),
    );
    let recorder = Recorder::answering([Then::Approved {
        destination: "there".to_owned(),
        tools: Vec::new(),
    }]);
    let core = reviewing_core(&world, &recorder);
    world.run(async {
        let front = open(&world, &core).await;
        let plain = front.join(ClientInfo::user()).await;
        let observer = front.join(ClientInfo::observer()).await;
        let supervisor = front
            .join(ClientInfo {
                role: ClientRole::Supervisor,
                ..reviewer()
            })
            .await;
        front.prompt("Write me a probe.").await;
        let (id, request) = review(&front, 0).await;

        // Another client than one of the person's that can sign.
        for (who, other) in [
            ("user", &plain),
            ("observer", &observer),
            ("supervisor", &supervisor),
        ] {
            other.drain();
            assert!(
                reviews_in(&other.seen.borrow()).is_empty(),
                "the {who} client was put the review"
            );
            let refused =
                answer(other, &id, yes_by(crate::person(), &request.proposal)).unwrap_err();
            assert_eq!(
                refused.code, "role_not_allowed",
                "the {who} client's answer: {}",
                refused.message
            );
        }

        // A yes not signed over the proposal asked.
        let unsigned = ExtensionReviewResponse {
            approved: true,
            ..ExtensionReviewResponse::default()
        };
        let not_hex = ExtensionReviewResponse {
            signature: Some("not a signature".to_owned()),
            ..unsigned.clone()
        };
        let by_the_model = yes_by(crate::model_key(), &request.proposal);
        let mut other = request.proposal.clone();
        if let Some(ApprovalProposal::UserPins { revision, .. }) = &mut other {
            *revision += 1;
        }
        let over_another = yes_by(crate::person(), &other);
        for (case, response) in [
            ("no signature", unsigned),
            ("not hexadecimal", not_hex),
            ("another key", by_the_model),
            ("another proposal", over_another),
        ] {
            let refused = answer(&front, &id, response).unwrap_err();
            assert_eq!(
                refused.code, "invalid_answer",
                "{case}: {}",
                refused.message
            );
        }
        settle().await;
        assert!(recorder.given().is_empty(), "a refused answer approved");
        assert!(front.ends().is_empty(), "the review was settled");

        // The person's own yes is taken.
        answer(&front, &id, yes_by(crate::person(), &request.proposal))
            .expect("the person's yes is taken");
        front.turns(1).await;
        assert_eq!(recorder.given().len(), 1);
    });
}

/// A rejection reaches the model as the person's words, and a proposal of
/// the same hash is then refused without asking, for the rest of the
/// session.
#[test]
fn a_rejection_is_quoted_and_the_same_proposal_is_not_asked_again() {
    let mut script: Vec<Response> = proposing("c1", proposal_of(ONE_TOOL)).into();
    script.extend(proposing("c2", proposal_of(ONE_TOOL)));
    let world = World::new("propose_reject", script);
    let recorder = Recorder::answering([]);
    let core = reviewing_core(&world, &recorder);
    world.run(async {
        let front = open(&world, &core).await;
        front.prompt("Write me a probe.").await;
        let (id, _) = review(&front, 0).await;
        answer(
            &front,
            &id,
            ExtensionReviewResponse {
                approved: false,
                signature: None,
                note: Some("Ask before it runs anything.".to_owned()),
                failed: None,
            },
        )
        .expect("a no is taken");
        front.turns(1).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "denied", "{text}");
        assert!(text.contains("\"Ask before it runs anything.\""), "{text}");

        front.prompt("Try again.").await;
        front.turns(2).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "denied", "{text}");
        assert!(text.contains("rejected this same proposal"), "{text}");
        assert_eq!(reviews_in(&front.seen.borrow()).len(), 1, "asked again");
        assert!(recorder.given().is_empty());
    });
}

/// The user's pins moved under a signed yes: the pin is proposed again,
/// and the person asked again, afresh.
#[test]
fn pins_that_moved_under_a_yes_ask_again() {
    let world = World::new("propose_moved", proposing("c1", proposal_of(ONE_TOOL)));
    let recorder = Recorder::answering([
        Then::Moved,
        Then::Approved {
            destination: "there".to_owned(),
            tools: vec!["probe/t".to_owned()],
        },
    ]);
    let core = reviewing_core(&world, &recorder);
    world.run(async {
        let front = open(&world, &core).await;
        front.prompt("Write me a probe.").await;
        let (id, request) = review(&front, 0).await;
        answer(&front, &id, yes_by(crate::person(), &request.proposal)).unwrap();
        let (again, asked_again) = review(&front, 1).await;
        assert_ne!(again, id, "the same question");
        answer(
            &front,
            &again,
            yes_by(crate::person(), &asked_again.proposal),
        )
        .unwrap();
        front.turns(1).await;
        assert_eq!(recorder.given().len(), 2);
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "success", "{text}");
    });
}

/// What refuses the tool at once, before any check, each in a session of
/// its own on one core, its approvals open (the setup the three share):
/// - where no client of the session can sign, a proposal whose script does
///   not even parse is refused for that, not for its script;
/// - at `read-only`, since an approval writes files;
/// - a name that differs only in case from one of the user's own extensions
///   names another extension: refused as `ext add` refuses it, and never put
///   to the person (on Windows the two would be one folder, and a yes would
///   replace the user's).
///
/// Each refusal is checked in its own session and changes nothing the next
/// is checked in: none writes, none is put to anyone, and the folder in
/// another case is there from the start, where the first two refuse before
/// any name is looked at.
#[test]
fn what_refuses_it_before_any_check_with_the_approvals_open() {
    let mut script: Vec<Response> = proposing("c1", unfit()).into();
    script.extend(proposing("c2", unfit()));
    script.extend(proposing("c3", proposal_of(ONE_TOOL)));
    let world = World::new("propose_refused_at_once", script);
    let theirs = crate::extensions_found::users(&world)
        .parent()
        .unwrap()
        .join("PROBE");
    std::fs::create_dir_all(&theirs).unwrap();
    std::fs::write(
        theirs.join("extension.toml"),
        "api = 1\nname = \"PROBE\"\nversion = \"0.1.0\"\nmain = \"main.js\"\n",
    )
    .unwrap();
    std::fs::write(theirs.join("main.js"), "").unwrap();
    let recorder = Recorder::answering([]);
    let core = reviewing_core(&world, &recorder);
    world.run(async {
        // No client that can sign.
        let case = "no client that can sign";
        let front = Front::start(&world, &core).await;
        front.prompt("Write me a probe.").await;
        front.turns(1).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "denied", "{case}: {text}");
        assert!(text.contains("can review and sign"), "{case}: {text}");
        assert!(
            !text.contains("checks"),
            "{case}: a check ran first: {text}"
        );
        assert!(
            !text.contains("short~1.js"),
            "{case}: the snapshot was made first: {text}"
        );

        // At `read-only`.
        let case = "read-only";
        let settings = SessionSettings {
            level: Some(Level::ReadOnly),
            ..SessionSettings::default()
        };
        let front = Front::start_as(&world, &core, reviewer(), settings)
            .await
            .expect("the session starts");
        front.prompt("Write me a probe.").await;
        front.turns(1).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "denied", "{case}: {text}");
        assert!(text.contains("`read-only`"), "{case}: {text}");
        assert!(
            !text.contains("short~1.js"),
            "{case}: the snapshot was made first: {text}"
        );
        assert!(
            reviews_in(&front.seen.borrow()).is_empty(),
            "{case}: a review was put"
        );

        // A name differing only in case from the user's `PROBE`.
        let case = "a name differing only in case";
        let front = open(&world, &core).await;
        let before = on_disk(&world);
        front.prompt("Write me a probe.").await;
        front.turns(1).await;
        assert!(
            reviews_in(&front.seen.borrow()).is_empty(),
            "{case}: a review was put"
        );
        let (outcome, text) = last_result(&front);
        assert_ne!(outcome, "success", "{case}: {text}");
        assert!(text.contains("`PROBE`"), "{case}: {text}");
        assert!(text.contains("only in case"), "{case}: {text}");
        assert_eq!(on_disk(&world), before, "{case}: something was written");
    });
    assert!(recorder.given().is_empty());
}

/// While the person's approvals are locked in the core, the tool is refused
/// at once, with words saying why, before any check and with nothing
/// written: the pins cannot be proposed without the person's open key
/// (call 12).
#[test]
fn while_the_approvals_are_locked_it_is_refused_before_any_check() {
    let world = World::new("propose_locked", proposing("c1", unfit()));
    let recorder = Recorder::answering([]);
    let core = world.closed_core_with(|options| options.reviews = true);
    world.set_up_key(&core);
    core.approve_with(Arc::clone(&recorder));
    world.run(async {
        let front = open(&world, &core).await;
        let before = on_disk(&world);
        front.prompt("Write me a probe.").await;
        front.turns(1).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "denied", "{text}");
        assert!(
            text.contains("The person's approvals are not open in this session"),
            "{text}"
        );
        assert!(text.contains("with their password"), "{text}");
        assert!(!text.contains("checks"), "a check ran first: {text}");
        assert!(
            !text.contains("short~1.js"),
            "the snapshot was made first: {text}"
        );
        assert!(reviews_in(&front.seen.borrow()).is_empty());
        assert_eq!(on_disk(&world), before);
    });
    assert!(recorder.given().is_empty());
}

/// On a core the administrator's anchor opened, with no password (the
/// signed approvals' fourth pull request, C4): the review is still put to
/// the client that declared `reviews`, the anchor standing in for nobody; a yes
/// signed by any key but the anchor's is refused and approves nothing; the
/// person's own yes, signed with the key their password makes, is taken.
/// Approvals open by the anchor never stand in for the person: nothing is
/// approved without their signed yes.
#[test]
fn on_a_core_the_anchor_opened_a_review_is_asked_and_only_its_key_signs() {
    let world = World::new("propose_anchor", proposing("c1", proposal_of(ONE_TOOL)));
    let recorder = Recorder::answering([Then::Approved {
        destination: "there".to_owned(),
        tools: Vec::new(),
    }]);
    let core = world.closed_core_with(|options| {
        options.reviews = true;
        options.anchor_opening = Some(crate::person().verifier());
    });
    world.set_up_key(&core);
    core.approve_with(Arc::clone(&recorder));
    world.run(async {
        let front = open(&world, &core).await;
        front.prompt("Write me a probe.").await;
        let (id, request) = review(&front, 0).await;
        let refused = answer(&front, &id, yes_by(crate::model_key(), &request.proposal))
            .expect_err("a yes by another key than the anchor's is refused");
        assert_eq!(refused.code, "invalid_answer", "{}", refused.message);
        settle().await;
        assert!(recorder.given().is_empty(), "a yes by another key approved");
        assert!(front.ends().is_empty(), "the review was settled");
        answer(&front, &id, yes_by(crate::person(), &request.proposal))
            .expect("the person's yes is taken");
        front.turns(1).await;
        assert_eq!(recorder.given().len(), 1);
    });
}

/// A `deny` rule on the tool's name refuses it, as any rule does.
#[test]
fn a_deny_rule_on_it_refuses_it() {
    let world = World::new("propose_denied", proposing("c1", proposal_of(ONE_TOOL)));
    let recorder = Recorder::answering([]);
    let core = world.core_with(|options| {
        options.reviews = true;
        options
            .rules
            .push(cineris_core::parse_rule("ext:propose_extension", RuleAction::Deny).unwrap());
    });
    core.approve_with(Arc::clone(&recorder));
    world.run(async {
        let front = open(&world, &core).await;
        front.prompt("Write me a probe.").await;
        front.turns(1).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "denied", "{text}");
        assert!(reviews_in(&front.seen.borrow()).is_empty());
    });
}

/// The tool is declared only where a person may review: not in a core
/// that says none may (a headless run's), and in one that says one may.
#[test]
fn it_is_declared_only_where_a_person_may_review() {
    for (reviews, declared) in [(false, false), (true, true)] {
        let world = World::new("propose_declared", [says("Hello.")]);
        let core = world.core_with(|options| options.reviews = reviews);
        world.run(async {
            let front = open(&world, &core).await;
            front.prompt("Hi.").await;
            front.turns(1).await;
        });
        let request = world.provider.requests().pop().unwrap();
        assert_eq!(
            request
                .tools
                .iter()
                .any(|tool| tool.name == "propose_extension"),
            declared,
            "reviews: {reviews}"
        );
    }
}

/// A name a project's extension holds, or an MCP server's, is refused
/// before any check; a name of the user's own extension is a change, and
/// is asked.
#[test]
fn a_name_another_holds_is_refused_and_a_users_own_is_a_change() {
    // A project's extension of the name, in any case.
    let world = World::new(
        "propose_project_name",
        proposing("c1", proposal_of(ONE_TOOL)),
    );
    std::fs::create_dir_all(world.workspace.join(".cineris/extensions/PROBE")).unwrap();
    let recorder = Recorder::answering([]);
    let core = reviewing_core(&world, &recorder);
    world.run(async {
        let front = open(&world, &core).await;
        front.prompt("Write me a probe.").await;
        front.turns(1).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "error", "{text}");
        assert!(text.contains("the project has an extension"), "{text}");
    });

    // An MCP server of the name.
    let world = World::new("propose_mcp_name", proposing("c1", proposal_of(ONE_TOOL)));
    let core = world.core_with(|options| {
        options.reviews = true;
        options.on_registry = Some(Arc::new(|registry| {
            registry
                .set_source(NAME, cineris_tools::SourceKind::Mcp, "a server", Vec::new())
                .unwrap();
        }));
    });
    core.approve_with(Arc::clone(&recorder));
    world.run(async {
        let front = open(&world, &core).await;
        front.prompt("Write me a probe.").await;
        front.turns(1).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "error", "{text}");
        assert!(text.contains("MCP server"), "{text}");
    });

    // The user's own extension of the name: asked, as a change.
    let world = World::new("propose_users_name", proposing("c1", proposal_of(ONE_TOOL)));
    let config = world.dirs().config.unwrap();
    std::fs::create_dir_all(config.join("extensions").join(NAME)).unwrap();
    let core = reviewing_core(&world, &recorder);
    world.run(async {
        let front = open(&world, &core).await;
        front.prompt("Write me a probe.").await;
        let (id, _) = review(&front, 0).await;
        answer(&front, &id, ExtensionReviewResponse::default()).unwrap();
        front.turns(1).await;
    });
}

/// Section 1: after a proposal that passed its checks and was rejected,
/// and after one interrupted at its review, no file under either root of
/// extensions, no store, no cache entry, no approved copy and no source
/// of the registry differs from before; and the interrupt withdrew the
/// review and wrote nothing.
#[test]
fn nothing_is_written_or_loaded_before_a_signed_yes() {
    let mut script: Vec<Response> = proposing("c1", proposal_of(ONE_TOOL)).into();
    script.push(calls(&[(
        "c2",
        "propose_extension",
        proposal_of(&format!("{ONE_TOOL}\n// again")),
    )]));
    let world = World::new("propose_nothing_before", script);
    let recorder = Recorder::answering([]);
    let registry: Arc<Mutex<Option<Arc<cineris_tools::ToolRegistry>>>> = Arc::default();
    let core = world.core_with(|options| {
        options.reviews = true;
        let registry = Arc::clone(&registry);
        options.on_registry = Some(Arc::new(move |seen| {
            *registry.lock().unwrap() = Some(Arc::clone(seen));
        }));
    });
    core.approve_with(Arc::clone(&recorder));
    world.run(async {
        let front = open(&world, &core).await;
        let sources = || {
            registry
                .lock()
                .unwrap()
                .as_ref()
                .expect("the session's registry")
                .sources()
        };
        let before = (on_disk(&world), sources());

        // Rejected, after passing its checks.
        front.prompt("Write me a probe.").await;
        let (id, _) = review(&front, 0).await;
        answer(&front, &id, ExtensionReviewResponse::default()).unwrap();
        front.turns(1).await;
        assert_eq!(last_result(&front).0, "denied");
        assert_eq!(
            (on_disk(&world), sources()),
            before,
            "a rejection wrote something"
        );

        // Interrupted at its review.
        front.prompt("Again.").await;
        let (id, _) = review(&front, 1).await;
        front.interrupt(false).await;
        front.turns(2).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "interrupted", "{text}");
        assert!(text.contains("Nothing was written"), "{text}");
        let late = answer(
            &front,
            &id,
            yes_by(crate::person(), &review(&front, 1).await.1.proposal),
        )
        .unwrap_err();
        assert_eq!(late.code, "request_not_open", "{}", late.message);
        assert_eq!(
            (on_disk(&world), sources()),
            before,
            "an interrupt wrote something"
        );
        assert!(recorder.given().is_empty());
    });
}

/// The whole of it, scripted end to end with the session's own approval
/// and no recorder: the model proposes, the checks pass, nothing is written
/// until the person signs, the signed yes writes the extension to the
/// user's folder and pins it by the person's key at the hash shown, and the
/// model calls the new tool through `tool_call` in the same turn.
#[test]
fn a_signed_proposal_is_written_pinned_and_called_in_the_same_turn() {
    let world = World::new(
        "propose_end_to_end",
        [
            calls(&[("c1", "propose_extension", proposal_of(ONE_TOOL))]),
            calls(&[(
                "c2",
                "tool_call",
                json!({"tool": format!("{NAME}/t"), "arguments": {}}),
            )]),
            says("Done."),
        ],
    );
    let core = world.core_with(|options| options.reviews = true);
    world.run(async {
        let front = open(&world, &core).await;
        let before = on_disk(&world);
        front.prompt("Write me a probe, then use it.").await;
        let (id, request) = review(&front, 0).await;
        assert_eq!(on_disk(&world), before, "nothing is written before the yes");
        answer(&front, &id, yes_by(crate::person(), &request.proposal))
            .expect("a signed yes is taken");
        // The new tool is third-party code: it asks unless a rule allows it.
        let (asked, question) = front.approval().await;
        assert_eq!(question.tool, "tool_call");
        front.answer(&asked, ApprovalChoice::AllowOnce).unwrap();
        front.turns(1).await;

        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "success", "{text}");
        // Written as shown, in the user's folder.
        let folder = crate::extensions_found::users(&world);
        assert_eq!(
            std::fs::read_to_string(folder.join("main.js")).unwrap(),
            ONE_TOOL
        );
        assert_eq!(
            std::fs::read_to_string(folder.join("extension.toml")).unwrap(),
            MANIFEST
        );
        // Pinned by the person's key, at the hash the review showed.
        let definition = crate::extensions_found::definition(&folder);
        assert_eq!(definition.hash.to_hex(), request.hash);
        let pins = PinStore::new(
            crate::extensions_found::state(&world).pins_file(),
            crate::extensions_found::clock(&world),
        )
        .pins(Some(&crate::person().verifier()))
        .unwrap();
        assert_eq!(pins.standing(&definition), Standing::Approved);
        // Called in the same turn, as the extension's tool.
        let results = front.results();
        let (_, called, said) = results
            .iter()
            .find(|(tool, _, _)| tool == "tool_call")
            .expect("a result of tool_call");
        assert_eq!(called.to_string(), "success", "{said}");
        assert!(said.contains("a tool of the extension `probe`"), "{said}");
        front.close().await;
    });
    // Without the declared tool list changing: every request of the turn,
    // before the proposal, after its approval and after its tool's call,
    // declares the same tools, and the new one is not among them.
    let requests = world.provider.requests();
    let declared = |at: usize| -> Vec<(String, String, String)> {
        requests[at]
            .tools
            .iter()
            .map(|tool| {
                (
                    tool.name.clone(),
                    tool.description.clone(),
                    tool.schema.to_string(),
                )
            })
            .collect()
    };
    assert_eq!(requests.len(), 3, "a proposal, a call and the last word");
    for at in 1..requests.len() {
        assert_eq!(declared(at), declared(0), "request {at} declared others");
    }
    assert!(
        declared(0)
            .iter()
            .all(|(name, _, _)| !name.starts_with(NAME)),
        "the new tool was declared"
    );
    // What the tool adds to every request of a session that declares it
    // (section 9): its definition as the model is sent it.
    let definition = requests[0]
        .tools
        .iter()
        .find(|tool| tool.name == "propose_extension")
        .expect("declared in the session's first request");
    let bytes =
        definition.name.len() + definition.description.len() + definition.schema.to_string().len();
    #[expect(
        clippy::cast_precision_loss,
        reason = "a definition is far below 2^52 bytes"
    )]
    cineris_testkit::numbers::report("propose_extension.definition", bytes as f64, "bytes");
}

/// A proposal that does not pass its checks comes back to the model with
/// the reason, and the person is not asked: a script that does not parse
/// names its file and line, and a test that fails names the test and what
/// it gave. Nothing is written.
#[test]
fn a_proposal_that_fails_its_checks_comes_back_to_the_model_with_the_reason() {
    let mut failing_test = proposal_of(ONE_TOOL);
    failing_test["tests"][0]["expect"]["result"] = json!(2);
    let world = World::new(
        "propose_failed_checks",
        [
            calls(&[(
                "c1",
                "propose_extension",
                proposal_of("cineris.tool({ name: 't',\n  run: ( => 1 });"),
            )]),
            calls(&[("c2", "propose_extension", failing_test)]),
            says("Done."),
        ],
    );
    let recorder = Recorder::answering([]);
    let core = reviewing_core(&world, &recorder);
    world.run(async {
        let front = open(&world, &core).await;
        let before = on_disk(&world);
        front.prompt("Write me a probe.").await;
        front.turns(1).await;
        let results = front.results();
        let said: Vec<&(String, _, String)> = results
            .iter()
            .filter(|(tool, _, _)| tool == "propose_extension")
            .collect();
        assert_eq!(said.len(), 2, "{results:?}");
        for (_, outcome, text) in &said {
            assert_eq!(outcome.to_string(), "error", "{text}");
            assert!(
                text.contains("did not pass its checks, so the person was not asked"),
                "{text}"
            );
        }
        let syntax = &said[0].2;
        assert!(
            syntax.contains("main.js") && syntax.contains('2'),
            "{syntax}"
        );
        let test = &said[1].2;
        assert!(test.contains("it answers"), "{test}");
        assert!(reviews_in(&front.seen.borrow()).is_empty());
        assert_eq!(on_disk(&world), before);
    });
    assert!(recorder.given().is_empty());
}

/// The model is told each new command as it is typed, `/name:command`,
/// once the session's own approval has loaded it.
#[test]
fn a_new_command_is_named_to_the_model_as_it_is_typed() {
    let script = format!(
        "{ONE_TOOL}\ncineris.command({{ name: 'c', description: 'a command', run() {{ return \
         'c'; }} }});"
    );
    let world = World::new("propose_command", proposing("c1", proposal_of(&script)));
    let core = world.core_with(|options| options.reviews = true);
    world.run(async {
        let front = open(&world, &core).await;
        front.prompt("Write me a probe with a command.").await;
        let (id, request) = review(&front, 0).await;
        answer(&front, &id, yes_by(crate::person(), &request.proposal))
            .expect("a signed yes is taken");
        front.turns(1).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "success", "{text}");
        assert!(text.contains("`/probe:c`"), "{text}");
        front.close().await;
    });
}

/// A core whose sessions declare `propose_extension`, whose front end in
/// its own process can open the person's approvals at a review's yes (the
/// application's: `CoreOptions::unlocks`), with the person's key set up and
/// the approvals not open yet; the session's own approval.
fn unlocking_core(world: &World) -> Core {
    let core = world.closed_core_with(|options| {
        options.reviews = true;
        options.unlocks = true;
    });
    world.set_up_key(&core);
    core
}

/// While the approvals are locked, in a core whose front end can open them
/// (call 12), a proposal goes through its checks and is put with no
/// proposal and no summary, writing nothing. The front end then opens them
/// with the person's password, has the core propose the pins for that
/// review, and signs that: the extension is written as shown, pinned by
/// the person's key at the hash shown with the registration the checks
/// saw, and called in the same turn.
#[test]
fn while_locked_a_review_with_no_proposal_is_signed_once_the_core_proposes_it() {
    let world = World::new(
        "propose_locked_unlocks",
        [
            calls(&[("c1", "propose_extension", proposal_of(ONE_TOOL))]),
            calls(&[(
                "c2",
                "tool_call",
                json!({"tool": format!("{NAME}/t"), "arguments": {}}),
            )]),
            says("Done."),
        ],
    );
    let core = unlocking_core(&world);
    world.run(async {
        let front = open(&world, &core).await;
        let before = on_disk(&world);
        front.prompt("Write me a probe, then use it.").await;
        let (id, request) = review(&front, 0).await;
        assert_eq!(request.proposal, None, "a proposal was made while locked");
        assert!(request.summary.is_empty(), "{:?}", request.summary);
        assert_eq!(request.approved, None);
        assert_eq!(request.registered.tools[0].name, "t");
        assert_eq!(on_disk(&world), before, "nothing is written before the yes");

        // The yes: the password opens the approvals, the core proposes.
        core.open_approvals(crate::person().key())
            .expect("the approvals open");
        let proposal = core
            .propose_review(&front.session, &request.hash)
            .expect("the core proposes the pins");
        let ApprovalProposal::UserPins { pins, .. } = &proposal else {
            panic!("not the user's pins: {proposal:?}");
        };
        let pin = pins.iter().find(|pin| pin.name == NAME).expect("its pin");
        assert_eq!(pin.hash, request.hash);
        assert!(pin.registration.is_some(), "{pin:?}");
        // Asked again, it is the same proposal.
        assert_eq!(
            core.propose_review(&front.session, &request.hash),
            Ok(proposal.clone())
        );
        answer(&front, &id, signed_yes(crate::person(), &proposal))
            .expect("the yes over the core's proposal is taken");
        let (asked, question) = front.approval().await;
        assert_eq!(question.tool, "tool_call");
        front.answer(&asked, ApprovalChoice::AllowOnce).unwrap();
        front.turns(1).await;

        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "success", "{text}");
        let folder = crate::extensions_found::users(&world);
        assert_eq!(
            std::fs::read_to_string(folder.join("main.js")).unwrap(),
            ONE_TOOL
        );
        let definition = crate::extensions_found::definition(&folder);
        assert_eq!(definition.hash.to_hex(), request.hash);
        let pins = PinStore::new(
            crate::extensions_found::state(&world).pins_file(),
            crate::extensions_found::clock(&world),
        )
        .pins(Some(&crate::person().verifier()))
        .unwrap();
        assert_eq!(pins.standing(&definition), Standing::Approved);
        let results = front.results();
        let (_, called, said) = results
            .iter()
            .find(|(tool, _, _)| tool == "tool_call")
            .expect("a result of tool_call");
        assert_eq!(called.to_string(), "success", "{said}");
        front.close().await;
    });
}

/// A review put while the approvals are locked, in a core whose front end
/// can open them, refuses what comes before the core's own proposal for it,
/// each checked in turn on its one session and core (none of them marks,
/// proposes or settles anything the next is checked against):
/// - `Core::propose_review` proposes only for the session's own pending
///   review, with the approvals open: refused while they are locked, for a
///   hash no review of the session has, and for another session's review;
///   and the review is put again only for that hash in that session;
/// - a yes before the core proposed is refused as an unsigned yes is,
///   approves nothing, and the review stays open: whatever it is signed
///   over.
///
/// The person's no then settles it, as theirs, and its review is gone.
#[test]
fn before_the_core_proposes_a_locked_review_refuses_a_yes_and_others_proposals() {
    let world = World::new(
        "propose_locked_refusals",
        proposing("c1", proposal_of(ONE_TOOL)),
    );
    let recorder = Recorder::answering([]);
    let core = unlocking_core(&world);
    core.approve_with(Arc::clone(&recorder));
    world.run(async {
        let front = open(&world, &core).await;
        let other = open(&world, &core).await;
        front.prompt("Write me a probe.").await;
        let (id, request) = review(&front, 0).await;
        assert_eq!(request.proposal, None);

        // `propose_review`, locked, then for another hash or session.
        let locked = core
            .propose_review(&front.session, &request.hash)
            .unwrap_err();
        assert!(
            locked.contains("not open"),
            "propose_review while locked: {locked}"
        );
        core.open_approvals(crate::person().key()).unwrap();
        let unknown = core
            .propose_review(&front.session, &"0".repeat(64))
            .unwrap_err();
        assert!(
            unknown.contains("no review"),
            "propose_review for another hash: {unknown}"
        );
        let theirs = core
            .propose_review(&other.session, &request.hash)
            .unwrap_err();
        assert!(
            theirs.contains("no review"),
            "propose_review for another session: {theirs}"
        );
        // Put again only for the review of that hash in that session.
        assert!(
            !core.review_again(&front.session, &"0".repeat(64)),
            "review_again for another hash"
        );
        assert!(
            !core.review_again(&other.session, &request.hash),
            "review_again for another session"
        );

        // A yes before the core proposed.
        let elsewhere = ApprovalProposal::UserPins {
            revision: 1,
            pins: Vec::new(),
            held: Vec::new(),
        };
        let unsigned = ExtensionReviewResponse {
            approved: true,
            ..ExtensionReviewResponse::default()
        };
        for (case, response) in [
            (
                "a yes before the proposal, signed over other pins",
                signed_yes(crate::person(), &elsewhere),
            ),
            ("a yes before the proposal, unsigned", unsigned),
        ] {
            let refused = answer(&front, &id, response).unwrap_err();
            assert_eq!(
                refused.code, "invalid_answer",
                "{case}: {}",
                refused.message
            );
        }
        settle().await;
        assert!(
            recorder.given().is_empty(),
            "a yes before the proposal approved"
        );
        assert!(
            front.ends().is_empty(),
            "a yes before the proposal settled the review"
        );

        // The person's no: neither refusal marked it, and it is theirs.
        answer(&front, &id, ExtensionReviewResponse::default()).unwrap();
        front.turns(1).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "denied", "{text}");
        assert_eq!(reviews_in(&front.seen.borrow()).len(), 1, "put again");
        // Settled, its review is gone.
        let gone = core
            .propose_review(&front.session, &request.hash)
            .unwrap_err();
        assert!(gone.contains("no review"), "{gone}");
        assert!(!core.review_again(&front.session, &request.hash));
    });
}

/// While the approvals were locked, the review could not show what else a
/// yes changes. Here the user's pins hold a pin another key signed, which
/// the approval carries as held: the front end, once the password opened
/// the approvals, has the core put the review again and answers with a
/// rejection, which is not the person's. The review is put again with its
/// proposal and a summary that names the held pin, and a second yes, over
/// that, writes and pins it; no rejection is recorded.
#[test]
fn a_locked_review_that_would_change_more_than_shown_is_put_again() {
    let world = World::new(
        "propose_locked_again",
        proposing("c1", proposal_of(ONE_TOOL)),
    );
    let core = unlocking_core(&world);
    world.run(async {
        let front = open(&world, &core).await;
        front.prompt("Write me a probe.").await;
        let (id, request) = review(&front, 0).await;
        assert_eq!(request.proposal, None);
        // The user's pins hold, by the yes, a pin another key signed.
        let store = PinStore::new(
            crate::extensions_found::state(&world).pins_file(),
            crate::extensions_found::clock(&world),
        );
        cineris_policy::test_support::Person::with_password("somebody else's password").pin(
            &store,
            &cineris_policy::Definition {
                kind: cineris_protocol::methods::TrustResourceKind::Extension,
                name: "other".to_owned(),
                hash: cineris_base::ContentHash::of(b"other"),
            },
        );
        core.open_approvals(crate::person().key()).unwrap();
        assert!(core.review_again(&front.session, &request.hash));
        answer(
            &front,
            &id,
            failed("it would also change what it did not show"),
        )
        .unwrap();

        let (again, asked_again) = review(&front, 1).await;
        assert_ne!(again, id);
        assert!(asked_again.proposal.is_some(), "put again with no proposal");
        assert!(
            asked_again
                .summary
                .iter()
                .any(|line| line.starts_with("the extension `other`, kept as held")),
            "{:?}",
            asked_again.summary
        );
        answer(
            &front,
            &again,
            yes_by(crate::person(), &asked_again.proposal),
        )
        .unwrap();
        front.turns(1).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "success", "{text}");
        let folder = crate::extensions_found::users(&world);
        let definition = crate::extensions_found::definition(&folder);
        assert_eq!(definition.hash.to_hex(), request.hash);
        let pins = store.pins(Some(&crate::person().verifier())).unwrap();
        assert_eq!(pins.standing(&definition), Standing::Approved);
    });
}

/// A plain rejection of a review put while the approvals were locked, with
/// nothing marked to put it again, is the person's: it is rejected, and the
/// same proposal is not put to them again.
#[test]
fn a_locked_reviews_plain_rejection_is_recorded() {
    let mut script: Vec<Response> = proposing("c1", proposal_of(ONE_TOOL)).into();
    script.extend(proposing("c2", proposal_of(ONE_TOOL)));
    let world = World::new("propose_locked_rejected", script);
    let core = unlocking_core(&world);
    world.run(async {
        let front = open(&world, &core).await;
        front.prompt("Write me a probe.").await;
        let (id, request) = review(&front, 0).await;
        assert_eq!(request.proposal, None);
        answer(&front, &id, ExtensionReviewResponse::default()).unwrap();
        front.turns(1).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "denied", "{text}");

        front.prompt("Try again.").await;
        front.turns(2).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "denied", "{text}");
        assert!(text.contains("rejected this same proposal"), "{text}");
        assert_eq!(reviews_in(&front.seen.borrow()).len(), 1, "asked again");
    });
}

/// The mark to put a review again is for the one answer it was made for:
/// the review put again, here still while the approvals are locked, is
/// marked by nothing, so a failed answer to it ends the call as the front
/// end's failure and is not put a third time.
#[test]
fn the_mark_to_put_a_review_again_is_for_one_answer() {
    let world = World::new(
        "propose_locked_again_once",
        proposing("c1", proposal_of(ONE_TOOL)),
    );
    let core = unlocking_core(&world);
    world.run(async {
        let front = open(&world, &core).await;
        front.prompt("Write me a probe.").await;
        let (id, request) = review(&front, 0).await;
        assert!(core.review_again(&front.session, &request.hash));
        answer(
            &front,
            &id,
            failed("it would also change what it did not show"),
        )
        .unwrap();
        let (again, asked_again) = review(&front, 1).await;
        assert_eq!(asked_again.proposal, None, "the approvals are still locked");
        answer(&front, &again, failed("the password could not be asked")).unwrap();
        front.turns(1).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "error", "{text}");
        assert!(text.contains("could not complete the review"), "{text}");
        assert_eq!(reviews_in(&front.seen.borrow()).len(), 2);
    });
}

/// A failed answer the front end did not mark to be put again ends the
/// call with the front end's words, as its and not the person's: nothing
/// is written, and nothing is recorded as rejected, so the same proposal is
/// put to them again when the model makes it again.
#[test]
fn a_failed_answer_is_not_the_persons_no() {
    let mut script: Vec<Response> = proposing("c1", proposal_of(ONE_TOOL)).into();
    script.extend(proposing("c2", proposal_of(ONE_TOOL)));
    let world = World::new("propose_failed", script);
    let recorder = Recorder::answering([]);
    let core = reviewing_core(&world, &recorder);
    world.run(async {
        let front = open(&world, &core).await;
        let before = on_disk(&world);
        front.prompt("Write me a probe.").await;
        let (id, _) = review(&front, 0).await;
        answer(&front, &id, failed("the password could not be asked")).unwrap();
        front.turns(1).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "error", "{text}");
        assert!(text.contains("could not complete the review"), "{text}");
        assert!(
            text.contains("\"the password could not be asked\""),
            "{text}"
        );
        assert!(text.contains("not the person's answer"), "{text}");
        assert!(!text.contains("rejected"), "{text}");
        assert_eq!(on_disk(&world), before);

        front.prompt("Try again.").await;
        let (again, _) = review(&front, 1).await;
        answer(&front, &again, ExtensionReviewResponse::default()).unwrap();
        front.turns(2).await;
        assert!(recorder.given().is_empty());
    });
}

/// A review the front end marked, open with its proposal (the person's pins
/// moved after it was shown), is put again at the failed answer, with the
/// proposal as the pins stand; a yes to that is kept.
#[test]
fn a_marked_open_review_is_put_again_at_its_failed_answer() {
    let world = World::new("propose_open_again", proposing("c1", proposal_of(ONE_TOOL)));
    let recorder = Recorder::answering([Then::Approved {
        destination: "there".to_owned(),
        tools: vec!["probe/t".to_owned()],
    }]);
    let core = reviewing_core(&world, &recorder);
    world.run(async {
        let front = open(&world, &core).await;
        front.prompt("Write me a probe.").await;
        let (id, request) = review(&front, 0).await;
        assert!(request.proposal.is_some());
        assert!(core.review_again(&front.session, &request.hash));
        answer(
            &front,
            &id,
            failed("your approvals changed since the review was shown"),
        )
        .unwrap();
        let (again, asked_again) = review(&front, 1).await;
        assert_ne!(again, id);
        answer(
            &front,
            &again,
            yes_by(crate::person(), &asked_again.proposal),
        )
        .unwrap();
        front.turns(1).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "success", "{text}");
        assert_eq!(recorder.given().len(), 1);
    });
}

/// A plain no is the person's even when the front end marked the review to
/// be put again (they rejected it as it was being signed): it is rejected
/// and recorded, and the mark goes with it.
#[test]
fn a_plain_no_ignores_a_mark() {
    let mut script: Vec<Response> = proposing("c1", proposal_of(ONE_TOOL)).into();
    script.extend(proposing("c2", proposal_of(ONE_TOOL)));
    let world = World::new("propose_no_over_mark", script);
    let recorder = Recorder::answering([]);
    let core = reviewing_core(&world, &recorder);
    world.run(async {
        let front = open(&world, &core).await;
        front.prompt("Write me a probe.").await;
        let (id, request) = review(&front, 0).await;
        assert!(core.review_again(&front.session, &request.hash));
        answer(&front, &id, ExtensionReviewResponse::default()).unwrap();
        front.turns(1).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "denied", "{text}");
        assert_eq!(reviews_in(&front.seen.borrow()).len(), 1, "put again");
        front.prompt("Try again.").await;
        front.turns(2).await;
        let (_, text) = last_result(&front);
        assert!(text.contains("rejected this same proposal"), "{text}");
    });
}

/// Put again as many times as a call asks at most, the call ends saying how
/// many times it was put and why each could not be kept, a re-ask among
/// them, not as yeses.
#[test]
fn the_last_refusal_counts_the_asks_and_says_why_each() {
    let world = World::new("propose_asked_out", proposing("c1", proposal_of(ONE_TOOL)));
    let recorder = Recorder::answering([Then::Moved, Then::Moved]);
    let core = reviewing_core(&world, &recorder);
    world.run(async {
        let front = open(&world, &core).await;
        front.prompt("Write me a probe.").await;
        let (id, request) = review(&front, 0).await;
        assert!(core.review_again(&front.session, &request.hash));
        answer(&front, &id, failed("the pins moved since it was shown")).unwrap();
        for n in 1..3 {
            let (id, request) = review(&front, n).await;
            answer(&front, &id, yes_by(crate::person(), &request.proposal)).unwrap();
        }
        front.turns(1).await;
        let (outcome, text) = last_result(&front);
        assert_eq!(outcome, "error", "{text}");
        assert!(text.contains("was put to the person 3 times"), "{text}");
        assert!(
            text.contains("their interface put it to them again"),
            "{text}"
        );
        assert!(
            text.contains("their pins changed under their yes"),
            "{text}"
        );
        assert!(!text.contains("yeses"), "{text}");
    });
}
