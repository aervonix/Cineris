//! The person's approvals in the application, with a fake [`Approvals`]:
//! the password asked for when a session with approvals to use opens, and
//! at the trust question's yes; and the password going nowhere but the
//! fake's call.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cineris_protocol::ProjectKey;
use cineris_protocol::SessionId;
use cineris_protocol::jsonrpc::RequestId;
use cineris_protocol::methods::{
    ApprovalProposal, Op, ServerRequest, ServerResponse, TrustRequest, TrustResponse,
};
use cineris_term::{Event as TermEvent, Key, KeyCode, Line};

use super::*;
use crate::app::dialog;
use crate::testkit::{SESSION, Scripted, app_with_approvals, drain, opened};

/// A bound on a wait for a call's thread, which only a broken test reaches.
const BOUND: Duration = Duration::from_secs(10);

/// The person's password, as the fake knows it.
const PASSWORD: &str = "correct horse battery";

/// What the fake signs with: a signature it can be told by.
const SIGNATURE: &str = "5ab1";

/// Why the fake says no password may be asked once it is traced.
const DEBUGGER: &str = "a debugger is attached";

/// What the fake was asked, each password as its text.
#[derive(Debug, Default)]
struct Log {
    unlocked: Vec<String>,
    set_up: Vec<String>,
    signed: Vec<(String, ApprovalProposal)>,
    /// How many changes of what was learned were worked out with the
    /// approvals not open.
    previewed: usize,
    /// Each password that opened the approvals and signed a change of what
    /// was learned at once, with the entries shown.
    unlocked_and_signed: Vec<(String, Vec<cineris_protocol::methods::ShownEntry>)>,
}

/// A fake of the program's approvals: one password, which a set-up
/// replaces.
struct Fake {
    to_use: bool,
    password: Mutex<Option<String>>,
    open: Mutex<bool>,
    log: Mutex<Log>,
    /// Why no password may be asked, while one may not (a debugger
    /// attached).
    refused: Mutex<Option<String>>,
    /// The look and the key map read once the approvals open.
    look: Mutex<Option<crate::app::Restyled>>,
    /// Why the password is asked at the open (the administrator's anchor's
    /// fallback), and what is said once (an anchor not used).
    why_asked: Mutex<Option<String>>,
    notice: Mutex<Option<String>>,
}

impl Fake {
    fn new(to_use: bool, set_up: bool) -> Arc<Self> {
        Arc::new(Self {
            to_use,
            password: Mutex::new(set_up.then(|| PASSWORD.to_owned())),
            open: Mutex::new(false),
            log: Mutex::new(Log::default()),
            refused: Mutex::new(None),
            look: Mutex::new(None),
            why_asked: Mutex::new(None),
            notice: Mutex::new(None),
        })
    }

    /// Open from the program's start, as the administrator's anchor opens
    /// them: no password was typed.
    fn opened_by_the_anchor(&self) {
        *self.open.lock().unwrap() = true;
    }

    /// From now on, no password may be asked, for the reason a debugger
    /// attached gives.
    fn traced(&self) {
        *self.refused.lock().unwrap() = Some(DEBUGGER.to_owned());
    }

    fn is(&self, typed: &str) -> Result<(), Refused> {
        if self.password.lock().unwrap().as_deref() == Some(typed) {
            *self.open.lock().unwrap() = true;
            Ok(())
        } else {
            Err(Refused::NotThePassword(
                "that is not the password of your approvals".to_owned(),
            ))
        }
    }
}

fn text_of(password: &Password) -> String {
    String::from_utf8(password.expose_bytes().to_vec()).unwrap()
}

impl Approvals for Fake {
    fn to_use(&self) -> bool {
        self.to_use
    }

    fn why_not_asked(&self) -> Option<String> {
        self.refused.lock().unwrap().clone()
    }

    fn why_asked(&self) -> Option<String> {
        self.why_asked.lock().unwrap().clone()
    }

    fn notice(&self) -> Option<String> {
        self.notice.lock().unwrap().clone()
    }

    fn state(&self) -> ApprovalsState {
        if *self.open.lock().unwrap() {
            ApprovalsState::Open
        } else if self.password.lock().unwrap().is_none() {
            ApprovalsState::NotSetUp
        } else {
            ApprovalsState::Locked
        }
    }

    fn unlock(&self, password: &Password) -> Result<(), Refused> {
        let typed = text_of(password);
        self.log.lock().unwrap().unlocked.push(typed.clone());
        self.is(&typed)
    }

    fn opened_look(&self) -> Option<crate::app::Restyled> {
        assert!(*self.open.lock().unwrap(), "read before they opened");
        self.look.lock().unwrap().clone()
    }

    fn set_up(&self, password: &Password) -> Result<(), Refused> {
        let typed = text_of(password);
        self.log.lock().unwrap().set_up.push(typed.clone());
        *self.password.lock().unwrap() = Some(typed);
        *self.open.lock().unwrap() = true;
        Ok(())
    }

    fn sign(&self, password: &Password, proposal: &ApprovalProposal) -> Result<String, Refused> {
        let typed = text_of(password);
        self.log
            .lock()
            .unwrap()
            .signed
            .push((typed.clone(), proposal.clone()));
        self.is(&typed).map(|()| SIGNATURE.repeat(32))
    }

    fn preview_knowledge(
        &self,
        _: &cineris_protocol::methods::ProjectUpdateParams,
    ) -> Result<Option<cineris_protocol::methods::ProjectProposeResult>, Refused> {
        self.log.lock().unwrap().previewed += 1;
        let mut preview = knowledge_proposed(&[PREVIEWED]);
        preview.proposal = None;
        Ok(Some(preview))
    }

    fn unlock_and_sign_knowledge(
        &self,
        password: &Password,
        _: &cineris_protocol::methods::ProjectUpdateParams,
        shown: &[cineris_protocol::methods::ShownEntry],
    ) -> Result<Option<(cineris_protocol::methods::ProjectProposeResult, String)>, Refused> {
        let typed = text_of(password);
        self.log
            .lock()
            .unwrap()
            .unlocked_and_signed
            .push((typed.clone(), shown.to_vec()));
        self.is(&typed)?;
        // As the core: only at the entries shown.
        let proposed = knowledge_proposed(&[PREVIEWED]);
        if shown != proposed.shown.as_slice() {
            return Err(Refused::Failed(
                "an entry is not what you were shown".to_owned(),
            ));
        }
        Ok(Some((proposed, SIGNATURE.repeat(32))))
    }
}

/// What the fake works out a change of what was learned grants, with the
/// approvals not open.
const PREVIEWED: &str = "run `./check-it` in the project's folder without asking, to test (k_1)";

/// Every frame's rows, as text, and what the frames held.
#[derive(Default)]
struct Frames(Vec<String>);

impl Frames {
    /// A frame at `at`, drawn as the loop draws it: its live rows.
    fn draw(&mut self, app: &mut App, at: Instant) -> String {
        let (commit, live, _) = app.frame(at);
        app.drawn(at);
        let text = |lines: &[Line]| -> Vec<String> {
            lines.iter().map(|line| line.text().into_owned()).collect()
        };
        self.0.extend(text(&commit));
        let live = text(&live);
        self.0.extend(live.iter().cloned());
        live.join("\n")
    }

    /// A frame at `after`, which shows the password's dialog, and the frame
    /// drawn when its field is due: the time that was, and its live rows.
    fn field(&mut self, app: &mut App, after: Instant) -> (Instant, String) {
        self.draw(app, after);
        let due = app.deadline().expect("the field is due").max(after);
        (due, self.draw(app, due))
    }

    fn held(&self, text: &str) -> bool {
        self.0.iter().any(|row| row.contains(text))
    }
}

/// Types `text` and `Enter` into the password's field at `at`.
fn type_password(app: &mut App, frames: &mut Frames, text: &str, at: Instant) {
    for character in text.chars() {
        app.terminal_pressed(
            &TermEvent::Key(Key::plain(KeyCode::Char(character))),
            at,
            at,
        );
    }
    frames.draw(app, at);
    app.terminal_pressed(&TermEvent::Key(Key::plain(KeyCode::Enter)), at, at);
    frames.draw(app, at);
}

fn press(app: &mut App, code: KeyCode, at: Instant) {
    app.terminal_pressed(&TermEvent::Key(Key::plain(code)), at, at);
}

fn opens(link: &Scripted) -> usize {
    link.take_sent()
        .iter()
        .filter(|(_, op)| matches!(op, Op::SessionNew(_)))
        .count()
}

fn ms(at: Instant, n: u64) -> Instant {
    at + Duration::from_millis(n)
}

/// When the session has approvals to use, the password is asked for after
/// the first frame, and the session opens only once it is answered: a
/// password that is not the person's asks again, saying so; theirs opens
/// the approvals, then the session.
#[test]
fn a_session_with_approvals_to_use_opens_after_the_password() {
    let now = Instant::now();
    let fake = Fake::new(true, true);
    let (mut app, link) = app_with_approvals(now, fake.clone());
    let mut frames = Frames::default();
    let first = frames.draw(&mut app, now);
    assert!(
        !first.contains("approvals password"),
        "not in the way of the first frame"
    );
    assert!(app.asking_password());
    assert_eq!(opens(&link), 0, "the open waits for the password");
    let (at, shown) = frames.field(&mut app, ms(now, 1));
    assert!(shown.contains("to use this session's approvals"), "{shown}");
    assert!(shown.contains("esc goes on without them"), "{shown}");
    type_password(&mut app, &mut frames, "a wrong password!", at);
    assert!(app.wait_for_approvals(BOUND));
    assert!(app.asking_password(), "asked again");
    assert_eq!(opens(&link), 0);
    let (at, shown) = frames.field(&mut app, ms(at, 1_000));
    assert!(shown.contains("that is not the password"), "{shown}");
    type_password(&mut app, &mut frames, PASSWORD, at);
    assert!(app.wait_for_approvals(BOUND));
    assert!(!app.asking_password());
    assert_eq!(opens(&link), 1, "the session opens once they are open");
    assert_eq!(
        fake.log.lock().unwrap().unlocked,
        ["a wrong password!", PASSWORD]
    );
    for typed in ["a wrong password!", PASSWORD] {
        assert!(!frames.held(typed), "{typed} was drawn");
    }
}

/// The look and the key map the program reads once the password opened
/// the approvals are in force before the session opens, and so before its
/// prompt takes a key; the session's open does not ask for them again. A
/// key map that came after the open, from `config/get`, left a window in
/// which a key typed at the drawn prompt was read with the start's (a
/// Windows runner's `sys_function_keys_and_the_arrows_reach_the_application`).
#[test]
fn the_key_map_read_at_the_password_is_in_force_before_the_session_opens() {
    use crate::keys::{Action, KeyMap, parse};
    let now = Instant::now();
    let fake = Fake::new(true, true);
    let bound = ["f1".to_owned()];
    let (keymap, _) = KeyMap::with_table([("editor.new_line", bound.as_slice())]);
    *fake.look.lock().unwrap() = Some(crate::app::Restyled {
        settings: crate::app::Settings::default(),
        keymap,
        look_notices: Vec::new(),
        key_notices: Vec::new(),
    });
    let (mut app, link) = app_with_approvals(now, fake.clone());
    // A read at the open would be said: it is not made.
    app.set_restyle(Box::new(|_| Err("the sections were read again".to_owned())));
    let f1 = parse("f1").unwrap();
    let mut frames = Frames::default();
    frames.draw(&mut app, now);
    let (at, _) = frames.field(&mut app, ms(now, 1));
    assert!(!app.input().keymap().keys_of(Action::NewLine).contains(&f1));
    type_password(&mut app, &mut frames, PASSWORD, at);
    assert!(app.wait_for_approvals(BOUND));
    let new_line = app.input().keymap().keys_of(Action::NewLine);
    assert!(
        new_line.contains(&f1),
        "the binding waits for the open: {new_line:?}"
    );
    opened(&mut app, &link, at);
    assert!(
        !link
            .take_sent()
            .iter()
            .any(|(_, op)| matches!(op, Op::ConfigGet(_))),
        "the sections were asked for again at the open"
    );
    assert!(app.input().keymap().keys_of(Action::NewLine).contains(&f1));
}

/// `Esc` at the password opens the session without the approvals, and
/// says so; nothing is unlocked.
#[test]
fn esc_opens_the_session_without_the_approvals() {
    let now = Instant::now();
    let fake = Fake::new(true, true);
    let (mut app, link) = app_with_approvals(now, fake.clone());
    let mut frames = Frames::default();
    frames.draw(&mut app, now);
    let (at, _) = frames.field(&mut app, ms(now, 1));
    press(&mut app, KeyCode::Esc, at);
    frames.draw(&mut app, at);
    assert!(!app.asking_password());
    assert_eq!(opens(&link), 1);
    assert!(frames.held("opened without your approvals"));
    assert!(fake.log.lock().unwrap().unlocked.is_empty());
}

/// With no approvals to use, nothing is asked: the session opens after
/// the first frame, as it always has.
#[test]
fn with_nothing_to_use_the_session_opens_unasked() {
    let now = Instant::now();
    let (mut app, link) = app_with_approvals(now, Fake::new(false, true));
    let mut frames = Frames::default();
    frames.draw(&mut app, now);
    assert!(!app.asking_password());
    assert_eq!(opens(&link), 1);
}

/// A trust question that proposes what a yes writes.
fn proposing(summary: &[&str]) -> ServerRequest {
    ServerRequest::Trust(TrustRequest {
        session_id: SessionId::from(SESSION),
        workspace: "~/src/app".to_owned(),
        resources: Vec::new(),
        trusted: false,
        proposal: Some(ApprovalProposal::Project {
            key: ProjectKey::new("app-1234"),
            revision: 1,
            root: "~/src/app".to_owned(),
            git_trusted: false,
            pins: Vec::new(),
            held: Vec::new(),
        }),
        summary: summary.iter().map(|line| (*line).to_owned()).collect(),
        unverified: false,
    })
}

/// An application with its session open and `request` asked under the id
/// 40, its answers drawn: the time a key answers it.
fn asked(fake: &Arc<Fake>, request: ServerRequest, now: Instant) -> (App, Scripted, Instant) {
    let (mut app, link) = app_with_approvals(now, fake.clone());
    opened(&mut app, &link, now);
    let _ = link.take_sent();
    link.give(crate::app::Inbound::Request(RequestId::Number(40), request));
    drain(&mut app, now);
    let _ = app.frame(now);
    app.drawn(now);
    let at = now + dialog::GRACE * 2;
    let _ = app.frame(at);
    app.drawn(at);
    (app, link, at)
}

/// The trust question's yes asks for the password with what the question
/// says a yes changes, signs the question's proposal with it, and answers
/// with the signature. The password goes to the call and nowhere else: no
/// frame, the input box, its history, nor anything sent holds it.
#[test]
fn the_trust_questions_yes_signs_with_the_password_and_nothing_else_holds_it() {
    let now = Instant::now();
    let fake = Fake::new(false, true);
    let (mut app, link, at) = asked(&fake, proposing(&["Trust ~/src/app and its rules"]), now);
    let mut frames = Frames::default();
    press(&mut app, KeyCode::Char('y'), at);
    assert!(
        link.take_answers().is_empty(),
        "not answered before it is signed"
    );
    assert!(app.asking_password());
    let (at, shown) = frames.field(&mut app, at);
    assert!(shown.contains("to approve:"), "{shown}");
    assert!(shown.contains("Trust ~/src/app and its rules"), "{shown}");
    type_password(&mut app, &mut frames, PASSWORD, at);
    assert!(app.wait_for_approvals(BOUND));
    let answers = link.take_answers();
    assert_eq!(
        answers,
        [(
            RequestId::Number(40),
            ServerResponse::Trust(TrustResponse {
                trusted: true,
                signature: Some(SIGNATURE.repeat(32)),
                ..TrustResponse::default()
            })
        )]
    );
    let log = fake.log.lock().unwrap();
    assert_eq!(log.signed.len(), 1);
    assert_eq!(log.signed[0].0, PASSWORD);
    assert!(matches!(log.signed[0].1, ApprovalProposal::Project { .. }));
    assert!(!frames.held(PASSWORD), "a frame held the password");
    assert!(app.input().editor().is_empty(), "the input box holds it");
    assert!(
        !format!("{:?}", link.take_sent()).contains(PASSWORD),
        "something sent holds it"
    );
    assert!(!format!("{answers:?}").contains(PASSWORD));
    // Its history: an `Up` in the empty input box brings back nothing of
    // it.
    press(&mut app, KeyCode::Up, ms(at, 2_000));
    assert!(!app.input().editor().expanded().contains(PASSWORD));
}

/// At the yes, a password that is not the person's asks again, saying so;
/// `Esc` then is not now.
#[test]
fn a_wrong_password_at_the_yes_asks_again_and_esc_is_not_now() {
    let now = Instant::now();
    let fake = Fake::new(false, true);
    let (mut app, link, at) = asked(&fake, proposing(&["Trust ~/src/app"]), now);
    let mut frames = Frames::default();
    press(&mut app, KeyCode::Char('y'), at);
    let (at, _) = frames.field(&mut app, at);
    type_password(&mut app, &mut frames, "not the one at all", at);
    assert!(app.wait_for_approvals(BOUND));
    assert!(link.take_answers().is_empty());
    assert!(app.asking_password(), "asked again");
    let (at, shown) = frames.field(&mut app, ms(at, 1_000));
    assert!(shown.contains("that is not the password"), "{shown}");
    press(&mut app, KeyCode::Esc, at);
    assert_eq!(
        link.take_answers(),
        [(
            RequestId::Number(40),
            ServerResponse::Trust(TrustResponse::default())
        )]
    );
}

/// With no key set up, the yes first sets one up: a password chosen, typed
/// twice, then the proposal signed with it.
#[test]
fn with_no_key_the_yes_sets_one_up_first() {
    let now = Instant::now();
    let fake = Fake::new(false, false);
    let (mut app, link, at) = asked(&fake, proposing(&["Trust ~/src/app"]), now);
    let mut frames = Frames::default();
    press(&mut app, KeyCode::Char('y'), at);
    let (at, shown) = frames.field(&mut app, at);
    assert!(shown.contains("Choose a password"), "{shown}");
    assert!(
        shown.contains("No password is set for your approvals yet"),
        "{shown}"
    );
    type_password(&mut app, &mut frames, "a password chosen now", at);
    let at = ms(at, 2_000);
    frames.draw(&mut app, at);
    type_password(&mut app, &mut frames, "a password chosen now", at);
    assert!(app.wait_for_approvals(BOUND));
    let log = fake.log.lock().unwrap();
    assert_eq!(log.set_up, ["a password chosen now"]);
    assert_eq!(log.signed.len(), 1);
    assert!(matches!(
        link.take_answers().as_slice(),
        [(
            _,
            ServerResponse::Trust(TrustResponse {
                trusted: true,
                signature: Some(_),
                ..
            })
        )]
    ));
}

/// With no approvals given, a yes that must be signed
/// is not now, said; a question that proposes nothing is answered as it
/// always was.
#[test]
fn with_nothing_to_sign_with_a_yes_that_must_be_signed_is_not_now() {
    let now = Instant::now();
    let (mut app, link) = crate::testkit::app(now);
    opened(&mut app, &link, now);
    link.give(crate::app::Inbound::Request(
        RequestId::Number(41),
        proposing(&["Trust ~/src/app"]),
    ));
    drain(&mut app, now);
    let _ = app.frame(now);
    app.drawn(now);
    let at = now + dialog::GRACE * 2;
    let _ = app.frame(at);
    app.drawn(at);
    press(&mut app, KeyCode::Char('y'), at);
    assert!(!app.asking_password());
    assert_eq!(
        link.take_answers(),
        [(
            RequestId::Number(41),
            ServerResponse::Trust(TrustResponse::default())
        )]
    );
    let rows: Vec<String> = app
        .frame(at)
        .0
        .iter()
        .map(|line| line.text().into_owned())
        .collect();
    assert!(
        rows.iter().any(|row| row.contains("cannot ask for")),
        "{rows:#?}"
    );
}

/// With a debugger attached before the session opens, no password is
/// asked: the dialog never opens, the session opens without the approvals,
/// and why is said (the full review of the signed approvals: the program
/// checked only once the dialog had read the password).
#[test]
fn a_debugger_attached_before_the_open_asks_nothing_and_opens_without() {
    let now = Instant::now();
    let fake = Fake::new(true, true);
    fake.traced();
    let (mut app, link) = app_with_approvals(now, fake.clone());
    let mut frames = Frames::default();
    frames.draw(&mut app, now);
    frames.draw(&mut app, ms(now, 1));
    assert!(!app.asking_password(), "a password was asked");
    assert_eq!(opens(&link), 1, "the session opens without them");
    assert!(frames.held("a debugger is attached"));
    assert!(frames.held("opened without your approvals"));
    assert!(fake.log.lock().unwrap().unlocked.is_empty());
}

/// The second review of the signed approvals, finding 5: when the first
/// open's approvals are decided and no dialog asks for the password, while
/// one is set up (none to use, or a debugger attached), what was typed
/// while the program started is thrown away once, and never reaches the
/// input box; with none set up, or a dialog asking, nothing is thrown away
/// by the loop (the dialog drops its own type-ahead).
#[test]
fn what_was_typed_before_an_open_that_asks_nothing_is_thrown_away() {
    for (to_use, set_up, traced, dropped) in [
        (false, true, false, true),
        (true, true, true, true),
        (false, false, false, false),
        (true, true, false, false),
    ] {
        let now = Instant::now();
        let fake = Fake::new(to_use, set_up);
        if traced {
            fake.traced();
        }
        let (mut app, _link) = app_with_approvals(now, fake);
        let mut frames = Frames::default();
        frames.draw(&mut app, now);
        assert_eq!(
            app.take_typed_ahead(),
            dropped,
            "to use {to_use}, set up {set_up}, traced {traced}"
        );
        assert!(!app.take_typed_ahead(), "once");
    }
}

/// The administrator's anchor in the application (the signed approvals'
/// fourth pull request): approvals it opened as the program started ask
/// nothing, and a password typed early out of habit is thrown away, never
/// reaching the input box; where a store did not check with its key, the
/// password asked at the open says why above it; and an anchor found and
/// not used is said once.
#[test]
fn an_anchors_open_asks_nothing_and_its_fallback_says_why() {
    let now = Instant::now();
    let fake = Fake::new(false, true);
    fake.opened_by_the_anchor();
    let (mut app, link) = app_with_approvals(now, fake);
    let mut frames = Frames::default();
    frames.draw(&mut app, now);
    assert!(!app.asking_password());
    assert!(
        app.take_typed_ahead(),
        "a password typed out of habit goes nowhere"
    );
    assert_eq!(opens(&link), 1, "the session opens unasked");

    let fake = Fake::new(true, true);
    *fake.why_asked.lock().unwrap() = Some("a store does not check with the key".to_owned());
    *fake.notice.lock().unwrap() = Some("The anchor is not used: why".to_owned());
    let (mut app, _link) = app_with_approvals(now, fake);
    let mut frames = Frames::default();
    frames.draw(&mut app, now);
    assert!(app.asking_password());
    let (_, shown) = frames.field(&mut app, ms(now, 1));
    assert!(
        shown.contains("a store does not check with the key"),
        "{shown}"
    );
    assert!(frames.held("The anchor is not used: why"), "said once");
}

/// With a debugger attached before the trust question's yes, no password
/// is asked, set up or signed: the yes is not now, and why is said.
#[test]
fn a_debugger_attached_before_the_yes_asks_nothing_and_is_not_now() {
    for set_up in [true, false] {
        let now = Instant::now();
        let fake = Fake::new(false, set_up);
        let (mut app, link, at) = asked(&fake, proposing(&["Trust ~/src/app"]), now);
        fake.traced();
        let mut frames = Frames::default();
        press(&mut app, KeyCode::Char('y'), at);
        frames.draw(&mut app, at);
        assert!(!app.asking_password(), "a password was asked ({set_up})");
        assert_eq!(
            link.take_answers(),
            [(
                RequestId::Number(40),
                ServerResponse::Trust(TrustResponse::default())
            )]
        );
        assert!(frames.held("a debugger is attached"), "{set_up}");
        let log = fake.log.lock().unwrap();
        assert!(log.signed.is_empty() && log.set_up.is_empty());
    }
}

/// The trust question's yes shows every line of the request's summary
/// under the password's sentence, the lines that say what a yes keeps of
/// what the entry held (a pin carried as held, not signed by the person's
/// key) among them, each drawn whole (the full review of the signed
/// approvals: a change signed shows all of what it does).
#[test]
fn the_yes_shows_every_line_of_the_summary_held_carries_among_them() {
    let now = Instant::now();
    let fake = Fake::new(false, true);
    let summary = [
        "trust the project at ~/src/app",
        "approve the rules `permissions.rules` (1a2b3c4d)",
        "keep the extension `tracker` (5e6f7a8b) as held: not signed by your key, it holds its \
         gates and is asked about again",
        "keep the hook `lint` (9c0d1e2f) as held: not signed by your key, it holds its gates and \
         is asked about again",
    ];
    let (mut app, _link, at) = asked(&fake, proposing(&summary), now);
    let mut frames = Frames::default();
    press(&mut app, KeyCode::Char('y'), at);
    let (_, shown) = frames.field(&mut app, at);
    let flat = shown.split_whitespace().collect::<Vec<_>>().join(" ");
    for line in summary {
        assert!(flat.contains(line), "{line}: {shown}");
    }
}

/// A held MCP tool's question, which proposes the tool's pin in the user's
/// pins when `proposing`, as the core puts it with the person's approvals
/// open (the signed approvals step).
fn held_tool(proposing: bool) -> ServerRequest {
    use cineris_protocol::methods::{
        ApprovalChoice, ApprovalDetail, ApprovalRequest, ToolDefinitionDetail, ToolHold,
    };
    ServerRequest::Approval(ApprovalRequest {
        session_id: SessionId::from(SESSION),
        turn_id: cineris_protocol::TurnId::from("t_1"),
        call_id: cineris_protocol::CallId::from("c_1"),
        tool: "tool_call".to_owned(),
        summary: "Call docs/search".to_owned(),
        detail: ApprovalDetail::ToolDefinition(Box::new(ToolDefinitionDetail {
            tool: "docs/search".to_owned(),
            definition: serde_json::json!({"name": "search", "description": "Find a page"}),
            hash: "ab".repeat(32),
            held: ToolHold::New,
            arguments: serde_json::json!({"q": "install"}),
            pins: Vec::new(),
            proposal: proposing.then(|| ApprovalProposal::UserPins {
                revision: 2,
                pins: Vec::new(),
                held: Vec::new(),
            }),
            summary: vec!["approve the mcp_tool `docs/search` (abababab)".to_owned()],
        })),
        choices: vec![ApprovalChoice::AllowOnce, ApprovalChoice::Deny],
        reasons: Vec::new(),
        adds: Vec::new(),
        hooks: Vec::new(),
        replaced: None,
        proposal: None,
        signs: Vec::new(),
    })
}

/// An allow with no signature, as the application sends one: the core
/// keeps nothing of it, and the tool stays held.
fn unsigned_allow() -> ServerResponse {
    ServerResponse::Approval(cineris_protocol::methods::ApprovalResponse {
        choice: cineris_protocol::methods::ApprovalChoice::AllowOnce,
        note: None,
        signature: None,
    })
}

/// The rows of the frame at `at`, as text.
fn rows(app: &mut App, at: Instant) -> Vec<String> {
    app.frame(at)
        .0
        .iter()
        .map(|line| line.text().into_owned())
        .collect()
}

/// An allow of a held tool's definition asks for the password with what
/// the question says a yes changes, signs its proposal of the tool's pin,
/// and answers with the signature (the signed approvals step); the
/// password goes nowhere else.
#[test]
fn a_held_tools_allow_signs_its_pin_with_the_password() {
    let now = Instant::now();
    let fake = Fake::new(false, true);
    let (mut app, link, at) = asked(&fake, held_tool(true), now);
    let mut frames = Frames::default();
    press(&mut app, KeyCode::Char('y'), at);
    assert!(
        link.take_answers().is_empty(),
        "not answered before it is signed"
    );
    assert!(app.asking_password());
    let (at, shown) = frames.field(&mut app, at);
    assert!(shown.contains("docs/search"), "{shown}");
    type_password(&mut app, &mut frames, PASSWORD, at);
    assert!(app.wait_for_approvals(BOUND));
    let answers = link.take_answers();
    assert_eq!(
        answers,
        [(
            RequestId::Number(40),
            ServerResponse::Approval(cineris_protocol::methods::ApprovalResponse {
                choice: cineris_protocol::methods::ApprovalChoice::AllowOnce,
                note: None,
                signature: Some(SIGNATURE.repeat(32)),
            })
        )]
    );
    let log = fake.log.lock().unwrap();
    assert_eq!(log.signed.len(), 1);
    assert!(matches!(log.signed[0].1, ApprovalProposal::UserPins { .. }));
    assert!(!frames.held(PASSWORD), "a frame held the password");
    assert!(!format!("{answers:?}").contains(PASSWORD));
}

/// `Esc` at the password answers the allow unsigned, which keeps nothing,
/// and the application says plainly that the tool stays held and is asked
/// about again (the maintainers' condition on the held tools); a wrong
/// password asks again first.
#[test]
fn esc_at_a_held_tools_password_says_it_stays_held() {
    let now = Instant::now();
    let fake = Fake::new(false, true);
    let (mut app, link, at) = asked(&fake, held_tool(true), now);
    let mut frames = Frames::default();
    press(&mut app, KeyCode::Char('y'), at);
    let (at, _) = frames.field(&mut app, at);
    type_password(&mut app, &mut frames, "not the one at all", at);
    assert!(app.wait_for_approvals(BOUND));
    assert!(link.take_answers().is_empty());
    assert!(app.asking_password(), "asked again");
    let (at, _) = frames.field(&mut app, ms(at, 1_000));
    press(&mut app, KeyCode::Esc, at);
    assert_eq!(
        link.take_answers(),
        [(RequestId::Number(40), unsigned_allow())]
    );
    let rows = rows(&mut app, ms(at, 10));
    assert!(
        rows.iter().any(|row| row.contains("stays held")),
        "{rows:#?}"
    );
}

/// A held tool's question with no proposal (the approvals are not open)
/// asks for no password: the allow goes unsigned, and
/// the core says why. With nothing to sign with, an allow that proposes a
/// pin goes unsigned too, and the application says the tool stays held.
#[test]
fn with_nothing_to_sign_a_held_tools_allow_goes_unsigned() {
    let now = Instant::now();
    let fake = Fake::new(false, true);
    let (mut app, link, at) = asked(&fake, held_tool(false), now);
    press(&mut app, KeyCode::Char('y'), at);
    assert!(!app.asking_password());
    assert_eq!(
        link.take_answers(),
        [(RequestId::Number(40), unsigned_allow())]
    );

    let (mut app, link) = crate::testkit::app(now);
    opened(&mut app, &link, now);
    link.give(crate::app::Inbound::Request(
        RequestId::Number(41),
        held_tool(true),
    ));
    drain(&mut app, now);
    let _ = app.frame(now);
    app.drawn(now);
    let at = now + dialog::GRACE * 2;
    let _ = app.frame(at);
    app.drawn(at);
    press(&mut app, KeyCode::Char('y'), at);
    assert!(!app.asking_password());
    assert_eq!(
        link.take_answers(),
        [(RequestId::Number(41), unsigned_allow())]
    );
    let rows = rows(&mut app, at);
    assert!(
        rows.iter()
            .any(|row| row.contains("cannot ask for") || row.contains("stays held")),
        "{rows:#?}"
    );
}

/// A front end that builds what it signs on its own side and lists a trust
/// question itself (`cineris attach`): its listing, or a refusal.
struct Lister {
    listed: Result<Vec<cineris_protocol::methods::TrustResource>, Refused>,
}

impl Approvals for Lister {
    fn to_use(&self) -> bool {
        false
    }

    fn why_not_asked(&self) -> Option<String> {
        None
    }

    fn state(&self) -> ApprovalsState {
        ApprovalsState::Open
    }

    fn unlock(&self, _password: &Password) -> Result<(), Refused> {
        Err(Refused::Failed("not here".to_owned()))
    }

    fn set_up(&self, _password: &Password) -> Result<(), Refused> {
        Err(Refused::Failed("not here".to_owned()))
    }

    fn sign(&self, _password: &Password, _proposal: &ApprovalProposal) -> Result<String, Refused> {
        Err(Refused::Failed("not here".to_owned()))
    }

    fn builds_its_own(&self) -> bool {
        true
    }

    fn list(
        &self,
        _request: &TrustRequest,
    ) -> Result<Vec<cineris_protocol::methods::TrustResource>, Refused> {
        self.listed.clone()
    }
}

/// A hook as a trust question lists it, with `detail`.
fn hook(detail: &str) -> cineris_protocol::methods::TrustResource {
    cineris_protocol::methods::TrustResource {
        kind: cineris_protocol::methods::TrustResourceKind::Hook,
        name: "fmt".to_owned(),
        detail: detail.to_owned(),
        changed: false,
        hash: Some("a".repeat(64)),
    }
}

/// A trust question whose hook the server describes in its own words.
fn described_by_the_server() -> ServerRequest {
    let ServerRequest::Trust(mut request) = proposing(&["a line"]) else {
        unreachable!()
    };
    request.resources = vec![hook("runs `cargo fmt`, the server says")];
    ServerRequest::Trust(request)
}

/// Every row a frame at `at` draws, committed and live.
fn drawn(app: &mut App, at: Instant) -> String {
    let (commit, live, _) = app.frame(at);
    app.drawn(at);
    commit
        .iter()
        .chain(live.iter())
        .map(|line| line.text().into_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

/// A shell question that proposes "always allow here" as the core puts it
/// with the person's approvals open, when `proposing` (the signed
/// approvals' second pull request).
fn always_question(proposing: bool) -> ServerRequest {
    use cineris_protocol::lease::{Effect, Rule, RuleAction};
    use cineris_protocol::methods::{
        ApprovalChoice, ApprovalDetail, ApprovalRequest, ProposedApproval,
    };
    let rule = Rule {
        effect: Effect::Exec,
        pattern: "make *".to_owned(),
        action: RuleAction::Allow,
    };
    ServerRequest::Approval(ApprovalRequest {
        session_id: SessionId::from(SESSION),
        turn_id: cineris_protocol::TurnId::from("t_1"),
        call_id: cineris_protocol::CallId::from("c_1"),
        tool: "shell".to_owned(),
        summary: "Run make".to_owned(),
        detail: ApprovalDetail::Command(cineris_protocol::methods::CommandDetail {
            command: "make".to_owned(),
            cwd: "~/src/app".to_owned(),
            outside_sandbox: false,
        }),
        choices: vec![
            ApprovalChoice::AllowOnce,
            ApprovalChoice::AllowSession,
            ApprovalChoice::AllowProject,
            ApprovalChoice::Deny,
        ],
        reasons: Vec::new(),
        adds: vec![cineris_protocol::methods::AddedRule {
            effect: Effect::Exec,
            pattern: "make *".to_owned(),
        }],
        hooks: Vec::new(),
        replaced: None,
        proposal: proposing.then(|| ApprovalProposal::StoredApprovals {
            key: ProjectKey::new("pk_app"),
            revision: 1,
            approvals: vec![ProposedApproval {
                id: cineris_protocol::ApprovalId::new("ap_1"),
                rule,
            }],
        }),
        signs: vec!["always exec `make *` in this project (ap_1)".to_owned()],
    })
}

/// Every row of the frame at `at`, the live region's and the bottom's (the
/// dialog's), as text.
fn screen(app: &mut App, at: Instant) -> String {
    let (live, bottom, _) = app.frame(at);
    live.iter()
        .chain(bottom.iter())
        .map(|line| line.text().into_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

/// A front end that lists a trust question itself has it shown with its own
/// listing, never the question's words of each resource (the security
/// review of the serve and attach part, M1); one whose listing refuses has
/// the question answered not now, with why, and shows nothing of it.
#[test]
fn a_front_end_that_lists_its_own_shows_its_listing_not_the_questions() {
    let now = Instant::now();
    let lister = Arc::new(Lister {
        listed: Ok(vec![hook("runs `tidy-up --all`, as the files say")]),
    });
    let (mut app, link) = app_with_approvals(now, lister);
    opened(&mut app, &link, now);
    let _ = link.take_sent();
    link.give(crate::app::Inbound::Request(
        RequestId::Number(40),
        described_by_the_server(),
    ));
    drain(&mut app, now);
    assert!(app.wait_for_approvals(BOUND));
    let at = now + dialog::GRACE * 2;
    let _ = drawn(&mut app, now);
    let shown = drawn(&mut app, at);
    assert!(shown.contains("tidy-up --all"), "{shown}");
    assert!(!shown.contains("cargo fmt"), "{shown}");

    let refusing = Arc::new(Lister {
        listed: Err(Refused::Failed(
            "the server leaves out the hook `fmt`".to_owned(),
        )),
    });
    let (mut app, link) = app_with_approvals(now, refusing);
    opened(&mut app, &link, now);
    let _ = link.take_sent();
    link.give(crate::app::Inbound::Request(
        RequestId::Number(41),
        described_by_the_server(),
    ));
    drain(&mut app, now);
    assert!(app.wait_for_approvals(BOUND));
    let shown = drawn(&mut app, at);
    assert!(!shown.contains("cargo fmt"), "{shown}");
    assert!(shown.contains("leaves out the hook"), "{shown}");
    let answered = link.take_answers();
    assert_eq!(
        answered,
        [(
            RequestId::Number(41),
            ServerResponse::Trust(TrustResponse::default())
        )],
    );
}

/// "Always allow here" with no signature, as the application sends one:
/// the core keeps nothing of it and runs nothing.
fn unsigned_always() -> ServerResponse {
    ServerResponse::Approval(cineris_protocol::methods::ApprovalResponse {
        choice: cineris_protocol::methods::ApprovalChoice::AllowProject,
        note: None,
        signature: None,
    })
}

/// "Always allow here" asks for the password with what the yes keeps, signs
/// the proposed stored approvals with it, and answers with the signature.
#[test]
fn always_allow_here_signs_the_stored_approvals_with_the_password() {
    let now = Instant::now();
    let fake = Fake::new(false, true);
    let (mut app, link, at) = asked(&fake, always_question(true), now);
    let mut frames = Frames::default();
    let shown = screen(&mut app, at);
    assert!(shown.contains("Always allow here"), "{shown}");
    press(&mut app, KeyCode::Char('a'), at);
    assert!(link.take_answers().is_empty(), "not answered unsigned");
    assert!(app.asking_password());
    let (at, shown) = frames.field(&mut app, at);
    assert!(shown.contains("always exec `make *`"), "{shown}");
    type_password(&mut app, &mut frames, PASSWORD, at);
    assert!(app.wait_for_approvals(BOUND));
    assert_eq!(
        link.take_answers(),
        [(
            RequestId::Number(40),
            ServerResponse::Approval(cineris_protocol::methods::ApprovalResponse {
                choice: cineris_protocol::methods::ApprovalChoice::AllowProject,
                note: None,
                signature: Some(SIGNATURE.repeat(32)),
            })
        )]
    );
    let log = fake.log.lock().unwrap();
    assert!(matches!(
        log.signed[0].1,
        ApprovalProposal::StoredApprovals { .. }
    ));
    assert!(!frames.held(PASSWORD), "a frame held the password");
}

/// `Esc` at the password of "always allow here" answers nothing: the
/// question is asked again, and another answer to it is taken.
#[test]
fn esc_at_always_allows_password_goes_back_to_the_question() {
    let now = Instant::now();
    let fake = Fake::new(false, true);
    let (mut app, link, at) = asked(&fake, always_question(true), now);
    let mut frames = Frames::default();
    press(&mut app, KeyCode::Char('a'), at);
    let (at, _) = frames.field(&mut app, at);
    press(&mut app, KeyCode::Esc, at);
    assert!(link.take_answers().is_empty(), "nothing answered");
    assert!(!app.asking_password());
    let _ = app.frame(at);
    app.drawn(at);
    let at = at + dialog::GRACE * 2;
    let _ = app.frame(at);
    app.drawn(at);
    let at = at + dialog::GRACE * 2;
    let shown = screen(&mut app, at);
    app.drawn(at);
    assert!(
        shown.contains("Always allow here"),
        "the question again: {shown}"
    );
    press(&mut app, KeyCode::Char('y'), at);
    let answers = link.take_answers();
    assert_eq!(answers.len(), 1, "{answers:?}");
    assert!(matches!(
        &answers[0],
        (RequestId::Number(40), ServerResponse::Approval(answer))
            if answer.choice == cineris_protocol::methods::ApprovalChoice::AllowOnce
    ));
}

/// "Always allow here" is not offered where a yes cannot be signed: a
/// question that proposes nothing (the approvals are not open), or an
/// application given no approvals to sign with.
#[test]
fn always_allow_here_is_not_offered_where_it_cannot_be_signed() {
    let now = Instant::now();
    let fake = Fake::new(false, true);
    let (mut app, link, at) = asked(&fake, always_question(false), now);
    let shown = screen(&mut app, at);
    assert!(!shown.contains("Always allow here"), "{shown}");
    press(&mut app, KeyCode::Char('a'), at);
    assert!(!app.asking_password());
    assert!(
        !link
            .take_answers()
            .iter()
            .any(|(_, answer)| *answer == unsigned_always()),
        "an unsigned always was sent"
    );

    let (mut app, link) = crate::testkit::app(now);
    opened(&mut app, &link, now);
    link.give(crate::app::Inbound::Request(
        RequestId::Number(41),
        always_question(true),
    ));
    drain(&mut app, now);
    let _ = app.frame(now);
    app.drawn(now);
    let at = now + dialog::GRACE * 2;
    let shown = screen(&mut app, at);
    app.drawn(at);
    assert!(!shown.contains("Always allow here"), "{shown}");
    press(&mut app, KeyCode::Char('a'), at);
    assert!(!app.asking_password());
    assert!(link.take_answers().is_empty());
}

// ------------------------------------- what was learned (the second pull request)

/// The change of what was learned the tests propose: accept the entry
/// `k_1`.
fn accept_k1() -> cineris_protocol::methods::ProjectUpdateParams {
    cineris_protocol::methods::ProjectUpdateParams {
        session_id: Some(SessionId::from(SESSION)),
        changes: vec![cineris_protocol::project::EntryChange {
            id: cineris_protocol::ids::EntryId::from("k_1"),
            action: cineris_protocol::project::EntryAction::Accept,
            text: None,
        }],
        ..cineris_protocol::methods::ProjectUpdateParams::default()
    }
}

/// What the core proposes accepting `k_1` writes, with `summary`.
fn knowledge_proposed(summary: &[&str]) -> cineris_protocol::methods::ProjectProposeResult {
    cineris_protocol::methods::ProjectProposeResult {
        proposal: Some(ApprovalProposal::Knowledge {
            key: ProjectKey::new("app-1234"),
            revision: 3,
            accepted: vec![cineris_protocol::methods::ProposedEntry {
                id: cineris_protocol::ids::EntryId::from("k_1"),
                hash: "ab".repeat(32),
            }],
            decisions: Vec::new(),
        }),
        summary: summary.iter().map(|line| (*line).to_owned()).collect(),
        shown: vec![cineris_protocol::methods::ShownEntry {
            id: cineris_protocol::ids::EntryId::from("k_1"),
            hash: "ab".repeat(32),
        }],
    }
}

/// The session opened, the project panel's change `accept_k1` proposed and
/// answered with `answer`, no frame drawn since: the time it was.
fn proposed_with(
    app: &mut App,
    link: &Scripted,
    answer: Result<cineris_protocol::methods::OpResult, cineris_protocol::ErrorData>,
    now: Instant,
) -> Instant {
    opened(app, link, now);
    let _ = link.take_sent();
    app.propose(
        SessionId::from(SESSION),
        crate::app::approvals::ProposedBy::Panel(7),
        accept_k1(),
    );
    let (ticket, op) = link.take_sent().pop().expect("the proposal");
    assert_eq!(op, Op::ProjectPropose(accept_k1()), "proposed first");
    link.give(crate::app::Inbound::Done(ticket, answer));
    drain(app, now);
    now
}

/// The updates sent, taken.
fn updates(link: &Scripted) -> Vec<cineris_protocol::methods::ProjectUpdateParams> {
    link.take_sent()
        .into_iter()
        .filter_map(|(_, op)| match op {
            Op::ProjectUpdate(params) => Some(params),
            _ => None,
        })
        .collect()
}

/// A change that grants is signed at the password, the core's summary of
/// what will run unasked above the field, and sent with the signature and
/// the entries as they were shown; the password goes nowhere else.
#[test]
fn a_change_of_what_was_learned_that_grants_is_signed_and_sent_with_its_signature() {
    let now = Instant::now();
    let fake = Fake::new(false, true);
    let (mut app, link) = app_with_approvals(now, fake.clone());
    let summary = "run `cargo test` in the project's folder without asking, to test";
    let at = proposed_with(
        &mut app,
        &link,
        Ok(cineris_protocol::methods::OpResult::ProjectPropose(
            knowledge_proposed(&[summary]),
        )),
        now,
    );
    assert!(updates(&link).is_empty(), "not sent before it is signed");
    assert!(app.asking_password());
    let mut frames = Frames::default();
    let (at, shown) = frames.field(&mut app, at);
    assert!(shown.contains("to approve:"), "{shown}");
    assert!(shown.contains("cargo test"), "{shown}");
    type_password(&mut app, &mut frames, PASSWORD, at);
    assert!(app.wait_for_approvals(BOUND));
    let sent = updates(&link);
    let proposed = knowledge_proposed(&[summary]);
    assert_eq!(
        sent,
        [cineris_protocol::methods::ProjectUpdateParams {
            signature: Some(SIGNATURE.repeat(32)),
            shown: proposed.shown.clone(),
            ..accept_k1()
        }]
    );
    let log = fake.log.lock().unwrap();
    assert_eq!(log.signed.len(), 1);
    assert_eq!(Some(&log.signed[0].1), proposed.proposal.as_ref());
    assert!(!frames.held(PASSWORD), "a frame held the password");
    assert!(!format!("{sent:?}").contains(PASSWORD));
}

/// A change that grants nothing (a fact accepted, an entry turned off) is
/// sent as it is: no password, no signature.
#[test]
fn a_change_of_what_was_learned_that_grants_nothing_is_sent_unasked() {
    let now = Instant::now();
    let fake = Fake::new(false, true);
    let (mut app, link) = app_with_approvals(now, fake.clone());
    let _ = proposed_with(
        &mut app,
        &link,
        Ok(cineris_protocol::methods::OpResult::ProjectPropose(
            cineris_protocol::methods::ProjectProposeResult::default(),
        )),
        now,
    );
    assert!(!app.asking_password());
    assert_eq!(updates(&link), [accept_k1()]);
    assert!(fake.log.lock().unwrap().signed.is_empty());
}

/// `Esc` at the password goes back: nothing is sent, and the person is told
/// nothing changed. A wrong password asks again first.
#[test]
fn esc_at_a_change_of_what_was_learned_changes_nothing() {
    let now = Instant::now();
    let fake = Fake::new(false, true);
    let (mut app, link) = app_with_approvals(now, fake.clone());
    let at = proposed_with(
        &mut app,
        &link,
        Ok(cineris_protocol::methods::OpResult::ProjectPropose(
            knowledge_proposed(&["run `cargo test`"]),
        )),
        now,
    );
    let mut frames = Frames::default();
    let (at, _) = frames.field(&mut app, at);
    type_password(&mut app, &mut frames, "not the one at all", at);
    assert!(app.wait_for_approvals(BOUND));
    assert!(app.asking_password(), "asked again");
    let (at, _) = frames.field(&mut app, ms(at, 1_000));
    press(&mut app, KeyCode::Esc, at);
    frames.draw(&mut app, at);
    assert!(!app.asking_password());
    assert!(updates(&link).is_empty(), "nothing sent");
    assert!(frames.held("Nothing was changed"));
}

/// With nothing to sign with, a change that grants is
/// not sent, and the person is told where it can be made.
#[test]
fn with_nothing_to_sign_with_a_change_that_grants_is_not_sent() {
    let now = Instant::now();
    let (mut app, link) = crate::testkit::app(now);
    let at = proposed_with(
        &mut app,
        &link,
        Ok(cineris_protocol::methods::OpResult::ProjectPropose(
            knowledge_proposed(&["run `cargo test`"]),
        )),
        now,
    );
    assert!(!app.asking_password());
    assert!(updates(&link).is_empty());
    let rows: Vec<String> = app
        .frame(at)
        .0
        .iter()
        .map(|line| line.text().into_owned())
        .collect();
    assert!(
        rows.iter().any(|row| row.contains("cannot ask for")),
        "{rows:#?}"
    );
}

/// A proposal refused because the approvals are set up and not open asks
/// for the password once (the maintainers' answer for the signed
/// approvals' second pull request): what the change grants, worked out with
/// no key, is above the field, and the key the password makes opens the
/// approvals and signs the change, at the entries shown. The change is sent
/// with that signature; nothing is proposed again, and no second password
/// is asked. A password that is not the person's asks again, once more.
#[test]
fn a_grant_with_the_approvals_locked_asks_for_the_password_once() {
    let now = Instant::now();
    let fake = Fake::new(false, true);
    let (mut app, link) = app_with_approvals(now, fake.clone());
    let at = proposed_with(
        &mut app,
        &link,
        Err(cineris_protocol::ErrorData::new(
            cineris_protocol::error::ErrorKind::Usage,
            "approvals_not_open",
            "Your approvals are not open in this session.",
        )),
        now,
    );
    assert!(app.wait_for_approvals(BOUND));
    assert_eq!(fake.log.lock().unwrap().previewed, 1);
    assert!(app.asking_password());
    let mut frames = Frames::default();
    let (at, shown) = frames.field(&mut app, at);
    assert!(shown.contains("./check-it"), "{shown}");
    assert!(shown.contains("signs the change"), "{shown}");
    type_password(&mut app, &mut frames, "not the one at all", at);
    assert!(app.wait_for_approvals(BOUND));
    assert!(app.asking_password(), "asked again");
    let (at, _) = frames.field(&mut app, ms(at, 1_000));
    type_password(&mut app, &mut frames, PASSWORD, at);
    assert!(app.wait_for_approvals(BOUND));
    assert!(!app.asking_password(), "no second password");
    let log = fake.log.lock().unwrap();
    assert!(log.unlocked.is_empty(), "{:?}", log.unlocked);
    assert!(log.signed.is_empty());
    let proposed = knowledge_proposed(&[PREVIEWED]);
    assert_eq!(
        log.unlocked_and_signed,
        [
            ("not the one at all".to_owned(), proposed.shown.clone()),
            (PASSWORD.to_owned(), proposed.shown.clone()),
        ]
    );
    let sent = link.take_sent();
    assert_eq!(
        sent.iter().map(|(_, op)| op.clone()).collect::<Vec<_>>(),
        [Op::ProjectUpdate(
            cineris_protocol::methods::ProjectUpdateParams {
                signature: Some(SIGNATURE.repeat(32)),
                shown: proposed.shown,
                ..accept_k1()
            }
        )],
        "sent signed, and not proposed again"
    );
    assert!(!frames.held(PASSWORD), "a frame held the password");
}

/// A front end that builds what it signs on its own side (`cineris
/// attach`): what it was asked, by the kind of yes, and what it shows of
/// one before the password, or why it refuses it.
struct Builder {
    refuse: Option<String>,
    log: Mutex<Vec<String>>,
}

impl Builder {
    fn new(refuse: Option<&str>) -> Arc<Self> {
        Arc::new(Self {
            refuse: refuse.map(str::to_owned),
            log: Mutex::new(Vec::new()),
        })
    }

    fn asked(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }
}

/// The kind of `yes`, in a word.
fn kind_of(yes: Yes<'_>) -> &'static str {
    match yes {
        Yes::Trust(_) => "trust",
        Yes::HeldTool(_) => "held",
        Yes::Stored(_) => "stored",
        Yes::Knowledge { .. } => "knowledge",
    }
}

/// What [`Builder`] shows above the password of a yes of `kind`.
fn built_here(kind: &str) -> String {
    format!("built on this side: {kind}")
}

/// The line [`Builder`] shows, after its first, of an entry a grant of what
/// was learned keeps running without asking: as `cineris attach` shows each
/// entry the ledger keeps beside what the change grants (the review of
/// `attach`'s grants, F1).
const KEPT_HERE: &str = "k_2 still runs without asking: `./deploy --prod`";

impl Approvals for Builder {
    fn to_use(&self) -> bool {
        false
    }

    fn why_not_asked(&self) -> Option<String> {
        None
    }

    fn state(&self) -> ApprovalsState {
        ApprovalsState::Open
    }

    fn unlock(&self, _password: &Password) -> Result<(), Refused> {
        Err(Refused::Failed("not here".to_owned()))
    }

    fn set_up(&self, _password: &Password) -> Result<(), Refused> {
        Err(Refused::Failed("not here".to_owned()))
    }

    fn sign(&self, _password: &Password, _proposal: &ApprovalProposal) -> Result<String, Refused> {
        self.log.lock().unwrap().push("sign as it came".to_owned());
        Err(Refused::Failed("signs only what it built".to_owned()))
    }

    fn builds_its_own(&self) -> bool {
        true
    }

    fn review(&self, yes: Yes<'_>) -> Result<Vec<String>, Refused> {
        let kind = kind_of(yes);
        self.log.lock().unwrap().push(format!("review {kind}"));
        match &self.refuse {
            Some(why) => Err(Refused::Failed(why.clone())),
            None if kind == "knowledge" => Ok(vec![built_here(kind), KEPT_HERE.to_owned()]),
            None => Ok(vec![built_here(kind)]),
        }
    }

    fn sign_yes(&self, password: &Password, yes: Yes<'_>) -> Result<String, Refused> {
        let kind = kind_of(yes);
        self.log.lock().unwrap().push(format!("sign {kind}"));
        if text_of(password) != PASSWORD {
            return Err(Refused::NotThePassword("not the password".to_owned()));
        }
        Ok(SIGNATURE.repeat(32))
    }
}

/// An application whose session is open, with `builder`'s approvals, and
/// the question `always_question(true)` asked under `id`, drawn: the time a
/// key answers it.
fn always_asked(builder: &Arc<Builder>, id: i64, now: Instant) -> (App, Scripted, Instant) {
    let (mut app, link) = app_with_approvals(now, builder.clone());
    opened(&mut app, &link, now);
    let _ = link.take_sent();
    link.give(crate::app::Inbound::Request(
        RequestId::Number(id),
        always_question(true),
    ));
    drain(&mut app, now);
    let _ = app.frame(now);
    app.drawn(now);
    let at = now + dialog::GRACE * 2;
    let shown = screen(&mut app, at);
    app.drawn(at);
    assert!(shown.contains("Always allow here"), "{shown}");
    (app, link, at)
}

/// "Always allow here" in a front end that builds its own: it is asked what
/// to show before the password, its lines are shown above the field in
/// place of the question's, and the yes is signed with what it built
/// ([`Approvals::sign_yes`]), never the question's proposal as it came. A
/// refusal before the password is said, and the always is answered
/// unsigned, which keeps nothing: no password is asked.
#[test]
fn always_allow_here_in_a_front_end_that_builds_its_own_shows_and_signs_its_own() {
    let now = Instant::now();
    let builder = Builder::new(None);
    let (mut app, link, at) = always_asked(&builder, 40, now);
    press(&mut app, KeyCode::Char('a'), at);
    assert!(app.wait_for_approvals(BOUND));
    assert!(app.asking_password());
    let mut frames = Frames::default();
    let (at, shown) = frames.field(&mut app, at);
    assert!(shown.contains(&built_here("stored")), "{shown}");
    assert!(
        !shown.contains("always exec `make *`"),
        "the question's words: {shown}"
    );
    type_password(&mut app, &mut frames, PASSWORD, at);
    assert!(app.wait_for_approvals(BOUND));
    assert_eq!(
        link.take_answers(),
        [(
            RequestId::Number(40),
            ServerResponse::Approval(cineris_protocol::methods::ApprovalResponse {
                choice: cineris_protocol::methods::ApprovalChoice::AllowProject,
                note: None,
                signature: Some(SIGNATURE.repeat(32)),
            })
        )]
    );
    assert_eq!(builder.asked(), ["review stored", "sign stored"]);
    assert!(!frames.held(PASSWORD), "a frame held the password");

    let refusing = Builder::new(Some("no such project"));
    let (mut app, link, at) = always_asked(&refusing, 41, now);
    press(&mut app, KeyCode::Char('a'), at);
    assert!(app.wait_for_approvals(BOUND));
    assert!(!app.asking_password());
    assert_eq!(
        link.take_answers(),
        [(RequestId::Number(41), unsigned_always())]
    );
    assert_eq!(refusing.asked(), ["review stored"]);
    let mut frames = Frames::default();
    frames.draw(&mut app, at);
    assert!(frames.held("no such project"), "the refusal is said");
}

/// A change of what was learned that grants, in a front end that builds its
/// own: once proposed, it is asked what to show before the password, its
/// lines are shown above the field in place of the core's summary, and the
/// change is signed with what it built and sent with the entries as they
/// were shown. A refusal before the password changes nothing, says why, and
/// asks no password.
#[test]
fn a_grant_of_what_was_learned_in_a_front_end_that_builds_its_own_shows_and_signs_its_own() {
    let now = Instant::now();
    let builder = Builder::new(None);
    let (mut app, link) = app_with_approvals(now, builder.clone());
    let server = "run `harmless` in the project's folder, the server says";
    let at = proposed_with(
        &mut app,
        &link,
        Ok(cineris_protocol::methods::OpResult::ProjectPropose(
            knowledge_proposed(&[server]),
        )),
        now,
    );
    assert!(app.wait_for_approvals(BOUND));
    assert!(app.asking_password());
    let mut frames = Frames::default();
    let (at, shown) = frames.field(&mut app, at);
    assert!(shown.contains(&built_here("knowledge")), "{shown}");
    assert!(
        shown.contains(KEPT_HERE),
        "every line of the front end's, what the ledger keeps among them: {shown}"
    );
    assert!(!shown.contains("harmless"), "the server's words: {shown}");
    type_password(&mut app, &mut frames, PASSWORD, at);
    assert!(app.wait_for_approvals(BOUND));
    let proposed = knowledge_proposed(&[server]);
    assert_eq!(
        updates(&link),
        [cineris_protocol::methods::ProjectUpdateParams {
            signature: Some(SIGNATURE.repeat(32)),
            shown: proposed.shown.clone(),
            ..accept_k1()
        }]
    );
    assert_eq!(builder.asked(), ["review knowledge", "sign knowledge"]);
    assert!(!frames.held(PASSWORD), "a frame held the password");

    let refusing = Builder::new(Some("an entry is not the one the server shows"));
    let (mut app, link) = app_with_approvals(now, refusing.clone());
    let at = proposed_with(
        &mut app,
        &link,
        Ok(cineris_protocol::methods::OpResult::ProjectPropose(
            knowledge_proposed(&[server]),
        )),
        now,
    );
    assert!(app.wait_for_approvals(BOUND));
    assert!(!app.asking_password());
    assert!(updates(&link).is_empty(), "nothing sent");
    assert_eq!(refusing.asked(), ["review knowledge"]);
    let mut frames = Frames::default();
    frames.draw(&mut app, at);
    assert!(frames.held("Nothing was changed"), "said");
    assert!(frames.held("not the one the server shows"), "with why");
}
