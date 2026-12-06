//! The review's words and its signing, on a core in this process: what
//! the dialog is given to draw is `cineris-tui`'s to test, on its fake
//! terminal.

use std::cell::Cell;

use cineris_base::secret_buf::SecretBuf;
use cineris_core::signed::{Cost, KeyFile, PersonKey, Salt, Signature};
use cineris_protocol::SessionId;
use cineris_protocol::methods::{
    ApprovalProposal, Empty, ExtensionReviewRequest, ProposedPin, ReviewApproved, ReviewFile,
    ReviewRegistered, ReviewThere, ReviewTool, TrustResourceKind,
};
use cineris_tui::app::Reviews as _;
use cineris_tui::app::approvals::Refused;
use cineris_tui::app::reviews::ShownKind;

use super::{CHANGES, CoreReviews, LOCKED, LOCKED_ALSO, SIMULATED, Signing, sign_with};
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
        changed_outside: false,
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
    CoreReviews::new(home.core.clone(), allowed)
}

/// A home whose core has the person's approvals open, as the core that
/// puts a review with a proposal has them.
fn opened(test: &str) -> (Home, PersonKey) {
    let home = Home::new(test);
    let key = home.put_key();
    home.core.open_approvals(&key).unwrap();
    (home, key)
}

/// The hash `files` make as an extension's folder.
fn hash_of(files: &[ReviewFile]) -> String {
    let mut of = request();
    of.files = files.to_vec();
    cineris_core::ext::review::read(&of, false).unwrap().hash
}

/// `request` with the proposal the person's pins' store makes for it now,
/// as the core puts it.
fn as_the_core_puts(home: &Home, mut request: ExtensionReviewRequest) -> ExtensionReviewRequest {
    let read = cineris_core::ext::review::read(&request, false).unwrap();
    let now = home.core.pins_now(&request, &read).unwrap().expect("open");
    request.proposal = Some(now.proposal);
    request
}

/// A key the person's password does not make: pins signed with it do not
/// count with theirs, and are carried as held.
fn another_key() -> PersonKey {
    KeyFile::make(
        b"somebody else's password, not the person's",
        Salt::from_bytes([9; Salt::LEN]),
        Cost::new(64, 1, 1).unwrap(),
        cineris_protocol::ids::Timestamp::new("2026-11-25T10:00:00Z"),
    )
    .unwrap()
    .1
}

/// The user's pins holding `other`, signed by a key that is not the
/// person's: with their key it counts for nothing, and is carried as held.
fn a_pin_not_theirs(home: &Home) {
    home.core
        .pin_extension_for_tests(&another_key(), "other", &"9a".repeat(32), &"9b".repeat(32))
        .unwrap();
}

fn signing<'a>(
    shown_changes: Option<Vec<String>>,
    propose: &'a dyn Fn() -> Result<ApprovalProposal, String>,
    again: &'a dyn Fn() -> bool,
) -> Signing<'a> {
    Signing {
        shown_changes,
        propose,
        again,
    }
}

/// A review whose files do not hash to its hash is refused, whether or not
/// it carries a proposal: what would be approved is not what is shown.
#[test]
fn a_review_whose_files_do_not_hash_to_its_hash_is_refused() {
    let (home, _key) = opened("review_hash");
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
    let (home, _key) = opened("review_pins");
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
    let (home, _key) = opened("review_escapes");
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
    let (home, key) = opened("review_diff");
    let mut change = request_of(
        MANIFEST,
        "const a = 1;\nconst b = \"new\u{202e}\";\nconst c = 3;\n",
    );
    let before = vec![
        file("extension.toml", MANIFEST),
        file(
            "main.js",
            "const a = 1;\nconst b = \"old\";\nconst c = 3;\n",
        ),
    ];
    let base = hash_of(&before);
    home.core
        .pin_extension_for_tests(&key, NAME, &base, &"2f".repeat(32))
        .unwrap();
    change.approved = Some(ReviewApproved {
        hash: base,
        files: Some(before),
    });
    let change = as_the_core_puts(&home, change);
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
    let (home, _key) = opened("review_flags");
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
    assert_eq!(shown.sections[0].lines, [LOCKED, LOCKED_ALSO]);
    assert!(!shown.change);
    // A proposal cannot be checked while the approvals are locked here, so
    // a review carrying one is refused.
    assert!(reviews(&home).shown(&request()).is_err());
    let key = home.put_key();
    home.core.open_approvals(&key).unwrap();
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
    let never = || false;
    let refused = sign_with(
        &home.core,
        allowed,
        &password(PASSWORD),
        &locked,
        false,
        signing(None, &|| Ok(other.clone()), &never),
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
        signing(None, &|| Err("no review waits".to_owned()), &never),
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
        signing(
            None,
            &|| panic!("proposed before the password made the key"),
            &never,
        ),
    );
    assert!(
        matches!(wrong, Err(Refused::NotThePassword(_))),
        "{wrong:?}"
    );

    let signature = sign_with(
        &home.core,
        allowed,
        &password(PASSWORD),
        &locked,
        false,
        signing(None, &|| Ok(proposal.clone()), &never),
    )
    .expect("signed");
    let statement = cineris_core::signed::statement_of(&proposal).unwrap();
    let signature = Signature::from_hex(&signature).expect("128 hexadecimal digits");
    assert!(key.verifier().verify(&statement, &signature));
    assert!(home.core.approvals_open());
}

/// A review put while the approvals were locked says nothing of whether the
/// folder at its destination is a version the person approved: that could
/// not be known.
#[test]
fn a_locked_review_claims_nothing_of_the_folder_there() {
    let home = Home::new("review_locked_there");
    let mut locked = request();
    locked.proposal = None;
    locked.there = ReviewThere::Folder(cineris_protocol::methods::ReviewThereFolder {
        hash: "5c".repeat(32),
    });
    let shown = reviews(&home).shown(&locked).unwrap();
    assert!(
        !shown.replaces.contains("not a version you approved"),
        "{}",
        shown.replaces
    );
    assert!(
        shown.replaces.contains("is not known here"),
        "{}",
        shown.replaces
    );
}

/// A proposal that pins something besides the extension shown, which the
/// store would not propose for this approval, is refused: what is signed is
/// what the person's pins' store proposes now, and nothing more.
#[test]
fn a_proposal_that_pins_something_else_too_is_refused() {
    let (home, _key) = opened("review_extra_pin");
    let mut extra = request();
    if let Some(ApprovalProposal::UserPins { pins, .. }) = &mut extra.proposal {
        pins.push(ProposedPin {
            kind: TrustResourceKind::Extension,
            name: "other".to_owned(),
            hash: "9a".repeat(32),
            registration: Some("9b".repeat(32)),
        });
    }
    let refused = reviews(&home).shown(&extra).unwrap_err();
    assert!(
        refused.contains("not what your pins' store proposes"),
        "{refused}"
    );
    let mut held = request();
    if let Some(ApprovalProposal::UserPins { held, .. }) = &mut held.proposal {
        held.push(ProposedPin {
            kind: TrustResourceKind::Extension,
            name: "other".to_owned(),
            hash: "9a".repeat(32),
            registration: None,
        });
    }
    assert!(reviews(&home).shown(&held).is_err());
}

/// A change is diffed only against the version it names, and only where
/// that is the version the person's pins approve: a base whose files do not
/// hash to it is refused, and so is one the pins do not approve.
#[test]
fn a_diff_base_that_is_not_the_approved_version_is_refused() {
    let (home, _key) = opened("review_false_base");
    let mut change = request();
    change.approved = Some(ReviewApproved {
        hash: "2e".repeat(32),
        files: Some(change.files.clone()),
    });
    let refused = reviews(&home).shown(&change).unwrap_err();
    assert!(refused.contains("diffed against hashes to"), "{refused}");

    let before = vec![file("extension.toml", MANIFEST), file("main.js", "1;\n")];
    change.approved = Some(ReviewApproved {
        hash: hash_of(&before),
        files: Some(before),
    });
    let refused = reviews(&home).shown(&change).unwrap_err();
    assert!(
        refused.contains("your pins approve none of it"),
        "{refused}"
    );
}

/// A change of line endings alone is said, with the counts, where its diff
/// would have no line.
#[test]
fn a_change_of_line_endings_alone_shows_something() {
    let (home, key) = opened("review_crlf");
    let mut change = request();
    let crlf: Vec<ReviewFile> = change
        .files
        .iter()
        .map(|old| file(&old.path, &old.text.replace('\n', "\r\n")))
        .collect();
    let base = hash_of(&crlf);
    home.core
        .pin_extension_for_tests(&key, NAME, &base, &"2f".repeat(32))
        .unwrap();
    change.approved = Some(ReviewApproved {
        hash: base,
        files: Some(crlf),
    });
    let change = as_the_core_puts(&home, change);
    let shown = reviews(&home).shown(&change).unwrap();
    let diffs: Vec<_> = shown
        .sections
        .iter()
        .filter(|section| section.kind == ShownKind::Diff)
        .collect();
    assert_eq!(diffs.len(), 2, "{diffs:?}");
    for section in diffs {
        assert_eq!(
            section.lines.len(),
            1,
            "{}: {:?}",
            section.title,
            section.lines
        );
        assert!(
            section.lines[0].starts_with("Only its line endings changed: "),
            "{:?}",
            section.lines
        );
    }
    let main = shown
        .sections
        .iter()
        .find(|section| section.title == "`main.js`, changed")
        .unwrap();
    assert!(
        main.lines[0].contains(
            "1 of its lines ended with a carriage return and a line feed \
                                before, and 0 do now"
        ),
        "{:?}",
        main.lines
    );
}

/// The tabs of a line's indentation are drawn as spaces; a tab after it is
/// its escape, and counted, so that `"a\tb"` does not read as `"a    b"`.
#[test]
fn a_tab_after_the_indentation_is_an_escape() {
    let (home, _key) = opened("review_tabs");
    let script = "\t const a = \"a\tb\";\n";
    let shown = reviews(&home).shown(&request_of(MANIFEST, script)).unwrap();
    let main = shown
        .sections
        .iter()
        .find(|section| section.kind == ShownKind::File && section.title == "`main.js`")
        .unwrap();
    assert_eq!(main.lines, ["     const a = \"a\\tb\";"]);
    assert_eq!(main.unseen, 1);
}

/// What a yes also changes in the approvals is shown, in the store's words
/// worked out afresh from the pins, in a section of its own and above the
/// password: here a pin not signed by the person's key, carried as held.
#[test]
fn what_else_a_yes_changes_is_shown_in_the_stores_words() {
    let (home, _key) = opened("review_changes");
    a_pin_not_theirs(&home);
    let mut request = as_the_core_puts(&home, request());
    // What the request itself says it changes is never what is shown.
    request.summary = vec!["nothing else at all".to_owned()];
    let shown = reviews(&home).shown(&request).unwrap();
    let changes = shown
        .sections
        .iter()
        .find(|section| section.title == CHANGES)
        .unwrap();
    assert_eq!(changes.lines.len(), 2, "{:?}", changes.lines);
    assert!(changes.lines[0].starts_with("Approve the extension `probe`"));
    assert!(
        changes.lines[1].starts_with("The extension `other`, kept as held"),
        "{:?}",
        changes.lines
    );
    assert!(
        shown
            .password_lines
            .iter()
            .any(|line| line.starts_with("The extension `other`, kept as held")),
        "{:?}",
        shown.password_lines
    );
    assert!(
        shown
            .sections
            .iter()
            .all(|section| section.lines != ["nothing else at all"])
    );
}

/// A review put while the approvals were locked, whose approval would also
/// carry a pin as held, which it could not show: the yes signs nothing,
/// says what else it changes and that it is put again, and has the core put
/// it again. Neither the key nor the password is kept: the second yes asks
/// for the password again, and signs only over what it showed.
#[test]
fn a_locked_review_is_not_signed_over_what_it_did_not_show() {
    let home = Home::new("review_locked_held");
    let key = home.put_key();
    a_pin_not_theirs(&home);
    let reviews = reviews(&home);
    let mut locked = request();
    locked.proposal = None;
    let shown = reviews.shown(&locked).unwrap();
    assert_eq!(shown.sections[0].lines, [LOCKED, LOCKED_ALSO]);

    let asked_again = Cell::new(0);
    let again = || {
        asked_again.set(asked_again.get() + 1);
        true
    };
    let refused = sign_with(
        &home.core,
        allowed,
        &password(PASSWORD),
        &locked,
        false,
        signing(
            None,
            &|| panic!("proposed though the yes signs nothing"),
            &again,
        ),
    );
    let Err(Refused::Failed(why)) = &refused else {
        panic!("{refused:?}");
    };
    assert!(why.contains("the extension `other`, kept as held"), "{why}");
    assert!(
        why.contains(
            "put to you again, with what it changes, and you will be asked for your \
                      password once more"
        ),
        "{why}"
    );
    assert_eq!(asked_again.get(), 1);

    // Put again with its proposal, the approvals now open: shown with what
    // it changes, and signed only with the password typed again.
    let again_put = as_the_core_puts(&home, request());
    let shown = reviews.shown(&again_put).unwrap();
    assert!(
        shown
            .sections
            .iter()
            .any(|section| section.title == CHANGES)
    );
    let wrong = reviews.sign(
        &password("not the person's password at all"),
        &again_put,
        false,
    );
    assert!(
        matches!(wrong, Err(Refused::NotThePassword(_))),
        "{wrong:?}"
    );
    let signature = reviews
        .sign(&password(PASSWORD), &again_put, false)
        .expect("signed");
    let statement =
        cineris_core::signed::statement_of(again_put.proposal.as_ref().unwrap()).unwrap();
    let signature = Signature::from_hex(&signature).unwrap();
    assert!(key.verifier().verify(&statement, &signature));

    // Shown with its changes while open, a review put while locked is
    // signed over them.
    let shown_open = reviews.shown(&locked).unwrap();
    assert!(
        shown_open
            .sections
            .iter()
            .any(|section| section.title == CHANGES)
    );
    let proposal = again_put.proposal.clone().unwrap();
    assert!(
        reviews
            .changes_shown
            .lock()
            .unwrap()
            .contains_key(&CoreReviews::shown_key(&locked))
    );
    let summary = reviews
        .changes_shown
        .lock()
        .unwrap()
        .get(&CoreReviews::shown_key(&locked))
        .cloned();
    let signed = sign_with(
        &home.core,
        allowed,
        &password(PASSWORD),
        &locked,
        false,
        signing(summary, &|| Ok(proposal.clone()), &|| panic!("put again")),
    );
    assert!(signed.is_ok(), "{signed:?}");
}

/// A held entry already in the list, kept as it is, is no change: a review
/// put while the approvals were locked is signed at the first yes, and
/// never put again for it. Shown with the approvals open, it is a plain
/// line apart from what a yes changes, and is not above the password.
#[test]
fn a_held_entry_kept_as_it_is_signs_at_the_first_yes() {
    let home = Home::new("review_held_kept");
    let key = home.put_key();
    // `other`, signed by another key, is moved to the held list by the
    // person's own approval of `first`: the set is theirs, `other` held.
    a_pin_not_theirs(&home);
    home.core
        .pin_extension_for_tests(&key, "first", &"7a".repeat(32), &"7b".repeat(32))
        .unwrap();
    let mut locked = request();
    locked.proposal = None;
    let reviews = reviews(&home);
    reviews.shown(&locked).unwrap();
    let proposed = std::cell::RefCell::new(None);
    let signature = sign_with(
        &home.core,
        allowed,
        &password(PASSWORD),
        &locked,
        false,
        signing(
            None,
            &|| {
                let read = cineris_core::ext::review::read(&locked, false).unwrap();
                let now = home.core.pins_now(&locked, &read).unwrap().unwrap();
                *proposed.borrow_mut() = Some(now.proposal.clone());
                Ok(now.proposal)
            },
            &|| panic!("put again for a held entry kept as it is"),
        ),
    )
    .expect("signed at the first yes");
    let proposal = proposed.into_inner().unwrap();
    let ApprovalProposal::UserPins { held, .. } = &proposal else {
        panic!("{proposal:?}");
    };
    assert_eq!(held.len(), 1, "{held:?}");
    let statement = cineris_core::signed::statement_of(&proposal).unwrap();
    let signature = Signature::from_hex(&signature).unwrap();
    assert!(key.verifier().verify(&statement, &signature));

    let shown = reviews.shown(&as_the_core_puts(&home, request())).unwrap();
    let changes = shown
        .sections
        .iter()
        .find(|section| section.title == CHANGES)
        .unwrap();
    assert_eq!(changes.lines.len(), 2, "{:?}", changes.lines);
    assert!(changes.lines[0].starts_with("Approve the extension `probe`"));
    assert_eq!(changes.lines[1], "1 other entry stays held, as it is.");
    assert!(
        shown
            .password_lines
            .iter()
            .all(|line| !line.contains("held")),
        "{:?}",
        shown.password_lines
    );
}

/// The person's pins moved between the review being shown and the yes
/// (another session of theirs approved something): the yes signs nothing,
/// says so, and has the core put the review again, with the password asked
/// once more.
#[test]
fn a_yes_over_pins_that_moved_since_shown_is_put_again() {
    let (home, key) = opened("review_moved");
    let request = as_the_core_puts(&home, request());
    let reviews = reviews(&home);
    reviews.shown(&request).unwrap();
    home.core
        .pin_extension_for_tests(&key, "first", &"7a".repeat(32), &"7b".repeat(32))
        .unwrap();
    let asked_again = Cell::new(0);
    let again = || {
        asked_again.set(asked_again.get() + 1);
        true
    };
    let refused = sign_with(
        &home.core,
        allowed,
        &password(PASSWORD),
        &request,
        false,
        signing(None, &|| panic!("it carries its proposal"), &again),
    );
    let Err(Refused::Failed(why)) = &refused else {
        panic!("{refused:?}");
    };
    assert!(
        why.starts_with("your approvals changed since the review was shown"),
        "{why}"
    );
    assert!(
        why.contains(
            "put to you again, as they stand now, and you will be asked for your \
                      password once more"
        ),
        "{why}"
    );
    assert_eq!(asked_again.get(), 1);
}

/// A change of a version the person approved, proposed while their
/// approvals were locked, showed no diff: the yes signs nothing, says it is
/// a change, and has the core put it again, with its diff, the password
/// asked once more.
#[test]
fn a_change_proposed_while_locked_is_put_again_with_its_diff() {
    let home = Home::new("review_locked_change");
    let key = home.put_key();
    let before = vec![file("extension.toml", MANIFEST), file("main.js", "1;\n")];
    let base = hash_of(&before);
    home.core
        .pin_extension_for_tests(&key, NAME, &base, &"2f".repeat(32))
        .unwrap();
    let mut locked = request();
    locked.proposal = None;
    let reviews = reviews(&home);
    reviews.shown(&locked).unwrap();
    let asked_again = Cell::new(0);
    let again = || {
        asked_again.set(asked_again.get() + 1);
        true
    };
    let refused = sign_with(
        &home.core,
        allowed,
        &password(PASSWORD),
        &locked,
        false,
        signing(
            None,
            &|| panic!("proposed for a change with no diff"),
            &again,
        ),
    );
    let Err(Refused::Failed(why)) = &refused else {
        panic!("{refused:?}");
    };
    assert!(why.contains("is a change of the version"), "{why}");
    assert!(
        why.contains(
            "put to you again, with its diff, and you will be asked for your password \
                      once more"
        ),
        "{why}"
    );
    assert_eq!(asked_again.get(), 1);
}

/// A review of files changed outside a proposal (a hand edit's, step 29's
/// fourth pull request) is checked and signed exactly as a proposal's: its
/// files must hash to its hash and its proposal pin them, and the yes is
/// signed over that proposal. It says it has no tests; and its files are a
/// folder's, which a proposal's rules would refuse (a name no proposal may
/// have), not a proposal's.
#[test]
fn a_hand_edits_review_is_checked_and_signed_as_a_proposals() {
    let (home, key) = opened("review_hand_edit");
    let reviews = reviews(&home);
    let mut marked = request();
    marked.changed_outside = true;
    marked
        .files
        .push(file("notes/r\u{e9}sum\u{e9}.md", "Written by hand.\n"));
    let read = cineris_core::ext::review::read(&marked, false).expect("a folder's files");
    marked.hash.clone_from(&read.hash);
    marked.proposal = Some(pins_at(&read.hash, &read.registration));
    // Unmarked, the same files are a proposal's, and refused.
    let mut unmarked = marked.clone();
    unmarked.changed_outside = false;
    assert!(cineris_core::ext::review::read(&unmarked, false).is_err());

    let shown = reviews.shown(&marked).expect("shown as a proposal's");
    let tests = shown
        .sections
        .iter()
        .find(|section| section.title == "Its tests")
        .expect("its tests' section");
    assert_eq!(tests.lines, [super::HAND_EDIT_UNTESTED]);

    // Its hash is checked as a proposal's is.
    let mut other = marked.clone();
    other.files[0]
        .text
        .push_str("// changed after it was read\n");
    let refused = reviews.shown(&other).unwrap_err();
    assert!(
        refused.contains("not to the hash the review names"),
        "{refused}"
    );

    let signature = sign_with(
        &home.core,
        allowed,
        &password(PASSWORD),
        &marked,
        false,
        signing(
            None,
            &|| panic!("a proposal was asked for a review that has one"),
            &|| false,
        ),
    )
    .expect("signed");
    let statement = cineris_core::signed::statement_of(marked.proposal.as_ref().unwrap()).unwrap();
    let signature = Signature::from_hex(&signature).unwrap();
    assert!(key.verifier().verify(&statement, &signature));
}

/// On a core the administrator's anchor opened (the signed approvals'
/// fourth pull request, C4), the review finds the approvals open: it is
/// put with its proposal and shown with what a yes changes, and no unlock
/// is asked for it. Its yes still takes the person's password, as every
/// signature does: a password that is not theirs signs nothing, and theirs
/// signs with the key it makes. The anchor stands in for nobody.
#[test]
fn on_a_core_the_anchor_opened_a_review_skips_the_unlock_and_still_asks_the_password() {
    let home = Home::new("review_anchor");
    let key = home.put_key();
    let core = home.core_with_anchor(key.verifier());
    assert!(core.approvals_open(), "the anchor opened them at the start");
    let mut request = request();
    let read = cineris_core::ext::review::read(&request, false).unwrap();
    let now = core.pins_now(&request, &read).unwrap().expect("open");
    request.proposal = Some(now.proposal);
    let reviews = CoreReviews::new(core.clone(), allowed);
    let shown = reviews.shown(&request).unwrap();
    assert!(
        shown
            .sections
            .iter()
            .any(|section| section.title == CHANGES),
        "not shown as with the approvals open"
    );
    let unlocked = || panic!("an unlock was asked with the approvals open");
    let wrong = sign_with(
        &core,
        allowed,
        &password("not the person's password"),
        &request,
        false,
        signing(Some(shown_changes(&reviews, &request)), &unlocked, &|| {
            panic!("put again")
        }),
    );
    assert!(wrong.is_err(), "another password signed: {wrong:?}");
    let signature = sign_with(
        &core,
        allowed,
        &password(PASSWORD),
        &request,
        false,
        signing(Some(shown_changes(&reviews, &request)), &unlocked, &|| {
            panic!("put again")
        }),
    )
    .expect("the person's password signs");
    let statement = cineris_core::signed::statement_of(request.proposal.as_ref().unwrap()).unwrap();
    let signature = Signature::from_hex(&signature).unwrap();
    assert!(key.verifier().verify(&statement, &signature));
}

/// The approved version a change is diffed against was approved as a
/// folder (by `cineris ext add`, or a hand edit's review), so it is read as
/// one: a name a proposal may not have is shown in its diff, not refused.
#[test]
fn an_approved_version_is_read_as_a_folder() {
    let before = vec![
        file("extension.toml", MANIFEST),
        file("main.js", ONE_TOOL),
        file("notes/r\u{e9}sum\u{e9}.md", "Added with ext add.\n"),
    ];
    let mut marked = request();
    marked.changed_outside = true;
    marked.files = before.clone();
    let approved_hash = cineris_core::ext::review::read(&marked, false)
        .expect("a folder's files")
        .hash;
    let mut change = request();
    change.approved = Some(ReviewApproved {
        hash: approved_hash,
        files: Some(before),
    });
    cineris_core::ext::review::read(&change, false).expect("its approved version is read");
}

/// What `reviews` showed `request` to change in the approvals.
fn shown_changes(reviews: &CoreReviews, request: &ExtensionReviewRequest) -> Vec<String> {
    reviews
        .changes_shown
        .lock()
        .unwrap()
        .get(&CoreReviews::shown_key(request))
        .cloned()
        .expect("shown with the approvals open")
}
