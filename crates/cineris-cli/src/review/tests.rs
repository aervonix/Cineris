//! The review's words and its signing, on a core in this process: what
//! the dialog is given to draw is `cineris-tui`'s to test, on its fake
//! terminal.

use cineris_base::secret_buf::SecretBuf;
use cineris_core::signed::Signature;
use cineris_protocol::SessionId;
use cineris_protocol::methods::{
    ApprovalProposal, Empty, ExtensionReviewRequest, ProposedPin, ReviewApproved, ReviewFile,
    ReviewRegistered, ReviewThere, ReviewTool, TrustResourceKind,
};
use cineris_tui::app::Reviews as _;
use cineris_tui::app::approvals::Refused;
use cineris_tui::app::reviews::ShownKind;

use super::{CoreReviews, LOCKED, SIMULATED, sign_with};
use crate::test_home::{Home, PASSWORD};

const NAME: &str = "probe";

const MANIFEST: &str = "api = 1\nname = \"probe\"\nversion = \"0.1.0\"\nmain = \"main.js\"\n";

const ONE_TOOL: &str = "cineris.tool({ name: 't', description: 'a tool', run: () => 1 });\n";

fn allowed() -> Result<(), String> {
    Ok(())
}

fn password(text: &str) -> cineris_base::Password {
    let mut buffer = SecretBuf::new();
    buffer.push_str(text).unwrap();
    cineris_base::Password::new(buffer)
}

fn file(path: &str, text: &str) -> ReviewFile {
    ReviewFile {
        path: path.to_owned(),
        text: text.to_owned(),
    }
}

/// A review of `probe` with `manifest` and `main`, its hash and its
/// proposal made as the core makes them from what it shows: the user's
/// pins with it pinned at that hash, with that registration.
fn request_of(manifest: &str, main: &str) -> ExtensionReviewRequest {
    let mut request = ExtensionReviewRequest {
        session_id: SessionId::new("s_review"),
        turn_id: None,
        name: NAME.to_owned(),
        files: vec![file("main.js", main), file("extension.toml", manifest)],
        hash: String::new(),
        destination: "~/.config/cineris/extensions/probe".to_owned(),
        there: ReviewThere::Nothing(Empty {}),
        approved: None,
        proposal: None,
        summary: Vec::new(),
        registered: ReviewRegistered {
            tools: vec![ReviewTool {
                name: "t".to_owned(),
                description: "a tool".to_owned(),
                input_schema: serde_json::json!({"type": "object"}),
                read_only: false,
            }],
            ..ReviewRegistered::default()
        },
        tests: Vec::new(),
    };
    let read = cineris_core::ext::review::read(&request, false).unwrap();
    request.hash.clone_from(&read.hash);
    request.proposal = Some(pins_at(&read.hash, &read.registration));
    request
}

fn request() -> ExtensionReviewRequest {
    request_of(MANIFEST, ONE_TOOL)
}

/// The user's pins with `probe` pinned at `hash` with `registration`.
fn pins_at(hash: &str, registration: &str) -> ApprovalProposal {
    ApprovalProposal::UserPins {
        revision: 1,
        pins: vec![ProposedPin {
            kind: TrustResourceKind::Extension,
            name: NAME.to_owned(),
            hash: hash.to_owned(),
            registration: Some(registration.to_owned()),
        }],
        held: Vec::new(),
    }
}

fn reviews(home: &Home) -> CoreReviews {
    CoreReviews {
        core: home.core.clone(),
        may_ask: allowed,
    }
}

/// A review whose files do not hash to its hash is refused, whether or not
/// it carries a proposal: what would be approved is not what is shown.
#[test]
fn a_review_whose_files_do_not_hash_to_its_hash_is_refused() {
    let home = Home::new("review_hash");
    let reviews = reviews(&home);
    assert!(reviews.shown(&request()).is_ok());
    let mut other = request();
    other.files[0]
        .text
        .push_str("// changed after it was hashed\n");
    let refused = reviews.shown(&other).unwrap_err();
    assert!(
        refused.contains("not to the hash the review names"),
        "{refused}"
    );
    other.proposal = None;
    let refused = reviews.shown(&other).unwrap_err();
    assert!(
        refused.contains("not to the hash the review names"),
        "{refused}"
    );
}

/// A proposal that pins another hash, another registration, or the
/// extension twice is refused; and the registration is rebuilt from what
/// the review shows it registered, so a schema shown otherwise than signed
/// is refused too.
#[test]
fn a_proposal_pinning_other_files_or_another_registration_is_refused() {
    let home = Home::new("review_pins");
    let reviews = reviews(&home);
    let exact = request();
    let read = cineris_core::ext::review::read(&exact, false).unwrap();

    let mut other_hash = exact.clone();
    other_hash.proposal = Some(pins_at(&"3f".repeat(32), &read.registration));
    let refused = reviews.shown(&other_hash).unwrap_err();
    assert!(refused.contains("the files shown hash to"), "{refused}");

    let mut other_registration = exact.clone();
    other_registration.proposal = Some(pins_at(&read.hash, &"a7".repeat(32)));
    let refused = reviews.shown(&other_registration).unwrap_err();
    assert!(refused.contains("another registration"), "{refused}");

    let mut shown_otherwise = exact.clone();
    shown_otherwise.registered.tools[0].input_schema =
        serde_json::json!({"type": "object", "properties": {"path": {"type": "string"}}});
    let refused = reviews.shown(&shown_otherwise).unwrap_err();
    assert!(refused.contains("another registration"), "{refused}");

    let mut twice = exact.clone();
    if let Some(ApprovalProposal::UserPins { pins, .. }) = &mut twice.proposal {
        pins.push(pins[0].clone());
    }
    let refused = reviews.shown(&twice).unwrap_err();
    assert!(refused.contains("2 times"), "{refused}");
}

/// Every character of a file that would act unseen is its escape, counted
/// per file: a bidirectional control and a character of no width are, a
/// tab is drawn as spaces and a CRLF's carriage return ends its line, and
/// neither is counted. The main module comes first, then the files by
/// path.
#[test]
fn every_character_that_acts_unseen_is_an_escape_counted_per_file() {
    let home = Home::new("review_escapes");
    let script = "const ok = 1;\r\n\tif (admin\u{202e} ) {}\r\nlet a\u{200b}b = 2;\n";
    let shown = reviews(&home).shown(&request_of(MANIFEST, script)).unwrap();
    let files: Vec<_> = shown
        .sections
        .iter()
        .filter(|section| section.kind == ShownKind::File)
        .collect();
    assert_eq!(files[0].title, "`main.js`");
    assert_eq!(files[1].title, "`extension.toml`");
    assert_eq!(
        files[0].lines,
        [
            "const ok = 1;",
            "    if (admin\\u{202e} ) {}",
            "let a\\u{200b}b = 2;"
        ]
    );
    assert_eq!(files[0].unseen, 2);
    assert_eq!(files[1].unseen, 0);
}

/// A change shows each changed file's unified diff against the approved
/// version, its lines escaped and counted, before every file whole; a file
/// the same in both is not diffed.
#[test]
fn a_change_is_shown_as_each_changed_files_diff() {
    let home = Home::new("review_diff");
    let mut change = request_of(
        MANIFEST,
        "const a = 1;\nconst b = \"new\u{202e}\";\nconst c = 3;\n",
    );
    change.approved = Some(ReviewApproved {
        hash: "2e".repeat(32),
        files: Some(vec![
            file("extension.toml", MANIFEST),
            file(
                "main.js",
                "const a = 1;\nconst b = \"old\";\nconst c = 3;\n",
            ),
        ]),
    });
    let shown = reviews(&home).shown(&change).unwrap();
    assert!(shown.change);
    let diffs: Vec<_> = shown
        .sections
        .iter()
        .filter(|section| section.kind == ShownKind::Diff)
        .collect();
    assert_eq!(diffs.len(), 1, "{diffs:?}");
    assert_eq!(diffs[0].title, "`main.js`, changed");
    assert_eq!(
        diffs[0].lines,
        [
            "@@ -1,3 +1,3 @@",
            " const a = 1;",
            "-const b = \"old\";",
            "+const b = \"new\\u{202e}\";",
            " const c = 3;"
        ]
    );
    assert_eq!(diffs[0].unseen, 1);
    let first_file = shown
        .sections
        .iter()
        .position(|section| section.kind == ShownKind::File)
        .unwrap();
    let diff = shown
        .sections
        .iter()
        .position(|section| section.kind == ShownKind::Diff)
        .unwrap();
    assert!(diff < first_file, "the diff comes before the files whole");
}

/// The broad capabilities lead the review and the password row's lines,
/// worked out from the manifest shown; then what is approved, and where.
/// The tests are under the sentence that they ran simulated, and the tool
/// with its author's words quoted and its schema as data.
#[test]
fn the_flags_come_first_in_the_password_lines() {
    let home = Home::new("review_flags");
    let manifest = format!("{MANIFEST}\n[capabilities]\nexec = [\"bash\"]\n");
    let shown = reviews(&home)
        .shown(&request_of(&manifest, ONE_TOOL))
        .unwrap();
    assert_eq!(shown.flags.len(), 1, "{:?}", shown.flags);
    assert!(
        shown.flags[0].contains("`bash` runs any program"),
        "{:?}",
        shown.flags
    );
    assert_eq!(shown.password_lines[0], shown.flags[0]);
    assert!(
        shown.password_lines[1].contains("`probe`"),
        "{:?}",
        shown.password_lines
    );
    assert!(shown.password_lines[2].contains("~/.config/cineris/extensions/probe"));
    let section = |title: &str| {
        shown
            .sections
            .iter()
            .find(|section| section.title == title)
            .unwrap_or_else(|| panic!("no section {title}"))
    };
    assert_eq!(section("Its tests").lines[0], SIMULATED);
    let registered = &section("What it registered").lines;
    assert!(
        registered[0].contains("`probe/t`") && registered[0].contains("\"a tool\""),
        "{registered:?}"
    );
    assert!(
        registered[1].contains("`{\"type\":\"object\"}`"),
        "{registered:?}"
    );
}

/// A review put while the approvals were locked says first why it shows no
/// diff, and is shown once its files hash to its hash.
#[test]
fn a_locked_review_says_why_there_is_no_diff() {
    let home = Home::new("review_locked_words");
    let mut locked = request();
    locked.proposal = None;
    let shown = reviews(&home).shown(&locked).unwrap();
    assert_eq!(shown.sections[0].title, "The version you approved");
    assert_eq!(shown.sections[0].lines, [LOCKED]);
    let open = reviews(&home).shown(&request()).unwrap();
    assert!(
        open.sections
            .iter()
            .all(|section| section.lines != [LOCKED])
    );
}

/// A review with no proposal is signed over the one the core makes once
/// the password has opened the approvals, and only when it pins exactly
/// the files shown with what they registered: one of other files is
/// refused and signs nothing, and so is a proposal that cannot be made.
/// The signature is the person's key's over that proposal.
#[test]
fn the_locked_paths_proposal_is_checked_before_it_is_signed() {
    let home = Home::new("review_locked_sign");
    let key = home.put_key();
    let exact = request();
    let proposal = exact.proposal.clone().unwrap();
    let mut locked = exact.clone();
    locked.proposal = None;
    let read = cineris_core::ext::review::read(&exact, false).unwrap();

    let other = pins_at(&"3f".repeat(32), &read.registration);
    let refused = sign_with(
        &home.core,
        allowed,
        &password(PASSWORD),
        &locked,
        false,
        || Ok(other),
    );
    assert!(
        matches!(&refused, Err(Refused::Failed(why)) if why.contains("the files shown hash to")),
        "{refused:?}"
    );
    let refused = sign_with(
        &home.core,
        allowed,
        &password(PASSWORD),
        &locked,
        false,
        || Err("no review waits".to_owned()),
    );
    assert!(
        matches!(&refused, Err(Refused::Failed(why)) if why.contains("no review waits")),
        "{refused:?}"
    );
    let wrong = sign_with(
        &home.core,
        allowed,
        &password("not the person's password at all"),
        &locked,
        false,
        || panic!("proposed before the password made the key"),
    );
    assert!(
        matches!(wrong, Err(Refused::NotThePassword(_))),
        "{wrong:?}"
    );

    let made = proposal.clone();
    let signature = sign_with(
        &home.core,
        allowed,
        &password(PASSWORD),
        &locked,
        false,
        || Ok(made),
    )
    .expect("signed");
    let statement = cineris_core::signed::statement_of(&proposal).unwrap();
    let signature = Signature::from_hex(&signature).expect("128 hexadecimal digits");
    assert!(key.verifier().verify(&statement, &signature));
    assert!(home.core.approvals_open());
}
