//! The review of a self-written extension in the application (step 29),
//! with a fake [`Reviews`] and a fake of the program's approvals: shown in
//! the viewer, approved only once read whole at the window's width, signed
//! with the password, and rejected with a note.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use cineris_protocol::SessionId;
use cineris_protocol::event::{Event, RequestResolved, Resolution, TurnCompleted, TurnOutcome};
use cineris_protocol::methods::{ApprovalProposal, ReviewRegistered, ReviewThere, ServerRequest};
use cineris_term::{Event as TermEvent, Key, KeyCode, Line, Mods};

use super::*;
use crate::app::Inbound;
use crate::app::approvals::{Approvals, ApprovalsState};
use crate::app::reviews::{ShownKind, ShownSection};
use crate::testkit::{SESSION, Scripted, app_with_reviews, drain, event, opened};

/// A bound on a wait for a call's thread, which only a broken test reaches.
const BOUND: Duration = Duration::from_secs(10);

const PASSWORD: &str = "correct horse battery";

const SIGNATURE: &str = "5ab1";

/// The flag the fake words.
const FLAG: &str = "`bash` runs any program or code it is given: in effect, any program";

/// The review the core puts: the one place a test builds one, its
/// registration left at its default.
fn request() -> ExtensionReviewRequest {
    ExtensionReviewRequest {
        session_id: SessionId::from(SESSION),
        turn_id: None,
        name: "words".to_owned(),
        files: Vec::new(),
        hash: "ab".repeat(32),
        destination: "~/.config/cineris/extensions/words".to_owned(),
        there: ReviewThere::Nothing(cineris_protocol::methods::Empty {}),
        approved: None,
        proposal: Some(ApprovalProposal::UserPins {
            revision: 1,
            pins: Vec::new(),
            held: Vec::new(),
        }),
        summary: Vec::new(),
        registered: ReviewRegistered::default(),
        tests: Vec::new(),
        changed_outside: false,
    }
}

/// What the fake shows: a flag, a file of `lines` lines, and a diff.
fn shown(lines: usize, unseen: usize) -> ShownReview {
    ShownReview {
        name: "`words`".to_owned(),
        change: false,
        replaces: "A yes writes it to ~/.config/cineris/extensions/words, where nothing is now."
            .to_owned(),
        flags: vec![FLAG.to_owned()],
        sections: vec![
            ShownSection {
                title: "What it may do".to_owned(),
                kind: ShownKind::Words,
                lines: vec!["It runs `bash`.".to_owned()],
                unseen: 0,
            },
            ShownSection {
                title: "main.lua".to_owned(),
                kind: ShownKind::File,
                lines: (1..=lines).map(|n| format!("local x{n} = {n}")).collect(),
                unseen,
            },
        ],
        password_lines: vec!["The extension `words`, as the review showed it.".to_owned()],
    }
}

/// A fake of the program's reviews.
struct FakeReviews {
    shown: Result<ShownReview, String>,
    /// What each sign answers, in turn; then a signature.
    answers: Mutex<VecDeque<Result<String, Refused>>>,
    /// Each sign: the password as its text, and whether it set up.
    signed: Mutex<Vec<(String, bool)>>,
    /// Wording the review fails inside the program.
    panics: bool,
    /// The next sign waits for a word on it before it answers.
    hold: Mutex<Option<mpsc::Receiver<()>>>,
}

impl FakeReviews {
    fn new(shown: Result<ShownReview, String>) -> Arc<Self> {
        Arc::new(Self {
            shown,
            answers: Mutex::new(VecDeque::new()),
            signed: Mutex::new(Vec::new()),
            panics: false,
            hold: Mutex::new(None),
        })
    }

    /// A fake whose wording of the review panics.
    fn panicking() -> Arc<Self> {
        Arc::new(Self {
            shown: Err(String::new()),
            answers: Mutex::new(VecDeque::new()),
            signed: Mutex::new(Vec::new()),
            panics: true,
            hold: Mutex::new(None),
        })
    }

    /// The next sign waits until the sender this returns says go.
    fn held(&self) -> mpsc::Sender<()> {
        let (go, wait) = mpsc::channel();
        *self.hold.lock().unwrap() = Some(wait);
        go
    }

    fn then(&self, answer: Result<String, Refused>) {
        self.answers.lock().unwrap().push_back(answer);
    }
}

impl Reviews for FakeReviews {
    fn shown(&self, _request: &ExtensionReviewRequest) -> Result<ShownReview, String> {
        assert!(!self.panics, "the fake fails inside the program");
        self.shown.clone()
    }

    fn sign(
        &self,
        password: &Password,
        _request: &ExtensionReviewRequest,
        set_up: bool,
    ) -> Result<String, Refused> {
        let typed = String::from_utf8(password.expose_bytes().to_vec()).unwrap();
        self.signed.lock().unwrap().push((typed, set_up));
        let hold = self.hold.lock().unwrap().take();
        if let Some(wait) = hold {
            let _ = wait.recv_timeout(BOUND);
        }
        self.answers
            .lock()
            .unwrap()
            .pop_front()
            .unwrap_or_else(|| Ok(SIGNATURE.repeat(32)))
    }
}

/// A fake of the program's approvals: only how they stand is read, and
/// why they are not asked here, when they are not.
struct FakeApprovals(ApprovalsState, Option<&'static str>);

impl Approvals for FakeApprovals {
    fn to_use(&self) -> bool {
        false
    }
    fn state(&self) -> ApprovalsState {
        self.0
    }
    fn why_not_asked(&self) -> Option<String> {
        self.1.map(str::to_owned)
    }
    fn unlock(&self, _: &Password) -> Result<(), Refused> {
        Ok(())
    }
    fn set_up(&self, _: &Password) -> Result<(), Refused> {
        Ok(())
    }
    fn sign(&self, _: &Password, _: &ApprovalProposal) -> Result<String, Refused> {
        Err(Refused::Failed("not this way".to_owned()))
    }
}

fn text(lines: &[Line]) -> String {
    lines
        .iter()
        .map(|line| line.text().into_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

fn press(app: &mut App, key: Key, at: Instant) {
    app.terminal_pressed(&TermEvent::Key(key), at, at);
}

fn plain(code: KeyCode) -> Key {
    Key::plain(code)
}

/// An application with its session open and a review asked under the id
/// 40, worded: the viewer shows it.
fn asked(
    reviews: &Arc<FakeReviews>,
    approvals: Option<ApprovalsState>,
    now: Instant,
) -> (App, Scripted) {
    let approvals = approvals
        .map(|state| Arc::new(FakeApprovals(state, None)) as Arc<dyn crate::app::Approvals>);
    asked_with(reviews, approvals, now)
}

/// [`asked`], with the approvals given.
fn asked_with(
    reviews: &Arc<FakeReviews>,
    approvals: Option<Arc<dyn crate::app::Approvals>>,
    now: Instant,
) -> (App, Scripted) {
    let (mut app, link) = app_with_reviews(now, reviews.clone(), approvals);
    opened(&mut app, &link, now);
    let _ = link.take_sent();
    link.give(Inbound::Request(
        RequestId::Number(40),
        ServerRequest::ExtensionReview(request()),
    ));
    drain(&mut app, now);
    assert!(app.wait_for_reviews(BOUND));
    (app, link)
}

/// The rows of the review in front made for `width` on their thread, and
/// taken: what a frame at that width asks for, and the loop takes once
/// they come.
fn laid_out(app: &mut App, width: usize) {
    app.ask_review_rows(width);
    assert!(app.wait_for_rows(BOUND));
}

/// The inline dialog at `at` once its answers are due, laid out at the
/// window's width: its live rows, and the time they were drawn.
fn inline(app: &mut App, at: Instant) -> (Instant, String) {
    if app.viewing() {
        press(app, plain(KeyCode::Esc), at);
    }
    laid_out(app, app.width.max(1));
    let (mut said, _, _) = app.frame(at);
    app.drawn(at);
    let at = at + Duration::from_secs(5);
    let (commit, live, _) = app.frame(at);
    app.drawn(at);
    said.extend(commit);
    said.extend(live);
    (at, text(&said))
}

/// Reads the review whole in a viewer tall enough for every row, at
/// `width`, once laid out at it, and goes back to the dialog.
fn read_whole(app: &mut App, width: usize, at: Instant) -> String {
    if !app.viewing() {
        press(app, Key::with(KeyCode::Char('o'), Mods::CTRL), at);
    }
    assert!(app.viewing());
    laid_out(app, width);
    let shown = text(&app.viewer_frame(2_000, width, at));
    press(app, plain(KeyCode::Esc), at);
    assert!(!app.viewing());
    shown
}

/// Types `password` and `Enter` at the password's field, once it is due.
fn type_password(app: &mut App, password: &str, at: Instant) -> (Instant, String) {
    let _ = app.frame(at);
    app.drawn(at);
    let at = app.deadline().unwrap_or(at).max(at);
    let (_, live, _) = app.frame(at);
    app.drawn(at);
    for character in password.chars() {
        press(app, plain(KeyCode::Char(character)), at);
    }
    press(app, plain(KeyCode::Enter), at);
    (at, text(&live))
}

/// A review opens in the viewer. Approving is not offered until every row
/// has been on screen; once read whole it is, and a change of width takes
/// it away until it is read whole again at the new width.
#[test]
fn approving_waits_for_every_row_seen_and_again_after_a_width_change() {
    let now = Instant::now();
    let reviews = FakeReviews::new(Ok(shown(200, 0)));
    let (mut app, _link) = asked(&reviews, Some(ApprovalsState::Locked), now);
    assert!(app.viewing(), "it opens in the viewer");
    // A first frame of the viewer, too short for the review.
    let _ = app.viewer_frame(20, 99, now);
    press(&mut app, plain(KeyCode::Esc), now);
    let (at, shown) = inline(&mut app, now);
    assert!(shown.contains("Reject with a note"), "{shown}");
    assert!(!shown.contains("Approve and sign"), "{shown}");
    read_whole(&mut app, 99, at);
    let (at, shown) = inline(&mut app, at);
    assert!(shown.contains("Approve and sign"), "{shown}");
    app.resize(60, 40);
    let (at, shown) = inline(&mut app, at);
    assert!(!shown.contains("Approve and sign"), "{shown}");
    read_whole(&mut app, 60, at);
    let (_, shown) = inline(&mut app, at);
    assert!(shown.contains("Approve and sign"), "{shown}");
}

/// The flags come first, before what a yes replaces and every section; a
/// file with characters that act unseen is flagged with their count.
#[test]
fn the_flags_come_first_and_a_files_unseen_characters_are_counted() {
    let now = Instant::now();
    let reviews = FakeReviews::new(Ok(shown(3, 2)));
    let (mut app, _link) = asked(&reviews, Some(ApprovalsState::Locked), now);
    let whole = read_whole(&mut app, 99, now);
    let place = |what: &str| {
        whole
            .find(what)
            .unwrap_or_else(|| panic!("{what}: {whole}"))
    };
    assert!(place(FLAG) < place("A yes writes it"), "{whole}");
    assert!(
        place("A yes writes it") < place("What it may do"),
        "{whole}"
    );
    assert!(place("What it may do") < place("main.lua"), "{whole}");
    assert!(
        whole.contains("2 characters that act unseen are shown as escapes"),
        "{whole}"
    );
}

/// Approving asks for the password with the review's lines, and answers
/// the yes with the signature; the password goes to the call alone. With
/// no key set up, a password is chosen, and the call sets it up.
#[test]
fn approving_signs_with_the_password_and_chooses_one_when_none_is_set_up() {
    for (state, set_up) in [
        (ApprovalsState::Locked, false),
        (ApprovalsState::NotSetUp, true),
    ] {
        let now = Instant::now();
        let reviews = FakeReviews::new(Ok(shown(3, 0)));
        let (mut app, link) = asked(&reviews, Some(state), now);
        let (at, _) = inline(&mut app, now);
        press(&mut app, plain(KeyCode::Char('y')), at);
        assert!(app.asking_password());
        let (at, field) = if set_up {
            let (at, field) = type_password(&mut app, PASSWORD, at);
            let (at, _) = type_password(&mut app, PASSWORD, at + Duration::from_secs(2));
            (at, field)
        } else {
            type_password(&mut app, PASSWORD, at)
        };
        assert!(
            field.contains("The extension `words`, as the review showed it."),
            "{field}"
        );
        assert_eq!(field.contains("Choose a password"), set_up, "{field}");
        assert_eq!(field.contains(SETS_UP.split(':').next().unwrap()), set_up);
        assert!(app.wait_for_reviews(BOUND));
        assert_eq!(
            link.take_answers(),
            [(
                RequestId::Number(40),
                ServerResponse::ExtensionReview(ExtensionReviewResponse {
                    approved: true,
                    signature: Some(SIGNATURE.repeat(32)),
                    note: None,
                    failed: None,
                })
            )]
        );
        assert_eq!(
            *reviews.signed.lock().unwrap(),
            [(PASSWORD.to_owned(), set_up)]
        );
        let (_, after) = inline(&mut app, at);
        assert!(!after.contains("Approve the extension"), "{after}");
    }
}

/// A password that is not the person's asks again, saying so; a failure
/// is said, and answers a rejection with no note.
#[test]
fn a_wrong_password_asks_again_and_a_failure_is_not_a_no() {
    let now = Instant::now();
    let reviews = FakeReviews::new(Ok(shown(3, 0)));
    reviews.then(Err(Refused::NotThePassword(
        "that is not the password of your approvals".to_owned(),
    )));
    reviews.then(Err(Refused::Failed(
        "the key file cannot be read".to_owned(),
    )));
    let (mut app, link) = asked(&reviews, Some(ApprovalsState::Locked), now);
    let (at, _) = inline(&mut app, now);
    press(&mut app, plain(KeyCode::Char('y')), at);
    let (at, _) = type_password(&mut app, "not it", at);
    assert!(app.wait_for_reviews(BOUND));
    assert!(link.take_answers().is_empty());
    assert!(app.asking_password(), "asked again");
    let (at, field) = type_password(&mut app, PASSWORD, at + Duration::from_secs(2));
    assert!(field.contains("that is not the password"), "{field}");
    assert!(app.wait_for_reviews(BOUND));
    assert_eq!(
        link.take_answers(),
        failed_40("the key file cannot be read")
    );
    let (_, after) = inline(&mut app, at);
    assert!(
        after.contains("Your yes was not signed: the key file cannot be read"),
        "{after}"
    );
}

/// `Esc` at the password goes back to the review, which is answered
/// nothing; approving it again asks again.
#[test]
fn esc_at_the_password_goes_back_to_the_review() {
    let now = Instant::now();
    let reviews = FakeReviews::new(Ok(shown(3, 0)));
    let (mut app, link) = asked(&reviews, Some(ApprovalsState::Locked), now);
    let (at, _) = inline(&mut app, now);
    press(&mut app, plain(KeyCode::Char('y')), at);
    let _ = app.frame(at);
    app.drawn(at);
    let at = app.deadline().expect("the field is due").max(at);
    let _ = app.frame(at);
    app.drawn(at);
    press(&mut app, plain(KeyCode::Esc), at);
    assert!(!app.asking_password());
    assert!(link.take_answers().is_empty(), "no rejection");
    let (at, shown) = inline(&mut app, at);
    assert!(shown.contains("Approve and sign"), "{shown}");
    press(&mut app, plain(KeyCode::Char('y')), at);
    assert!(app.asking_password(), "asked again");
    assert!(reviews.signed.lock().unwrap().is_empty());
}

/// Rejecting with a note answers the rejection with the note, which goes
/// to the model as the person's words; `Esc` rejects with none.
#[test]
fn a_rejection_carries_the_note_and_esc_rejects_with_none() {
    let now = Instant::now();
    let reviews = FakeReviews::new(Ok(shown(3, 0)));
    let (mut app, link) = asked(&reviews, Some(ApprovalsState::Locked), now);
    let (at, _) = inline(&mut app, now);
    press(&mut app, plain(KeyCode::Char('e')), at);
    for character in "no bash, please".chars() {
        press(&mut app, plain(KeyCode::Char(character)), at);
    }
    press(&mut app, plain(KeyCode::Enter), at);
    assert_eq!(
        link.take_answers(),
        [(
            RequestId::Number(40),
            ServerResponse::ExtensionReview(ExtensionReviewResponse {
                approved: false,
                signature: None,
                note: Some("no bash, please".to_owned()),
                failed: None,
            })
        )]
    );
    link.give(Inbound::Request(
        RequestId::Number(41),
        ServerRequest::ExtensionReview(request()),
    ));
    drain(&mut app, at);
    assert!(app.wait_for_reviews(BOUND));
    press(&mut app, plain(KeyCode::Esc), at);
    let (at, _) = inline(&mut app, at);
    press(&mut app, plain(KeyCode::Esc), at);
    assert_eq!(
        link.take_answers(),
        [(
            RequestId::Number(41),
            ServerResponse::ExtensionReview(ExtensionReviewResponse::default())
        )]
    );
}

/// With no approvals given, approving is not offered, and the review says
/// why; rejecting still is.
#[test]
fn with_no_approvals_approving_is_not_offered_and_it_says_why() {
    let now = Instant::now();
    let reviews = FakeReviews::new(Ok(shown(3, 0)));
    let (mut app, _link) = asked(&reviews, None, now);
    read_whole(&mut app, 99, now);
    let (_, shown) = inline(&mut app, now);
    assert!(shown.contains("cannot ask for"), "{shown}");
    assert!(!shown.contains("Approve and sign"), "{shown}");
    assert!(shown.contains("Reject with a note"), "{shown}");
}

/// With no reviews given (`cineris attach`), a review is rejected at once
/// with no note; one the program refuses to show is said, and rejected.
#[test]
fn no_reviews_or_a_refused_show_answers_a_failure() {
    let now = Instant::now();
    let (mut app, link) = crate::testkit::app(now);
    opened(&mut app, &link, now);
    link.give(Inbound::Request(
        RequestId::Number(40),
        ServerRequest::ExtensionReview(request()),
    ));
    drain(&mut app, now);
    assert_eq!(link.take_answers(), failed_40(NO_REVIEWS));
    let reviews = FakeReviews::new(Err("its files do not hash to its hash".to_owned()));
    let (mut app, link) = asked(&reviews, Some(ApprovalsState::Locked), now);
    assert_eq!(
        link.take_answers(),
        failed_40("its files do not hash to its hash")
    );
    assert!(!app.viewing());
    let (_, shown) = inline(&mut app, now);
    assert!(shown.contains("do not hash to its hash"), "{shown}");
}

/// A review the core withdraws closes its dialog and its viewer; one
/// withdrawn while it was being worded is never shown.
#[test]
fn a_withdrawn_review_closes_and_one_withdrawn_before_it_is_shown_never_opens() {
    let now = Instant::now();
    let reviews = FakeReviews::new(Ok(shown(3, 0)));
    let (mut app, link) = asked(&reviews, Some(ApprovalsState::Locked), now);
    assert!(app.viewing());
    let withdrawn = |id: i64| {
        event(Event::RequestResolved(RequestResolved {
            request_id: RequestId::Number(id),
            resolution: Resolution::Cancelled,
        }))
    };
    link.give(withdrawn(40));
    drain(&mut app, now);
    assert!(!app.viewing(), "the viewer went with it");
    let (at, shown) = inline(&mut app, now);
    assert!(!shown.contains("Approve the extension"), "{shown}");
    link.give(Inbound::Request(
        RequestId::Number(41),
        ServerRequest::ExtensionReview(request()),
    ));
    link.give(withdrawn(41));
    drain(&mut app, at);
    assert!(app.wait_for_reviews(BOUND));
    assert!(!app.viewing());
    let (_, shown) = inline(&mut app, at);
    assert!(!shown.contains("Approve the extension"), "{shown}");
    assert!(link.take_answers().is_empty());
}

/// A change's review for the snapshots: two flags, a diff, and a file
/// with a line too long for a narrow window and characters shown as
/// escapes.
fn a_change() -> ShownReview {
    let mut review = shown(0, 0);
    review.change = true;
    review
        .flags
        .push("the programs it runs may reach any host".to_owned());
    review.sections.truncate(1);
    review.sections.push(ShownSection {
        title: "main.lua, changed".to_owned(),
        kind: ShownKind::Diff,
        lines: [
            "@@ -1,2 +1,2 @@",
            " local n = 0",
            "-return n",
            "+return n + 1",
        ]
        .map(str::to_owned)
        .to_vec(),
        unseen: 0,
    });
    review.sections.push(ShownSection {
        title: "main.lua".to_owned(),
        kind: ShownKind::File,
        lines: [
            "local n = 0",
            "-- a comment long enough that a narrow window has to wrap it onto the rows below it",
            "return n + 1 \\u{202e}",
        ]
        .map(str::to_owned)
        .to_vec(),
        unseen: 1,
    });
    review
}

/// The review as the person sees it: at 60 columns, its viewer's first
/// rows and its dialog not yet read whole; at 120, its dialog once read
/// whole, with approving offered.
#[test]
fn the_review_at_a_narrow_and_a_wide_width() {
    let now = Instant::now();
    let reviews = FakeReviews::new(Ok(a_change()));
    let (mut app, _link) = asked(&reviews, Some(ApprovalsState::Locked), now);
    app.resize(59, 20);
    laid_out(&mut app, 59);
    let viewer = app.viewer_frame(20, 59, now);
    crate::testing::assert_snapshot("app-review-viewer-narrow", &crate::testing::markup(&viewer));
    let (at, _) = inline(&mut app, now);
    crate::testing::assert_app_frame("app-review-narrow", &mut app, at, 60, 20);
    // The long line goes on below its number, the number left blank.
    let whole = read_whole(&mut app, 59, at);
    assert!(
        whole.contains("\n      │ to wrap it onto the rows below it"),
        "{whole}"
    );
    let (at, _) = inline(&mut app, at);
    app.resize(119, 40);
    read_whole(&mut app, 119, at);
    let (at, _) = inline(&mut app, at);
    crate::testing::assert_app_frame("app-review-wide", &mut app, at, 120, 40);
}

fn withdrawn(id: i64) -> Inbound {
    event(Event::RequestResolved(RequestResolved {
        request_id: RequestId::Number(id),
        resolution: Resolution::Cancelled,
    }))
}

/// The answer to the review 40 that is not the person's: a failure, for
/// `why`.
fn failed_40(why: &str) -> [(RequestId, ServerResponse); 1] {
    [(
        RequestId::Number(40),
        ServerResponse::ExtensionReview(ExtensionReviewResponse {
            approved: false,
            signature: None,
            note: None,
            failed: Some(why.to_owned()),
        }),
    )]
}

/// The person's plain rejection of the review 40: no note, no failure.
fn rejected_40() -> [(RequestId, ServerResponse); 1] {
    [(
        RequestId::Number(40),
        ServerResponse::ExtensionReview(ExtensionReviewResponse::default()),
    )]
}

/// How many calls made the rows of `app`'s review after it was shown.
fn laid_out_calls(app: &App) -> usize {
    app.reviews.as_ref().map_or(0, |here| here.laid_out)
}

/// How many times this thread, the interface's in a test, made a review's
/// sections.
fn sections_made_here() -> usize {
    crate::view::dialog::SECTIONS_MADE.with(std::cell::Cell::get)
}

/// The inline dialog's live rows in a frame at `at`.
fn live_at(app: &mut App, at: Instant) -> String {
    let (_, live, _) = app.frame(at);
    app.drawn(at);
    text(&live)
}

const LAYING_OUT: &str = "Laying the review out at this width";

/// A review's rows are made on a thread, never at a frame (the review of
/// step 29's third part measured them at a proposal's cap at 35 to 62 ms):
/// the call that words the review makes them for the width at the time,
/// and the frames at that width, a note's keys included, draw from them.
/// A new width asks one call for them, however many frames are drawn and
/// however often the width changes while it is out; until they come, the
/// dialog says they are being made and approving is not offered.
#[test]
fn a_reviews_rows_are_made_off_the_interfaces_thread_once_for_each_width() {
    let now = Instant::now();
    let reviews = FakeReviews::new(Ok(shown(200, 0)));
    let (mut app, _link) = asked(&reviews, Some(ApprovalsState::Locked), now);
    let viewer = text(&app.viewer_frame(2_000, 99, now));
    assert!(
        viewer.contains("local x200 = 200"),
        "the first frame: {viewer}"
    );
    press(&mut app, plain(KeyCode::Esc), now);
    let (at, shown) = inline(&mut app, now);
    assert!(shown.contains("Approve and sign"), "{shown}");
    press(&mut app, plain(KeyCode::Char('e')), at);
    for character in "a note, key by key".chars() {
        press(&mut app, plain(KeyCode::Char(character)), at);
        let live = live_at(&mut app, at);
        assert!(!live.contains(LAYING_OUT), "{live}");
    }
    assert_eq!(laid_out_calls(&app), 0, "the width it was worded at");

    let (mut app, _link) = asked(&reviews, Some(ApprovalsState::Locked), now);
    read_whole(&mut app, 99, now);
    let (at, _) = inline(&mut app, now);
    app.resize(59, 40);
    for _ in 0..3 {
        let live = live_at(&mut app, at);
        assert!(live.contains(LAYING_OUT), "{live}");
        assert!(!live.contains("Approve and sign"), "{live}");
    }
    assert_eq!(laid_out_calls(&app), 1, "one call, however many frames");
    assert!(app.wait_for_rows(BOUND));
    let live = live_at(&mut app, at);
    assert!(!live.contains(LAYING_OUT), "{live}");
    assert!(live.contains("What it may do"), "{live}");

    // The width changes again while a call is out: none more until it
    // answers, for a width no longer the window's, and then one.
    app.resize(69, 40);
    let _ = live_at(&mut app, at);
    app.resize(79, 40);
    let _ = live_at(&mut app, at);
    assert_eq!(laid_out_calls(&app), 2, "none while one is out");
    assert!(app.wait_for_rows(BOUND));
    let live = live_at(&mut app, at);
    assert!(live.contains(LAYING_OUT), "made for the old width: {live}");
    assert_eq!(laid_out_calls(&app), 3);
    assert!(app.wait_for_rows(BOUND));
    let live = live_at(&mut app, at);
    assert!(!live.contains(LAYING_OUT), "{live}");
    assert_eq!(sections_made_here(), 0, "none on the interface's thread");
}

/// Rows made with a look that has changed since are not kept, and the
/// next frame asks for them again with the new one. While they are made
/// again, approving is not offered, though the review was read whole at
/// the width; once they come, it is, as the look changes only how the
/// rows are drawn.
#[test]
fn rows_made_with_an_old_look_are_made_again_and_approving_waits_for_them() {
    let now = Instant::now();
    let reviews = FakeReviews::new(Ok(shown(200, 0)));
    let (mut app, _link) = asked(&reviews, Some(ApprovalsState::Locked), now);
    read_whole(&mut app, 99, now);
    let (at, shown) = inline(&mut app, now);
    assert!(shown.contains("Approve and sign"), "{shown}");
    app.set_caps(&crate::testkit::caps());
    let live = live_at(&mut app, at);
    assert!(live.contains(LAYING_OUT), "{live}");
    assert!(!live.contains("Approve and sign"), "{live}");
    // The look changes again while they are made: what comes is not kept.
    app.set_caps(&crate::testkit::caps());
    assert!(app.wait_for_rows(BOUND));
    let live = live_at(&mut app, at);
    assert!(live.contains(LAYING_OUT), "made with the old look: {live}");
    assert_eq!(laid_out_calls(&app), 2);
    assert!(app.wait_for_rows(BOUND));
    let live = live_at(&mut app, at);
    assert!(!live.contains(LAYING_OUT), "{live}");
    assert!(live.contains("Approve and sign"), "{live}");
}

/// The viewer shows a review whose rows are being made as the line that
/// says so, and that line is not the review read whole: approving waits
/// until the rows that came have been on screen.
#[test]
fn a_review_shown_while_its_rows_are_made_is_not_read_whole() {
    let now = Instant::now();
    let reviews = FakeReviews::new(Ok(shown(200, 0)));
    let (mut app, _link) = asked(&reviews, Some(ApprovalsState::Locked), now);
    assert!(app.viewing());
    app.resize(59, 40);
    let viewer = text(&app.viewer_frame(2_000, 59, now));
    assert!(viewer.contains(LAYING_OUT), "{viewer}");
    assert_eq!(laid_out_calls(&app), 1, "the viewer's frame asks for them");
    assert!(app.wait_for_rows(BOUND));
    let (at, shown) = inline(&mut app, now);
    assert!(!shown.contains("Approve and sign"), "{shown}");
    read_whole(&mut app, 59, at);
    let (_, shown) = inline(&mut app, at);
    assert!(shown.contains("Approve and sign"), "{shown}");
}

/// While the yes is being signed, neither approving nor a rejection with a
/// note is offered: a note begun then would be overtaken by the signature.
/// The plain rejection is, and it stays the person's no whatever comes
/// after it: a signature, or the program's failure to sign.
#[test]
fn while_signing_only_the_plain_rejection_is_offered() {
    for late in [None, Some("your approvals did not open")] {
        while_signing(late);
    }
}

fn while_signing(late: Option<&str>) {
    let now = Instant::now();
    let reviews = FakeReviews::new(Ok(shown(3, 0)));
    if let Some(why) = late {
        reviews.then(Err(Refused::Failed(why.to_owned())));
    }
    let (mut app, link) = asked(&reviews, Some(ApprovalsState::Locked), now);
    let (at, _) = inline(&mut app, now);
    let made = laid_out_calls(&app);
    press(&mut app, plain(KeyCode::Char('y')), at);
    let (at, _) = type_password(&mut app, PASSWORD, at);
    // The signature waits on the channel, not yet taken.
    let (at, shown) = inline(&mut app, at + Duration::from_secs(2));
    assert_eq!(
        laid_out_calls(&app),
        made,
        "signing makes only the head again"
    );
    assert!(shown.contains("Signing your approval"), "{shown}");
    assert!(!shown.contains("Reject with a note"), "{shown}");
    assert!(!shown.contains("Approve and sign"), "{shown}");
    assert!(shown.contains("Reject"), "{shown}");
    press(&mut app, plain(KeyCode::Char('e')), at);
    let (at, shown) = inline(&mut app, at);
    assert!(!shown.contains("Your note"), "no note begun: {shown}");
    press(&mut app, plain(KeyCode::Char('n')), at);
    assert!(app.wait_for_reviews(BOUND));
    assert_eq!(
        link.take_answers(),
        rejected_40(),
        "what came late: {late:?}"
    );
    let (_, shown) = inline(&mut app, at);
    assert!(!shown.contains("not signed"), "{shown}");
}

/// A change of width takes approving away at once: a `y` read after it,
/// before a frame, does not sign.
#[test]
fn a_y_right_after_a_width_change_is_not_taken() {
    let now = Instant::now();
    let reviews = FakeReviews::new(Ok(shown(200, 0)));
    let (mut app, _link) = asked(&reviews, Some(ApprovalsState::Locked), now);
    let _ = app.viewer_frame(2_000, 99, now);
    let (at, shown) = inline(&mut app, now);
    assert!(shown.contains("Approve and sign"), "{shown}");
    app.resize(60, 40);
    press(&mut app, plain(KeyCode::Char('y')), at);
    assert!(!app.asking_password());
}

/// `Ctrl+O` in the same read as the `Esc` that left the viewer reopens it,
/// though the dialog has had no frame of its own yet.
#[test]
fn ctrl_o_right_after_esc_from_the_viewer_reopens_it() {
    let now = Instant::now();
    let reviews = FakeReviews::new(Ok(shown(3, 0)));
    let (mut app, _link) = asked(&reviews, Some(ApprovalsState::Locked), now);
    assert!(app.viewing());
    let _ = app.viewer_frame(40, 99, now);
    press(&mut app, plain(KeyCode::Esc), now);
    press(&mut app, Key::with(KeyCode::Char('o'), Mods::CTRL), now);
    assert!(app.viewing());
}

/// A review withdrawn while its password is asked closes the password,
/// which then signs nothing.
#[test]
fn a_review_withdrawn_at_its_password_closes_the_password() {
    let now = Instant::now();
    let reviews = FakeReviews::new(Ok(shown(3, 0)));
    let (mut app, link) = asked(&reviews, Some(ApprovalsState::Locked), now);
    let (at, _) = inline(&mut app, now);
    press(&mut app, plain(KeyCode::Char('y')), at);
    assert!(app.asking_password());
    link.give(withdrawn(40));
    drain(&mut app, at);
    assert!(!app.asking_password());
    let _ = type_password(&mut app, PASSWORD, at);
    assert!(app.wait_for_reviews(BOUND));
    assert!(reviews.signed.lock().unwrap().is_empty());
    assert!(link.take_answers().is_empty());
}

/// When no thread can be made for a call, a review to show is rejected,
/// saying why, and a yes to sign is not approved, saying why: neither is
/// left unanswered.
#[test]
fn a_call_with_no_thread_rejects_and_says_why() {
    let now = Instant::now();
    let reviews = FakeReviews::new(Ok(shown(3, 0)));
    let (mut app, link) = app_with_reviews(now, reviews.clone(), None);
    opened(&mut app, &link, now);
    app.reviews.as_mut().unwrap().no_thread = true;
    link.give(Inbound::Request(
        RequestId::Number(40),
        ServerRequest::ExtensionReview(request()),
    ));
    drain(&mut app, now);
    let unmade = "no thread could be made for it (the test makes none)";
    assert_eq!(link.take_answers(), failed_40(unmade));
    let (_, shown) = inline(&mut app, now);
    assert!(
        shown.contains("extension `words` could not be shown"),
        "{shown}"
    );
    assert!(shown.contains("no thread could be made"), "{shown}");

    let (mut app, link) = asked(&reviews, Some(ApprovalsState::Locked), now);
    let (at, _) = inline(&mut app, now);
    press(&mut app, plain(KeyCode::Char('y')), at);
    app.reviews.as_mut().unwrap().no_thread = true;
    let (at, _) = type_password(&mut app, PASSWORD, at);
    assert_eq!(link.take_answers(), failed_40(unmade));
    let (_, shown) = inline(&mut app, at);
    assert!(shown.contains("not signed: no thread"), "{shown}");

    // Its rows for a new width: it ends as the program's failure.
    let (mut app, link) = asked(&reviews, Some(ApprovalsState::Locked), now);
    app.reviews.as_mut().unwrap().no_thread = true;
    app.resize(59, 40);
    let _ = app.viewer_frame(40, 59, now);
    assert_eq!(link.take_answers(), failed_40(unmade));
    app.resize(99, 40);
    let (_, shown) = inline(&mut app, now);
    assert!(
        shown.contains("extension `words` could not be laid out for review"),
        "{shown}"
    );
}

/// A signing whose review has gone is not made: the password is dropped.
#[test]
fn a_signing_for_a_review_gone_is_not_made() {
    let now = Instant::now();
    let reviews = FakeReviews::new(Ok(shown(3, 0)));
    let (mut app, link) = asked(&reviews, Some(ApprovalsState::Locked), now);
    let (at, _) = inline(&mut app, now);
    press(&mut app, plain(KeyCode::Char('y')), at);
    app.dialogs.clear();
    let _ = type_password(&mut app, PASSWORD, at);
    assert!(app.wait_for_reviews(BOUND));
    assert!(reviews.signed.lock().unwrap().is_empty());
    assert!(link.take_answers().is_empty());
}

/// A signature that comes after its review was withdrawn answers nothing.
#[test]
fn a_signature_after_the_review_was_withdrawn_answers_nothing() {
    let now = Instant::now();
    let reviews = FakeReviews::new(Ok(shown(3, 0)));
    let (mut app, link) = asked(&reviews, Some(ApprovalsState::Locked), now);
    let (at, _) = inline(&mut app, now);
    press(&mut app, plain(KeyCode::Char('y')), at);
    let go = reviews.held();
    let (at, _) = type_password(&mut app, PASSWORD, at);
    link.give(withdrawn(40));
    drain(&mut app, at);
    go.send(()).unwrap();
    assert!(app.wait_for_reviews(BOUND));
    assert_eq!(reviews.signed.lock().unwrap().len(), 1);
    assert!(link.take_answers().is_empty());
}

/// A call that panics inside the program is answered as a failure: the
/// review is rejected, saying so.
#[test]
fn a_call_that_panics_rejects() {
    let now = Instant::now();
    let reviews = FakeReviews::panicking();
    let (mut app, link) = app_with_reviews(now, reviews, None);
    opened(&mut app, &link, now);
    link.give(Inbound::Request(
        RequestId::Number(40),
        ServerRequest::ExtensionReview(request()),
    ));
    drain(&mut app, now);
    // A short bound: a broken guard leaves the call unanswered.
    assert!(app.wait_for_reviews(Duration::from_secs(1)));
    assert_eq!(
        link.take_answers(),
        failed_40("it failed inside the program; the log says how")
    );
    let (_, shown) = inline(&mut app, now);
    assert!(shown.contains("failed inside the program"), "{shown}");
}

/// A review still being worded when the turn ends is never shown.
#[test]
fn a_review_worded_after_its_turn_ended_is_not_shown() {
    let now = Instant::now();
    let reviews = FakeReviews::new(Ok(shown(3, 0)));
    let (mut app, link) = app_with_reviews(now, reviews.clone(), None);
    opened(&mut app, &link, now);
    link.give(Inbound::Request(
        RequestId::Number(40),
        ServerRequest::ExtensionReview(request()),
    ));
    link.give(event(Event::TurnCompleted(TurnCompleted {
        outcome: TurnOutcome::Interrupted,
        stop_reason: None,
        error: None,
        usage: cineris_protocol::usage::UsageTotals::default(),
        verification: None,
        duration_ms: None,
    })));
    drain(&mut app, now);
    assert!(app.wait_for_reviews(BOUND));
    assert!(!app.viewing());
    assert!(app.dialogs.is_empty());
}

/// Approvals that may not be asked here refuse the yes, saying why, and
/// the review is rejected with no note.
#[test]
fn approvals_refused_here_reject_the_yes_and_say_why() {
    let now = Instant::now();
    let reviews = FakeReviews::new(Ok(shown(3, 0)));
    let approvals = Arc::new(FakeApprovals(
        ApprovalsState::Locked,
        Some("the approvals are asked in another window"),
    )) as Arc<dyn crate::app::Approvals>;
    let (mut app, link) = asked_with(&reviews, Some(approvals), now);
    let (at, _) = inline(&mut app, now);
    press(&mut app, plain(KeyCode::Char('y')), at);
    assert!(!app.asking_password());
    assert_eq!(
        link.take_answers(),
        failed_40("the approvals are asked in another window")
    );
    let (_, shown) = inline(&mut app, at);
    assert!(shown.contains("asked in another window"), "{shown}");
}

/// A note of nothing but white space rejects with no note.
#[test]
fn a_blank_note_rejects_with_none() {
    let now = Instant::now();
    let reviews = FakeReviews::new(Ok(shown(3, 0)));
    let (mut app, link) = asked(&reviews, Some(ApprovalsState::Locked), now);
    let (at, _) = inline(&mut app, now);
    press(&mut app, plain(KeyCode::Char('e')), at);
    for _ in 0..3 {
        press(&mut app, plain(KeyCode::Char(' ')), at);
    }
    press(&mut app, plain(KeyCode::Enter), at);
    assert_eq!(link.take_answers(), rejected_40());
}

/// What the fake shows at a proposal's cap: a new extension whose one file
/// holds the 256 KiB a proposal's files may hold in all, in lines of 44
/// bytes, and the same file as a diff, every line added (the shape the
/// review of step 29's third part measured).
fn at_the_cap() -> ShownReview {
    let lines: Vec<String> = (1..=256 * 1024 / 44)
        .map(|n| format!("local value_{n:06} = {n:06} -- a line, here"))
        .collect();
    let mut diff = vec![format!("@@ -0,0 +1,{} @@", lines.len())];
    diff.extend(lines.iter().map(|line| format!("+{line}")));
    let mut review = shown(0, 0);
    review.sections = vec![
        ShownSection {
            title: "What it may do".to_owned(),
            kind: ShownKind::Words,
            lines: vec!["It runs `bash`.".to_owned()],
            unseen: 0,
        },
        ShownSection {
            title: "main.lua, as it changes".to_owned(),
            kind: ShownKind::Diff,
            lines: diff,
            unseen: 0,
        },
        ShownSection {
            title: "main.lua".to_owned(),
            kind: ShownKind::File,
            lines,
            unseen: 0,
        },
    ];
    review
}

/// The times of a review's frames at a proposal's cap, its rows made on
/// the review's thread: the first frame, which opens it in the viewer and
/// finds its rows made by the call that worded it; a frame for each key
/// that scrolls the viewer, and for each key of a note at the dialog; the
/// frame right after a resize, which asks for the rows at the new width
/// and says they are being made; and the first frame after they came. The
/// time the thread took to make them is reported apart: no frame waits
/// for it. In a release build, each frame is held within one frame at 60
/// frames a second (16.7 ms), so that none is a visible pause, and the
/// keys' frames within the key's budget, 2 ms at the 99th percentile
/// (`docs/performance-budgets.md`). Made by the interface's thread, as it
/// was before, the rows cost 35 to 62 ms. A measurement:
///
/// ```text
/// cargo test --release -p cineris-tui --lib perf_a_reviews_frames_at_the_cap -- --ignored --nocapture
/// ```
#[test]
#[ignore = "a measurement: see its documentation"]
fn perf_a_reviews_frames_at_the_cap() {
    let ms = |started: Instant| started.elapsed().as_secs_f64() * 1000.0;
    let at = |times: &mut Vec<f64>, share: usize| {
        times.sort_by(f64::total_cmp);
        times[(times.len() * share / 100).min(times.len() - 1)]
    };
    let now = Instant::now();
    let reviews = FakeReviews::new(Ok(at_the_cap()));
    let (mut app, _link) = asked(&reviews, Some(ApprovalsState::Locked), now);
    assert!(app.viewing());
    let started = Instant::now();
    let _ = app.viewer_frame(40, 99, now);
    let first = ms(started);
    let mut scrolls = Vec::new();
    for _ in 0..200 {
        let started = Instant::now();
        press(&mut app, plain(KeyCode::PageDown), now);
        let _ = app.viewer_frame(40, 99, now);
        scrolls.push(ms(started));
    }
    press(&mut app, plain(KeyCode::Esc), now);
    let (at_due, _) = inline(&mut app, now);
    press(&mut app, plain(KeyCode::Char('e')), at_due);
    let mut notes = Vec::new();
    for character in "a note, key by key, ".repeat(10).chars() {
        let started = Instant::now();
        press(&mut app, plain(KeyCode::Char(character)), at_due);
        let _ = app.frame(at_due);
        notes.push(ms(started));
        app.drawn(at_due);
    }
    app.resize(119, 50);
    let started = Instant::now();
    let live = live_at(&mut app, at_due);
    let resized = ms(started);
    assert!(live.contains(LAYING_OUT), "{live}");
    let started = Instant::now();
    assert!(app.wait_for_rows(BOUND));
    let made = ms(started);
    let started = Instant::now();
    let live = live_at(&mut app, at_due);
    let after = ms(started);
    assert!(!live.contains(LAYING_OUT), "{live}");
    assert_eq!(sections_made_here(), 0, "none on the interface's thread");

    let (scroll_p99, note_p99) = (at(&mut scrolls, 99), at(&mut notes, 99));
    println!(
        "a review at the cap: first frame {first:.3} ms; a scroll's frame p99 {scroll_p99:.3} \
         ms; a note key's frame p99 {note_p99:.3} ms; the frame after a resize {resized:.3} \
         ms; the rows made on their thread {made:.1} ms; the first frame after they came \
         {after:.3} ms"
    );
    cineris_testkit::numbers::report("review_cap.first_frame", first, "ms");
    cineris_testkit::numbers::report("review_cap.scroll_frame_p99", scroll_p99, "ms");
    cineris_testkit::numbers::report("review_cap.note_key_frame_p99", note_p99, "ms");
    cineris_testkit::numbers::report("review_cap.resize_frame", resized, "ms");
    cineris_testkit::numbers::report("review_cap.rows_on_their_thread", made, "ms");
    cineris_testkit::numbers::report("review_cap.frame_after_rows", after, "ms");
    if cfg!(debug_assertions) {
        return;
    }
    for (what, took) in [
        ("the first frame", first),
        ("the frame after a resize", resized),
        ("the first frame after the rows came", after),
    ] {
        assert!(took < 16.7, "{what} took {took:.3} ms: a visible pause");
    }
    assert!(
        scroll_p99 < 2.0,
        "a scroll's frame at the 99th: {scroll_p99:.3} ms"
    );
    assert!(
        note_p99 < 2.0,
        "a note key's frame at the 99th: {note_p99:.3} ms"
    );
}

/// A review of files changed outside a proposal (a hand edit's, asked for
/// with `/extensions`): marked by the core, never by the request's words.
fn hand_edit() -> ExtensionReviewRequest {
    ExtensionReviewRequest {
        changed_outside: true,
        proposal: None,
        ..request()
    }
}

/// An application with its session open and `request` put under the id
/// 40, worded.
fn asked_for(reviews: &Arc<FakeReviews>, request: ExtensionReviewRequest, now: Instant) -> App {
    let approvals: Arc<dyn crate::app::Approvals> =
        Arc::new(FakeApprovals(ApprovalsState::Locked, None));
    let (mut app, link) = app_with_reviews(now, reviews.clone(), Some(approvals));
    opened(&mut app, &link, now);
    let _ = link.take_sent();
    link.give(Inbound::Request(
        RequestId::Number(40),
        ServerRequest::ExtensionReview(request),
    ));
    drain(&mut app, now);
    assert!(app.wait_for_reviews(BOUND));
    app
}

/// A marked review says at its head, before the flags, who may have
/// changed its files; a proposal's says nothing of it.
#[test]
fn a_hand_edits_review_says_its_files_were_changed_outside_a_proposal() {
    let now = Instant::now();
    let reviews = FakeReviews::new(Ok(shown(3, 0)));
    let mut app = asked_for(&reviews, hand_edit(), now);
    let whole = read_whole(&mut app, 99, now);
    let line = "These files were changed outside a proposal: by you, or by a program, the \
                model's commands included where nothing confines them.";
    let flat = whole.split_whitespace().collect::<Vec<_>>().join(" ");
    let at = flat
        .find(line)
        .unwrap_or_else(|| panic!("not said: {whole}"));
    assert!(at < flat.find(FLAG).unwrap(), "{whole}");
    assert!(flat.find("Approve the extension").unwrap() < at, "{whole}");

    let reviews = FakeReviews::new(Ok(shown(3, 0)));
    let mut app = asked_for(&reviews, request(), now);
    let whole = read_whole(&mut app, 99, now);
    assert!(!whole.contains("changed outside a proposal"), "{whole}");
}

/// A turn's end withdraws its own reviews, never one put outside any turn:
/// the hand edit's review stays open, to be answered.
#[test]
fn a_turns_end_leaves_a_review_put_outside_any_turn() {
    let now = Instant::now();
    let reviews = FakeReviews::new(Ok(shown(3, 0)));
    let (mut app, link) = app_with_reviews(now, reviews.clone(), None);
    opened(&mut app, &link, now);
    link.give(Inbound::Request(
        RequestId::Number(40),
        ServerRequest::ExtensionReview(hand_edit()),
    ));
    link.give(event(Event::TurnCompleted(TurnCompleted {
        outcome: TurnOutcome::Completed,
        stop_reason: None,
        error: None,
        usage: cineris_protocol::usage::UsageTotals::default(),
        verification: None,
        duration_ms: None,
    })));
    drain(&mut app, now);
    assert!(app.wait_for_reviews(BOUND));
    assert!(!app.dialogs.is_empty(), "worded across the turn's end");
    link.give(event(Event::TurnCompleted(TurnCompleted {
        outcome: TurnOutcome::Completed,
        stop_reason: None,
        error: None,
        usage: cineris_protocol::usage::UsageTotals::default(),
        verification: None,
        duration_ms: None,
    })));
    drain(&mut app, now);
    assert!(!app.dialogs.is_empty(), "shown across the turn's end");
    // The core withdraws it by its id.
    link.give(withdrawn(40));
    drain(&mut app, now);
    assert!(app.dialogs.is_empty());
}
