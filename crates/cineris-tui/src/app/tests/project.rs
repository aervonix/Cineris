//! The project panel in the application (step 24): when it opens and
//! closes, what each key sends, `y` only on a detail drawn whole, the
//! deletion asked in the row, promote while a turn runs, and hostile text
//! in the frame.

use cineris_base::{FakeClock, SharedClock};
use cineris_protocol::event::ProjectUpdated;
use cineris_protocol::ids::EntryId;
use cineris_protocol::methods::{ProjectEntriesResult, ProjectListParams};
use cineris_protocol::project::{EntryAction, EntryChange, EntryStatus, ProjectEntry};

use super::*;
use crate::app::panels::project::TALLER;
use crate::app::ready::{GRACE, QUIET};
use crate::focus::Target;
use crate::view::project::tests::entries;

/// The time the panel reads: 2026-11-16T12:00:00Z, as the view's tests.
fn clock() -> SharedClock {
    Arc::new(FakeClock::starting_at("2026-11-16T12:00:00Z").expect("a time"))
}

fn project_id(app: &App) -> u64 {
    app.panels().find("project").expect("the project panel")
}

/// Answers every `project/list` sent with `entries`.
fn list(app: &mut App, link: &Scripted, entries: &[ProjectEntry], at: Instant) {
    for (ticket, op) in link.take_sent() {
        if let Op::ProjectList(params) = op {
            assert_eq!(
                params,
                ProjectListParams {
                    session_id: Some(SessionId::from(SESSION)),
                    workspace: None,
                }
            );
            link.give(Inbound::Done(
                ticket,
                Ok(OpResult::ProjectList(ProjectEntriesResult {
                    entries: entries.to_vec(),
                    problems: Vec::new(),
                })),
            ));
        }
    }
    drain(app, at);
}

/// The program's approvals as these tests have them: `state`, and never
/// asked to sign (a command's `y` is offered only where they can sign: the
/// signed approvals' second pull request).
struct Approvals(crate::app::ApprovalsState);

impl crate::app::Approvals for Approvals {
    fn to_use(&self) -> bool {
        false
    }

    fn state(&self) -> crate::app::ApprovalsState {
        self.0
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
        Err(crate::app::approvals::Refused::Failed(
            "these tests sign nothing".to_owned(),
        ))
    }
}

/// An application `rows` high with its session open long before `at`, the
/// project's entries listed as it opened, and a frame drawn; its approvals
/// open.
fn with_entries(at: Instant, rows: usize, entries: &[ProjectEntry]) -> (App, Scripted) {
    with_entries_and(
        at,
        rows,
        entries,
        Some(Arc::new(Approvals(crate::app::ApprovalsState::Open))),
    )
}

/// [`with_entries`], with the program's `approvals`, or none
/// (`cineris attach`).
fn with_entries_and(
    at: Instant,
    rows: usize,
    entries: &[ProjectEntry],
    approvals: Option<Arc<dyn crate::app::Approvals>>,
) -> (App, Scripted) {
    let long_before = at - Duration::from_secs(10);
    let (mut app, link) = match approvals {
        Some(approvals) => crate::testkit::app_with_approvals(long_before, approvals),
        None => app(long_before),
    };
    app.set_clock(clock());
    app.resize(98, rows);
    opened(&mut app, &link, long_before);
    list(&mut app, &link, entries, long_before);
    let _ = app.frame(long_before);
    app.drawn(long_before);
    (app, link)
}

/// One key read at `at`, and the frame the loop draws for it.
fn press(app: &mut App, binding: &str, at: Instant) {
    key(app, binding, at);
    let _ = app.frame(at);
    app.drawn(at);
}

/// `/project` typed long before `at`, its `Enter` at `at`, its list
/// answered and the frame drawn: the panel has the focus. The time it is
/// ready.
fn project_focused(
    app: &mut App,
    link: &Scripted,
    entries: &[ProjectEntry],
    at: Instant,
) -> Instant {
    type_text(app, "/project", at - Duration::from_secs(5));
    key(app, "esc", at - Duration::from_secs(5));
    key(app, "enter", at);
    list(app, link, entries, at);
    let _ = app.frame(at);
    app.drawn(at);
    assert_eq!(
        app.input().focus().focused(),
        Target::Panel(project_id(app))
    );
    at + QUIET
}

/// The changes sent so far, taken, each answered as the core answers one
/// that worked: with `changed`, the entries as they are now.
fn answered(
    app: &mut App,
    link: &Scripted,
    changed: &[ProjectEntry],
    at: Instant,
) -> Vec<EntryChange> {
    let mut sent = proposed_nothing(app, link, at);
    sent.extend(link.take_sent());
    let mut changes = Vec::new();
    for (ticket, op) in sent {
        if let Op::ProjectUpdate(params) = op {
            assert_eq!(params.session_id, Some(SessionId::from(SESSION)));
            assert!(params.add.is_empty());
            changes.extend(params.changes);
            link.give(Inbound::Done(
                ticket,
                Ok(OpResult::ProjectUpdate(ProjectEntriesResult {
                    entries: changed.to_vec(),
                    problems: Vec::new(),
                })),
            ));
        }
    }
    drain(app, at);
    changes
}

/// Every change proposed so far answered as the core answers one that
/// grants nothing (a fact's, or a change the tests' entries need no
/// signature for): the application then sends it as it is.
/// What else was sent is given back.
fn proposed_nothing(app: &mut App, link: &Scripted, at: Instant) -> Vec<(Ticket, Op)> {
    let mut rest = Vec::new();
    for (ticket, op) in link.take_sent() {
        if let Op::ProjectPropose(params) = &op {
            assert_eq!(params.session_id, Some(SessionId::from(SESSION)));
            link.give(Inbound::Done(
                ticket,
                Ok(OpResult::ProjectPropose(
                    cineris_protocol::methods::ProjectProposeResult::default(),
                )),
            ));
        } else {
            rest.push((ticket, op));
        }
    }
    drain(app, at);
    rest
}

/// The changes sent so far, taken and refused with `code` and `message`:
/// a change proposed is refused as it is proposed.
fn refused(
    app: &mut App,
    link: &Scripted,
    code: &str,
    message: &str,
    at: Instant,
) -> Vec<EntryChange> {
    let mut changes = Vec::new();
    for (ticket, op) in link.take_sent() {
        if let Op::ProjectUpdate(params) | Op::ProjectPropose(params) = op {
            changes.extend(params.changes);
            link.give(Inbound::Done(
                ticket,
                Err(ErrorData::new(ErrorKind::Usage, code, message)),
            ));
        }
    }
    drain(app, at);
    changes
}

fn change(id: &str, action: EntryAction, text: Option<&str>) -> EntryChange {
    EntryChange {
        id: EntryId::from(id),
        action,
        text: text.map(str::to_owned),
    }
}

fn live_text(app: &mut App, at: Instant) -> Vec<String> {
    let (_, live, _) = app.frame(at);
    app.drawn(at);
    text(&live)
}

fn notices(app: &mut App, at: Instant) -> String {
    let mut scrollback = Vec::new();
    let _ = screen(app, at, &mut scrollback);
    scrollback.join("\n")
}

#[test]
fn the_project_opens_by_itself_collapsed_when_entries_wait_and_not_otherwise() {
    let now = Instant::now() + Duration::from_secs(20);
    let (mut app, _link) = with_entries(now, 40, &entries());
    let live = live_text(&mut app, now);
    assert!(
        live.iter()
            .any(|row| row == "◇ Project  3 entries wait for review · 1 in use"),
        "{live:#?}"
    );
    assert!(app.input().focus().on_input(), "it takes no focus");
    // Only an entry accepted: nothing waits, and nothing opens.
    let (mut app, _link) = with_entries(now, 40, &entries()[2..3]);
    assert!(!app.panels().is_open(project_id(&app)));
    let live = live_text(&mut app, now);
    assert!(
        !live.iter().any(|row| row.starts_with("◇ Project")),
        "{live:#?}"
    );
}

#[test]
fn slash_project_lists_again_and_opens_it_focused_with_every_entry() {
    let now = Instant::now() + Duration::from_secs(20);
    let (mut app, link) = with_entries(now, 60, &entries()[2..3]);
    let _ = project_focused(&mut app, &link, &entries(), now);
    let live = live_text(&mut app, now);
    for row in [
        "◇ Project  3 entries wait for review · 1 in use",
        "    observed 3 times, learned in session s_1 on 2026-11-14",
    ] {
        assert!(live.iter().any(|shown| shown == row), "{row}: {live:#?}");
    }
    // The focus stays on the entry it started on, by its id, as the list
    // comes: the one accepted, which has nothing to accept.
    assert!(
        live.iter()
            .any(|row| row == "    The parser is hand-written."),
        "{live:#?}"
    );
    assert!(
        live.last().is_some_and(|hint| !hint.contains("y accepts")
            && hint.contains("e edits")
            && hint.contains("x closes")),
        "{live:#?}"
    );
    // `x` closes it, though three wait.
    press(&mut app, "x", now + QUIET);
    assert!(!app.panels().is_open(project_id(&app)));
    assert!(app.input().focus().on_input());
}

#[test]
fn y_accepts_the_focused_entry_once_its_detail_was_drawn_and_the_result_replaces_it() {
    let now = Instant::now() + Duration::from_secs(20);
    let (mut app, link) = with_entries(now, 60, &entries());
    let ready = project_focused(&mut app, &link, &entries(), now);
    press(&mut app, "y", ready);
    let mut accepted = entries()[0].clone();
    accepted.accepted_at = Some(Timestamp::from("2026-11-16T12:00:00Z"));
    assert_eq!(
        answered(&mut app, &link, &[accepted], ready),
        [change("k_1", EntryAction::Accept, None)]
    );
    let live = live_text(&mut app, ready);
    assert!(
        live.iter()
            .any(|row| row == "◇ Project  2 entries wait for review · 2 in use"),
        "{live:#?}"
    );
    // The accepted entry is in use now, after those that wait.
    assert!(
        live.iter()
            .any(|row| row.starts_with("  ✓ command  test: cargo test")),
        "{live:#?}"
    );
}

/// A command's `y` is offered only where the person's approvals can sign
/// its acceptance (the maintainers' answer for the signed approvals'
/// second pull request): with none to sign with, or no password set up,
/// the hint row says why in its place, and `y` sends nothing and says
/// nothing changed. A convention's acceptance grants nothing, and keeps its
/// `y` with no approvals at all.
#[test]
fn a_commands_y_is_offered_only_where_the_approvals_can_sign() {
    let now = Instant::now() + Duration::from_secs(20);
    for (approvals, why) in [
        (None, crate::app::approvals::KNOWLEDGE_NOT_HERE),
        (
            Some(Arc::new(Approvals(crate::app::ApprovalsState::NotSetUp))
                as Arc<dyn crate::app::Approvals>),
            crate::app::approvals::KNOWLEDGE_NOT_SET_UP,
        ),
    ] {
        let (mut app, link) = with_entries_and(now, 60, &entries(), approvals);
        let ready = project_focused(&mut app, &link, &entries(), now);
        let live = live_text(&mut app, ready);
        let hint = live.last().cloned().unwrap_or_default();
        assert!(!hint.contains("y accepts"), "{hint}");
        assert!(hint.contains(why.0), "{hint}");
        key(&mut app, "y", ready);
        let sent = link.take_sent();
        assert!(
            !sent
                .iter()
                .any(|(_, op)| matches!(op, Op::ProjectPropose(_) | Op::ProjectUpdate(_))),
            "nothing sent: {sent:?}"
        );
        let said = notices(&mut app, ready);
        assert!(said.contains("Nothing was changed"), "{said}");
        assert!(said.contains(&why.1[..40]), "{said}");
    }

    // The convention below it, with no approvals: its `y` proposes.
    let (mut app, link) = with_entries_and(now, 60, &entries(), None);
    let ready = project_focused(&mut app, &link, &entries(), now);
    press(&mut app, "down", ready);
    let ready = ready + QUIET;
    let _ = live_text(&mut app, ready);
    let live = live_text(&mut app, ready + QUIET);
    let hint = live.last().cloned().unwrap_or_default();
    assert!(hint.contains("y accepts"), "{hint}");
    press(&mut app, "y", ready + QUIET);
    assert!(
        link.take_sent()
            .iter()
            .any(|(_, op)| matches!(op, Op::ProjectPropose(_))),
        "the convention's acceptance is proposed"
    );

    // With the approvals open, the command's `y` is offered.
    let (mut app, link) = with_entries(now, 60, &entries());
    let ready = project_focused(&mut app, &link, &entries(), now);
    let live = live_text(&mut app, ready);
    let hint = live.last().cloned().unwrap_or_default();
    assert!(hint.contains("y accepts"), "{hint}");
}

/// Before the panel is ready, `y` is typing: it goes to the editor, and
/// the focus with it.
#[test]
fn a_y_before_the_panel_is_ready_is_typing() {
    let now = Instant::now() + Duration::from_secs(20);
    let (mut app, link) = with_entries(now, 60, &entries());
    let _ = project_focused(&mut app, &link, &entries(), now);
    press(&mut app, "y", now + GRACE / 2);
    assert!(answered(&mut app, &link, &[], now).is_empty());
    assert!(app.input().focus().on_input());
}

#[test]
fn y_on_an_entry_whose_detail_does_not_fit_says_to_make_the_window_taller() {
    let now = Instant::now() + Duration::from_secs(20);
    let (mut app, link) = with_entries(now, 20, &entries());
    let ready = project_focused(&mut app, &link, &entries(), now);
    let live = live_text(&mut app, ready);
    assert!(
        live.iter().any(|row| row.starts_with("  ? command")),
        "the entry is drawn: {live:#?}"
    );
    assert!(
        !live.iter().any(|row| row.contains("not run in this build")),
        "its detail is cut: {live:#?}"
    );
    let hint = live.last().cloned().unwrap_or_default();
    assert!(hint.contains("make the window taller to accept"), "{hint}");
    assert!(!hint.contains("y accepts"), "{hint}");
    // Read with no frame after it, so that the frame below commits what
    // it said.
    key(&mut app, "y", ready);
    assert!(
        answered(&mut app, &link, &[], ready).is_empty(),
        "nothing sent"
    );
    let said = notices(&mut app, ready);
    let said = said.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(said.contains(TALLER), "{said}");
    // Taller, the same key accepts, once the detail drawn whole has had
    // its grace.
    app.resize(98, 60);
    let later = ready + Duration::from_secs(2);
    let _ = live_text(&mut app, later);
    press(&mut app, "y", later + GRACE);
    assert_eq!(
        answered(&mut app, &link, &[], later + GRACE),
        [change("k_1", EntryAction::Accept, None)]
    );
}

#[test]
fn p_promotes_an_accepted_entry_and_while_a_turn_runs_the_hint_says_so_and_the_refusal_is_said() {
    let now = Instant::now() + Duration::from_secs(20);
    let (mut app, link) = with_entries(now, 60, &entries());
    app.resize(119, 60);
    let ready = project_focused(&mut app, &link, &entries(), now);
    // A command never accepted has nothing to promote.
    let hint = live_text(&mut app, ready)
        .last()
        .cloned()
        .unwrap_or_default();
    assert!(!hint.contains("promotes"), "{hint}");
    press(&mut app, "p", ready);
    assert!(answered(&mut app, &link, &[], ready).is_empty());
    // The fact, accepted and in use, after the three that wait.
    for _ in 0..3 {
        key(&mut app, "down", ready);
    }
    let _ = live_text(&mut app, ready);
    let ready = ready + Duration::from_secs(2);
    let _ = live_text(&mut app, ready);
    press(&mut app, "p", ready);
    assert_eq!(
        answered(&mut app, &link, &[], ready),
        [change("k_3", EntryAction::Promote, None)]
    );
    // A turn of this session runs: the key says it waits for its end, and
    // the core refuses a promote meanwhile, with its sentence.
    link.give(event(Event::TurnStarted(TurnStarted {})));
    drain(&mut app, ready);
    let live = live_text(&mut app, ready);
    let hint = live.last().cloned().unwrap_or_default();
    assert!(hint.contains("p promotes after this turn"), "{hint}");
    let later = ready + Duration::from_secs(2);
    let _ = live_text(&mut app, later);
    press(&mut app, "p", later);
    let sentence = "A turn of this project is running: promote the entry once it ends.";
    assert_eq!(
        refused(&mut app, &link, "turn_running", sentence, later),
        [change("k_3", EntryAction::Promote, None)]
    );
    assert!(notices(&mut app, later).contains(sentence));
}

/// This client's own prompt starts a turn: `p` says it waits, before the
/// turn's first event.
#[test]
fn a_prompt_sent_says_promote_waits_for_the_turn() {
    let now = Instant::now() + Duration::from_secs(20);
    let (mut app, link) = with_entries(now, 60, &entries());
    app.resize(119, 60);
    let ready = project_focused(&mut app, &link, &entries(), now);
    for _ in 0..3 {
        key(&mut app, "down", ready);
    }
    app.focus_panel(None);
    type_text(&mut app, "go on", ready);
    key(&mut app, "enter", ready);
    app.focus_panel(Some(project_id(&app)));
    for _ in 0..3 {
        key(&mut app, "down", ready);
    }
    let hint = live_text(&mut app, ready)
        .last()
        .cloned()
        .unwrap_or_default();
    assert!(hint.contains("p promotes after this turn"), "{hint}");
}

#[test]
fn an_entry_of_the_repositorys_file_offers_no_edit_or_delete() {
    let now = Instant::now() + Duration::from_secs(20);
    let (mut app, link) = with_entries(now, 60, &entries());
    app.resize(119, 60);
    let ready = project_focused(&mut app, &link, &entries(), now);
    // The shared flaky test, the third that waits.
    for _ in 0..2 {
        key(&mut app, "down", ready);
    }
    let _ = live_text(&mut app, ready);
    let ready = ready + Duration::from_secs(2);
    let hint = live_text(&mut app, ready)
        .last()
        .cloned()
        .unwrap_or_default();
    assert!(
        hint.contains("y accepts") && !hint.contains("edits") && !hint.contains("deletes"),
        "{hint}"
    );
    press(&mut app, "e", ready);
    press(&mut app, "d", ready + Duration::from_secs(1));
    let live = live_text(&mut app, ready + Duration::from_secs(1));
    assert!(
        !live.iter().any(|row| row.contains("delete this entry?")),
        "{live:#?}"
    );
    assert!(app.input().item_edit().is_none(), "no edit began");
    assert!(answered(&mut app, &link, &[], ready).is_empty());
}

/// The question changes the focused row: a `y` read before the grace
/// after it is drawn is no answer, and goes to the editor.
#[test]
fn a_y_straight_after_d_is_typing_not_a_delete() {
    let now = Instant::now() + Duration::from_secs(20);
    let (mut app, link) = with_entries(now, 60, &entries());
    let ready = project_focused(&mut app, &link, &entries(), now);
    key(&mut app, "d", ready);
    key(&mut app, "y", ready);
    let _ = live_text(&mut app, ready);
    assert!(answered(&mut app, &link, &[], ready).is_empty());
    assert!(app.input().focus().on_input());
}

#[test]
fn n_turns_an_entry_off_and_e_edits_its_text_in_the_editor() {
    let now = Instant::now() + Duration::from_secs(20);
    let (mut app, link) = with_entries(now, 60, &entries());
    let ready = project_focused(&mut app, &link, &entries(), now);
    press(&mut app, "n", ready);
    assert_eq!(
        answered(&mut app, &link, &[], ready),
        [change("k_1", EntryAction::Disable, None)]
    );
    let at = ready + Duration::from_secs(2);
    let _ = live_text(&mut app, at);
    press(&mut app, "e", at);
    type_text(&mut app, ", all of them", at);
    // A prompt given back while the item is edited waits in the draft the
    // edit set aside, and the edit goes on as it was (the review of step
    // 28's hooks).
    link.give(event(Event::Notice(
        cineris_protocol::event::Notice::PromptReturned(
            cineris_protocol::event::PromptReturnedNotice {
                message: "A hook refused the prompt.".to_owned(),
                parts: vec![Part::text("the refused prompt")],
                delivery: None,
                hooks: Vec::new(),
                command: None,
                ticket: None,
            },
        ),
    )));
    drain(&mut app, at);
    press(&mut app, "enter", at);
    assert_eq!(
        answered(&mut app, &link, &[], at),
        [change(
            "k_1",
            EntryAction::Edit,
            Some("the parser's tests, all of them")
        )]
    );
    assert_eq!(
        app.input().focus().focused(),
        Target::Panel(project_id(&app))
    );
    assert_eq!(app.input().editor().expanded(), "the refused prompt");
}

#[test]
fn a_project_updated_event_changes_the_rows_and_closes_it_when_nothing_waits() {
    let now = Instant::now() + Duration::from_secs(20);
    let (mut app, link) = with_entries(now, 40, &entries());
    let project = project_id(&app);
    assert!(app.panels().is_open(project));
    let mut changed = entries();
    for entry in &mut changed {
        entry.accepted_at = Some(Timestamp::from("2026-11-16T12:00:00Z"));
        entry.status = EntryStatus::Active;
    }
    link.give(event(Event::ProjectUpdated(ProjectUpdated {
        entries: changed[..3].to_vec(),
        removed: vec![EntryId::from("k_4")],
    })));
    drain(&mut app, now);
    assert!(!app.panels().is_open(project), "nothing waits");
    // A new proposal opens it again.
    let mut proposal = entries()[1].clone();
    proposal.id = EntryId::from("k_5");
    link.give(event(Event::ProjectUpdated(ProjectUpdated {
        entries: vec![proposal],
        removed: Vec::new(),
    })));
    drain(&mut app, now);
    assert!(app.panels().is_open(project));
    let live = live_text(&mut app, now);
    assert!(
        live.iter()
            .any(|row| row == "◇ Project  1 entry waits for review · 3 in use"),
        "{live:#?}"
    );
}

#[test]
fn hostile_entries_are_drawn_visible_in_the_frame() {
    let now = Instant::now() + Duration::from_secs(20);
    let hostile = "\u{1b}[2J\u{202e}gone\u{200b}\u{9b}31m\u{e0041}";
    let mut entries = entries();
    for entry in &mut entries {
        entry.text = format!("{hostile}{}", entry.text);
        entry.evidence = Some(hostile.to_owned());
        if let Some(command) = &mut entry.command {
            command.command = format!("{hostile}{}", command.command);
            command.cwd = Some(hostile.to_owned());
        }
    }
    let (mut app, link) = with_entries(now, 60, &entries);
    let _ = project_focused(&mut app, &link, &entries, now);
    for columns in [20, 60, 120] {
        app.resize(columns - 1, 60);
        let (_, live, _) = app.frame(now);
        let problems = crate::testing::problems(&live, columns - 1);
        assert!(problems.is_empty(), "at {columns}: {problems:#?}");
        if columns < 120 {
            continue;
        }
        let shown = text(&live);
        assert!(
            shown.iter().any(|row| row.starts_with("◇ Project")),
            "the panel is drawn: {shown:#?}"
        );
        let escaped = shown
            .iter()
            .filter(|row| row.contains("\\u{202e}gone\\u{200b}"))
            .count();
        // The four entries' rows, and the focused command's line, folder,
        // text and evidence.
        assert!(escaped >= 7, "{escaped}: {shown:#?}");
    }
}

/// A question of one entry is forgotten when the focus leaves it: `y` on
/// the next entry accepts that one, and coming back asks nothing.
#[test]
fn the_delete_question_is_forgotten_when_the_focus_moves() {
    let now = Instant::now() + Duration::from_secs(20);
    let (mut app, link) = with_entries(now, 60, &entries());
    let ready = project_focused(&mut app, &link, &entries(), now);
    press(&mut app, "d", ready);
    press(&mut app, "down", ready);
    let at = ready + Duration::from_secs(2);
    let live = live_text(&mut app, at);
    assert!(
        !live.iter().any(|row| row.contains("delete this entry?")),
        "{live:#?}"
    );
    press(&mut app, "y", at);
    assert_eq!(
        answered(&mut app, &link, &[], at),
        [change("k_2", EntryAction::Accept, None)]
    );
    // Asked on the first, away and back: no question, and `y` accepts.
    let at = at + Duration::from_secs(2);
    press(&mut app, "up", at);
    press(&mut app, "d", at + Duration::from_secs(1));
    press(&mut app, "down", at + Duration::from_secs(1));
    press(&mut app, "up", at + Duration::from_secs(1));
    let at = at + Duration::from_secs(3);
    let live = live_text(&mut app, at);
    assert!(
        !live.iter().any(|row| row.contains("delete this entry?")),
        "{live:#?}"
    );
    press(&mut app, "y", at);
    assert_eq!(
        answered(&mut app, &link, &[], at),
        [change("k_1", EntryAction::Accept, None)]
    );
}

/// A delete held back for a change on its way is never sent, and the
/// entry stays: the answer to the change on its way removes nothing.
#[test]
fn a_delete_held_back_leaves_the_entry() {
    let now = Instant::now() + Duration::from_secs(20);
    let (mut app, link) = with_entries(now, 60, &entries());
    let ready = project_focused(&mut app, &link, &entries(), now);
    press(&mut app, "n", ready);
    let (ticket, _) = link
        .take_sent()
        .into_iter()
        .find(|(_, op)| matches!(op, Op::ProjectUpdate(_)))
        .expect("the change on its way");
    let at = ready + Duration::from_secs(2);
    press(&mut app, "d", at);
    press(&mut app, "y", at + GRACE);
    assert!(
        answered(&mut app, &link, &[], at + GRACE).is_empty(),
        "held back"
    );
    let mut off = entries()[1].clone();
    off.status = EntryStatus::Active;
    link.give(Inbound::Done(
        ticket,
        Ok(OpResult::ProjectUpdate(ProjectEntriesResult {
            entries: vec![off],
            problems: Vec::new(),
        })),
    ));
    drain(&mut app, at + GRACE);
    let live = live_text(&mut app, at + GRACE);
    assert!(
        live.iter()
            .any(|row| row.starts_with("  ? command  test: cargo test")),
        "the first entry stays: {live:#?}"
    );
}

#[test]
fn a_result_for_a_session_left_is_dropped() {
    let now = Instant::now() + Duration::from_secs(20);
    let (mut app, link) = with_entries(now, 60, &entries());
    let ready = project_focused(&mut app, &link, &entries(), now);
    press(&mut app, "y", ready);
    let (ticket, _) = link
        .take_sent()
        .into_iter()
        .find(|(_, op)| matches!(op, Op::ProjectPropose(_)))
        .expect("the accept");
    app.focus_panel(None);
    run_command(&mut app, "/new", ready);
    assert!(
        !app.panels().is_open(project_id(&app)),
        "left with its session"
    );
    let mut accepted = entries()[0].clone();
    accepted.accepted_at = Some(Timestamp::from("2026-11-16T12:00:00Z"));
    link.give(Inbound::Done(
        ticket,
        Ok(OpResult::ProjectUpdate(ProjectEntriesResult {
            entries: vec![accepted],
            problems: Vec::new(),
        })),
    ));
    drain(&mut app, ready);
    assert!(!app.panels().is_open(project_id(&app)));
}

/// The focused entry changed by `project.updated` between its frame and
/// `y`: the key acts on nothing the person was not shown.
#[test]
fn an_entry_changed_between_its_frame_and_y_holds_y_back() {
    let now = Instant::now() + Duration::from_secs(20);
    let (mut app, link) = with_entries(now, 60, &entries());
    let ready = project_focused(&mut app, &link, &entries(), now);
    let mut changed = entries()[0].clone();
    if let Some(command) = &mut changed.command {
        command.command = "cargo test -p parser -- --ignored".to_owned();
    }
    link.give(event(Event::ProjectUpdated(ProjectUpdated {
        entries: vec![changed],
        removed: Vec::new(),
    })));
    drain(&mut app, ready);
    key(&mut app, "y", ready);
    assert!(answered(&mut app, &link, &[], ready).is_empty());
    assert!(app.input().focus().on_input(), "typed, not taken");
}

/// The entries the session's open asks for, where the core keeps none (no
/// state directory): nothing is said.
#[test]
fn no_project_kept_says_nothing_as_the_session_opens() {
    let now = Instant::now() + Duration::from_secs(20);
    let (mut app, link) = app(now);
    opened(&mut app, &link, now);
    for (ticket, op) in link.take_sent() {
        if let Op::ProjectList(_) = op {
            link.give(Inbound::Done(
                ticket,
                Err(ErrorData::new(
                    ErrorKind::Usage,
                    "not_available",
                    "There is no state directory, so no project profile is kept.",
                )),
            ));
        }
    }
    drain(&mut app, now);
    assert!(!notices(&mut app, now).contains("no state directory"));
}

/// The detail drawn whole for an entry for the first time starts the
/// readiness again: a `y` straight after a resize made it fit is held.
#[test]
fn a_detail_first_drawn_whole_has_its_grace() {
    let now = Instant::now() + Duration::from_secs(20);
    let (mut app, link) = with_entries(now, 20, &entries());
    let ready = project_focused(&mut app, &link, &entries(), now);
    let _ = live_text(&mut app, ready);
    app.resize(98, 60);
    let at = ready + Duration::from_secs(2);
    let _ = live_text(&mut app, at);
    key(&mut app, "y", at + GRACE / 2);
    assert!(
        answered(&mut app, &link, &[], at).is_empty(),
        "in its grace"
    );
}

/// A question asked of an entry that went from the list meanwhile (the
/// focus is on another now, with no move of the person's) takes no key:
/// `y` on the entry shown accepts it.
#[test]
fn a_question_of_an_entry_gone_takes_no_key_of_the_next() {
    let now = Instant::now() + Duration::from_secs(20);
    let (mut app, link) = with_entries(now, 60, &entries());
    let ready = project_focused(&mut app, &link, &entries(), now);
    press(&mut app, "d", ready);
    link.give(event(Event::ProjectUpdated(ProjectUpdated {
        entries: Vec::new(),
        removed: vec![EntryId::from("k_1")],
    })));
    drain(&mut app, ready);
    let at = ready + Duration::from_secs(2);
    let _ = live_text(&mut app, at);
    let at = at + GRACE;
    let _ = live_text(&mut app, at);
    press(&mut app, "y", at);
    assert_eq!(
        answered(&mut app, &link, &[], at),
        [change("k_2", EntryAction::Accept, None)]
    );
}

/// An accepted command runs without asking only in a project trusted as it
/// is: the detail says what the session's trust, as `session.updated` gives
/// it, lets it do.
#[test]
fn the_detail_says_what_the_sessions_trust_lets_a_command_do() {
    let now = Instant::now() + Duration::from_secs(20);
    let mut accepted = entries();
    accepted[0].accepted_at = Some(Timestamp::from("2026-11-15T10:00:00Z"));
    let (mut app, link) = with_entries(now, 60, &accepted);
    let ready = project_focused(&mut app, &link, &accepted, now);
    // The two that wait, then the command.
    for _ in 0..2 {
        key(&mut app, "down", ready);
    }
    let said = |app: &mut App| live_text(app, ready).join(" ");
    assert!(
        said(&mut app).contains("still asks before it runs: this project is not trusted"),
        "{}",
        said(&mut app)
    );
    let mut trusted = crate::testkit::session().build();
    trusted.trust = Some(cineris_protocol::session::TrustStanding::Trusted);
    link.give(event(Event::SessionUpdated(
        cineris_protocol::event::SessionUpdated { session: trusted },
    )));
    drain(&mut app, ready);
    assert!(
        said(&mut app).contains("in use and accepted: it runs without asking"),
        "{}",
        said(&mut app)
    );
}

#[test]
fn d_asks_in_the_row_y_then_deletes_once_ready_and_any_other_key_keeps_it() {
    let now = Instant::now() + Duration::from_secs(20);
    let (mut app, link) = with_entries(now, 60, &entries());
    let ready = project_focused(&mut app, &link, &entries(), now);
    press(&mut app, "d", ready);
    let live = live_text(&mut app, ready);
    assert!(
        live.iter()
            .any(|row| row == "    delete this entry? y deletes · any other key keeps it"),
        "{live:#?}"
    );
    assert!(answered(&mut app, &link, &[], ready).is_empty());
    // Any other key keeps it, and is taken: the focus stays.
    press(&mut app, "n", ready + GRACE);
    assert!(answered(&mut app, &link, &[], ready + GRACE).is_empty());
    assert_eq!(
        app.input().focus().focused(),
        Target::Panel(project_id(&app))
    );
    let live = live_text(&mut app, ready + GRACE);
    assert!(
        !live.iter().any(|row| row.contains("delete this entry?")),
        "{live:#?}"
    );
    // Asked again, `y` deletes: the entry goes when the core says it was
    // removed, as it tells every session of the project.
    let at = ready + Duration::from_secs(2);
    press(&mut app, "d", at);
    press(&mut app, "y", at + GRACE);
    assert_eq!(
        answered(&mut app, &link, &[], at + GRACE),
        [change("k_1", EntryAction::Delete, None)]
    );
    let live = live_text(&mut app, at + GRACE);
    assert!(
        live.iter()
            .any(|row| row == "◇ Project  3 entries wait for review · 1 in use"),
        "{live:#?}"
    );
    link.give(event(Event::ProjectUpdated(ProjectUpdated {
        entries: Vec::new(),
        removed: vec![EntryId::from("k_1")],
    })));
    drain(&mut app, at + GRACE);
    let live = live_text(&mut app, at + GRACE);
    assert!(
        live.iter()
            .any(|row| row == "◇ Project  2 entries wait for review · 1 in use"),
        "{live:#?}"
    );
}

/// An entry in use and accepted has nothing for `y` to do: no `y` is
/// offered, and one pressed sends nothing.
#[test]
fn y_on_an_entry_in_use_and_accepted_sends_nothing() {
    let now = Instant::now() + Duration::from_secs(20);
    let (mut app, link) = with_entries(now, 60, &entries());
    let ready = project_focused(&mut app, &link, &entries(), now);
    // The fact, accepted, after the three that wait.
    for _ in 0..3 {
        key(&mut app, "down", ready);
    }
    let at = ready + Duration::from_secs(2);
    let hint = live_text(&mut app, at).last().cloned().unwrap_or_default();
    assert!(
        !hint.contains("accepts") && !hint.contains("taller"),
        "{hint}"
    );
    // Once its detail drawn whole has had its grace.
    press(&mut app, "y", at + GRACE);
    assert!(answered(&mut app, &link, &[], at + GRACE).is_empty());
    assert_eq!(
        app.input().focus().focused(),
        Target::Panel(project_id(&app)),
        "taken, not typed"
    );
}

/// A list the core refuses (no project kept here) ends the panel's
/// `reading…`, and says why where the entries would be.
#[test]
fn a_refused_list_ends_the_reading_and_says_why() {
    let now = Instant::now() + Duration::from_secs(20);
    let long_before = now - Duration::from_secs(10);
    let (mut app, link) = app(long_before);
    app.set_clock(clock());
    app.resize(98, 60);
    opened(&mut app, &link, long_before);
    let refusal = || {
        ErrorData::new(
            ErrorKind::Usage,
            "not_available",
            "There is no state directory, so no project profile is kept.",
        )
    };
    for (ticket, op) in link.take_sent() {
        if let Op::ProjectList(_) = op {
            link.give(Inbound::Done(ticket, Err(refusal())));
        }
    }
    drain(&mut app, long_before);
    type_text(&mut app, "/project", now - Duration::from_secs(5));
    key(&mut app, "esc", now - Duration::from_secs(5));
    key(&mut app, "enter", now);
    for (ticket, op) in link.take_sent() {
        if let Op::ProjectList(_) = op {
            link.give(Inbound::Done(ticket, Err(refusal())));
        }
    }
    drain(&mut app, now);
    let live = live_text(&mut app, now);
    assert!(!live.iter().any(|row| row.contains("reading")), "{live:#?}");
    assert!(
        live.iter()
            .any(|row| row.contains("There is no state directory, so no project profile is kept.")),
        "{live:#?}"
    );
}

/// The question names the key the map binds to `focus.accept`.
#[test]
fn the_delete_question_names_the_bound_key() {
    let now = Instant::now() + Duration::from_secs(20);
    let (mut app, link) = with_entries(now, 60, &entries());
    let keys = ["z".to_owned()];
    let (keymap, errors) = crate::keys::KeyMap::with_table([("focus.accept", &keys[..])]);
    assert!(errors.is_empty(), "{errors:?}");
    app.set_keymap(keymap);
    let ready = project_focused(&mut app, &link, &entries(), now);
    press(&mut app, "d", ready);
    let live = live_text(&mut app, ready);
    assert!(
        live.iter()
            .any(|row| row == "    delete this entry? z deletes · any other key keeps it"),
        "{live:#?}"
    );
}
