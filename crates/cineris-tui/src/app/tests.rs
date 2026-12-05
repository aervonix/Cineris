//! The application driven as the loop drives it, with a scripted link in
//! the core's place: what each key, event and result does, and what the
//! frames show.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use cineris_protocol::event::{
    Delta, Event, ItemCompleted, ItemDelta, ItemKind, ItemStarted, RequestResolved, Resolution,
    TextDelta, TurnCompleted, TurnOutcome, TurnStarted,
};
use cineris_protocol::item::{AssistantMessageItem, StopReason, UserMessageItem};
use cineris_protocol::jsonrpc::RequestId;
use cineris_protocol::lease::Level;
use cineris_protocol::message::Part;
use cineris_protocol::methods::{
    ApprovalChoice, ApprovalDetail, ApprovalResponse, CommandDetail, Disposition, Op, OpResult,
    ServerRequest, ServerResponse, SessionForkResult, SessionResult, TurnInterruptResult,
    TurnStartResult,
};
use cineris_protocol::model::{ModelInfo, ModelRole};
use cineris_protocol::session::{SandboxStatus, SessionSettings, SessionSummary};
use cineris_protocol::{
    CallId, ErrorData, ErrorKind, Item, ItemId, ModelId, ProviderId, SessionEvent, SessionId,
    Speed, Timestamp, TurnId,
};
use cineris_term::{Capabilities, Event as TermEvent, Line, Overrides, Platform};

use super::*;
use crate::keys::parse;
use crate::testing::{app_frame, assert_app_frame};
use crate::testkit::{
    SESSION, Scripted, WORKSPACE, app, app_opening, approval, ask, caps, drain, event, opened,
    opened_with, session, shown_dialog,
};

mod commands;
mod custom;
mod dialogs;
mod export;
mod files;
mod first_run;
mod measure;
mod output;
mod panels;
mod project;
mod prompts;
mod restyle;
mod rewind;
mod screen;
mod sessions;
mod trust_standing;
mod usage;

pub(crate) fn app_with(now: Instant, prompt: Option<&str>) -> (App, Scripted) {
    let open = Open::New {
        workspace: WORKSPACE.to_owned(),
        settings: SessionSettings::default(),
        ephemeral: false,
    };
    app_opening(now, prompt, open)
}

pub(crate) fn key(app: &mut App, binding: &str, at: Instant) {
    app.terminal(&TermEvent::Key(parse(binding).expect("a key")), at);
}

pub(crate) fn type_text(app: &mut App, text: &str, at: Instant) {
    for c in text.chars() {
        app.terminal(
            &TermEvent::Key(cineris_term::Key::plain(cineris_term::KeyCode::Char(c))),
            at,
        );
    }
}

pub(crate) fn text(lines: &[Line]) -> Vec<String> {
    lines
        .iter()
        .map(|line| line.text().trim_end().to_owned())
        .collect()
}

/// Every line the frames committed, and the live region now.
pub(crate) fn screen(app: &mut App, now: Instant, scrollback: &mut Vec<String>) -> Vec<String> {
    let (commit, live, _) = app.frame(now);
    scrollback.extend(text(&commit));
    text(&live)
}

fn turn_start(sent: &[(Ticket, Op)]) -> Vec<&cineris_protocol::methods::TurnStartParams> {
    sent.iter()
        .filter_map(|(_, op)| match op {
            Op::TurnStart(params) => Some(params),
            _ => None,
        })
        .collect()
}

/// A command that would run outside the sandbox, and may be allowed for
/// longer.
fn outside(call: &str) -> ServerRequest {
    let ServerRequest::Approval(mut request) = approval(call) else {
        unreachable!("an approval");
    };
    request.detail = ApprovalDetail::Command(CommandDetail {
        command: "cargo publish --dry-run".to_owned(),
        cwd: "/work/app".to_owned(),
        outside_sandbox: true,
    });
    request.choices.push(ApprovalChoice::AllowProject);
    ServerRequest::Approval(request)
}

/// The answers given so far, taken.
fn answers(link: &Scripted) -> Vec<ApprovalChoice> {
    std::mem::take(&mut link.script().answers)
        .into_iter()
        .map(|(_, response)| match response {
            ServerResponse::Approval(approval) => approval.choice,
            other => panic!("not an approval's answer: {other:?}"),
        })
        .collect()
}

#[test]
fn the_session_is_opened_after_the_first_frame_and_its_header_comes_first() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    assert!(
        link.take_sent().is_empty(),
        "nothing before the first frame"
    );
    let _ = app.frame(now);
    app.drawn(now);
    let sent = link.take_sent();
    let open = sent
        .iter()
        .find(|(_, op)| matches!(op, Op::SessionNew(_)))
        .map(|(ticket, _)| *ticket)
        .expect("the open");
    // A notice of the assembly arrives before the open's result: it is held,
    // so that the header is the first block.
    link.give(event(Event::Notice(cineris_protocol::event::Notice::Info(
        cineris_protocol::event::InfoNotice {
            message: "This project is not trusted.".to_owned(),
        },
    ))));
    drain(&mut app, now);
    link.give(Inbound::Done(
        open,
        Ok(OpResult::SessionNew(SessionResult {
            session: session().build(),
        })),
    ));
    drain(&mut app, now);
    let mut scrollback = Vec::new();
    let _ = screen(&mut app, now, &mut scrollback);
    let header = scrollback
        .iter()
        .position(|line| line.contains("Cineris"))
        .expect("the header");
    let notice = scrollback
        .iter()
        .position(|line| line.contains("not trusted"))
        .expect("the notice");
    assert!(header < notice, "{scrollback:#?}");
}

#[test]
fn a_prompt_before_the_session_is_open_is_held_and_sent_once_it_is() {
    let now = Instant::now();
    let (mut app, link) = app_with(now, Some("from the command line"));
    assert!(app.running(), "a prompt given is a turn on its way");
    type_text(&mut app, "and this", now);
    key(&mut app, "enter", now);
    assert!(turn_start(&link.script().sent).is_empty());
    opened(&mut app, &link, now);
    let sent = link.take_sent();
    let prompts = turn_start(&sent);
    assert_eq!(prompts.len(), 1, "one at a time: {sent:#?}");
    assert_eq!(prompts[0].input, vec![Part::text("from the command line")]);
    assert_eq!(prompts[0].delivery, None);
    let (ticket, _) = sent
        .iter()
        .find(|(_, op)| matches!(op, Op::TurnStart(_)))
        .expect("the prompt");
    link.give(Inbound::Done(
        *ticket,
        Ok(OpResult::TurnStart(TurnStartResult {
            turn_id: TurnId::from("t_1"),
            disposition: Disposition::Started,
        })),
    ));
    drain(&mut app, now);
    // The second came while the first was on its way: it waits for it.
    let sent = link.take_sent();
    let prompts = turn_start(&sent);
    assert_eq!(prompts.len(), 1, "{sent:#?}");
    assert_eq!(prompts[0].input, vec![Part::text("and this")]);
    assert_eq!(
        prompts[0].delivery,
        Some(cineris_protocol::item::Delivery::Queue)
    );
}

#[test]
fn enter_sends_a_prompt_and_then_steers_and_tab_queues() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    type_text(&mut app, "fix the build", now);
    key(&mut app, "enter", now);
    assert!(app.running(), "running from the moment it is sent");
    type_text(&mut app, "also clippy", now);
    key(&mut app, "enter", now);
    type_text(&mut app, "then docs", now);
    key(&mut app, "tab", now);
    key(&mut app, "enter", now);
    let sent = link.take_sent();
    let prompts = turn_start(&sent);
    let deliveries: Vec<_> = prompts.iter().map(|p| p.delivery.clone()).collect();
    assert_eq!(
        deliveries,
        [
            None,
            Some(cineris_protocol::item::Delivery::Steer),
            Some(cineris_protocol::item::Delivery::Queue),
        ]
    );
}

#[test]
fn esc_right_after_enter_interrupts_and_a_second_within_two_seconds_stops_now() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    type_text(&mut app, "go", now);
    key(&mut app, "enter", now);
    key(&mut app, "esc", now);
    key(&mut app, "ctrl+c", now + Duration::from_millis(1500));
    key(&mut app, "esc", now + Duration::from_millis(5000));
    let interrupts: Vec<bool> = link
        .take_sent()
        .into_iter()
        .filter_map(|(_, op)| match op {
            Op::TurnInterrupt(params) => Some(params.now),
            _ => None,
        })
        .collect();
    assert_eq!(interrupts, [false, true, false]);
}

#[test]
fn a_refused_prompt_comes_back_into_the_editor_and_says_why() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    type_text(&mut app, "keep me", now);
    key(&mut app, "enter", now);
    let (ticket, _) = link.take_sent().pop().expect("the prompt");
    link.give(Inbound::Done(
        ticket,
        Err(ErrorData::new(
            ErrorKind::Usage,
            "history_changing",
            "The session's history is being changed.",
        )),
    ));
    drain(&mut app, now);
    assert!(!app.running());
    assert_eq!(app.input().editor().expanded(), "keep me");
    let mut scrollback = Vec::new();
    let _ = screen(&mut app, now, &mut scrollback);
    assert!(
        scrollback.iter().any(|line| line.contains("send it again")),
        "{scrollback:#?}"
    );
}

#[test]
fn steering_that_was_never_delivered_comes_back_into_the_editor() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    type_text(&mut app, "go", now);
    key(&mut app, "enter", now);
    key(&mut app, "esc", now);
    let (ticket, _) = link.take_sent().pop().expect("the interrupt");
    link.give(Inbound::Done(
        ticket,
        Ok(OpResult::TurnInterrupt(TurnInterruptResult {
            interrupted: true,
            undelivered: vec![vec![Part::text("the steer")]],
            undelivered_commands: Vec::new(),
        })),
    ));
    drain(&mut app, now);
    assert_eq!(app.input().editor().expanded(), "the steer");
}

#[test]
fn a_dialog_that_appears_while_the_person_types_takes_keys_only_after_a_grace() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    link.give(Inbound::Request(RequestId::Number(7), approval("c_1")));
    drain(&mut app, now);
    // Typed before the dialog was drawn: the editor's.
    type_text(&mut app, "y", now);
    let _ = app.frame(now);
    app.drawn(now);
    // Typed in the grace after it: still the editor's.
    type_text(&mut app, "yes", now + Duration::from_millis(100));
    assert!(
        link.script().answers.is_empty(),
        "typing answered the dialog"
    );
    assert_eq!(app.input().editor().expanded(), "yyes");
    // Typing reached the editor while the dialog was up: its answers wait
    // for a second with no input. A paste is input too, and never answers.
    app.terminal(&TermEvent::Paste("y".to_owned()), now + dialog::GRACE * 2);
    assert!(link.script().answers.is_empty());
    let ready = app.deadline().expect("the answers are due");
    assert_eq!(ready, now + dialog::GRACE * 2 + dialog::QUIET);
    let _ = app.frame(ready);
    app.drawn(ready);
    // Once they are drawn, a key answers.
    key(&mut app, "y", ready + dialog::GRACE);
    let answers = std::mem::take(&mut link.script().answers);
    assert_eq!(
        answers,
        [(
            RequestId::Number(7),
            ServerResponse::Approval(ApprovalResponse {
                choice: ApprovalChoice::AllowOnce,
                note: None,
                signature: None,
            })
        )]
    );
}

/// Whether or not anyone was typing, a dialog takes no key in its grace,
/// and shows its answers only when they can be pressed: the loop is woken
/// for that.
#[test]
fn a_dialog_takes_keys_and_shows_its_answers_only_after_its_grace() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    link.give(Inbound::Request(RequestId::Number(8), approval("c_1")));
    drain(&mut app, now);
    assert_eq!(app.deadline(), None, "no grace before it is drawn");
    // The question, and no answers yet.
    assert_app_frame("app-approval-in-its-grace", &mut app, now, 100, 40);
    app.drawn(now);
    assert_eq!(app.deadline(), Some(now + dialog::GRACE));
    key(&mut app, "y", now + dialog::GRACE / 2);
    assert!(answers(&link).is_empty(), "a key in the grace answered");
    // The key reached the editor: the answers wait for a second with none,
    // and are drawn only then.
    let end = now + dialog::GRACE / 2 + dialog::QUIET;
    assert_eq!(app.deadline(), Some(end));
    let rows = text(&app.frame(end - Duration::from_millis(1)).1);
    assert!(
        !rows.iter().any(|row| row.contains("Allow once")),
        "{rows:#?}"
    );
    assert_app_frame("app-approval-answers-drawn", &mut app, end, 100, 40);
    assert_eq!(app.deadline(), None, "nothing more to wake for");
    // After a pause since the key before, a key answers.
    key(&mut app, "y", end + dialog::GRACE);
    assert_eq!(answers(&link), [ApprovalChoice::AllowOnce]);
}

#[test]
fn typing_that_goes_on_past_the_grace_never_answers_a_dialog() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    ask(&mut app, &link, 9, approval("c_1"), now);
    // A key every 100 ms for a second, each frame drawn: the grace ends,
    // and the answers are drawn, in the middle of it.
    let mut at = now;
    for _ in 0..10 {
        at += Duration::from_millis(100);
        key(&mut app, "y", at);
        let _ = app.frame(at);
    }
    assert!(answers(&link).is_empty());
    assert_eq!(app.input().editor().expanded(), "yyyyyyyyyy");
    // A second with no input after the last key: the answers, and a key.
    let ready = at + dialog::QUIET;
    assert_eq!(app.deadline(), Some(ready));
    let _ = app.frame(ready);
    key(&mut app, "n", ready + dialog::GRACE);
    assert_eq!(answers(&link), [ApprovalChoice::Deny]);
}

/// In a session whose commands are confined, a command outside the sandbox
/// is a request to leave it: once, or not at all.
#[test]
fn leaving_a_confined_sessions_sandbox_offers_only_once_and_deny() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    let confined = session().sandbox(SandboxStatus::Enforcing).build();
    opened_with(&mut app, &link, now, confined);
    ask(&mut app, &link, 10, outside("c_1"), now);
    let at = now + dialog::GRACE;
    // Once and deny are offered, and nothing that would allow it for longer.
    assert_app_frame(
        "app-approval-outside-a-confined-sandbox",
        &mut app,
        at,
        100,
        40,
    );
    key(&mut app, "s", at);
    key(&mut app, "a", at + dialog::GRACE);
    key(&mut app, "e", at + dialog::GRACE * 2);
    assert!(answers(&link).is_empty());
    // Answers it does not offer type into the editor: it waits a quiet
    // second again.
    assert_eq!(app.input().editor().expanded(), "sae");
    let at = ready_again(&mut app);
    key(&mut app, "y", at);
    assert_eq!(answers(&link), [ApprovalChoice::AllowOnce]);
}

/// With the sandbox off every command runs outside it: that is asked as
/// any other call is.
#[test]
fn a_command_in_a_session_with_the_sandbox_off_may_be_allowed_for_longer() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    ask(&mut app, &link, 11, outside("c_1"), now);
    let at = now + dialog::GRACE;
    assert_app_frame("app-approval-sandbox-off", &mut app, at, 100, 40);
    key(&mut app, "s", at);
    assert_eq!(answers(&link), [ApprovalChoice::AllowSession]);
}

/// A dialog taller than the window gives way in its detail: its question
/// stays at the top, the rest is said, and only this call can be allowed.
#[test]
fn a_dialog_taller_than_the_window_keeps_its_question_and_offers_only_this_call() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    app.resize(99, 20);
    let ServerRequest::Approval(mut request) = approval("c_1") else {
        unreachable!("an approval");
    };
    let script: Vec<String> = (1..=80).map(|line| format!("echo {line}")).collect();
    // Reasons enough that the dialog drawn at its first size is too tall.
    request.reasons.extend(
        [
            "It runs a script.",
            "The script is long.",
            "It was not seen before.",
        ]
        .map(str::to_owned),
    );
    request.detail = ApprovalDetail::Command(CommandDetail {
        command: script.join("\n"),
        cwd: "/work/app".to_owned(),
        outside_sandbox: false,
    });
    ask(&mut app, &link, 12, ServerRequest::Approval(request), now);
    let at = now + dialog::GRACE;
    let rows = text(&app.frame(at).1);
    assert!(rows.len() <= 20, "{} rows:\n{rows:#?}", rows.len());
    assert!(
        rows.iter().any(|row| row.contains("? Run cargo build?")),
        "{rows:#?}"
    );
    assert!(
        rows.iter()
            .any(|row| row.contains("more lines are not shown")),
        "{rows:#?}"
    );
    assert!(
        rows.iter().any(|row| row.contains("y Allow once")),
        "{rows:#?}"
    );
    assert!(
        !rows.iter().any(|row| row.contains("Allow this session")),
        "{rows:#?}"
    );
    key(&mut app, "s", at);
    assert!(answers(&link).is_empty());
    let at = ready_again(&mut app);
    key(&mut app, "y", at);
    assert_eq!(answers(&link), [ApprovalChoice::AllowOnce]);
}

/// `Ctrl+O` in an approval shows the request whole in the viewer: every line
/// of a command the dialog had to cut. `Esc` returns to the dialog, still
/// waiting for its answer; a request settled elsewhere closes the viewer.
#[test]
fn ctrl_o_shows_the_request_whole_and_esc_returns_to_its_dialog() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    app.resize(99, 20);
    let ServerRequest::Approval(mut request) = approval("c_1") else {
        unreachable!("an approval");
    };
    let script: Vec<String> = (1..=80).map(|line| format!("echo {line}")).collect();
    request.detail = ApprovalDetail::Command(CommandDetail {
        command: script.join("\n"),
        cwd: "/work/app".to_owned(),
        outside_sandbox: false,
    });
    ask(&mut app, &link, 12, ServerRequest::Approval(request), now);
    let at = now + dialog::GRACE;
    let rows = text(&app.frame(at).1);
    assert!(
        rows.iter().any(|row| row.contains("ctrl+o shows it whole")),
        "the hint row says so: {rows:#?}"
    );
    assert!(
        !rows.iter().any(|row| row.contains("echo 80")),
        "cut in the dialog"
    );

    key(&mut app, "ctrl+o", at + dialog::GRACE);
    assert!(app.viewing());
    let rows = text(&app.viewer_frame(200, 99, at));
    for line in ["echo 1", "echo 40", "echo 80"] {
        assert!(
            rows.iter().any(|row| row.trim_start() == line),
            "{line} is not shown whole: {rows:#?}"
        );
    }
    assert!(rows.iter().any(|row| row.contains("? Run cargo build?")));
    key(&mut app, "esc", at + dialog::GRACE * 2);
    assert!(!app.viewing());
    assert!(answers(&link).is_empty(), "returning answered nothing");
    let rows = text(&app.frame(at + dialog::GRACE * 2).1);
    app.drawn(at + dialog::GRACE * 2);
    assert!(rows.iter().any(|row| row.contains("? Run cargo build?")));

    // Shown whole again, then settled elsewhere: the viewer closes with it.
    key(&mut app, "ctrl+o", at + dialog::GRACE * 4);
    assert!(app.viewing());
    link.give(event(Event::RequestResolved(RequestResolved {
        request_id: RequestId::Number(12),
        resolution: Resolution::Cancelled,
    })));
    drain(&mut app, at + dialog::GRACE * 4);
    assert!(!app.viewing());
}

/// A dialog that comes while the viewer is open is not shown until the
/// viewer closes: its grace begins with the inline frame that draws it,
/// nothing is due while the viewer is open (the loop sleeps), and a key typed
/// just after the viewer closes is typing, not an answer (the review of the
/// second pull request).
#[test]
fn a_dialog_that_comes_under_the_viewer_waits_for_the_inline_screen() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    key(&mut app, "ctrl+o", now);
    assert!(app.viewing());
    link.give(Inbound::Request(RequestId::Number(30), approval("c_1")));
    drain(&mut app, now);
    // The viewer is drawn, for long past the grace.
    for step in 0..10 {
        let at = now + dialog::GRACE * step;
        let _ = app.viewer_frame(30, 80, at);
        app.drawn(at);
        assert_eq!(app.deadline(), None, "nothing is due under the viewer");
    }
    let closed = now + dialog::GRACE * 10;
    key(&mut app, "esc", closed);
    assert!(!app.viewing());
    let rows = text(&app.frame(closed).1);
    app.drawn(closed);
    assert!(
        rows.iter().any(|row| row.contains("? Run cargo build?")),
        "{rows:#?}"
    );
    assert!(
        !rows.iter().any(|row| row.contains("y Allow once")),
        "the answers wait for the grace: {rows:#?}"
    );
    // Typing that goes on just after: no answer.
    key(&mut app, "a", closed + dialog::GRACE / 6);
    key(&mut app, "y", closed + dialog::GRACE / 3);
    assert!(
        answers(&link).is_empty(),
        "a key typed as the viewer closed answered"
    );
    // A second after that typing, the answers, and a key answers.
    let later = closed + dialog::GRACE / 3 + dialog::QUIET;
    let _ = app.frame(later);
    key(&mut app, "y", later + dialog::GRACE * 2);
    assert_eq!(answers(&link), [ApprovalChoice::AllowOnce]);
}

/// A viewer opened over a dialog whose grace had begun (`/view` typed
/// during it, which goes to the editor) leaves nothing due while it is
/// open: the loop sleeps instead of drawing the full screen again and again.
#[test]
fn a_viewer_opened_over_a_dialog_in_its_grace_leaves_nothing_due() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    link.give(Inbound::Request(RequestId::Number(34), approval("c_1")));
    drain(&mut app, now);
    let _ = app.frame(now);
    app.drawn(now);
    assert!(app.deadline().is_some(), "the dialog's grace is under way");
    // Typed in one go, during the grace: the editor takes it.
    for c in "/view".chars() {
        app.terminal(
            &TermEvent::Key(cineris_term::Key::plain(cineris_term::KeyCode::Char(c))),
            now,
        );
    }
    key(&mut app, "enter", now);
    key(&mut app, "enter", now);
    assert!(app.viewing(), "the viewer did not open");
    let past = now + dialog::GRACE * 4;
    let _ = app.viewer_frame(30, 80, past);
    app.drawn(past);
    assert_eq!(app.deadline(), None, "a deadline under the viewer");
    let _ = link;
}

/// Back from the viewer the dialog starts its grace again: `Ctrl+O` on an
/// approval, `Esc` back, and `y` typed at once does not answer it.
#[test]
fn a_key_straight_after_the_viewer_closes_does_not_answer() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    let at = shown_dialog(&mut app, &link, 35, now);
    key(&mut app, "ctrl+o", at + dialog::GRACE);
    assert!(app.viewing());
    let closed = at + dialog::GRACE * 4;
    key(&mut app, "esc", closed);
    assert!(!app.viewing());
    key(&mut app, "y", closed + dialog::GRACE / 6);
    assert!(
        answers(&link).is_empty(),
        "a key straight after the viewer answered"
    );
    let _ = app.frame(closed + dialog::GRACE / 6);
    app.drawn(closed + dialog::GRACE / 6);
    // It reached the editor: a second later the answers are drawn again,
    // and a key answers.
    let ready = closed + dialog::GRACE / 6 + dialog::QUIET;
    assert_eq!(app.deadline(), Some(ready));
    let _ = app.frame(ready);
    key(&mut app, "y", ready + dialog::GRACE);
    assert_eq!(answers(&link), [ApprovalChoice::AllowOnce]);
}

/// An approval of a call whose arguments a hook replaced (step 28): the
/// application's dialog says which hook changed it and shows both sets of
/// arguments, and offers what the request offers, "allow once" and
/// "deny"; `y` allows it once.
#[test]
fn an_approval_a_hook_changed_shows_both_sets_of_arguments() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    let ServerRequest::Approval(mut request) = approval("c_1") else {
        unreachable!("an approval");
    };
    request.summary = "Run cargo test --offline".to_owned();
    request.detail = ApprovalDetail::Command(CommandDetail {
        command: "cargo test --offline".to_owned(),
        cwd: "/work/app".to_owned(),
        outside_sandbox: false,
    });
    request.choices = vec![ApprovalChoice::AllowOnce, ApprovalChoice::Deny];
    let replaced = cineris_protocol::item::ReplacedArguments {
        hook: "offline".to_owned(),
        arguments: serde_json::json!({"command": "cargo test --offline"}),
        original: Some(serde_json::json!({"command": "cargo test"})),
        reason: None,
    };
    request.reasons.push(replaced.reason_line());
    request.replaced = Some(Box::new(replaced));
    ask(&mut app, &link, 12, ServerRequest::Approval(request), now);
    let at = app.deadline().map_or(now + dialog::GRACE * 2, |due| {
        due.max(now + dialog::GRACE * 2)
    });
    let rows = text(&app.frame(at).1);
    let all = rows.join("\n");
    assert_eq!(
        all.matches("The hook `offline` changed").count(),
        1,
        "{all}"
    );
    assert!(all.contains(r#"{"command":"cargo test"}"#), "{all}");
    assert!(
        all.contains(r#"{"command":"cargo test --offline"}"#),
        "{all}"
    );
    assert!(!all.contains("Allow this session"), "{all}");
    key(&mut app, "y", at);
    assert_eq!(answers(&link), [ApprovalChoice::AllowOnce]);
}

/// A prompt a hook refused (step 28) comes back into the editor, and the
/// transcript says which hook refused it and why.
#[test]
fn a_prompt_a_hook_refused_comes_back_into_the_editor_with_why() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    link.give(event(Event::TurnStarted(TurnStarted {})));
    link.give(event(Event::Notice(
        cineris_protocol::event::Notice::PromptReturned(
            cineris_protocol::event::PromptReturnedNotice {
                message: "A hook refused the prompt.".to_owned(),
                parts: vec![
                    Part::text("use the key sk-123"),
                    Part::Image(cineris_protocol::message::ImagePart {
                        media_type: "image/png".to_owned(),
                        data: Some("iVBORw0KGgo=".to_owned()),
                        artifact: None,
                    }),
                ],
                delivery: None,
                hooks: vec![cineris_protocol::item::HookReason {
                    hook: "no-keys".to_owned(),
                    reason: Some("it names a key".to_owned()),
                }],
                command: None,
                ticket: None,
            },
        ),
    )));
    // The turn the prompt would have started ends `denied`, with the same
    // refusal as its error: said once, by the notice.
    link.give(event(Event::TurnCompleted(TurnCompleted {
        outcome: TurnOutcome::Denied,
        stop_reason: None,
        error: Some(ErrorData::new(
            ErrorKind::Permission,
            cineris_protocol::error::code::PROMPT_DENIED,
            "A hook refused the prompt, which was not sent to the model (`no-keys`: it names a \
             key).",
        )),
        usage: Default::default(),
        verification: None,
        duration_ms: None,
    })));
    drain(&mut app, now);
    assert_eq!(app.input().editor().expanded(), "use the key sk-123");
    let mut scrollback = Vec::new();
    let live = screen(&mut app, now, &mut scrollback);
    // The notice wraps: its words, one space between each.
    let all = [scrollback, live].concat().join("\n");
    let words = all.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        words.contains(
            "A hook refused the prompt, which was not sent (no-keys: it names a key). It is back \
             in the editor. 1 of its parts that are not text (an image) could not be put back."
        ),
        "{all}"
    );
    assert_eq!(
        words.matches("refused the prompt").count(),
        1,
        "said once: {all}"
    );
    // With an item being edited, the text waits in the draft the edit set
    // aside (`Input::give_back_to_draft`), and the notice says so; a notice
    // with no text (another client's prompt) says nothing of the editor.
    let returned = cineris_protocol::event::PromptReturnedNotice {
        message: "A hook refused the prompt.".to_owned(),
        parts: Vec::new(),
        delivery: None,
        hooks: Vec::new(),
        command: None,
        ticket: None,
    };
    assert!(
        state::returned_text(&returned, state::Back::Draft, 0).ends_with(
            "It is back in the prompt you were writing, which comes back when the item edit ends."
        )
    );
    assert_eq!(
        state::returned_text(&returned, state::Back::Nowhere, 0),
        "A hook refused the prompt."
    );
}

/// After input that reached the editor while a dialog was up (a key it does
/// not offer types into it): the frame the loop draws when the dialog is
/// ready again, and a moment later, when a key answers it.
fn ready_again(app: &mut App) -> Instant {
    let due = app.deadline().expect("the dialog is due to be ready again");
    let _ = app.frame(due);
    app.drawn(due);
    due + dialog::GRACE
}

#[test]
fn esc_denies_and_e_denies_with_a_note() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    let at = shown_dialog(&mut app, &link, 1, now);
    key(&mut app, "esc", at);
    let at = shown_dialog(&mut app, &link, 2, at);
    key(&mut app, "e", at);
    type_text(&mut app, "use make", at);
    key(&mut app, "enter", at);
    let answers = std::mem::take(&mut link.script().answers);
    assert_eq!(
        answers,
        [
            (
                RequestId::Number(1),
                ServerResponse::Approval(ApprovalResponse {
                    choice: ApprovalChoice::Deny,
                    note: None,
                    signature: None,
                })
            ),
            (
                RequestId::Number(2),
                ServerResponse::Approval(ApprovalResponse {
                    choice: ApprovalChoice::Deny,
                    note: Some("use make".to_owned()),
                    signature: None,
                })
            ),
        ]
    );
}

#[test]
fn a_choice_not_on_offer_is_not_taken() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    let at = shown_dialog(&mut app, &link, 3, now);
    // The request offers no "always allow here": `a` types into the editor.
    key(&mut app, "a", at);
    assert!(link.script().answers.is_empty());
    assert_eq!(app.input().editor().expanded(), "a");
    let at = ready_again(&mut app);
    key(&mut app, "s", at);
    assert_eq!(link.script().answers.len(), 1);
}

#[test]
fn a_request_settled_elsewhere_closes_its_dialog() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    let at = shown_dialog(&mut app, &link, 4, now);
    let (_, live, _) = app.frame(at);
    assert!(
        text(&live)
            .iter()
            .any(|line| line.contains("Run cargo build?"))
    );
    link.give(event(Event::RequestResolved(RequestResolved {
        request_id: RequestId::Number(4),
        resolution: Resolution::Cancelled,
    })));
    drain(&mut app, at);
    let (_, live, _) = app.frame(at);
    assert!(
        !text(&live)
            .iter()
            .any(|line| line.contains("Run cargo build?")),
        "{:#?}",
        text(&live)
    );
    // The dialog's keys are gone with it: `y` is typing again.
    key(&mut app, "y", at);
    assert!(link.script().answers.is_empty());
}

#[test]
fn a_turn_shows_the_message_the_answer_and_its_end() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    for inbound in [
        event(Event::TurnStarted(TurnStarted {})),
        event(Event::ItemCompleted(ItemCompleted {
            item: Item::UserMessage(UserMessageItem {
                id: ItemId::from("i_1"),
                parts: vec![Part::text("why does it fail?")],
                delivery: None,
                command: None,
                created_at: None,
            }),
        })),
        event(Event::ItemStarted(ItemStarted {
            item_id: ItemId::from("i_2"),
            kind: ItemKind::AssistantMessage,
            tool: None,
            call_id: None,
        })),
        event(Event::ItemDelta(ItemDelta {
            item_id: ItemId::from("i_2"),
            delta: Delta::Text(TextDelta {
                text: "It fails because the feature is off.\n".to_owned(),
            }),
        })),
        event(Event::ItemCompleted(ItemCompleted {
            item: Item::AssistantMessage(AssistantMessageItem {
                id: ItemId::from("i_2"),
                parts: vec![Part::text("It fails because the feature is off.\n")],
                stop_reason: Some(StopReason::End),
                raw_stop: None,
                stop_detail: None,
                truncated: false,
                origin: None,
                usage: None,
                error: None,
                created_at: None,
            }),
        })),
        event(Event::TurnCompleted(TurnCompleted {
            outcome: TurnOutcome::Completed,
            stop_reason: Some(StopReason::End),
            error: None,
            usage: Default::default(),
            verification: None,
            duration_ms: Some(1200),
        })),
    ] {
        link.give(inbound);
    }
    drain(&mut app, now);
    assert!(!app.running());
    let mut scrollback = Vec::new();
    let live = screen(&mut app, now, &mut scrollback);
    let all = scrollback.join("\n");
    assert!(all.contains("why does it fail?"), "{all}");
    assert!(
        all.contains("It fails because the feature is off."),
        "{all}"
    );
    assert!(
        live.iter().any(|line| line.contains("Describe a task")),
        "{live:#?}"
    );
    assert_eq!(app.last_answer(), "It fails because the feature is off.\n");
}

#[test]
fn a_failed_turn_says_what_went_wrong_and_what_to_do() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    link.give(event(Event::TurnStarted(TurnStarted {})));
    link.give(event(Event::TurnCompleted(TurnCompleted {
        outcome: TurnOutcome::Failed,
        stop_reason: None,
        error: Some(ErrorData::new(
            ErrorKind::Auth,
            "missing_key",
            "No key for anthropic.",
        )),
        usage: Default::default(),
        verification: None,
        duration_ms: None,
    })));
    drain(&mut app, now);
    let mut scrollback = Vec::new();
    let _ = screen(&mut app, now, &mut scrollback);
    let all = scrollback.join("\n");
    assert!(all.contains("No key for anthropic."), "{all}");
    assert!(all.contains("cineris auth login"), "{all}");
}

#[test]
fn the_hint_row_follows_the_turn() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    let (_, live, _) = app.frame(now);
    let hint = text(&live).last().cloned().unwrap_or_default();
    assert!(hint.contains("opus-5.5 high"), "{hint}");
    type_text(&mut app, "go", now);
    key(&mut app, "enter", now);
    let (_, live, _) = app.frame(now + Duration::from_secs(14));
    let hint = text(&live).last().cloned().unwrap_or_default();
    assert!(hint.contains("14s"), "{hint}");
    assert!(hint.contains("esc stops"), "{hint}");
    // The box says what typing does now.
    assert!(
        text(&live)
            .iter()
            .any(|line| line.contains("Type to steer this turn")),
        "{live:#?}"
    );
}

#[test]
fn quitting_with_ctrl_d_or_quit_or_twice_ctrl_c() {
    let now = Instant::now();
    for keys in [&["ctrl+d"][..], &["ctrl+c", "ctrl+c"]] {
        let (mut app, link) = app(now);
        opened(&mut app, &link, now);
        for binding in keys {
            assert!(app.exit().is_none());
            key(&mut app, binding, now);
        }
        assert_eq!(app.exit(), Some(&Exit::Quit), "{keys:?}");
    }
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    type_text(&mut app, "/quit", now);
    // `Enter` takes the menu's row first, then sends.
    key(&mut app, "enter", now);
    key(&mut app, "enter", now);
    assert_eq!(app.exit(), Some(&Exit::Quit));
    assert!(
        turn_start(&link.take_sent()).is_empty(),
        "/quit is no prompt"
    );
}

#[test]
fn the_core_going_away_ends_the_application() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    let gone = ErrorData::new(ErrorKind::Internal, "core_gone", "The core stopped.");
    link.give(Inbound::Gone(gone.clone()));
    drain(&mut app, now);
    assert_eq!(app.exit(), Some(&Exit::Gone(gone)));
}

#[test]
fn a_prompt_that_starts_with_a_slash_and_is_no_command_is_a_prompt() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    type_text(&mut app, "/usr/bin is missing", now);
    // The command menu opened on `/`; it is closed first.
    key(&mut app, "esc", now);
    key(&mut app, "enter", now);
    let sent = link.take_sent();
    let prompts = turn_start(&sent);
    assert_eq!(prompts.len(), 1, "{sent:#?}");
    assert_eq!(prompts[0].input, vec![Part::text("/usr/bin is missing")]);
}

#[test]
fn compact_sends_its_focus() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    type_text(&mut app, "/compact keep the lexer", now);
    key(&mut app, "esc", now);
    key(&mut app, "enter", now);
    let sent = link.take_sent();
    let focus = sent.iter().find_map(|(_, op)| match op {
        Op::SessionCompact(params) => Some(params.focus.clone()),
        _ => None,
    });
    assert_eq!(focus, Some(Some("keep the lexer".to_owned())));
}

#[test]
fn the_live_region_is_at_most_half_the_window() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    app.resize(99, 20);
    link.give(event(Event::ItemStarted(ItemStarted {
        item_id: ItemId::from("i_2"),
        kind: ItemKind::AssistantMessage,
        tool: None,
        call_id: None,
    })));
    // A table holds its rows live until it ends: a tall live region.
    let mut table = String::from("| a | b |\n|---|---|\n");
    for row in 0..30 {
        table.push_str(&format!("| {row} | x |\n"));
    }
    link.give(event(Event::ItemDelta(ItemDelta {
        item_id: ItemId::from("i_2"),
        delta: Delta::Text(TextDelta { text: table }),
    })));
    drain(&mut app, now);
    let (_, live, _) = app.frame(now);
    assert!(live.len() <= 10, "{} rows:\n{:#?}", live.len(), text(&live));
}

#[test]
fn turn_start_results_are_quiet_and_a_disposition_counts_as_a_turn() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    type_text(&mut app, "go", now);
    key(&mut app, "enter", now);
    let (ticket, _) = link.take_sent().pop().expect("the prompt");
    link.give(Inbound::Done(
        ticket,
        Ok(OpResult::TurnStart(TurnStartResult {
            turn_id: TurnId::from("t_1"),
            disposition: Disposition::Started,
        })),
    ));
    drain(&mut app, now);
    assert!(app.running());
}

#[test]
fn prompts_held_for_a_session_that_does_not_open_come_back_with_why() {
    let now = Instant::now();
    let (mut app, link) = app_with(now, Some("from the command line"));
    type_text(&mut app, "and this", now);
    key(&mut app, "enter", now);
    let _ = app.frame(now);
    app.drawn(now);
    let (ticket, _) = link
        .take_sent()
        .into_iter()
        .find(|(_, op)| matches!(op, Op::SessionNew(_)))
        .expect("the open");
    link.give(Inbound::Done(
        ticket,
        Err(ErrorData::new(
            ErrorKind::Config,
            "invalid_configuration",
            "The project's configuration is not valid.",
        )),
    ));
    drain(&mut app, now);
    assert!(!app.running(), "no spinner for a turn that never starts");
    assert_eq!(
        app.input().editor().expanded(),
        "from the command line\nand this"
    );
    // With no session and none on its way, a prompt is given back.
    key(&mut app, "enter", now);
    assert!(turn_start(&link.take_sent()).is_empty());
    assert_eq!(
        app.input().editor().expanded(),
        "from the command line\nand this"
    );
    let mut scrollback = Vec::new();
    let _ = screen(&mut app, now, &mut scrollback);
    let all = scrollback.join("\n");
    assert!(all.contains("configuration is not valid"), "{all}");
    assert!(all.contains("/new starts one"), "{all}");
}

#[test]
fn stopping_before_the_session_is_open_gives_the_held_prompts_back() {
    let now = Instant::now();
    let (mut app, link) = app_with(now, Some("from the command line"));
    key(&mut app, "esc", now);
    assert!(!app.running());
    assert_eq!(app.input().editor().expanded(), "from the command line");
    opened(&mut app, &link, now);
    assert!(turn_start(&link.take_sent()).is_empty(), "nothing is sent");
}

#[test]
fn new_closes_the_session_and_opens_another_in_the_workspace() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    let _ = link.take_sent();
    type_text(&mut app, "/new", now);
    key(&mut app, "enter", now);
    key(&mut app, "enter", now);
    let sent = link.take_sent();
    assert!(
        sent.iter().any(|(_, op)| matches!(
            op,
            Op::SessionClose(close) if close.session_id == SessionId::from(SESSION)
        )),
        "{sent:#?}"
    );
    let (ticket, workspace) = sent
        .iter()
        .find_map(|(ticket, op)| match op {
            Op::SessionNew(params) => Some((*ticket, params.workspace.clone())),
            _ => None,
        })
        .expect("a new session");
    assert_eq!(workspace, "/work/app");
    let next = session().id("s_next").build();
    link.give(Inbound::Done(
        ticket,
        Ok(OpResult::SessionNew(SessionResult { session: next })),
    ));
    drain(&mut app, now);
    assert_eq!(
        app.session().map(|session| session.session_id.clone()),
        Some(SessionId::from("s_next"))
    );
    // Not while a turn runs.
    type_text(&mut app, "go", now);
    key(&mut app, "enter", now);
    let _ = link.take_sent();
    type_text(&mut app, "/new", now);
    key(&mut app, "enter", now);
    key(&mut app, "enter", now);
    let sent = link.take_sent();
    assert!(
        !sent.iter().any(|(_, op)| matches!(op, Op::SessionNew(_))),
        "{sent:#?}"
    );
}

/// A session is forked from its log: it is opened, forked, and closed once
/// the fork is open.
#[test]
fn a_fork_opens_its_session_forks_it_and_closes_the_original() {
    let now = Instant::now();
    let original = SessionId::from("s_old");
    let (mut app, link) = app_opening(now, None, Open::Fork(original.clone()));
    let _ = app.frame(now);
    app.drawn(now);
    let sent = link.take_sent();
    let opened_first = sent
        .iter()
        .find_map(|(ticket, op)| match op {
            Op::SessionOpen(open) if open.session_id == original => Some(*ticket),
            _ => None,
        })
        .unwrap_or_else(|| panic!("the original is opened first: {sent:#?}"));
    let old = session().id(original.clone()).build();
    link.give(Inbound::Done(
        opened_first,
        Ok(OpResult::SessionOpen(SessionResult { session: old })),
    ));
    drain(&mut app, now);
    assert!(app.session().is_none(), "the original is not the session");
    let sent = link.take_sent();
    let fork = sent
        .iter()
        .find_map(|(ticket, op)| match op {
            Op::SessionFork(fork) if fork.session_id == original => Some(*ticket),
            _ => None,
        })
        .unwrap_or_else(|| panic!("the fork follows: {sent:#?}"));
    link.give(Inbound::Done(
        fork,
        Ok(OpResult::SessionFork(SessionForkResult {
            session: session().build(),
            before: None,
        })),
    ));
    drain(&mut app, now);
    assert_eq!(
        app.session().map(|session| session.session_id.clone()),
        Some(SessionId::from(SESSION))
    );
    let sent = link.take_sent();
    assert!(
        sent.iter().any(|(_, op)| matches!(
            op,
            Op::SessionClose(close) if close.session_id == original
        )),
        "{sent:#?}"
    );
}

#[test]
fn a_continue_whose_list_fails_says_why() {
    let now = Instant::now();
    let open = Open::Continue {
        workspace: "/work/app".to_owned(),
        settings: SessionSettings::default(),
        ephemeral: false,
    };
    let (mut app, link) = app_opening(now, Some("go on"), open);
    let _ = app.frame(now);
    app.drawn(now);
    let (ticket, _) = link
        .take_sent()
        .into_iter()
        .find(|(_, op)| matches!(op, Op::SessionList(_)))
        .expect("the list");
    link.give(Inbound::Done(
        ticket,
        Err(ErrorData::new(
            ErrorKind::Internal,
            "store_unreadable",
            "The session store cannot be read.",
        )),
    ));
    drain(&mut app, now);
    assert!(!app.running());
    assert_eq!(app.input().editor().expanded(), "go on");
    let mut scrollback = Vec::new();
    let _ = screen(&mut app, now, &mut scrollback);
    let all = scrollback.join("\n");
    assert!(all.contains("session store cannot be read"), "{all}");
}

/// A command of 09-tui that this build does not have is said to be
/// missing: it is no prompt for the model.
#[test]
fn a_command_not_in_this_build_is_said_and_not_sent() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    let _ = link.take_sent();
    type_text(&mut app, "/lease 3", now);
    key(&mut app, "esc", now);
    key(&mut app, "enter", now);
    assert!(turn_start(&link.take_sent()).is_empty());
    assert_eq!(app.input().editor().expanded(), "/lease 3");
    let mut scrollback = Vec::new();
    let _ = screen(&mut app, now, &mut scrollback);
    assert!(
        scrollback
            .iter()
            .any(|line| line.contains("/lease is not in this build yet")),
        "{scrollback:#?}"
    );
}

/// Each wait of a [`Played`] terminal: its timeout, and how many bytes had
/// been written before it.
type Waits = Arc<Mutex<Vec<(Option<Duration>, usize)>>>;

/// A terminal for the loop's tests: it plays back steps on a clock of its
/// own, which a wait that times out moves on by the wait's length, so that
/// the loop's waits are tested without waiting.
/// What the played terminal writes where the program stopped.
const SUSPENDED: &[u8] = b"<suspended>";

struct Played {
    steps: std::collections::VecDeque<(cineris_term::Ready, Vec<u8>)>,
    written: Arc<Mutex<Vec<u8>>>,
    waits: Waits,
    base: Instant,
    elapsed: Duration,
}

impl cineris_term::Device for Played {
    fn size(&self) -> std::io::Result<(u16, u16)> {
        Ok((100, 30))
    }
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.written
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(())
    }
    fn wait(
        &mut self,
        timeout: Option<Duration>,
        into: &mut Vec<u8>,
    ) -> std::io::Result<cineris_term::Ready> {
        let written = self
            .written
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len();
        self.waits
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((timeout, written));
        let Some((ready, bytes)) = self.steps.pop_front() else {
            return Err(std::io::Error::other("the script has ended"));
        };
        // A wait with no limit that "times out" stands for a pause of a
        // second: the person stopped typing.
        self.elapsed += match ready {
            cineris_term::Ready::Timeout => timeout.unwrap_or(Duration::from_secs(1)),
            _ => Duration::from_millis(1),
        };
        into.extend_from_slice(&bytes);
        Ok(ready)
    }
    fn waker(&self) -> cineris_term::Waker {
        cineris_term::Waker::new(|| {})
    }
    /// Marks where the program stopped, in what it wrote.
    fn suspend(&mut self) {
        self.written
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(SUSPENDED);
    }
    fn leave(&mut self) {}
    fn now(&self) -> Instant {
        self.base + self.elapsed
    }
}

/// The loop itself: woken by the core, it draws a dialog without its
/// answers, sleeps exactly to the end of the grace, draws them, waits with
/// no timer while idle, and stops reading once the application ends.
#[test]
fn the_loop_wakes_for_a_dialogs_answers_and_sleeps_while_idle() {
    use cineris_term::Ready;
    let base = Instant::now();
    let (mut app, link) = app(base);
    // The open is the first thing sent: its result, then a request.
    link.give(Inbound::Done(
        Ticket(1),
        Ok(OpResult::SessionNew(SessionResult {
            session: session().build(),
        })),
    ));
    link.give(Inbound::Request(RequestId::Number(7), approval("c_1")));
    let written = Arc::new(Mutex::new(Vec::new()));
    let waits = Arc::new(Mutex::new(Vec::new()));
    let device = Played {
        steps: [
            // The core's waker.
            (Ready::Woken, Vec::new()),
            // The grace's end.
            (Ready::Timeout, Vec::new()),
            (Ready::Input, b"y".to_vec()),
            (Ready::Timeout, Vec::new()),
            // Ctrl+D quits; what follows it is never read.
            (Ready::Input, b"\x04".to_vec()),
            (Ready::Input, b"left for the shell".to_vec()),
        ]
        .into_iter()
        .collect(),
        written: Arc::clone(&written),
        waits: Arc::clone(&waits),
        base,
        elapsed: Duration::ZERO,
    };
    let mut terminal = cineris_term::Terminal::with_device(device, caps()).expect("the terminal");
    run(&mut terminal, &mut app).expect("the loop ends");
    assert_eq!(app.exit(), Some(&Exit::Quit));
    assert_eq!(answers(&link), [ApprovalChoice::AllowOnce]);

    let written = written
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    let waits = waits.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let before = |index: usize| String::from_utf8_lossy(&written[..waits[index].1]).into_owned();
    assert_eq!(waits.len(), 5, "the last input is not read: {waits:?}");
    // Before anything arrived: idle, no timer.
    assert_eq!(waits[0].0, None, "{waits:?}");
    // The dialog drawn without its answers, and a wait to the grace's end.
    assert_eq!(waits[1].0, Some(dialog::GRACE), "{waits:?}");
    assert!(before(1).contains("Run cargo build?"));
    assert!(!before(1).contains("Allow once"));
    // Its answers drawn then, and an idle wait for the key.
    assert!(before(2).contains("Allow once"), "{}", before(2));
    assert_eq!(waits[2].0, None, "{waits:?}");
    assert_eq!(waits[4].0, None, "{waits:?}");
}

/// The grace is over, but the frame with the answers was not drawn yet: a
/// key cannot answer what was not shown.
#[test]
fn a_key_before_the_answers_are_drawn_never_answers() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    ask(&mut app, &link, 13, approval("c_1"), now);
    // A frame in the grace, as the spinner draws them: still no answers.
    let _ = app.frame(now + dialog::GRACE / 2);
    let late = now + dialog::GRACE * 2;
    assert_eq!(app.deadline(), Some(now + dialog::GRACE), "a frame is due");
    key(&mut app, "y", late);
    assert!(answers(&link).is_empty());
    // It reached the editor: the answers wait a second more.
    let _ = app.frame(late);
    let ready = late + dialog::QUIET;
    assert_eq!(app.deadline(), Some(ready));
    let _ = app.frame(ready);
    assert_eq!(app.deadline(), None);
    key(&mut app, "y", ready + dialog::GRACE);
    assert_eq!(answers(&link), [ApprovalChoice::AllowOnce]);
}

/// `Esc` pressed in a dialog's grace was meant for the dialog: it does not
/// stop the turn, and it does not deny either.
#[test]
fn esc_in_a_dialogs_grace_neither_denies_nor_stops_the_turn() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    type_text(&mut app, "go", now);
    key(&mut app, "enter", now);
    let _ = link.take_sent();
    ask(&mut app, &link, 14, approval("c_1"), now);
    key(&mut app, "esc", now + dialog::GRACE / 3);
    let sent = link.take_sent();
    assert!(
        !sent
            .iter()
            .any(|(_, op)| matches!(op, Op::TurnInterrupt(_))),
        "{sent:#?}"
    );
    assert!(answers(&link).is_empty());
    assert!(app.running());
}

/// The case the review drew: 80 by 24, two reasons, a note of what a
/// lasting answer allows, and a command of 13 lines. The note gives way, the
/// command is shown whole, and only this call can be allowed.
#[test]
fn a_dialog_one_row_too_tall_drops_the_lasting_note_and_keeps_its_question() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    app.resize(80, 24);
    let ServerRequest::Approval(mut request) = approval("c_1") else {
        unreachable!("an approval");
    };
    request
        .reasons
        .push("It writes outside the project's own files.".to_owned());
    request.adds = vec![cineris_protocol::methods::AddedRule {
        effect: cineris_protocol::lease::Effect::Exec,
        pattern: format!("cargo build --release --target {} *", "x".repeat(40)),
    }];
    let script: Vec<String> = (1..=13).map(|line| format!("echo {line}")).collect();
    request.detail = ApprovalDetail::Command(CommandDetail {
        command: script.join("\n"),
        cwd: "/work/app".to_owned(),
        outside_sandbox: false,
    });
    ask(&mut app, &link, 15, ServerRequest::Approval(request), now);
    let at = now + dialog::GRACE;
    let rows = text(&app.frame(at).1);
    assert!(rows.len() <= 24, "{} rows:\n{rows:#?}", rows.len());
    assert!(rows[0].contains("? Run cargo build?"), "{rows:#?}");
    for line in 1..=13 {
        assert!(
            rows.contains(&format!("    echo {line}")),
            "echo {line}: {rows:#?}"
        );
    }
    assert!(
        !rows
            .iter()
            .any(|row| row.contains("Allowing it for longer")),
        "{rows:#?}"
    );
    assert!(
        !rows.iter().any(|row| row.contains("Allow this session")),
        "{rows:#?}"
    );
    key(&mut app, "s", at);
    assert!(answers(&link).is_empty());
}

/// In a window too small for any detail, the question and the answers are
/// what is kept, and only this call can be allowed.
#[test]
fn in_a_tiny_window_a_dialog_keeps_its_question_and_its_answers() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    app.resize(60, 8);
    ask(&mut app, &link, 16, approval("c_1"), now);
    let at = now + dialog::GRACE;
    let rows = text(&app.frame(at).1);
    assert!(rows.len() <= 8, "{} rows:\n{rows:#?}", rows.len());
    assert!(rows[0].contains("? Run cargo build?"), "{rows:#?}");
    assert!(
        rows.iter().any(|row| row.contains("y Allow once")),
        "{rows:#?}"
    );
    assert!(
        !rows.iter().any(|row| row.contains("Allow this session")),
        "{rows:#?}"
    );
    key(&mut app, "s", at);
    assert!(answers(&link).is_empty());
    let at = ready_again(&mut app);
    key(&mut app, "y", at);
    assert_eq!(answers(&link), [ApprovalChoice::AllowOnce]);
}

/// `/new` opens its session as the command line asked for the first: in
/// memory only after `--no-session`, with the same settings.
#[test]
fn new_keeps_what_the_command_line_asked_for() {
    let now = Instant::now();
    let settings = SessionSettings {
        speed: Some(Speed::Fast),
        ..SessionSettings::default()
    };
    let open = Open::New {
        workspace: "/work/app".to_owned(),
        settings: settings.clone(),
        ephemeral: true,
    };
    let (mut app, link) = app_opening(now, None, open);
    opened(&mut app, &link, now);
    let _ = link.take_sent();
    type_text(&mut app, "/new", now);
    key(&mut app, "enter", now);
    key(&mut app, "enter", now);
    let sent = link.take_sent();
    let params = sent
        .iter()
        .find_map(|(_, op)| match op {
            Op::SessionNew(params) => Some(params.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("a new session: {sent:#?}"));
    assert!(params.ephemeral, "{params:#?}");
    assert_eq!(params.settings, settings);
}

#[test]
fn new_while_a_session_is_being_opened_says_so() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    let _ = link.take_sent();
    for _ in 0..2 {
        type_text(&mut app, "/new", now);
        key(&mut app, "enter", now);
        key(&mut app, "enter", now);
    }
    let sent = link.take_sent();
    let opens = sent
        .iter()
        .filter(|(_, op)| matches!(op, Op::SessionNew(_)))
        .count();
    assert_eq!(opens, 1, "{sent:#?}");
    let mut scrollback = Vec::new();
    let _ = screen(&mut app, now, &mut scrollback);
    assert!(
        scrollback
            .iter()
            .any(|line| line.contains("A session is being opened")),
        "{scrollback:#?}"
    );
}

/// A fork that fails after its original was opened closes the original,
/// says why, and takes nothing of the original's for its own session.
#[test]
fn a_fork_that_fails_closes_its_original_and_takes_nothing_of_it() {
    let now = Instant::now();
    let original = SessionId::from("s_old");
    let (mut app, link) = app_opening(now, Some("go"), Open::Fork(original.clone()));
    let _ = app.frame(now);
    app.drawn(now);
    let (ticket, _) = link
        .take_sent()
        .into_iter()
        .find(|(_, op)| matches!(op, Op::SessionOpen(_)))
        .expect("the original's open");
    let old = session().id(original.clone()).build();
    link.give(Inbound::Done(
        ticket,
        Ok(OpResult::SessionOpen(SessionResult {
            session: old.clone(),
        })),
    ));
    drain(&mut app, now);
    // The original's own events, while the fork is on its way: an answer
    // streaming in it is none of the fork's.
    let of_original = |seq: u64, event: Event| {
        Inbound::Event(SessionEvent {
            session_id: original.clone(),
            seq,
            turn_id: Some(TurnId::from("t_old")),
            event,
        })
    };
    link.give(of_original(
        1,
        Event::ItemStarted(ItemStarted {
            item_id: ItemId::from("i_old"),
            kind: ItemKind::AssistantMessage,
            tool: None,
            call_id: None,
        }),
    ));
    link.give(of_original(
        2,
        Event::ItemDelta(ItemDelta {
            item_id: ItemId::from("i_old"),
            delta: Delta::Text(TextDelta {
                text: "from the original\n\n".to_owned(),
            }),
        }),
    ));
    drain(&mut app, now);
    let (fork, _) = link
        .take_sent()
        .into_iter()
        .find(|(_, op)| matches!(op, Op::SessionFork(_)))
        .expect("the fork");
    link.give(Inbound::Done(
        fork,
        Err(ErrorData::new(
            ErrorKind::Usage,
            "session_locked",
            "The session is open elsewhere.",
        )),
    ));
    drain(&mut app, now);
    assert!(app.session().is_none(), "{:?}", app.session());
    assert!(!app.running());
    assert_eq!(app.input().editor().expanded(), "go");
    let sent = link.take_sent();
    assert!(
        sent.iter().any(|(_, op)| matches!(
            op,
            Op::SessionClose(close) if close.session_id == original
        )),
        "{sent:#?}"
    );
    // A late update of the original is not taken for a session of this
    // client's.
    link.give(of_original(
        3,
        Event::SessionUpdated(cineris_protocol::event::SessionUpdated { session: old }),
    ));
    drain(&mut app, now);
    assert!(app.session().is_none(), "{:?}", app.session());
    let mut scrollback = Vec::new();
    let live = screen(&mut app, now, &mut scrollback);
    assert!(
        scrollback
            .iter()
            .any(|line| line.contains("open elsewhere")),
        "{scrollback:#?}"
    );
    let all = [scrollback, live].concat().join("\n");
    assert!(!all.contains("from the original"), "{all}");
}

/// An approval that offers every answer there is.
fn every_answer(call: &str) -> ServerRequest {
    let ServerRequest::Approval(mut request) = approval(call) else {
        unreachable!("an approval");
    };
    request.choices.push(ApprovalChoice::AllowProject);
    ServerRequest::Approval(request)
}

/// The rows of the frame at `at`, and that none is wider than `width`.
fn rows_within(app: &mut App, at: Instant, width: usize) -> Vec<String> {
    let (_, live, _) = app.frame(at);
    for line in &live {
        assert!(
            line.width() <= width,
            "{} > {width}: {:?}",
            line.width(),
            line.text()
        );
    }
    text(&live)
}

/// In a narrow window the answers wrap onto rows of their own, each drawn
/// whole, and each can be pressed.
#[test]
fn in_a_narrow_window_the_answers_wrap_and_each_can_be_pressed() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    app.resize(39, 30);
    ask(&mut app, &link, 20, every_answer("c_1"), now);
    let at = now + dialog::GRACE;
    let rows = rows_within(&mut app, at, 39);
    for answer in [
        "y Allow once",
        "s Allow this session",
        "n Deny",
        "e Deny with a note",
    ] {
        assert!(
            rows.iter().any(|row| row.contains(answer)),
            "{answer}: {rows:#?}"
        );
    }
    // "Always allow here" is offered only where a yes can be signed: this
    // application was given no approvals to sign with.
    assert!(!rows.iter().any(|row| row.contains("Always allow here")));
    key(&mut app, "s", at);
    assert_eq!(answers(&link), [ApprovalChoice::AllowSession]);
}

/// Narrower still, an answer that cannot be drawn whole cannot be pressed,
/// and no lasting answer is offered.
#[test]
fn an_answer_not_drawn_whole_cannot_be_pressed() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    app.resize(16, 30);
    ask(&mut app, &link, 21, every_answer("c_1"), now);
    let at = now + dialog::GRACE;
    let rows = rows_within(&mut app, at, 16);
    assert!(
        rows.iter().any(|row| row.contains("y Allow once")),
        "{rows:#?}"
    );
    // Each answer not drawn whole, pressed when the dialog takes keys: it
    // types into the editor, and the dialog waits a quiet second again.
    let mut at = at;
    for binding in ["s", "a", "e"] {
        key(&mut app, binding, at);
        assert!(answers(&link).is_empty(), "{binding} answered");
        at = ready_again(&mut app);
    }
    assert_eq!(app.input().editor().expanded(), "sae");
    key(&mut app, "y", at);
    assert_eq!(answers(&link), [ApprovalChoice::AllowOnce]);
}

/// The question is wrapped, never cut, however narrow the window.
#[test]
fn a_long_question_wraps_and_is_never_cut() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    app.resize(30, 30);
    let ServerRequest::Approval(mut request) = approval("c_1") else {
        unreachable!("an approval");
    };
    request.summary = "Edit crates/cineris-tui/src/app/dialog/tests.rs".to_owned();
    ask(&mut app, &link, 22, ServerRequest::Approval(request), now);
    let rows = rows_within(&mut app, now + dialog::GRACE, 30);
    assert!(rows[0].starts_with("? Edit"), "{rows:#?}");
    assert!(
        rows.iter().any(|row| row.contains("tests.rs?")),
        "{rows:#?}"
    );
    assert!(!rows[0].contains('…'), "{rows:#?}");
}

/// A detail that fits is shown whole, and a lasting answer offered: the
/// detail gives way only to what does not fit.
#[test]
fn a_detail_that_fits_is_shown_whole_with_every_answer() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    app.resize(80, 24);
    let ServerRequest::Approval(mut request) = approval("c_1") else {
        unreachable!("an approval");
    };
    request.reasons.clear();
    let script: Vec<String> = (1..=16).map(|line| format!("echo {line}")).collect();
    request.detail = ApprovalDetail::Command(CommandDetail {
        command: script.join("\n"),
        cwd: "/work/app".to_owned(),
        outside_sandbox: false,
    });
    ask(&mut app, &link, 23, ServerRequest::Approval(request), now);
    let at = now + dialog::GRACE;
    let rows = rows_within(&mut app, at, 80);
    assert!(rows.len() <= 24, "{} rows:\n{rows:#?}", rows.len());
    for line in 1..=16 {
        assert!(
            rows.contains(&format!("    echo {line}")),
            "echo {line}: {rows:#?}"
        );
    }
    assert!(
        rows.iter().any(|row| row.contains("s Allow this session")),
        "{rows:#?}"
    );
    key(&mut app, "s", at);
    assert_eq!(answers(&link), [ApprovalChoice::AllowSession]);
}

/// A window too small for the question and the answers together takes no
/// answer, and nothing keeps the loop busy; a larger one shows them again.
#[test]
fn a_window_too_small_for_the_question_and_its_answers_takes_none() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    app.resize(60, 1);
    ask(&mut app, &link, 24, approval("c_1"), now);
    let at = now + dialog::GRACE;
    let rows = rows_within(&mut app, at, 60);
    assert!(rows.len() <= 1, "{rows:#?}");
    assert_eq!(app.deadline(), None, "no wake for answers that cannot show");
    key(&mut app, "y", at);
    assert!(answers(&link).is_empty());
    app.resize(60, 24);
    // The key went to the editor: the answers come a second after it.
    let later = at + dialog::QUIET;
    let rows = rows_within(&mut app, later, 60);
    assert!(
        rows.iter().any(|row| row.contains("y Allow once")),
        "{rows:#?}"
    );
    key(&mut app, "y", later + dialog::GRACE);
    assert_eq!(answers(&link), [ApprovalChoice::AllowOnce]);
}

/// While a note is written, a paste is the note's: it is sent with the
/// denial, and nothing is left in the editor.
#[test]
fn a_paste_while_a_note_is_written_is_the_notes() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    let at = shown_dialog(&mut app, &link, 25, now);
    key(&mut app, "e", at);
    app.terminal(&TermEvent::Paste("use trash, not rm".to_owned()), at);
    key(&mut app, "enter", at);
    let given = std::mem::take(&mut link.script().answers);
    assert_eq!(
        given,
        [(
            RequestId::Number(25),
            ServerResponse::Approval(ApprovalResponse {
                choice: ApprovalChoice::Deny,
                note: Some("use trash, not rm".to_owned()),
                signature: None,
            })
        )]
    );
    assert_eq!(app.input().editor().expanded(), "");
}

/// A long note shows its end, where the typing is.
#[test]
fn a_long_note_shows_its_end() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    app.resize(50, 30);
    let at = shown_dialog(&mut app, &link, 26, now);
    key(&mut app, "e", at);
    type_text(
        &mut app,
        "please use the trash command and never rm the build folder",
        at,
    );
    let rows = rows_within(&mut app, at, 50);
    let note = rows
        .iter()
        .find(|row| row.contains("Note for the model"))
        .cloned()
        .unwrap_or_default();
    assert!(note.ends_with("folder"), "{note}");
}

/// `Esc` read less than the grace after the key before it was typing that
/// carried on: it neither denies nor stops the turn. After a pause it
/// denies.
#[test]
fn esc_without_a_pause_after_the_answers_are_drawn_does_nothing() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    type_text(&mut app, "go", now);
    key(&mut app, "enter", now);
    let _ = link.take_sent();
    let at = shown_dialog(&mut app, &link, 27, now + dialog::GRACE * 4);
    key(&mut app, "x", at);
    key(&mut app, "esc", at + dialog::GRACE / 3);
    let sent = link.take_sent();
    assert!(
        !sent
            .iter()
            .any(|(_, op)| matches!(op, Op::TurnInterrupt(_))),
        "{sent:#?}"
    );
    assert!(answers(&link).is_empty());
    let at = ready_again(&mut app);
    key(&mut app, "esc", at);
    assert_eq!(answers(&link), [ApprovalChoice::Deny]);
}

/// The look changed (a reply to a query of the terminal's): the dialog is
/// drawn again in it, not taken from what was drawn before.
#[test]
fn a_dialog_is_drawn_again_when_the_look_changes() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    let at = shown_dialog(&mut app, &link, 28, now);
    let before = app.frame(at).1;
    let mono = Capabilities::detect(|_| None, Platform::Unix, Overrides::default());
    app.set_caps(&mono);
    let after = app.frame(at).1;
    // The dialog's rows say the same; the hint row's separator is the
    // glyph set's, which the new look changed.
    let dialog = |rows: &[Line]| rows[..rows.len() - 1].to_vec();
    assert_eq!(text(&dialog(&before)), text(&dialog(&after)));
    assert_ne!(
        dialog(&before),
        dialog(&after),
        "the rows kept the old look"
    );
}

/// Keys that come in one read were typed together: none of them answers,
/// even the first after a long quiet. A key after a pause does.
#[test]
fn keys_read_together_never_answer_a_dialog() {
    use cineris_term::Ready;
    let base = Instant::now();
    let (mut app, link) = app(base);
    link.give(Inbound::Done(
        Ticket(1),
        Ok(OpResult::SessionNew(SessionResult {
            session: session().build(),
        })),
    ));
    link.give(Inbound::Request(RequestId::Number(7), approval("c_1")));
    let waits = Arc::new(Mutex::new(Vec::new()));
    let device = Played {
        steps: [
            (Ready::Woken, Vec::new()),
            (Ready::Timeout, Vec::new()),
            // "sp", in one read: typing.
            (Ready::Input, b"sp".to_vec()),
            (Ready::Timeout, Vec::new()),
            // A pause, then a key alone.
            (Ready::Timeout, Vec::new()),
            (Ready::Input, b"y".to_vec()),
            (Ready::Timeout, Vec::new()),
        ]
        .into_iter()
        .collect(),
        written: Arc::new(Mutex::new(Vec::new())),
        waits: Arc::clone(&waits),
        base,
        elapsed: Duration::ZERO,
    };
    let mut terminal = cineris_term::Terminal::with_device(device, caps()).expect("the terminal");
    // The script's end ends the loop: the editor holds "sp", so Ctrl+D
    // would delete, not quit.
    let ended = run(&mut terminal, &mut app);
    assert!(
        matches!(&ended, Err(error) if error.to_string() == "the script has ended"),
        "{ended:?}"
    );
    assert_eq!(answers(&link), [ApprovalChoice::AllowOnce]);
    assert_eq!(app.input().editor().expanded(), "sp");
}

/// Through the loop: an `Esc` pressed in the dialog's grace, while the
/// terminal's replies to its queries are due (none comes here), is held by
/// the terminal until they are no longer due, long after the dialog drew
/// its answers. It is judged by when it was pressed, and denies nothing
/// (small fixes II).
#[test]
fn an_escape_the_terminal_held_does_not_answer_a_dialog_it_was_pressed_before() {
    use cineris_term::Ready;
    let base = Instant::now();
    let (mut app, link) = app(base);
    link.give(Inbound::Done(
        Ticket(1),
        Ok(OpResult::SessionNew(SessionResult {
            session: session().build(),
        })),
    ));
    link.give(Inbound::Request(RequestId::Number(7), approval("c_1")));
    let waits = Arc::new(Mutex::new(Vec::new()));
    let device = Played {
        steps: [
            // The core's waker: the dialog's first frame.
            (Ready::Woken, Vec::new()),
            // An `Esc` in its grace, held; the grace's end.
            (Ready::Input, b"\x1b".to_vec()),
            (Ready::Timeout, Vec::new()),
            // The hold's end, when the replies are no longer due.
            (Ready::Timeout, Vec::new()),
        ]
        .into_iter()
        .collect(),
        written: Arc::new(Mutex::new(Vec::new())),
        waits: Arc::clone(&waits),
        base,
        elapsed: Duration::ZERO,
    };
    let mut terminal = cineris_term::Terminal::with_device(device, caps()).expect("the terminal");
    let ended = run(&mut terminal, &mut app);
    assert!(
        matches!(&ended, Err(error) if error.to_string() == "the script has ended"),
        "{ended:?}"
    );
    assert!(
        terminal.now() >= base + cineris_term::terminal::REPLIES_DUE,
        "the Escape was read when the hold ended"
    );
    assert_eq!(answers(&link), []);
}

fn resource(
    kind: cineris_protocol::methods::TrustResourceKind,
    name: &str,
    detail: &str,
    changed: bool,
) -> cineris_protocol::methods::TrustResource {
    cineris_protocol::methods::TrustResource {
        kind,
        name: name.to_owned(),
        detail: detail.to_owned(),
        changed,
        hash: None,
    }
}

fn trust_request(resources: Vec<cineris_protocol::methods::TrustResource>) -> ServerRequest {
    ServerRequest::Trust(cineris_protocol::methods::TrustRequest {
        session_id: SessionId::from(SESSION),
        trusted: false,
        proposal: None,
        summary: Vec::new(),
        workspace: "~/src/app".to_owned(),
        resources,
        unverified: false,
    })
}

fn project_resources() -> Vec<cineris_protocol::methods::TrustResource> {
    use cineris_protocol::methods::TrustResourceKind as Kind;
    vec![
        resource(
            Kind::Repository,
            "git",
            "Git may read this repository's own configuration.",
            false,
        ),
        resource(
            Kind::Rules,
            "permissions.rules",
            "allow write .github/**",
            false,
        ),
        resource(
            Kind::Rules,
            "profiles.ci.permissions.rules",
            "allow exec make deploy",
            false,
        ),
        resource(
            Kind::Settings,
            "limits.turn.time",
            "limits.turn.time = \"0s\" (a first limit, where you have none: it could stop every turn)",
            false,
        ),
    ]
}

/// The trust question, asked while the session is being opened: it lists
/// what trust turns on, each rule with its profile, and takes the owner's
/// three answers by their keys, `Esc` being not now.
#[test]
fn the_trust_question_lists_what_trust_turns_on_and_takes_three_answers() {
    use cineris_protocol::methods::TrustResponse;
    let trusted = TrustResponse {
        trusted: true,
        never: false,
        keep: false,
        signature: None,
    };
    let never = TrustResponse {
        trusted: false,
        never: true,
        keep: false,
        signature: None,
    };
    for (binding, expected) in [
        ("y", trusted),
        ("n", TrustResponse::default()),
        ("x", never),
        ("esc", TrustResponse::default()),
    ] {
        let now = Instant::now();
        let (mut app, link) = app(now);
        let _ = app.frame(now);
        app.drawn(now);
        ask(&mut app, &link, 30, trust_request(project_resources()), now);
        let at = now + dialog::GRACE;
        let rows = text(&app.frame(at).1);
        for shown in [
            "? Trust this project?",
            "~/src/app",
            "git",
            "rule     allow write .github/**",
            "allow exec make deploy (profile ci)",
            "setting  limits.turn.time = \"0s\"",
            "y Trust it",
            "n Not now",
            "x Never for this project",
            "esc is not now",
        ] {
            assert!(
                rows.iter().any(|row| row.contains(shown)),
                "{shown}: {rows:#?}"
            );
        }
        key(&mut app, binding, at);
        let given = std::mem::take(&mut link.script().answers);
        assert_eq!(
            given,
            [(RequestId::Number(30), ServerResponse::Trust(expected))],
            "{binding}"
        );
    }
}

/// A question about what is new in a trusted project (the follow-ups of
/// step 23) asks to trust what is new, offers to keep trusting it without
/// that in place of never, names what is new in that answer, and says what
/// each answer does; `x` keeps.
#[test]
fn a_trusted_projects_question_offers_to_keep_its_trust_and_not_never() {
    use cineris_protocol::methods::TrustResourceKind as Kind;
    use cineris_protocol::methods::TrustResponse;
    let git = || resource(Kind::Repository, "git", "Git may read it.", false);
    let rule = || resource(Kind::Rules, "permissions.rules", "allow exec make *", true);
    let extension = || {
        resource(
            Kind::Extension,
            "probe",
            "`probe` in `.cineris/extensions/probe`. It has changed since you approved it.",
            true,
        )
    };
    for (resources, label, said) in [
        (
            vec![rule()],
            "x Keep trusting it, without the new rules",
            "asks no more until they change",
        ),
        (
            vec![git()],
            "x Keep trusting it, without git",
            "asks no more until they change",
        ),
        (
            vec![git(), rule()],
            "x Keep trusting it, without these",
            "asks no more until they change",
        ),
        // An extension changed is not rules changed, and a keep of it is
        // asked about again at the next start (the early review of step
        // 28's second part).
        (
            vec![extension()],
            "x Keep trusting it, without these",
            "until the next start, which asks again",
        ),
        (
            vec![rule(), extension()],
            "x Keep trusting it, without these",
            "asks again of its extensions, hooks and servers at the next start",
        ),
    ] {
        let rules_listed = resources
            .iter()
            .any(|resource| resource.kind == Kind::Rules);
        let now = Instant::now();
        let (mut app, link) = app(now);
        app.resize(120, 40);
        let _ = app.frame(now);
        app.drawn(now);
        let ServerRequest::Trust(mut request) = trust_request(resources) else {
            unreachable!()
        };
        request.trusted = true;
        ask(&mut app, &link, 32, ServerRequest::Trust(request), now);
        let at = now + dialog::GRACE;
        let rows = text(&app.frame(at).1);
        for shown in [
            "? Trust what is new in this project?",
            "You trust this project.",
            "y Trust it",
            label,
        ] {
            assert!(
                rows.iter().any(|row| row.contains(shown)),
                "{shown}: {rows:#?}"
            );
        }
        let joined = rows
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(joined.contains(said), "{said}: {rows:#?}");
        assert!(!rows.iter().any(|row| row.contains("Never")), "{rows:#?}");
        assert_eq!(
            rows.iter()
                .any(|row| row.contains("Its rules have changed since you trusted it")),
            rules_listed,
            "{rows:#?}"
        );
        key(&mut app, "x", at);
        let given = std::mem::take(&mut link.script().answers);
        assert_eq!(
            given,
            [(
                RequestId::Number(32),
                ServerResponse::Trust(TrustResponse {
                    keep: true,
                    ..TrustResponse::default()
                })
            )],
            "{label}"
        );
    }
}

/// A list of what trust turns on that does not fit is cut, and the project
/// cannot be trusted from there: not now and never stay.
#[test]
fn a_trust_question_that_does_not_fit_cannot_be_trusted_from_there() {
    use cineris_protocol::methods::TrustResourceKind as Kind;
    let now = Instant::now();
    let (mut app, link) = app(now);
    app.resize(80, 14);
    let _ = app.frame(now);
    app.drawn(now);
    let rules: Vec<_> = (1..=30)
        .map(|n| {
            resource(
                Kind::Rules,
                "permissions.rules",
                &format!("allow exec tool{n} *"),
                false,
            )
        })
        .collect();
    ask(&mut app, &link, 31, trust_request(rules), now);
    let at = now + dialog::GRACE;
    let rows = text(&app.frame(at).1);
    assert!(rows.len() <= 14, "{rows:#?}");
    assert!(rows[0].contains("Trust this project?"), "{rows:#?}");
    assert!(
        rows.iter()
            .any(|row| row.contains("cannot be trusted from here")),
        "{rows:#?}"
    );
    assert!(
        !rows.iter().any(|row| row.contains("Trust it")),
        "{rows:#?}"
    );
    key(&mut app, "y", at);
    assert!(link.script().answers.is_empty());
    let at = ready_again(&mut app);
    key(&mut app, "x", at);
    assert_eq!(
        std::mem::take(&mut link.script().answers),
        [(
            RequestId::Number(31),
            ServerResponse::Trust(cineris_protocol::methods::TrustResponse {
                trusted: false,
                never: true,
                keep: false,
                signature: None,
            })
        )]
    );
}

/// A question's choices come from outside (an extension's hook, from step
/// 28): one that holds a character that acts unseen is drawn with it as an
/// escape, so that it cannot turn the answers' row around.
#[test]
fn a_questions_choices_are_drawn_with_what_acts_unseen_escaped() {
    use cineris_protocol::methods::QuestionRequest;
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    let request = ServerRequest::Question(QuestionRequest {
        session_id: SessionId::from(SESSION),
        turn_id: None,
        question: "Which?".to_owned(),
        choices: vec!["keep\u{202e}ti".to_owned(), "drop".to_owned()],
        extension: None,
    });
    ask(&mut app, &link, 33, request, now);
    let rows = text(&app.frame(now + dialog::GRACE).1);
    assert!(
        !rows.iter().any(|row| row.contains('\u{202e}')),
        "the override reached the screen: {rows:#?}"
    );
    assert!(
        rows.iter()
            .any(|row| row.contains("1 keep") && row.contains("2 drop")),
        "{rows:#?}"
    );
}

/// A question of the core's, an undo's about files edited since: its
/// choices by their digits, `Esc` no answer.
#[test]
fn a_question_is_answered_by_the_digit_of_its_choice_or_left_unanswered() {
    use cineris_protocol::methods::{QuestionRequest, QuestionResponse};
    let request = || {
        ServerRequest::Question(QuestionRequest {
            session_id: SessionId::from(SESSION),
            turn_id: None,
            question: "This file was changed after the turn that changed it: `a.rs`. Put it back?"
                .to_owned(),
            choices: vec![
                "Put them back".to_owned(),
                "Keep them as they are".to_owned(),
            ],
            extension: None,
        })
    };
    for (binding, answer) in [
        ("2", Some("Keep them as they are".to_owned())),
        ("1", Some("Put them back".to_owned())),
        ("esc", None),
    ] {
        let now = Instant::now();
        let (mut app, link) = app(now);
        opened(&mut app, &link, now);
        ask(&mut app, &link, 32, request(), now);
        let at = now + dialog::GRACE;
        let rows = text(&app.frame(at).1);
        assert!(
            rows.iter().any(|row| row.contains("Put it back?")),
            "{rows:#?}"
        );
        assert!(
            rows.iter()
                .any(|row| row.contains("1 Put them back   2 Keep them as they are")),
            "{rows:#?}"
        );
        assert!(
            rows.iter()
                .any(|row| row.contains("esc leaves it unanswered")),
            "{rows:#?}"
        );
        // A digit with no choice answers nothing: it types into the editor.
        key(&mut app, "9", at);
        assert!(link.script().answers.is_empty());
        let at = ready_again(&mut app);
        key(&mut app, binding, at);
        assert_eq!(
            std::mem::take(&mut link.script().answers),
            [(
                RequestId::Number(32),
                ServerResponse::Question(QuestionResponse { answer })
            )],
            "{binding}"
        );
    }
}

/// A question with no choices is answered in words.
#[test]
fn a_question_with_no_choices_is_answered_in_words() {
    use cineris_protocol::methods::{QuestionRequest, QuestionResponse};
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    ask(
        &mut app,
        &link,
        33,
        ServerRequest::Question(QuestionRequest {
            session_id: SessionId::from(SESSION),
            turn_id: None,
            question: "Which colour?".to_owned(),
            choices: Vec::new(),
            extension: None,
        }),
        now,
    );
    let at = now + dialog::GRACE;
    let rows = text(&app.frame(at).1);
    assert!(rows.iter().any(|row| row.contains("y Answer")), "{rows:#?}");
    key(&mut app, "y", at);
    type_text(&mut app, "blue", at);
    app.terminal(&TermEvent::Paste(" and green".to_owned()), at);
    key(&mut app, "enter", at);
    assert_eq!(
        std::mem::take(&mut link.script().answers),
        [(
            RequestId::Number(33),
            ServerResponse::Question(QuestionResponse {
                answer: Some("blue and green".to_owned())
            })
        )]
    );
}

/// The models the core lists: one with levels and a fast speed, one with
/// neither.
fn models() -> Vec<ModelInfo> {
    serde_json::from_value(serde_json::json!([
        {"id": "claude-opus-5-5", "provider": "anthropic", "display_name": "Claude Opus 5.5",
         "protocol": "anthropic-messages", "context_window": 1_000_000, "max_output": 128_000,
         "reasoning": {"kind": "levels", "levels": ["low", "medium", "high", "max"],
                       "default": "medium"},
         "capabilities": {"strict_tools": true, "mid_conversation_system": true,
                          "structured_output": true},
         "speeds": [{"speed": "fast", "label": "Fast mode", "effect": "faster_output",
                     "when_unavailable": "error", "separate_limit": true,
                     "shares_cache": false, "preview": false}]},
        {"id": "some-open-model", "provider": "local", "display_name": "Some open model",
         "protocol": "openai-chat", "context_window": 32768, "max_output": 8192,
         "reasoning": {"kind": "none"},
         "capabilities": {"strict_tools": false, "mid_conversation_system": false,
                          "structured_output": false}}
    ]))
    .expect("models")
}

/// An opened application that has had the core's list of models.
fn with_models(now: Instant) -> (App, Scripted) {
    let (mut app, link) = app(now);
    let _ = app.frame(now);
    app.drawn(now);
    let mut sent = link.take_sent();
    let open = sent
        .iter()
        .find(|(_, op)| matches!(op, Op::SessionNew(_)))
        .map(|(ticket, _)| *ticket)
        .expect("the open");
    link.give(Inbound::Done(
        open,
        Ok(OpResult::SessionNew(SessionResult {
            session: session().build(),
        })),
    ));
    drain(&mut app, now);
    sent.extend(link.take_sent());
    if let Some((ticket, _)) = sent.iter().find(|(_, op)| matches!(op, Op::ModelsList(_))) {
        link.give(Inbound::Done(
            *ticket,
            Ok(OpResult::ModelsList(
                cineris_protocol::methods::ModelsListResult { models: models() },
            )),
        ));
        drain(&mut app, now);
    }
    (app, link)
}

/// Types a command and sends it: the command menu takes the first `Enter`.
fn run_command(app: &mut App, line: &str, now: Instant) {
    type_text(app, line, now);
    key(app, "esc", now);
    key(app, "enter", now);
}

/// The settings the last `session/set` sent.
fn last_set(link: &Scripted) -> SessionSettings {
    link.take_sent()
        .into_iter()
        .rev()
        .find_map(|(_, op)| match op {
            Op::SessionSet(params) => Some(params.settings),
            _ => None,
        })
        .expect("a session/set")
}

fn notices(app: &mut App, now: Instant) -> String {
    let mut scrollback = Vec::new();
    let live = screen(app, now, &mut scrollback);
    [scrollback, live].concat().join("\n")
}

#[test]
fn help_lists_every_command_and_the_keys() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    run_command(&mut app, "/help", now);
    let all = notices(&mut app, now);
    for name in [
        "compact",
        "config",
        "context",
        "copy",
        "effort",
        "help",
        "mode",
        "model",
        "new",
        "permissions",
        "profile",
        "quit",
        "reload",
        "sessions",
        "status",
        "theme",
        "undo",
        "verify",
        "view",
    ] {
        assert!(all.contains(&format!("/{name}")), "/{name}: {all}");
    }
    assert!(all.contains("enter         submit"), "{all}");
    assert!(all.contains("ctrl+t        toggle round"), "{all}");
}

#[test]
fn model_picks_from_the_core_list_and_sets_the_main_model() {
    let now = Instant::now();
    let (mut app, link) = with_models(now);
    run_command(&mut app, "/model", now);
    let menu = app.input().menu().cloned().expect("the picker");
    assert_eq!(menu.rows.len(), 2);
    assert!(menu.rows[0].label.contains("claude-opus-5-5"));
    key(&mut app, "down", now);
    key(&mut app, "enter", now);
    let settings = last_set(&link);
    let main = &settings.roles[&ModelRole::Main];
    assert_eq!(main.model, Some(ModelId::from("some-open-model")));
    assert_eq!(main.provider, Some(ProviderId::from("local")));
}

/// `/effort` lists the model's levels, and its fast mode toggles with
/// `Tab` where the model offers it: each a `session/set`.
#[test]
fn effort_picks_a_level_and_tab_toggles_fast_mode() {
    let now = Instant::now();
    let (mut app, link) = with_models(now);
    // The session's main model is claude-opus-5-5, which has both.
    run_command(&mut app, "/effort", now);
    let menu = app.input().menu().cloned().expect("the picker");
    let labels: Vec<&str> = menu.rows.iter().map(|row| row.label.as_str()).collect();
    assert_eq!(labels, ["low", "medium", "high", "max"]);
    assert_eq!(menu.current, Some(2), "high is in effect");
    let toggle = menu.toggle.expect("fast mode, which the model offers");
    assert_eq!(toggle.label, "fast mode");
    assert!(!toggle.on);
    key(&mut app, "tab", now);
    assert_eq!(last_set(&link).speed, Some(Speed::Fast));
    key(&mut app, "down", now);
    key(&mut app, "enter", now);
    let settings = last_set(&link);
    assert_eq!(
        settings.roles[&ModelRole::Main].effort,
        Some("max".to_owned())
    );
}

#[test]
fn effort_on_a_model_with_no_levels_says_so() {
    let now = Instant::now();
    let (mut app, link) = with_models(now);
    let open_model = session().main_model("some-open-model").build();
    link.give(event(Event::SessionUpdated(
        cineris_protocol::event::SessionUpdated {
            session: open_model,
        },
    )));
    drain(&mut app, now);
    run_command(&mut app, "/effort", now);
    assert!(app.input().menu().is_none());
    assert!(
        notices(&mut app, now).contains("no levels of effort"),
        "the reply"
    );
}

#[test]
fn mode_picks_a_level() {
    let now = Instant::now();
    let (mut app, link) = with_models(now);
    run_command(&mut app, "/mode", now);
    let menu = app.input().menu().cloned().expect("the picker");
    assert_eq!(menu.rows.len(), 5);
    assert_eq!(menu.current, Some(1), "supervised");
    key(&mut app, "up", now);
    key(&mut app, "enter", now);
    assert_eq!(last_set(&link).level, Some(Level::ReadOnly));
}

/// `/sessions` lists this workspace's sessions; picking another closes
/// this one and opens it.
#[test]
fn sessions_switches_to_another_session() {
    let now = Instant::now();
    let (mut app, link) = with_models(now);
    run_command(&mut app, "/sessions", now);
    let (ticket, params) = link
        .take_sent()
        .into_iter()
        .find_map(|(ticket, op)| match op {
            Op::SessionList(params) => Some((ticket, params)),
            _ => None,
        })
        .expect("the list");
    assert_eq!(params.workspace.as_deref(), Some("/work/app"));
    let summary = |id: &str, title: &str| SessionSummary {
        session_id: SessionId::from(id),
        workspace: "/work/app".to_owned(),
        title: Some(title.to_owned()),
        created_at: Timestamp::from("2026-11-15T09:00:00Z"),
        updated_at: Timestamp::from("2026-11-15T09:30:00Z"),
        parent: None,
        model: None,
        turns: 1,
    };
    link.give(Inbound::Done(
        ticket,
        Ok(OpResult::SessionList(
            cineris_protocol::methods::SessionListResult {
                sessions: vec![
                    summary(SESSION, "this one"),
                    summary("s_other", "the lexer"),
                ],
                next_cursor: None,
            },
        )),
    ));
    drain(&mut app, now);
    let menu = app.input().menu().cloned().expect("the picker");
    assert_eq!(menu.rows[1].label, "the lexer");
    key(&mut app, "down", now);
    key(&mut app, "enter", now);
    let sent = link.take_sent();
    assert!(
        sent.iter().any(|(_, op)| matches!(
            op,
            Op::SessionClose(close) if close.session_id == SessionId::from(SESSION)
        )),
        "{sent:#?}"
    );
    assert!(
        sent.iter().any(|(_, op)| matches!(
            op,
            Op::SessionOpen(open) if open.session_id == SessionId::from("s_other")
        )),
        "{sent:#?}"
    );
}

#[test]
fn undo_sends_session_undo_and_says_what_it_did() {
    let now = Instant::now();
    let (mut app, link) = with_models(now);
    run_command(&mut app, "/undo", now);
    let (ticket, params) = link
        .take_sent()
        .into_iter()
        .find_map(|(ticket, op)| match op {
            Op::SessionUndo(params) => Some((ticket, params)),
            _ => None,
        })
        .expect("session/undo");
    assert!(params.restore_files);
    link.give(Inbound::Done(
        ticket,
        Ok(OpResult::SessionUndo(SessionResult {
            session: session().build(),
        })),
    ));
    drain(&mut app, now);
    assert!(notices(&mut app, now).contains("The last turn is undone"));
}

/// `/permissions` lists the stored approvals; `Delete` revokes the
/// selected one and the list comes again.
#[test]
fn permissions_lists_the_approvals_and_delete_revokes_one() {
    let now = Instant::now();
    let (mut app, link) = with_models(now);
    run_command(&mut app, "/permissions", now);
    let (ticket, _) = link
        .take_sent()
        .into_iter()
        .find(|(_, op)| matches!(op, Op::PermissionsList(_)))
        .expect("the list");
    let approval: cineris_protocol::methods::StoredApproval =
        serde_json::from_value(serde_json::json!({
            "id": "ap_1",
            "rule": {"effect": "exec", "match": "cargo test *", "action": "allow"},
            "scope": "project",
            "created_at": "2026-11-15T09:00:00Z"
        }))
        .expect("an approval");
    link.give(Inbound::Done(
        ticket,
        Ok(OpResult::PermissionsList(
            cineris_protocol::methods::PermissionsListResult {
                approvals: vec![approval],
                not_counting: Vec::new(),
            },
        )),
    ));
    drain(&mut app, now);
    let menu = app.input().menu().cloned().expect("the picker");
    assert!(menu.rows[0].label.contains("allow exec cargo test *"));
    key(&mut app, "delete", now);
    let sent = link.take_sent();
    assert!(
        sent.iter().any(|(_, op)| matches!(
            op,
            Op::PermissionsRevoke(revoke) if revoke.ids.len() == 1
        )),
        "{sent:#?}"
    );
    assert!(
        sent.iter()
            .any(|(_, op)| matches!(op, Op::PermissionsList(_))),
        "listed again: {sent:#?}"
    );
}

#[test]
fn status_shows_the_session_and_the_limits_in_force() {
    let now = Instant::now();
    let (mut app, link) = with_models(now);
    run_command(&mut app, "/status", now);
    let (ticket, params) = link
        .take_sent()
        .into_iter()
        .find_map(|(ticket, op)| match op {
            Op::ConfigGet(params) => Some((ticket, params)),
            _ => None,
        })
        .expect("config/get");
    assert_eq!(params.keys, ["limits"]);
    let config = serde_json::json!({"limits": {"turn": {"requests": 20, "time": null}}});
    link.give(Inbound::Done(
        ticket,
        Ok(OpResult::ConfigGet(
            cineris_protocol::methods::ConfigGetResult {
                config: config.as_object().cloned().unwrap_or_default(),
                origins: Default::default(),
                ..Default::default()
            },
        )),
    ));
    drain(&mut app, now);
    let all = notices(&mut app, now);
    assert!(
        !all.contains("trust "),
        "no standing given, none said: {all}"
    );
    for shown in [
        "model      claude-opus-5-5",
        "mode       supervised",
        "sandbox    off",
        "limits     limits.turn.requests = 20",
        "mcp        none",
    ] {
        assert!(all.contains(shown), "{shown}: {all}");
    }
    assert!(!all.contains("limits.turn.time"), "an unset limit: {all}");
}

/// `/mcp` lists the session's servers from `mcp/status`, read-only, and
/// says what to run to approve one that waits (since step 30).
#[test]
fn mcp_lists_the_servers_and_how_to_approve_one() {
    use cineris_protocol::methods::{ComponentState, ComponentStatus, McpStatusResult};
    let now = Instant::now();
    let (mut app, link) = with_models(now);
    run_command(&mut app, "/mcp", now);
    let (ticket, _) = link
        .take_sent()
        .into_iter()
        .find(|(_, op)| matches!(op, Op::McpStatus(_)))
        .expect("mcp/status");
    let server = |name: &str, state: ComponentState, tools: u32, error: Option<&str>| {
        let mut status: ComponentStatus = serde_json::from_value(serde_json::json!({
            "name": name, "state": "ready", "tools": 0
        }))
        .expect("a status");
        status.state = state;
        status.tools = tools;
        status.error = error.map(str::to_owned);
        status
    };
    link.give(Inbound::Done(
        ticket,
        Ok(OpResult::McpStatus(McpStatusResult {
            servers: vec![
                server("docs", ComponentState::Ready, 2, None),
                server(
                    "tracker",
                    ComponentState::NeedsApproval,
                    0,
                    Some("it is not approved"),
                ),
            ],
        })),
    ));
    drain(&mut app, now);
    let all = notices(&mut app, now);
    for shown in [
        "docs  ready, 2 tools",
        "tracker  needs_approval: it is not approved",
        "`cineris mcp approve NAME`",
    ] {
        assert!(all.contains(shown), "{shown}: {all}");
    }
    assert!(!all.contains("not in this build"), "{all}");
}

#[test]
fn config_shows_the_configuration_in_effect() {
    let now = Instant::now();
    let (mut app, link) = with_models(now);
    run_command(&mut app, "/config", now);
    let (ticket, _) = link
        .take_sent()
        .into_iter()
        .find(|(_, op)| matches!(op, Op::ConfigGet(_)))
        .expect("config/get");
    let config =
        serde_json::json!({"model": {"main": "claude-opus-5-5"}, "tui": {"prose_width": 80}});
    link.give(Inbound::Done(
        ticket,
        Ok(OpResult::ConfigGet(
            cineris_protocol::methods::ConfigGetResult {
                config: config.as_object().cloned().unwrap_or_default(),
                origins: Default::default(),
                ..Default::default()
            },
        )),
    ));
    drain(&mut app, now);
    let all = notices(&mut app, now);
    assert!(all.contains("model.main = \"claude-opus-5-5\""), "{all}");
    assert!(all.contains("tui.prose_width = 80"), "{all}");
}

#[test]
fn copy_puts_the_last_answer_on_the_clipboard() {
    let now = Instant::now();
    let (mut app, link) = with_models(now);
    run_command(&mut app, "/copy", now);
    assert!(app.take_effects().is_empty(), "nothing to copy yet");
    link.give(event(Event::ItemCompleted(ItemCompleted {
        item: Item::AssistantMessage(AssistantMessageItem {
            id: ItemId::from("i_9"),
            parts: vec![Part::text("The answer.\n")],
            stop_reason: Some(StopReason::End),
            raw_stop: None,
            stop_detail: None,
            truncated: false,
            origin: None,
            usage: None,
            error: None,
            created_at: None,
        }),
    })));
    drain(&mut app, now);
    run_command(&mut app, "/copy", now);
    assert_eq!(
        app.take_effects(),
        [Effect::Copy("The answer.\n".to_owned())]
    );
}

/// Where the terminal is thought not to take the clipboard sequence, `/copy`
/// still sends it, and shows the answer in the viewer too, with the mouse
/// not reported, so that a plain drag selects it (step 25,
/// `copy-where-the-clipboard-sequence-is-not-taken`). The viewer closed, the
/// mouse is the application's again.
#[test]
fn copy_shows_the_answer_to_copy_by_hand_where_the_clipboard_may_not_be_taken() {
    let now = Instant::now();
    let (mut app, link) = with_models(now);
    let mut caps = crate::testkit::caps();
    caps.clipboard = false;
    app.set_caps(&caps);
    link.give(event(Event::ItemCompleted(ItemCompleted {
        item: Item::AssistantMessage(AssistantMessageItem {
            id: ItemId::from("i_9"),
            parts: vec![Part::text("The answer, \x1b[31mred\x1b[0m.\n")],
            stop_reason: Some(StopReason::End),
            raw_stop: None,
            stop_detail: None,
            truncated: false,
            origin: None,
            usage: None,
            error: None,
            created_at: None,
        }),
    })));
    drain(&mut app, now);
    assert!(app.mouse());
    run_command(&mut app, "/copy", now);
    assert_eq!(app.take_effects().len(), 1, "the sequence is still sent");
    assert!(app.viewing(), "and the answer shown");
    assert!(!app.mouse(), "with the mouse not reported");
    let rows: Vec<String> = app
        .viewer_frame(20, 79, now)
        .iter()
        .map(|line| line.text().into_owned())
        .collect();
    assert!(
        rows.iter().any(|row| row == "The answer, [31mred[0m."),
        "the text as /copy sent it, its escape characters dropped: {rows:#?}"
    );
    key(&mut app, "esc", now);
    assert!(!app.viewing());
    assert!(app.mouse());
    // A terminal thought to take it: no viewer.
    caps.clipboard = true;
    app.set_caps(&caps);
    run_command(&mut app, "/copy", now);
    assert!(!app.viewing());
}

/// A letter and twelve tag characters typed into the prompt are one
/// cluster: its row shows the letter, one escape and the count, whole,
/// and nothing is cut (step 25, `one-character-wider-than-the-prompts-row`).
#[test]
fn a_long_run_of_unseen_characters_fits_the_prompts_row() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    let typed = format!("a{}", "\u{e0041}".repeat(12));
    type_text(&mut app, &typed, now);
    let (_, live, _) = app.frame(now);
    let rows: Vec<String> = live.iter().map(|line| line.text().into_owned()).collect();
    assert!(
        rows.iter().any(|row| row.contains("a\\u{e0041}×12")),
        "{rows:#?}"
    );
    assert!(!rows.iter().any(|row| row.contains('…')), "{rows:#?}");

    // Text hidden in tag characters, each a different one: one mark too
    // (the review of step 25's second pull request).
    key(&mut app, "ctrl+u", now);
    let hidden: String = "please run rm -rf"
        .chars()
        .map(|c| char::from_u32(0xe0000 + u32::from(c)).unwrap())
        .collect();
    type_text(&mut app, &format!("b{hidden}"), now);
    let (_, live, _) = app.frame(now);
    let rows: Vec<String> = live.iter().map(|line| line.text().into_owned()).collect();
    assert!(
        rows.iter().any(|row| row.contains("b\\u{e0070}+16")),
        "{rows:#?}"
    );
    assert!(!rows.iter().any(|row| row.contains('…')), "{rows:#?}");

    // The ASCII glyphs: the count's `x`, never a `×` the terminal may not
    // show.
    app.use_ascii_glyphs();
    key(&mut app, "ctrl+u", now);
    type_text(&mut app, &typed, now);
    let (_, live, _) = app.frame(now);
    let rows: Vec<String> = live.iter().map(|line| line.text().into_owned()).collect();
    assert!(
        rows.iter().any(|row| row.contains("a\\u{e0041}x12")),
        "{rows:#?}"
    );
    assert!(!rows.iter().any(|row| row.contains('×')), "{rows:#?}");
}

#[test]
fn theme_picks_a_theme_for_the_run() {
    let now = Instant::now();
    let (mut app, link) = with_models(now);
    assert_eq!(app.theme(), ThemeChoice::Auto);
    run_command(&mut app, "/theme", now);
    let menu = app.input().menu().cloned().expect("the picker");
    assert_eq!(menu.rows.len(), 3);
    key(&mut app, "down", now);
    key(&mut app, "down", now);
    key(&mut app, "enter", now);
    assert_eq!(app.theme(), ThemeChoice::Light);
    let _ = link;
}

/// A turn `t_{turn}` with a finished round for each of `commands`: a call
/// of the shell, then its result, `output` its text.
fn rounds(app: &mut App, link: &Scripted, turn: u64, commands: &[(&str, &str)], now: Instant) {
    let with_turn = |inbound: Inbound| match inbound {
        Inbound::Event(mut event) => {
            event.turn_id = Some(TurnId::from(format!("t_{turn}").as_str()));
            Inbound::Event(event)
        }
        other => other,
    };
    link.give(with_turn(event(Event::TurnStarted(TurnStarted {}))));
    for (n, (command, output)) in commands.iter().enumerate() {
        let id = format!("{turn}_{n}");
        link.give(with_turn(event(Event::ItemCompleted(ItemCompleted {
            item: Item::AssistantMessage(AssistantMessageItem {
                id: ItemId::from(format!("m{id}").as_str()),
                parts: vec![Part::ToolCall(cineris_protocol::message::ToolCallPart {
                    id: CallId::from(format!("c{id}").as_str()),
                    name: "shell".to_owned(),
                    arguments: serde_json::json!({"command": command}),
                    raw: None,
                })],
                stop_reason: Some(StopReason::ToolCalls),
                raw_stop: None,
                stop_detail: None,
                truncated: false,
                origin: None,
                usage: None,
                error: None,
                created_at: None,
            }),
        }))));
        link.give(with_turn(event(Event::ItemCompleted(ItemCompleted {
            item: Item::ToolResult(cineris_protocol::item::ToolResultItem {
                id: ItemId::from(format!("r{id}").as_str()),
                call_id: CallId::from(format!("c{id}").as_str()),
                tool: "shell".to_owned(),
                outcome: cineris_protocol::item::ToolOutcome::Success,
                content: vec![Part::text(*output)],
                payload: Some(serde_json::json!({"exit_code": 0, "output": output})),
                artifacts: Vec::new(),
                duration_ms: Some(100),
                created_at: None,
                replaced: None,
            }),
        }))));
    }
    drain(app, now);
    let _ = app.frame(now);
    app.drawn(now);
}

/// `/view`, or `Ctrl+O`, opens the session full screen: a title row, the
/// transcript with its boxes closed and the latest selected, and the keys;
/// `Up` and `Down` move between boxes, `Enter` opens one with all its
/// output, and `Esc` returns.
#[test]
fn the_viewer_moves_between_boxes_and_opens_the_selected_one() {
    let now = Instant::now();
    let (mut app, link) = with_models(now);
    let long: String = (1..=30).map(|n| format!("line {n}\n")).collect();
    rounds(
        &mut app,
        &link,
        2,
        &[("cargo build", "built"), ("cargo test", &long)],
        now,
    );
    rounds(&mut app, &link, 3, &[("cargo fmt", "formatted")], now);
    run_command(&mut app, "/view", now);
    assert!(app.viewing());
    let rows = text(&app.viewer_frame(60, 100, now));
    assert_eq!(rows.len(), 60);
    assert!(rows[0].starts_with(" Viewer   ~/src/app"), "{rows:#?}");
    assert!(rows[0].contains("turns 2 and 3"), "{rows:#?}");
    assert!(rows[0].ends_with("esc returns to the session"), "{rows:#?}");
    let keys = &rows[59];
    assert!(keys.contains("up/down moves between boxes"), "{keys}");
    assert!(keys.ends_with("box 3 of 3"), "{keys}");
    assert!(keys.contains("enter expands"), "{keys}");
    // The selected box says so on its own border; the others do not.
    let labelled: Vec<&String> = rows
        .iter()
        .filter(|row| row.starts_with('╰') && row.contains("enter expands"))
        .collect();
    assert_eq!(labelled.len(), 1, "{rows:#?}");

    // Up to the second box, the long output's, and open it: all of it.
    key(&mut app, "up", now);
    let rows = text(&app.viewer_frame(60, 100, now));
    assert!(rows[59].ends_with("box 2 of 3"), "{rows:#?}");
    assert!(
        !rows.iter().any(|row| row.contains("line 1 ")),
        "closed, it shows no output"
    );
    key(&mut app, "enter", now);
    let rows = text(&app.viewer_frame(60, 100, now));
    assert!(rows[59].contains("enter collapses"), "{rows:#?}");
    for n in [1, 15, 30] {
        assert!(
            rows.iter().any(|row| row.contains(&format!("line {n}"))),
            "line {n} of the output is not in the open box: {rows:#?}"
        );
    }
    key(&mut app, "enter", now);
    let rows = text(&app.viewer_frame(60, 100, now));
    assert!(!rows.iter().any(|row| row.contains("line 15")));

    key(&mut app, "esc", now);
    assert!(!app.viewing());
    let _ = link;
}

/// `/view n` opens the box `n` open; in a window too short for it the box's
/// top is shown, and the page keys scroll.
#[test]
fn view_n_opens_that_box_and_the_page_keys_scroll() {
    let now = Instant::now();
    let (mut app, link) = with_models(now);
    let long: String = (1..=40).map(|n| format!("line {n}\n")).collect();
    rounds(
        &mut app,
        &link,
        1,
        &[("cargo test", &long), ("cargo fmt", "formatted")],
        now,
    );
    run_command(&mut app, "/view 1", now);
    let rows = text(&app.viewer_frame(20, 100, now));
    assert_eq!(rows.len(), 20);
    assert!(rows[19].ends_with("box 1 of 2"), "{rows:#?}");
    assert!(rows[19].contains("enter collapses"), "{rows:#?}");
    assert!(
        rows.iter().any(|row| row.contains("cargo test")),
        "the box's top: {rows:#?}"
    );
    assert!(!rows.iter().any(|row| row.contains("line 40")));
    key(&mut app, "pagedown", now);
    key(&mut app, "pagedown", now);
    let rows = text(&app.viewer_frame(20, 100, now));
    assert!(rows.iter().any(|row| row.contains("line 40")), "{rows:#?}");
    key(&mut app, "home", now);
    let rows = text(&app.viewer_frame(20, 100, now));
    assert!(
        rows[2].contains("Cineris") || rows.iter().any(|row| row.contains("Cineris")),
        "{rows:#?}"
    );
    let _ = link;
}

/// `/` searches: what is typed shows in the key row, `Enter` scrolls to the
/// next row that holds it, and a search that finds nothing says so.
#[test]
fn the_viewer_searches_and_says_when_nothing_is_found() {
    let now = Instant::now();
    let (mut app, link) = with_models(now);
    let long: String = (1..=40).map(|n| format!("row {n}\n")).collect();
    rounds(&mut app, &link, 1, &[("cargo test", &long)], now);
    run_command(&mut app, "/view 1", now);
    key(&mut app, "home", now);
    let _ = app.viewer_frame(12, 100, now);
    key(&mut app, "/", now);
    type_text(&mut app, "row 33", now);
    let rows = text(&app.viewer_frame(12, 100, now));
    assert!(rows[11].starts_with(" / row 33"), "{rows:#?}");
    key(&mut app, "enter", now);
    let rows = text(&app.viewer_frame(12, 100, now));
    assert!(
        rows[2].contains("row 33"),
        "the match at the top: {rows:#?}"
    );
    key(&mut app, "/", now);
    type_text(&mut app, "nowhere", now);
    key(&mut app, "enter", now);
    let rows = text(&app.viewer_frame(12, 100, now));
    assert!(rows[11].contains("no match"), "{rows:#?}");
    key(&mut app, "esc", now);
    assert!(!app.viewing());
    let _ = link;
}

/// A resumed session's history is drawn under its header; of the events
/// that came while it was read, those it already holds are dropped and the
/// later ones follow it.
#[test]
fn a_resumed_session_draws_its_history_then_what_came_after() {
    let now = Instant::now();
    let (mut app, link) = app_opening(now, None, Open::Resume(SessionId::from(SESSION)));
    let _ = app.frame(now);
    app.drawn(now);
    let (open, _) = link
        .take_sent()
        .into_iter()
        .find(|(_, op)| matches!(op, Op::SessionOpen(_)))
        .expect("the open");
    let stored = session().seq(5).build();
    link.give(Inbound::Done(
        open,
        Ok(OpResult::SessionOpen(SessionResult { session: stored })),
    ));
    drain(&mut app, now);
    let (read, params) = link
        .take_sent()
        .into_iter()
        .find_map(|(ticket, op)| match op {
            Op::SessionRead(params) => Some((ticket, params)),
            _ => None,
        })
        .expect("the history is read");
    assert_eq!(params.session_id, SessionId::from(SESSION));
    let notice = |seq: u64, text: &str| {
        Inbound::Event(SessionEvent {
            session_id: SessionId::from(SESSION),
            seq,
            turn_id: None,
            event: Event::Notice(cineris_protocol::event::Notice::Info(
                cineris_protocol::event::InfoNotice {
                    message: text.to_owned(),
                },
            )),
        })
    };
    // The open's own notice, an answer the history holds, and a notice
    // after the read.
    link.give(notice(3, "said at the open"));
    link.give(Inbound::Event(SessionEvent {
        session_id: SessionId::from(SESSION),
        seq: 4,
        turn_id: None,
        event: Event::ItemCompleted(ItemCompleted {
            item: Item::AssistantMessage(AssistantMessageItem {
                id: ItemId::from("i_3"),
                parts: vec![Part::text("already in the history\n")],
                stop_reason: Some(StopReason::End),
                raw_stop: None,
                stop_detail: None,
                truncated: false,
                origin: None,
                usage: None,
                error: None,
                created_at: None,
            }),
        }),
    }));
    link.give(notice(6, "after the read"));
    drain(&mut app, now);
    let user = Item::UserMessage(UserMessageItem {
        id: ItemId::from("i_1"),
        parts: vec![Part::text("fix the build")],
        delivery: None,
        command: None,
        created_at: None,
    });
    let answer = Item::AssistantMessage(AssistantMessageItem {
        id: ItemId::from("i_2"),
        parts: vec![Part::text("It builds now.\n")],
        stop_reason: Some(StopReason::End),
        raw_stop: None,
        stop_detail: None,
        truncated: false,
        origin: None,
        usage: None,
        error: None,
        created_at: None,
    });
    link.give(Inbound::Done(
        read,
        Ok(OpResult::SessionRead(
            cineris_protocol::methods::SessionReadResult {
                items: vec![user, answer],
                incomplete: Vec::new(),
                next_cursor: None,
                seq: 5,
                masked: 0,
                redacted: false,
            },
        )),
    ));
    drain(&mut app, now);
    let mut scrollback = Vec::new();
    let live = screen(&mut app, now, &mut scrollback);
    let all = [scrollback, live].concat();
    let at = |what: &str| {
        all.iter()
            .position(|line| line.contains(what))
            .unwrap_or_else(|| panic!("{what}: {all:#?}"))
    };
    assert!(at("Cineris") < at("fix the build"));
    assert!(at("fix the build") < at("It builds now."));
    assert!(at("It builds now.") < at("after the read"));
    assert!(at("said at the open") > at("Cineris"));
    assert!(
        !all.iter()
            .any(|line| line.contains("already in the history")),
        "{all:#?}"
    );
}

/// A new session has no history to read, though its open said something.
#[test]
fn a_new_session_reads_no_history() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    let _ = app.frame(now);
    app.drawn(now);
    let (open, _) = link
        .take_sent()
        .into_iter()
        .find(|(_, op)| matches!(op, Op::SessionNew(_)))
        .expect("the open");
    let new = session().seq(3).build();
    link.give(Inbound::Done(
        open,
        Ok(OpResult::SessionNew(SessionResult { session: new })),
    ));
    drain(&mut app, now);
    let sent = link.take_sent();
    assert!(
        !sent.iter().any(|(_, op)| matches!(op, Op::SessionRead(_))),
        "{sent:#?}"
    );
}

/// `Ctrl+G` hands the terminal back from the loop for the external editor;
/// with a terminal that cannot be handed over (the test's own) the prompt
/// stays as it was and the reason is said.
#[test]
fn ctrl_g_leaves_the_loop_for_the_editor_and_the_prompt_stays() {
    use cineris_term::Ready;
    let base = Instant::now();
    let (mut app, link) = app(base);
    link.give(Inbound::Done(
        Ticket(1),
        Ok(OpResult::SessionNew(SessionResult {
            session: session().build(),
        })),
    ));
    let written = Arc::new(Mutex::new(Vec::new()));
    let device = Played {
        steps: [
            (Ready::Woken, Vec::new()),
            (Ready::Input, b"hi".to_vec()),
            (Ready::Timeout, Vec::new()),
            // Ctrl+G.
            (Ready::Input, b"\x07".to_vec()),
            (Ready::Timeout, Vec::new()),
        ]
        .into_iter()
        .collect(),
        written: Arc::clone(&written),
        waits: Arc::new(Mutex::new(Vec::new())),
        base,
        elapsed: Duration::ZERO,
    };
    let mut terminal = cineris_term::Terminal::with_device(device, caps()).expect("the terminal");
    let ended = run(&mut terminal, &mut app);
    assert!(
        matches!(&ended, Err(error) if error.to_string() == "the script has ended"),
        "{ended:?}"
    );
    assert_eq!(app.input().editor().expanded(), "hi");
    let shown = String::from_utf8_lossy(&written.lock().unwrap_or_else(PoisonError::into_inner))
        .into_owned();
    assert!(
        shown.contains("The external editor gave nothing back"),
        "{shown}"
    );
}

/// `/status` names a project marked never, with the commands that change
/// it (the owner's answer of 2026-11-15).
#[test]
fn status_says_a_project_is_marked_never_and_how_to_change_it() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    let never = session()
        .trust(cineris_protocol::session::TrustStanding::Never)
        .build();
    opened_with(&mut app, &link, now, never);
    let _ = link.take_sent();
    run_command(&mut app, "/status", now);
    let (ticket, _) = link
        .take_sent()
        .into_iter()
        .find(|(_, op)| matches!(op, Op::ConfigGet(_)))
        .expect("config/get");
    link.give(Inbound::Done(
        ticket,
        Ok(OpResult::ConfigGet(
            cineris_protocol::methods::ConfigGetResult {
                config: serde_json::Map::new(),
                origins: Default::default(),
                ..Default::default()
            },
        )),
    ));
    drain(&mut app, now);
    let all = notices(&mut app, now);
    assert!(all.contains("trust      never"), "{all}");
    assert!(all.contains("cineris permissions trust"), "{all}");
}

/// The width of the widest line of a frame's text from [`app_frame`], its
/// style markers and the closing `|` taken off.
fn widest_line(frame: &str) -> usize {
    frame
        .lines()
        .filter(|line| !line.starts_with("==") && !line.starts_with("--"))
        .filter(|line| !line.starts_with("cursor at"))
        .map(|line| {
            let mut inside = false;
            line.trim_end_matches('|')
                .chars()
                .filter(|c| match c {
                    '{' => {
                        inside = true;
                        false
                    }
                    '}' => {
                        inside = false;
                        false
                    }
                    _ => !inside,
                })
                .count()
        })
        .max()
        .unwrap_or(0)
}

/// The snapshot helper draws the application's real frame at the size it is
/// given, and says the size and where the cursor goes.
#[test]
fn an_app_frame_snapshot_is_drawn_at_the_size_it_is_asked_for() {
    let now = Instant::now();
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    let narrow = app_frame(&mut app, now, 60, 12);
    let wide = app_frame(&mut app, now, 120, 12);
    assert!(narrow.starts_with("== 60 columns, 12 rows\n"), "{narrow}");
    assert!(wide.starts_with("== 120 columns, 12 rows\n"), "{wide}");
    // The views get one column less than the window.
    assert!(widest_line(&narrow) <= 59, "{narrow}");
    assert!(widest_line(&wide) > 100, "{wide}");
    assert!(narrow.contains("\ncursor at row "), "{narrow}");
    // The first frame commits the header; the next has nothing left to.
    assert!(narrow.contains("-- committed: 6 lines\n"), "{narrow}");
    assert!(wide.contains("-- committed: 0 lines\n"), "{wide}");
}

/// A [`Played`] terminal that also keeps each change of its exclusive mode.
struct Closing {
    played: Played,
    modes: Arc<Mutex<Vec<bool>>>,
}

impl cineris_term::Device for Closing {
    fn size(&self) -> std::io::Result<(u16, u16)> {
        self.played.size()
    }
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<()> {
        self.played.write(bytes)
    }
    fn wait(
        &mut self,
        timeout: Option<Duration>,
        into: &mut Vec<u8>,
    ) -> std::io::Result<cineris_term::Ready> {
        self.played.wait(timeout, into)
    }
    fn waker(&self) -> cineris_term::Waker {
        self.played.waker()
    }
    fn suspend(&mut self) {
        self.played.suspend();
    }
    fn leave(&mut self) {}
    fn now(&self) -> Instant {
        self.played.now()
    }
    fn exclusive(&mut self, on: bool) -> std::io::Result<()> {
        self.modes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(on);
        Ok(())
    }
}

/// A played terminal of `steps`, from `base`, and what it writes.
fn played(steps: Vec<(cineris_term::Ready, Vec<u8>)>, base: Instant) -> Played {
    Played {
        steps: steps.into_iter().collect(),
        written: Arc::new(Mutex::new(Vec::new())),
        waits: Arc::new(Mutex::new(Vec::new())),
        base,
        elapsed: Duration::ZERO,
    }
}

/// Through the loop (the signed approvals): while the approvals' password
/// is asked, the terminal is closed to other programs, from the frame that
/// first draws the dialog until the frame after it has gone; and open again
/// after.
#[test]
fn the_loop_closes_the_terminal_to_others_while_the_password_is_asked() {
    use cineris_term::Ready;
    let base = Instant::now();
    let (mut app, link) = app(base);
    link.give(Inbound::Done(
        Ticket(1),
        Ok(OpResult::SessionNew(SessionResult {
            session: session().build(),
        })),
    ));
    app.ask_password(
        crate::secret::PasswordAsk::new(crate::secret::Purpose::Sign, vec!["x".to_owned()]),
        |_, _| {},
    );
    let modes = Arc::new(Mutex::new(Vec::new()));
    let device = Closing {
        // The core's waker; then `Ctrl+C`, which answers the dialog with
        // nothing whenever it comes; then nothing more has arrived, and the
        // frame after it is drawn.
        played: played(
            vec![
                (Ready::Woken, Vec::new()),
                (Ready::Input, b"\x03".to_vec()),
                (Ready::Timeout, Vec::new()),
            ],
            base,
        ),
        modes: Arc::clone(&modes),
    };
    let mut terminal = cineris_term::Terminal::with_device(device, caps()).expect("the terminal");
    let ended = run(&mut terminal, &mut app);
    assert!(
        matches!(&ended, Err(error) if error.to_string() == "the script has ended"),
        "{ended:?}"
    );
    assert!(!app.asking_password());
    assert_eq!(
        *modes.lock().unwrap_or_else(PoisonError::into_inner),
        [true, false]
    );
    assert!(!terminal.is_exclusive());
}

/// Through the loop (the signed approvals): a paste the loop reads is
/// written over once it is done with, where it reads keys between frames
/// and where it reads them between batches of what came from the core.
#[test]
fn the_loop_writes_over_each_paste_it_reads() {
    use cineris_term::Ready;
    let wiped = || crate::secret::password::PASTES_WIPED.with(std::cell::Cell::get);
    // Between frames.
    let base = Instant::now();
    let (mut app, link) = app(base);
    link.give(Inbound::Done(
        Ticket(1),
        Ok(OpResult::SessionNew(SessionResult {
            session: session().build(),
        })),
    ));
    let mut terminal = cineris_term::Terminal::with_device(
        played(
            vec![
                (Ready::Woken, Vec::new()),
                (Ready::Input, b"\x1b[200~pasted\x1b[201~".to_vec()),
            ],
            base,
        ),
        caps(),
    )
    .expect("the terminal");
    let before = wiped();
    let _ = run(&mut terminal, &mut app);
    assert_eq!(wiped() - before, 1, "between frames");
    assert_eq!(app.input().editor().expanded(), "pasted");

    // Between batches: more came from the core than one batch takes.
    let (mut app, link) = crate::testkit::app(base);
    link.give(Inbound::Done(
        Ticket(1),
        Ok(OpResult::SessionNew(SessionResult {
            session: session().build(),
        })),
    ));
    for _ in 0..(crate::app::BATCH * 3) {
        link.give(event(Event::TurnStarted(
            cineris_protocol::event::TurnStarted {},
        )));
    }
    let mut terminal = cineris_term::Terminal::with_device(
        played(
            vec![
                (Ready::Woken, Vec::new()),
                (Ready::Input, b"\x1b[200~between\x1b[201~".to_vec()),
            ],
            base,
        ),
        caps(),
    )
    .expect("the terminal");
    let before = wiped();
    let _ = run(&mut terminal, &mut app);
    assert_eq!(wiped() - before, 1, "between batches");
}

/// The person's approvals for the tests of what was typed before the first
/// frame: a key set up and locked, `to_use` as given; and the person's
/// input, `during`, arriving at the terminal while the program decides it,
/// which `takes` that long on the terminal's clock, `elapsed`.
struct TypedWhileDeciding {
    arriving: Arc<Mutex<Vec<u8>>>,
    during: Vec<u8>,
    elapsed: Arc<Mutex<Duration>>,
    takes: Duration,
    to_use: bool,
    state: crate::app::approvals::ApprovalsState,
}

impl crate::app::Approvals for TypedWhileDeciding {
    fn to_use(&self) -> bool {
        // The call reads the key and the pins: the person, who sees the
        // first frame, types meanwhile.
        self.arriving
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(&self.during);
        *self.elapsed.lock().unwrap_or_else(PoisonError::into_inner) += self.takes;
        self.to_use
    }
    fn state(&self) -> crate::app::approvals::ApprovalsState {
        self.state
    }
    fn why_not_asked(&self) -> Option<String> {
        None
    }
    fn unlock(&self, _: &cineris_base::Password) -> Result<(), crate::app::approvals::Refused> {
        Ok(())
    }
    fn set_up(&self, _: &cineris_base::Password) -> Result<(), crate::app::approvals::Refused> {
        Ok(())
    }
    fn sign(
        &self,
        _: &cineris_base::Password,
        _: &cineris_protocol::methods::ApprovalProposal,
    ) -> Result<String, crate::app::approvals::Refused> {
        Ok(String::new())
    }
}

/// A terminal whose input is what has arrived by the time it is read: all
/// of it at once, and a pause when nothing has. Its first pause, the read
/// before the first frame finding nothing more, lasts `stopped`; in its
/// second, `later` arrives after `gap`. It ends after a few pauses. Its
/// clock, `elapsed`, is shared with the approvals, whose call takes time.
struct Arriving {
    arrived: Arc<Mutex<Vec<u8>>>,
    later: Vec<u8>,
    stopped: Duration,
    gap: Duration,
    base: Instant,
    elapsed: Arc<Mutex<Duration>>,
    pauses: usize,
}

impl cineris_term::Device for Arriving {
    fn size(&self) -> std::io::Result<(u16, u16)> {
        Ok((100, 30))
    }
    fn write(&mut self, _: &[u8]) -> std::io::Result<()> {
        Ok(())
    }
    fn wait(
        &mut self,
        timeout: Option<Duration>,
        into: &mut Vec<u8>,
    ) -> std::io::Result<cineris_term::Ready> {
        let mut arrived = self.arrived.lock().unwrap_or_else(PoisonError::into_inner);
        let mut elapsed = self.elapsed.lock().unwrap_or_else(PoisonError::into_inner);
        if arrived.is_empty() {
            self.pauses += 1;
            // The first pause is the read before the first frame; `later`
            // comes in the second, once the approvals are decided.
            if self.pauses == 1 {
                *elapsed += self.stopped;
            }
            if self.pauses == 2 && !self.later.is_empty() {
                *elapsed += self.gap;
                arrived.append(&mut self.later);
                return Ok(cineris_term::Ready::Timeout);
            }
            if self.pauses > 3 {
                return Err(std::io::Error::other("the script has ended"));
            }
            *elapsed += timeout.unwrap_or(Duration::from_secs(1));
            return Ok(cineris_term::Ready::Timeout);
        }
        *elapsed += Duration::from_millis(1);
        into.append(&mut arrived);
        Ok(cineris_term::Ready::Input)
    }
    fn waker(&self) -> cineris_term::Waker {
        cineris_term::Waker::new(|| {})
    }
    fn suspend(&mut self) {}
    fn leave(&mut self) {}
    fn now(&self) -> Instant {
        self.base + *self.elapsed.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// What a start of the loop leaves: the input box, the pastes written
/// over, and the application, for its look and dialogs.
struct Started {
    typed: String,
    wiped: usize,
    app: App,
}

/// Runs the loop with `before` arrived before the first frame, `during`
/// arriving while the approvals are decided (`to_use` and `state`), and
/// `later` after a quiet gap.
fn started(
    before: &[u8],
    during: &[u8],
    later: &[u8],
    to_use: bool,
    state: crate::app::approvals::ApprovalsState,
) -> Started {
    let timed = Timed {
        stopped: Duration::ZERO,
        gap: Duration::from_secs(2),
        takes: Duration::ZERO,
    };
    started_timed(before, during, later, to_use, state, timed)
}

/// How long the person stopped before the first frame was written, after
/// what came `before` it, the gap before `later` came after it, and how
/// long the approvals' call took.
struct Timed {
    stopped: Duration,
    gap: Duration,
    takes: Duration,
}

/// [`started`], with the pauses `timed` says.
fn started_timed(
    before: &[u8],
    during: &[u8],
    later: &[u8],
    to_use: bool,
    state: crate::app::approvals::ApprovalsState,
    timed: Timed,
) -> Started {
    let base = Instant::now();
    let arrived = Arc::new(Mutex::new(before.to_vec()));
    let elapsed = Arc::new(Mutex::new(Duration::ZERO));
    let approvals = Arc::new(TypedWhileDeciding {
        arriving: Arc::clone(&arrived),
        during: during.to_vec(),
        elapsed: Arc::clone(&elapsed),
        takes: timed.takes,
        to_use,
        state,
    });
    let (mut app, _link) = crate::testkit::app_with_approvals(base, approvals);
    let device = Arriving {
        arrived,
        later: later.to_vec(),
        stopped: timed.stopped,
        gap: timed.gap,
        base,
        elapsed,
        pauses: 0,
    };
    let mut terminal = cineris_term::Terminal::with_device(device, caps()).expect("the terminal");
    let wiped = || crate::secret::password::PASTES_WIPED.with(std::cell::Cell::get);
    let before_wiped = wiped();
    let _ = run(&mut terminal, &mut app);
    drop(terminal);
    Started {
        typed: app.input().editor().expanded(),
        wiped: wiped() - before_wiped,
        app,
    }
}

const LOCKED: crate::app::approvals::ApprovalsState = crate::app::approvals::ApprovalsState::Locked;

/// With approvals set up and none to use, when nothing was typed before the
/// first frame, what the person types at that frame while the program
/// decides is kept: the call that decides reads the key and the pins, and
/// a person's first keys were lost to it (the review of step 29's third
/// pull request, where a terminal test's request never reached the input
/// box).
#[test]
fn a_key_typed_at_the_first_frame_is_kept_while_the_approvals_are_decided() {
    let started = started(b"", b"late", b"", false, LOCKED);
    assert_eq!(started.typed, "late");
}

/// Typing that began before the first frame and runs on across it is
/// thrown away up to a quiet gap, so that a password typed ahead is never
/// half kept; what is typed after the gap is kept.
#[test]
fn typing_run_on_across_the_first_frame_is_thrown_away_until_a_quiet_gap() {
    let started = started(b"hunt", b"er2", b"later", false, LOCKED);
    assert_eq!(started.typed, "later");
}

/// The quiet gap counts from the last key typed ahead, not from the first
/// frame: a person who typed, stopped, and waited for the program to show
/// has the first key they type at it taken (a terminal test's quit, typed
/// as soon as the screen showed, was thrown away when it counted from the
/// frame).
#[test]
fn typing_that_stopped_a_quiet_before_the_first_frame_does_not_run_on() {
    let timed = Timed {
        stopped: Duration::from_secs(2),
        gap: Duration::from_millis(10),
        takes: Duration::ZERO,
    };
    let started = started_timed(b"hunter2", b"", b"late", false, LOCKED, timed);
    assert_eq!(started.typed, "late");
}

/// Time the loop was not reading is never quiet: typing that runs on
/// across the first frame, read only once a slow call to decide returns
/// (a cold disk, a loaded machine), is thrown away as after a quick one.
#[test]
fn typing_run_on_through_a_slow_decision_is_thrown_away() {
    for takes in [Duration::from_millis(50), Duration::from_millis(1500)] {
        let timed = Timed {
            stopped: Duration::ZERO,
            gap: Duration::from_secs(2),
            takes,
        };
        let started = started_timed(b"hunt", b"er2", b"", false, LOCKED, timed);
        assert_eq!(started.typed, "", "a call of {takes:?}");
    }
}

/// A way out is never held back by typing that runs on from before the
/// first frame, and is no part of a password: `Ctrl+D` within the quiet,
/// on the empty prompt, ends the program.
#[test]
fn ctrl_d_within_the_quiet_after_typing_ahead_ends_the_program() {
    let timed = Timed {
        stopped: Duration::ZERO,
        gap: Duration::from_millis(10),
        takes: Duration::ZERO,
    };
    let started = started_timed(b"hunter2", b"", b"\x04", false, LOCKED, timed);
    assert_eq!(started.typed, "");
    assert!(started.app.exit().is_some());
}

/// `Ctrl+C` within the quiet is taken as at any time (on the idle, empty
/// prompt, a second one quits), and the run goes on for the keys after it:
/// a key read with it is still thrown away.
#[test]
fn ctrl_c_within_the_quiet_after_typing_ahead_is_taken() {
    let timed = Timed {
        stopped: Duration::ZERO,
        gap: Duration::from_millis(10),
        takes: Duration::ZERO,
    };
    let started = started_timed(b"hunter2", b"", b"\x03x", false, LOCKED, timed);
    assert_eq!(started.typed, "");
    assert!(started.app.input().quit_armed());
}

/// A paste whose start came before the first frame and whose end came
/// after it is thrown away whole, and written over.
#[test]
fn a_paste_split_across_the_first_frame_is_thrown_away() {
    let started = started(b"\x1b[200~hunter", b"2pass\x1b[201~", b"", false, LOCKED);
    assert!(!started.typed.contains("hunter"), "{:?}", started.typed);
    assert!(!started.typed.contains("pass"), "{:?}", started.typed);
    assert_eq!(started.wiped, 1);
}

/// A whole paste before the first frame is thrown away and written over;
/// what is typed after a quiet gap is kept.
#[test]
fn a_whole_paste_before_the_first_frame_is_thrown_away() {
    let started = started(
        b"\x1b[200~hunter2pass\x1b[201~",
        b"",
        b"later",
        false,
        LOCKED,
    );
    assert_eq!(started.typed, "later");
    assert_eq!(started.wiped, 1);
}

/// What is thrown away is the typing: a terminal's reply that came before
/// the first frame (its background, light) is still applied.
#[test]
fn a_reply_before_the_first_frame_is_applied_when_the_typing_is_thrown_away() {
    let started = started(b"x\x1b]11;rgb:ff/ff/ff\x1b\\", b"", b"", false, LOCKED);
    assert_eq!(started.typed, "");
    assert_eq!(
        started.app.look().theme.background(),
        crate::theme::Background::Light
    );
}

/// With nothing to throw away (no key set up), what was typed before the
/// first frame reaches the input box.
#[test]
fn with_no_key_set_up_keys_before_the_first_frame_reach_the_input_box() {
    let started = started(
        b"early",
        b"",
        b"",
        false,
        crate::app::approvals::ApprovalsState::NotSetUp,
    );
    assert_eq!(started.typed, "early");
}

/// With approvals to use, a paste before the first frame goes to the
/// password's dialog, which drops it, not ready for it, and it is written
/// over; nothing of it is in the input box.
#[test]
fn with_approvals_to_use_a_paste_before_the_first_frame_is_dropped_and_wiped() {
    let started = started(b"\x1b[200~hunter2pass\x1b[201~", b"", b"", true, LOCKED);
    assert!(started.app.asking_password());
    assert_eq!(started.typed, "");
    assert_eq!(started.wiped, 1);
}

/// A `Ctrl+D` before the first frame, kept, ends the program: a paste after
/// it in the same batch is written over all the same.
#[test]
fn what_is_left_of_the_batch_when_the_program_ends_is_written_over() {
    let started = started(
        b"\x04\x1b[200~hunter2pass\x1b[201~",
        b"",
        b"",
        false,
        crate::app::approvals::ApprovalsState::NotSetUp,
    );
    assert!(started.app.exit().is_some());
    assert_eq!(started.wiped, 1);
}
