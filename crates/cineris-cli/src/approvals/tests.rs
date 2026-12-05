use std::collections::VecDeque;

use cineris_base::secret_buf::SecretBuf;
use cineris_core::{ApprovalsHeld, HeldKey, UserFileWithoutPin};
use cineris_protocol::ids::Timestamp;

use super::*;
use crate::test_home::{Home, PASSWORD};

fn held(key: HeldKey) -> ApprovalsHeld {
    ApprovalsHeld {
        user_config_carries: false,
        key,
        pins: 0,
        pins_held: Vec::new(),
        pins_carry_signature: false,
        projects_carrying: 0,
        projects_not_carrying: 0,
        project_carries: false,
        project_pins: Vec::new(),
        stored_carrying: 0,
        stored_not_carrying: 0,
        project_stored_carries: false,
        learned_carrying: 0,
        learned_carries: false,
    }
}

/// The status says what is set up and what carries a signature, in words
/// that say it is not checked, and names no secret.
#[test]
fn the_status_says_what_carries_a_signature_and_that_nothing_is_checked() {
    let none = status_text(&held(HeldKey::None), "cin");
    assert!(
        none.contains("not set") && none.contains("`cin approvals setup`"),
        "{none}"
    );
    assert!(
        none.contains("pins.toml): none") && none.contains("trust.toml): none"),
        "{none}"
    );
    assert!(none.contains("knowledge.toml): none signed"), "{none}");
    let mut set = held(HeldKey::Made {
        fingerprint: "0123456789abcdef".to_owned(),
        made_at: Timestamp::new("2026-11-27T10:00:00Z"),
    });
    set.pins = 2;
    set.pins_carry_signature = true;
    set.projects_carrying = 3;
    set.projects_not_carrying = 1;
    set.learned_carrying = 4;
    let text = status_text(&set, "cineris");
    // The ledgers of what was learned are counted, and not checked.
    assert!(
        text.contains("knowledge.toml): 4 project(s) carrying a signature, not checked"),
        "{text}"
    );
    assert!(
        text.contains("key 0123456789abcdef, made 2026-11-27T10:00:00Z"),
        "{text}"
    );
    assert!(
        text.contains("2, carrying a signature, not checked"),
        "{text}"
    );
    assert!(
        text.contains("3 carrying a signature, not checked; 1 carrying none"),
        "{text}"
    );
    assert!(text.contains("checks no signature"), "{text}");
    // A held entry is named apart, never counted with the signed pins and
    // never said to have been approved (the second review, finding 1).
    set.pins_held = vec![("extension".to_owned(), "help`er".to_owned())];
    let text = status_text(&set, "cineris");
    assert!(
        text.contains("2, carrying a signature, not checked"),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "Held in pins.toml: the extension `help\\`er`: {}.",
            cineris_core::HELD
        )),
        "{text}"
    );
    assert!(!text.contains("approved earlier"), "{text}");
    set.pins_held.clear();
    set.pins_carry_signature = false;
    let text = status_text(&set, "cineris");
    assert!(
        text.contains("2, carrying no signature: each asks again"),
        "{text}"
    );
    let unread = status_text(
        &held(HeldKey::Unreadable("it is not TOML".to_owned())),
        "cin",
    );
    assert!(
        unread.contains("could not be read: it is not TOML"),
        "{unread}"
    );
}

/// A password is never asked while a debugger is attached, nor in a
/// process whose threads are open to the user's other programs (Windows,
/// when the process could not close itself): the seam the process
/// hardening's checks go in refuses with words that say why.
#[test]
fn no_password_is_asked_while_a_debugger_is_attached() {
    assert_eq!(may_ask_with(false, false), Ok(()));
    let refused = may_ask_with(true, false).unwrap_err();
    assert!(refused.contains("debugger"), "{refused}");
    let refused = may_ask_with(true, true).unwrap_err();
    assert!(refused.contains("debugger"), "{refused}");
    let refused = may_ask_with(false, true).unwrap_err();
    assert!(
        refused.contains("could not close its own process")
            && refused.contains("default access list"),
        "{refused}"
    );
    // This test's process is not traced, and never closed itself: on
    // Windows that refuses, on Linux it does not.
    if cfg!(windows) {
        assert_eq!(may_ask(), Err(NOT_CLOSED.to_owned()));
    } else {
        assert_eq!(may_ask(), Ok(()));
    }
}

/// A yes or no read at the terminal is judged in place and written over
/// once judged (`yes_of`): a password typed at the wrong prompt is in it.
#[test]
fn a_yes_or_no_line_is_judged_and_written_over() {
    let before = LINES_WIPED.with(std::cell::Cell::get);
    for (line, yes) in [
        ("y\n", true),
        (" YES \r\n", true),
        ("Yes\n", true),
        ("\n", false),
        ("n\n", false),
        ("Vq7 tidemork 91 Plover\n", false),
        ("yess\n", false),
    ] {
        assert_eq!(yes_of(line.to_owned()), yes, "{line:?}");
    }
    assert_eq!(LINES_WIPED.with(std::cell::Cell::get) - before, 7);
}

/// The reset's warning says what each approval held back, and that what
/// each pinned keeps its gates, until it is approved again: what
/// `docs/architecture/06-permissions-and-sandbox.md` says it warns of.
#[test]
fn the_resets_warning_says_what_keeps_its_gates() {
    assert!(RESET_WARNING.contains("asks again"), "{RESET_WARNING}");
    assert!(
        RESET_WARNING.contains("stays held back")
            && RESET_WARNING.contains("keeps its gates, until you approve it again"),
        "{RESET_WARNING}"
    );
}

/// With no terminal the refusal names the command to run at one, and says
/// that a hash is no approval on its own.
#[test]
fn with_no_terminal_the_refusal_names_the_command_to_run_at_one() {
    let said = no_terminal("cin", "ext add ./tracker");
    assert!(
        said.contains("Run `cin ext add ./tracker` in your own terminal"),
        "{said}"
    );
    assert!(said.contains("not an approval on its own"), "{said}");
}

/// A reset says each store it left as it was, a line each, its words shown
/// as text (the core's reset leaves a store it cannot read or lock, and
/// says so in `ResetReport::left`).
#[test]
fn a_reset_says_each_store_it_left_as_it_was() {
    let report = cineris_core::ResetReport {
        pins: 2,
        projects: 1,
        stored: 3,
        learned: 3,
        user_config: true,
        user_config_set_aside: Some(
            "The approval of your own configuration could not be read, so it counted for \
             nothing, and it was moved aside to `~/x`: your next yes writes a new one."
                .to_owned(),
        ),
        left: vec![
            "~/.local/state/cineris/trust.toml could not be read".to_owned(),
            "a\u{1b}[2Jb".to_owned(),
        ],
    };
    let said = reset_text("key 0123", &report);
    assert!(said.contains("moved aside to `~/x`"), "{said}");
    assert!(
        said.contains("off 2 of your own pins, 1 projects' trust and 3 projects' stored"),
        "{said}"
    );
    assert!(
        said.contains("Left as it was: ~/.local/state/cineris/trust.toml could not be read\n"),
        "{said}"
    );
    assert!(!said.contains('\u{1b}'), "{said}");
    // What was learned keeps its entries, and counts none of its accepted
    // commands (the signed approvals' second pull request).
    assert!(
        said.contains("off 3 projects' accepted commands") && said.contains("every entry is kept"),
        "{said}"
    );
    let none = cineris_core::ResetReport {
        pins: 0,
        projects: 0,
        stored: 0,
        learned: 0,
        user_config: false,
        user_config_set_aside: None,
        left: Vec::new(),
    };
    let said = reset_text("key 0123", &none);
    assert!(!said.contains("Left as it was"));
    assert!(!said.contains("moved aside"), "{said}");
    assert!(!said.contains("accepted commands"), "{said}");
}

/// What a signed change did is said once it is written, a line each, the
/// pins it kept as held among them (the full review of the signed
/// approvals); nothing when nothing was signed.
#[test]
fn a_signed_changes_lines_are_said_each_on_a_line_of_its_own() {
    assert_eq!(signed_text(&[]), "");
    let said = signed_text(&[
        "approve the extension `tracker` (1a2b3c4d)".to_owned(),
        "the extension `probe`, kept as held: it holds its gates".to_owned(),
    ]);
    assert_eq!(
        said,
        "What your password signed:\n  approve the extension `tracker` (1a2b3c4d)\n  the \
         extension `probe`, kept as held: it holds its gates\n"
    );
}

// What each prompt asks, and does with each answer, in this process: the
// blocking tests of the prompts on every system. The system tests that
// type at a real terminal for the same (`crates/cineris-cli/tests/system/approvals.rs`)
// run on Windows in the nightly only, where ConPTY makes each start of the
// binary dear (the signed approvals' cost of the tests).

/// A password that is not the person's.
const WRONG: &str = "not the person's password at all";

/// What the person types at a prompt.
#[derive(Debug, Clone, Copy)]
enum Typed {
    Password(&'static str),
    Esc,
    CtrlC,
}

/// A prompt that answers from what was typed, in turn, and keeps what it
/// was asked. Asked more than was typed, it fails the test.
struct Script {
    typed: VecDeque<Typed>,
    asked: Vec<PasswordAsk>,
    interrupted: bool,
}

impl Script {
    fn new(typed: &[Typed]) -> Self {
        Self {
            typed: typed.iter().copied().collect(),
            asked: Vec::new(),
            interrupted: false,
        }
    }
}

impl Prompt for Script {
    fn read(&mut self, ask: &PasswordAsk) -> io::Result<Option<Password>> {
        self.asked.push(ask.clone());
        let typed = self
            .typed
            .pop_front()
            .unwrap_or_else(|| panic!("asked more than was typed: {:?}", self.asked));
        self.interrupted = matches!(typed, Typed::CtrlC);
        Ok(match typed {
            Typed::Password(text) => {
                let mut buffer = SecretBuf::new();
                buffer.push_str(text).unwrap();
                Some(Password::new(buffer))
            }
            Typed::Esc | Typed::CtrlC => None,
        })
    }

    fn ending(&self) -> Option<u8> {
        None
    }

    fn interrupted(&self) -> bool {
        self.interrupted
    }
}

fn allowed() -> Result<(), String> {
    Ok(())
}

fn traced() -> Result<(), String> {
    may_ask_with(true, false)
}

fn lines() -> Vec<String> {
    vec!["approve the extension `tracker` (1a2b3c4d)".to_owned()]
}

/// `approvals setup` asks to choose the password once nothing refuses it,
/// with nothing set up; a set-up with a key there already is refused before
/// anything is asked; `Esc` is no; with no terminal it asks nothing and
/// says where to run it; and while a debugger is attached it says that,
/// first. The rules of a chosen password (twelve characters, typed twice
/// and the same) are the prompt's, tested on `cineris-tui`'s fake terminal.
/// At a real terminal: `sys_approvals_setup_chooses_a_password_twice_unechoed`.
#[test]
fn a_set_up_asks_to_choose_and_a_second_is_refused_before_anything_is_asked() {
    let home = Home::new("approvals_set_up_asks");
    let mut script = Script::new(&[Typed::Password("twelve chars")]);
    let chosen_now = chosen(&home.core, Some(&mut script), false).unwrap();
    assert_eq!(chosen_now.expose_bytes(), b"twelve chars");
    assert_eq!(script.asked.len(), 1);
    assert_eq!(script.asked[0].purpose, Purpose::Choose);
    assert!(
        script.asked[0].lines[0].starts_with("Every approval you give from now on is signed"),
        "{:?}",
        script.asked[0]
    );
    assert_eq!(script.asked[0].warning, None);
    let mut script = Script::new(&[Typed::Esc]);
    assert_eq!(
        chosen(&home.core, Some(&mut script), false).unwrap_err(),
        NotSigned::Declined
    );
    assert_eq!(
        chosen(&home.core, None, false).unwrap_err(),
        NotSigned::Refused("the terminal could not be taken".to_owned())
    );

    home.put_key();
    let mut script = Script::new(&[]);
    let refused = chosen(&home.core, Some(&mut script), false).unwrap_err();
    assert_eq!(
        refused,
        NotSigned::Refused(KeyRefusal::KeyExists.to_string())
    );
    assert!(
        KeyRefusal::KeyExists
            .to_string()
            .contains("a password is set for your approvals already")
    );
    assert!(script.asked.is_empty());

    let why = before_asking(allowed, false, "cin", "approvals setup").unwrap_err();
    assert!(
        why.contains("Run `cin approvals setup` in your own terminal"),
        "{why}"
    );
    assert_eq!(
        before_asking(allowed, true, "cin", "approvals setup"),
        Ok(())
    );
    assert_eq!(
        before_asking(traced, false, "cin", "approvals setup").unwrap_err(),
        TRACED
    );
}

/// `approvals reset` warns, before the new password is chosen, that every
/// approval asks again; the reset takes the signature off a project's trust
/// signed with the old key, which `status` then counts as carrying none;
/// and the old password no longer makes a key that opens anything. At a
/// real terminal: `sys_approvals_reset_and_status`.
#[test]
fn a_reset_warns_first_and_status_counts_what_it_took_the_signature_off() {
    let home = Home::new("approvals_reset_warns");
    let key = home.put_key();
    home.core.open_approvals(&key).unwrap();
    let project = home.core.project(&home.workspace).unwrap();
    home.core.trust_project(&project, &key).unwrap();
    let before = status_text(&home.core.approvals_held(None).unwrap(), "cin");
    assert!(
        before.contains("Approvals password: set, key")
            && before.contains("Projects' trust (trust.toml): 1 carrying a signature, not checked"),
        "{before}"
    );

    let fresh = "a fresh password after a reset";
    let mut script = Script::new(&[Typed::Password(fresh)]);
    let password = chosen(&home.core, Some(&mut script), true).unwrap();
    assert_eq!(script.asked.len(), 1);
    assert_eq!(script.asked[0].purpose, Purpose::Choose);
    assert_eq!(script.asked[0].warning.as_deref(), Some(RESET_WARNING));
    assert_eq!(
        script.asked[0].lines,
        ["A new password for your approvals, for one you have forgotten."]
    );
    let (_, report) = home
        .core
        .reset_approvals_at(
            password.expose_bytes(),
            cineris_core::signed::Cost::new(64, 1, 1).unwrap(),
        )
        .unwrap();
    let said = reset_text("key 0123", &report);
    assert!(
        said.contains("0 of your own pins, 1 projects' trust"),
        "{said}"
    );
    let after = status_text(&home.core.approvals_held(None).unwrap(), "cin");
    assert!(
        after.contains("Projects' trust (trust.toml): 0 carrying a signature, not checked; 1"),
        "{after}"
    );
    let refused = home.another_core().person_key(PASSWORD.as_bytes());
    assert!(
        matches!(refused, Err(KeyRefusal::NotThePassword { .. })),
        "the old password: {:?}",
        refused.map(|_| "a key")
    );
}

/// A change signed at a subcommand (`ext add`, `permissions trust`) asks
/// for the password under what it approves; one that is not the person's
/// asks again, saying so, and theirs makes the key that opens the
/// approvals. Three that are not end it; `Esc` and `Ctrl+C` are no; and
/// with no terminal taken nothing is asked. At a real terminal:
/// `sys_ext_add_is_signed_with_the_password_at_a_terminal`.
#[test]
fn a_subcommands_yes_asks_again_for_a_wrong_password_and_signs_with_the_right_one() {
    let home = Home::new("approvals_subcommand_yes");
    home.put_key();
    let mut script = Script::new(&[Typed::Password(WRONG), Typed::Password(PASSWORD)]);
    let key = key_with(&home.core, allowed, Some(&mut script), &lines()).unwrap();
    home.core.open_approvals(&key).unwrap();
    assert_eq!(script.asked.len(), 2);
    for ask in &script.asked {
        assert_eq!(ask.purpose, Purpose::Sign);
        assert_eq!(ask.lines, lines());
    }
    assert_eq!(script.asked[0].warning, None);
    let warning = script.asked[1].warning.clone().unwrap_or_default();
    assert!(
        warning.contains("not the password of your approvals"),
        "{warning}"
    );

    let mut script = Script::new(&[Typed::Password(WRONG); TRIES]);
    let refused = key_with(&home.core, allowed, Some(&mut script), &lines()).unwrap_err();
    assert_eq!(
        refused,
        NotSigned::Refused(format!(
            "{TRIES} passwords were typed, and none was the password of your approvals"
        ))
    );
    for typed in [Typed::Esc, Typed::CtrlC] {
        let mut script = Script::new(&[typed]);
        assert_eq!(
            key_with(&home.core, allowed, Some(&mut script), &lines()).unwrap_err(),
            NotSigned::Declined,
            "{typed:?}"
        );
    }
    assert!(matches!(
        key_with(&home.core, allowed, None, &lines()),
        Err(NotSigned::Refused(why)) if why.contains("could not be taken")
    ));
}

/// While a debugger is attached, no prompt asks: a subcommand's yes is
/// refused saying why, before anything is asked, and so is a headless
/// run's password, which goes on without the approvals, saying why once.
/// At a real terminal:
/// `sys_no_password_is_asked_at_a_subcommand_or_a_run_while_a_debugger_is_attached`.
#[test]
fn no_prompt_asks_while_a_debugger_is_attached() {
    let home = Home::new("approvals_traced_prompts");
    home.put_key();
    let mut script = Script::new(&[]);
    assert_eq!(
        key_with(&home.core, traced, Some(&mut script), &lines()).unwrap_err(),
        NotSigned::Refused(TRACED.to_owned())
    );
    let ran = unlock_at_start(&home.core, None, traced, &mut script);
    assert_eq!(
        ran,
        AtStart::GoesOn(Some(format!(
            "{TRACED}: your extensions and this project's trust are not used in this run"
        )))
    );
    assert!(script.asked.is_empty(), "{:?}", script.asked);
    assert!(!home.core.approvals_open());
}

/// A headless run with approvals to use asks for the password before its
/// session opens: the person's opens them, with nothing to say; one that
/// is not asks again, saying so; `Esc` goes on without them, saying so;
/// `Ctrl+C` ends the run. With no terminal it asks nothing and says why,
/// and with nothing to use it asks nothing and says nothing. At a real
/// terminal: `sys_a_headless_run_with_no_terminal_asks_nothing_and_says_why`,
/// and `sys_a_headless_runs_approvals_password_answered_with_esc_or_ctrl_c`
/// for `Esc` and `Ctrl+C`.
#[test]
fn a_headless_runs_password_opens_the_approvals_or_goes_on_without_them() {
    let home = Home::new("approvals_headless_prompt");
    let project = home.core.project(&home.workspace).unwrap();
    assert_eq!(
        open_at_start(
            &home.core,
            Some(&project),
            &home.workspace,
            None,
            UserFileWithoutPin::Defaults
        ),
        AtStart::GoesOn(None),
        "nothing to use"
    );
    let key = home.put_key();
    home.core.open_approvals(&key).unwrap();
    home.core.trust_project(&project, &key).unwrap();

    let core = home.another_core();
    assert_eq!(
        open_at_start(
            &core,
            Some(&project),
            &home.workspace,
            None,
            UserFileWithoutPin::Defaults
        ),
        AtStart::GoesOn(Some(NO_TERMINAL.to_owned()))
    );
    let mut script = Script::new(&[Typed::Password(WRONG), Typed::Password(PASSWORD)]);
    assert_eq!(
        unlock_at_start(&core, None, allowed, &mut script),
        AtStart::GoesOn(None)
    );
    assert!(core.approvals_open());
    assert_eq!(script.asked.len(), 2);
    assert_eq!(script.asked[0].purpose, Purpose::Unlock);
    assert_eq!(
        script.asked[0].lines,
        [cineris_tui::app::approvals::UNLOCKS]
    );
    assert!(
        script.asked[1]
            .warning
            .as_deref()
            .is_some_and(|warning| warning.contains("not the password of your approvals")),
        "{:?}",
        script.asked[1]
    );

    let core = home.another_core();
    let mut script = Script::new(&[Typed::Esc]);
    assert_eq!(
        unlock_at_start(&core, None, allowed, &mut script),
        AtStart::GoesOn(Some(WITHOUT.to_owned()))
    );
    let mut script = Script::new(&[Typed::CtrlC]);
    assert_eq!(
        unlock_at_start(&core, None, allowed, &mut script),
        AtStart::Interrupted
    );
    assert!(!core.approvals_open());
}

/// A server whose stores cannot be read goes on without the approvals and
/// says why, once, as with no terminal; it asks nothing (the security
/// review of the serve and attach part, L2: it said nothing).
#[test]
fn a_server_whose_stores_cannot_be_read_says_so_and_asks_nothing() {
    let home = Home::new("approvals_serve_unreadable");
    home.put_key();
    let state = home.core.state_dir().unwrap();
    std::fs::create_dir_all(state.root()).unwrap();
    std::fs::write(state.pins_file(), "this is [not toml\n").unwrap();
    let core = home.another_core();
    let AtStart::GoesOn(Some(said)) = open_for_serve(&core, None, false) else {
        panic!("nothing was said");
    };
    assert!(said.contains("could not be read"), "{said}");
    assert!(said.contains(SERVE_WITHOUT), "{said}");
    assert!(!core.approvals_open());
}

/// A headless run at a terminal asks for the password exactly when the
/// application does ([`asks_at_start`]; the signed approvals' third pull
/// request, its second review, A): with a key set up and no store carrying
/// a signature (the person's approval of their own file deleted by the
/// model's code, say), a destination in the user's file that waits is
/// asked about, not judged as if nobody could approve. With no key set up
/// nothing asks because of the file; with no terminal a run says nothing
/// more than before; once the approvals are open nothing asks again.
#[test]
fn a_run_at_a_terminal_asks_when_the_users_file_waits_and_a_key_is_set_up() {
    let home = Home::new("approvals_asks_for_a_waiting_file");
    let file = home.dirs.user_config.clone().unwrap();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(
        &file,
        "[providers.anthropic]\nbase_url = \"https://elsewhere.example\"\n\n\
         [usage]\nrefresh = [\"anthropic\"]\n",
    )
    .unwrap();
    assert!(
        home.core
            .user_config_waiting(&home.workspace)
            .unwrap()
            .is_some(),
        "the file waits with no key set up too"
    );
    assert!(
        !asks_at_start(&home.core, None, &home.workspace),
        "no key set up: nobody could approve, and nothing asks"
    );

    let key = home.put_key();
    let core = home.another_core();
    assert!(
        !core.approvals_held(None).unwrap().to_use(),
        "nothing carries a signature"
    );
    let waiting = core.user_config_waiting(&home.workspace).unwrap();
    assert!(
        waiting.as_ref().is_some_and(|waiting| waiting
            .resources
            .iter()
            .any(|resource| resource.detail.contains("elsewhere.example"))),
        "the destination waits for a yes: {waiting:?}"
    );
    assert!(
        asks_at_start(&core, None, &home.workspace),
        "a key is set up and the destination waits: the password is asked"
    );
    assert_eq!(
        open_at_start(
            &core,
            None,
            &home.workspace,
            None,
            UserFileWithoutPin::Defaults
        ),
        AtStart::GoesOn(None),
        "with no terminal, said as before"
    );
    core.open_approvals(&key).unwrap();
    assert!(!asks_at_start(&core, None, &home.workspace), "open already");
}

/// `cineris config approve`'s heading (the second review of the signed
/// approvals' third pull request): where a key is set up and no approval
/// of the user's file verifies, it cannot tell a first approval from a lost
/// one and says that one may be gone; with no key set up it keeps the
/// first question's words.
#[test]
fn config_approve_says_an_approval_may_be_lost_only_where_a_key_is_set_up() {
    let home = Home::new("approvals_lost_heading");
    let file = home.dirs.user_config.clone().unwrap();
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "[usage]\nrefresh = [\"anthropic\"]\n").unwrap();
    let waiting = home
        .core
        .user_config_waiting(&home.workspace)
        .unwrap()
        .expect("it waits");
    assert!(!waiting.unverified, "no key set up");
    let text = crate::user_config::question_text(&waiting);
    assert!(
        text.starts_with(cineris_tui::view::dialog::USER_CONFIG_FIRST)
            && text.contains(cineris_tui::view::dialog::USER_CONFIG_FIRST_AFTER),
        "{text}"
    );

    home.put_key();
    let core = home.another_core();
    let waiting = core
        .user_config_waiting(&home.workspace)
        .unwrap()
        .expect("it waits");
    assert!(waiting.unverified, "a key is set up and nothing verifies");
    let text = crate::user_config::question_text(&waiting);
    assert!(
        text.starts_with(cineris_tui::view::dialog::USER_CONFIG_UNVERIFIED)
            && text.contains("refresh"),
        "{text}"
    );
}

/// A verifier of another password than the person's: an old anchor's.
fn another_key() -> cineris_core::signed::Verifier {
    cineris_core::signed::KeyFile::make(
        b"the password before the reset",
        cineris_core::signed::Salt::from_bytes([3; cineris_core::signed::Salt::LEN]),
        cineris_core::signed::Cost::new(64, 1, 1).unwrap(),
        cineris_protocol::ids::Timestamp::new("2026-11-25T10:00:00Z"),
    )
    .unwrap()
    .1
    .verifier()
}

/// The administrator's anchor at the open (the signed approvals' fourth
/// pull request, C4 and C5). Where it holds and the stores check with its
/// key, nothing is asked, by the application's rule, a headless run with a
/// terminal or none, or a server with or without one, and a headless run
/// with no terminal does not say it went without them. Where a store does
/// not check with its key, the password is asked, the reason above it; the
/// key it makes opens them, and a yes with it is refused, since it is not
/// the anchor's; with no terminal it goes as when they are locked. The
/// status says which.
#[test]
fn an_anchor_opens_without_asking_and_its_fallback_asks_saying_why() {
    let home = Home::new("approvals_anchor_open");
    let project = home.core.project(&home.workspace).unwrap();
    let key = home.put_key();
    home.core.open_approvals(&key).unwrap();
    home.core.trust_project(&project, &key).unwrap();

    let core = home.core_with_anchor(key.verifier());
    assert!(core.approvals_open());
    assert!(!asks_at_start(&core, Some(&project), &home.workspace));
    assert_eq!(
        open_at_start(
            &core,
            Some(&project),
            &home.workspace,
            None,
            UserFileWithoutPin::Defaults
        ),
        AtStart::GoesOn(None),
        "no terminal, and nothing to say: open"
    );
    assert_eq!(open_for_serve(&core, None, false), AtStart::GoesOn(None));
    assert_eq!(open_for_serve(&core, None, true), AtStart::GoesOn(None));
    let status = anchor::AnchorStatus {
        file: None,
        read: Ok(None),
        holding: cineris_core::signed::anchor::Holding::default(),
        nopasswd: false,
        opens: None,
    };
    let opened = status.clone().of_core(&core);
    assert!(
        opened
            .opens
            .as_deref()
            .is_some_and(|opens| opens.contains("opens your approvals with it")),
        "{opened:?}"
    );

    // The project's trust was signed by another key than the anchor's.
    let core = home.core_with_anchor(another_key());
    assert!(!core.approvals_open());
    assert_eq!(core.anchor_fallback(), Some(cineris_core::anchor::FALLBACK));
    assert!(asks_at_start(&core, Some(&project), &home.workspace));
    let fell_back = status.of_core(&core);
    assert!(
        fell_back
            .opens
            .as_deref()
            .is_some_and(|opens| opens.contains(cineris_core::anchor::FALLBACK)),
        "{fell_back:?}"
    );
    assert_eq!(
        open_at_start(
            &core,
            Some(&project),
            &home.workspace,
            None,
            UserFileWithoutPin::Defaults
        ),
        AtStart::GoesOn(Some(NO_TERMINAL.to_owned())),
        "with no terminal, as when they are locked"
    );
    let mut script = Script::new(&[Typed::Password(PASSWORD)]);
    assert_eq!(
        unlock_at_start(&core, Some(&project), allowed, &mut script),
        AtStart::GoesOn(None)
    );
    assert_eq!(
        script.asked[0].warning.as_deref(),
        Some(cineris_core::anchor::FALLBACK),
        "the reason, above the password"
    );
    assert!(core.approvals_open(), "the typed key opened them");
    let mut script = Script::new(&[Typed::Password(PASSWORD)]);
    let Err(NotSigned::Refused(why)) = key_with(&core, allowed, Some(&mut script), &lines()) else {
        panic!("a yes with another key than the anchor's was taken");
    };
    assert!(why.contains("administrator's anchor names"), "{why}");
}

/// A yes that sets the key up is held to the administrator's anchor as
/// every yes is: a new key is not the anchor's, and is refused.
#[test]
fn a_yes_that_sets_a_key_up_is_held_to_the_anchor() {
    let home = Home::new("approvals_anchor_set_up");
    let core = home.core_with_anchor(another_key());
    let mut script = Script::new(&[Typed::Password("a new password of twelve")]);
    let Err(NotSigned::Refused(why)) = key_with(&core, allowed, Some(&mut script), &lines()) else {
        panic!("a key set up at a yes signed under another anchor");
    };
    assert!(why.contains("administrator's anchor names"), "{why}");
}
