//! The approvals password at a terminal, end to end (the signed approvals
//! step): `cineris approvals setup`, `reset` and `status`, `ext add` and
//! `permissions trust` signing with the password typed at the prompt, the
//! application asking for it when a session opens with approvals to use,
//! and guard A over a session's commands. Each under a pseudo-terminal of
//! its own, through the shell role of `tui`, keys sent with `send_key`.
//!
//! **Argon2's cost.** A key made at the standard cost takes seconds in an
//! unoptimised build. Every test but the two that must write one (`setup`,
//! and `reset`, which always writes the standard cost) writes the person's
//! key file itself, at a test's cost ([`Machine::person`]).

use std::path::PathBuf;
use std::time::Duration;

use cineris_testkit::VTerm;
use cineris_testkit::pty::Session;
use cineris_testkit::role::{NOT_RESTORED, RESTORED};

use super::tui::{LIMIT, shows_ever};
use crate::{Machine, shown};

/// The person's password: what [`Machine::person`] sets up.
/// Words of its own, so that no eight characters of it in a row are in
/// anything the binary says.
pub const PASSWORD: &str = "Vq7 tidemork 91 Plover";

/// The mark of [`Machine::trusted`], in each of its failures: a string
/// only the test kit's signed trust holds, which the check of the shipped
/// binary refuses (`xtask/src/shipped.rs`, `TEST_KIT_MARKS`, held to this
/// text by its test), so that no build of the product can trust a project
/// without the person.
pub const TRUSTED_BY_THE_TEST_KIT: &str = "CINERIS_TEST_KIT_SIGNED_TRUST";

/// Another, which is not theirs.
const WRONG: &str = "Zr4 bellgrave 55 Mottle";

/// What the binary ended with, as the shell said, and every row it showed.
pub struct Ended {
    pub code: Option<i32>,
    pub screen: String,
    /// The bytes the terminal's side read, as text, unparsed: what the
    /// binary wrote on Unix, and ConPTY's rendering of it on Windows.
    pub raw: String,
    /// The terminal's width.
    pub cols: usize,
}

impl Ended {
    pub fn expect_code(&self, code: i32) -> &Self {
        assert_eq!(self.code, Some(code), "{}", self.screen);
        self
    }
}

impl Machine {
    /// Sets the person's approvals up with [`PASSWORD`], as `cineris
    /// approvals setup` would, but at a test's cost, and approves the
    /// user's file as it is then ([`Machine::approve_user_config`]): where
    /// approvals are set up, where a provider's key is sent waits for the
    /// person's yes until the file is approved (the review of the signed
    /// approvals' third pull request, finding 1), and the machine's
    /// scripted provider would give way to the built-in one. A session of
    /// this person then has approvals to use, and asks the password first.
    pub fn person(&self) {
        self.approve_user_config();
    }

    /// The key file alone, nothing of the user's file approved: what it
    /// widens, the machine's provider included, waits for the person's yes.
    pub fn person_unapproved(&self) {
        use cineris_core::signed::KEY_FILE;
        let state = cineris_config::StateDir::from_dirs(&self.dirs()).unwrap();
        std::fs::create_dir_all(state.root()).unwrap();
        let (file, _) = person_key_file();
        file.write(
            &state.root().join(KEY_FILE),
            &cineris_base::SystemClock::new(),
        )
        .unwrap();
    }

    /// A core of this machine, in the test's own process: what a subcommand
    /// of the binary starts, on the machine's directories and variables.
    pub fn core_here(&self) -> cineris_core::Core {
        let mut env = cineris_config::Env::empty(cineris_config::Platform::CURRENT);
        for (name, value) in self.vars() {
            env.set(name, value.to_str().unwrap());
        }
        let mut options =
            cineris_core::CoreOptions::new(env, std::sync::Arc::new(cineris_core::TokioTimer));
        options.dirs = Some(self.dirs());
        cineris_core::Core::start(options).unwrap_or_else(|failure| {
            panic!(
                "{TRUSTED_BY_THE_TEST_KIT}: the core does not start: {}",
                failure.message
            )
        })
    }

    /// Trusts the workspace's project as `cineris permissions trust`'s yes
    /// at a terminal trusts it, with no terminal and no start of the
    /// binary: for a test that needs a trusted project to start from, and
    /// does not test the command (the signed approvals' cost on Windows,
    /// `docs/steps/signed-approvals/parts/test-cost.md`). A core of the
    /// machine reads the project's rules and settings, and, with
    /// `approving`, its extensions and hooks, as the command shows them;
    /// the key is made from [`PASSWORD`] against the key file
    /// [`person`](Self::person) wrote; and the core's own trust, the one
    /// the command's yes calls, proposes the change, signs it with the key
    /// and commits it. Nothing of the entry or its signature is written
    /// here, so it stays what the command writes when the statement
    /// changes; `sys_permissions_trust_approves_a_projects_extensions_and_mcp_servers_on_a_signed_yes`
    /// holds the two to the same file. Lives in this test binary only, so
    /// that no build of the product holds it (`xtask/src/shipped.rs`,
    /// `TEST_KIT_MARKS`).
    pub fn trusted(&self, approving: bool) {
        self.trusted_at(&self.workspace, approving);
    }

    /// As [`trusted`](Self::trusted), the project in `folder`: for a test
    /// that needs the person to have a signed approval, and its workspace
    /// still to ask about.
    pub fn trusted_at(&self, folder: &std::path::Path, approving: bool) {
        let core = self.core_here();
        let fail =
            |what: &str, why: &str| -> ! { panic!("{TRUSTED_BY_THE_TEST_KIT}: {what}: {why}") };
        std::fs::create_dir_all(folder).unwrap();
        let project = core
            .project(folder)
            .unwrap_or_else(|e| fail("the project", &e.message));
        let reading = core
            .trust_reading(&project)
            .unwrap_or_else(|e| fail("its rules", &e.message));
        // A yes approves every one listed, of each kind, as the command's
        // does; a no, none.
        let approving = if approving {
            cineris_core::Approving {
                extensions: core
                    .project_extensions(&project)
                    .unwrap_or_else(|e| fail("its extensions", &e.message)),
                hooks: core
                    .project_hook_commands(&project)
                    .unwrap_or_else(|e| fail("its hooks", &e.message)),
                servers: core
                    .project_mcp_servers(&project)
                    .unwrap_or_else(|e| fail("its MCP servers", &e.message)),
            }
        } else {
            cineris_core::Approving::default()
        };
        let key = core
            .person_key(PASSWORD.as_bytes())
            .unwrap_or_else(|refusal| fail("the key", &refusal.to_string()));
        core.trust_project_with(&project, &reading, &approving, &key)
            .unwrap_or_else(|e| fail("the trust", &e.message));
    }

    /// Adds the extension in `folder` as `cineris ext add`'s yes at a
    /// terminal adds it, with no start of the binary: the core's own steps
    /// of the command, in order (read, evaluated, and added with the key
    /// made from [`PASSWORD`], which signs the pin and commits it), so that
    /// nothing of the pin is written here. As [`trusted`](Self::trusted),
    /// for a test that needs the extension added and does not test the
    /// command.
    #[cfg(feature = "scripts")]
    pub fn added(&self, folder: &std::path::Path) {
        let core = self.core_here();
        let fail =
            |what: &str, why: &str| -> ! { panic!("{TRUSTED_BY_THE_TEST_KIT}: {what}: {why}") };
        let project = core
            .project(&self.workspace)
            .unwrap_or_else(|e| fail("the project", &e.message));
        let mut to_add = core
            .extension_to_add(&project, folder)
            .unwrap_or_else(|e| fail("the extension", &e.message));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        runtime
            .block_on(core.evaluate_extension(&mut to_add))
            .unwrap_or_else(|e| fail("its evaluation", &e.message));
        let key = core
            .person_key(PASSWORD.as_bytes())
            .unwrap_or_else(|refusal| fail("the key", &refusal.to_string()));
        runtime
            .block_on(core.add_extension(to_add, &key))
            .unwrap_or_else(|e| fail("the pin", &e.message));
    }

    /// The key file's place.
    pub fn key_file(&self) -> PathBuf {
        cineris_config::StateDir::from_dirs(&self.dirs())
            .unwrap()
            .root()
            .join(cineris_core::signed::KEY_FILE)
    }

    /// Runs the binary with `arguments` at a terminal of its own, answers
    /// each `[y/N]` it asks with the next of `yes`, and the password's
    /// prompt with `password`, once its field takes keys; then waits for
    /// it to end.
    pub fn signing(&self, arguments: &[&str], yes: &[&str], password: &str) -> Ended {
        let mut session = self.tui(arguments);
        for answer in yes {
            session.wait_for(LIMIT, "a question", |t| shows_ever(t, "[y/N]"));
            session.send(format!("{answer}\r").as_bytes());
        }
        type_password(&mut session, password);
        ended(&mut session)
    }
}

/// The key file [`Machine::person`] writes, and the key [`PASSWORD`] makes
/// of it: one salt, at a test's cost.
fn person_key_file() -> (
    cineris_core::signed::KeyFile,
    cineris_core::signed::PersonKey,
) {
    use cineris_core::signed::{Cost, KeyFile, Salt};
    KeyFile::make(
        PASSWORD.as_bytes(),
        Salt::from_bytes([7; Salt::LEN]),
        Cost::new(64, 1, 1).unwrap(),
        cineris_protocol::ids::Timestamp::new("2026-11-27T10:00:00Z"),
    )
    .unwrap()
}

/// The person's key, as [`PASSWORD`] makes it against the key file
/// [`Machine::person`] writes: what signs a scenario's yes in a test.
pub fn person_key() -> cineris_core::signed::PersonKey {
    person_key_file().1
}

/// Signs `proposal` as the person's front end signs a yes: with their key,
/// over the statement rebuilt from it.
pub fn sign(proposal: &cineris_protocol::methods::ApprovalProposal) -> String {
    let statement = cineris_core::signed::statement_of(proposal).expect("the proposal reads");
    person_key().sign(&statement).to_string()
}

/// Opens the application in the machine's workspace, which has approvals
/// to use, types the person's password when it asks, waits until the
/// session's header names `model`, and quits: what a session opened with
/// the person's approvals runs on.
pub fn header_with_the_password(machine: &Machine, model: &str) {
    use cineris_testkit::glyphs::RowPattern;
    let mut session = machine.tui(&[]);
    session.wait_for(LIMIT, "the approvals' password", |t| {
        t.shows("to use this session's approvals")
    });
    type_password(&mut session, PASSWORD);
    session.wait_for(LIMIT, "the header's model", |t| {
        super::tui::GLYPHS.history_has_row(t, |g| {
            RowPattern::starting_with(g.vertical).containing(model)
        })
    });
    super::tui::quit(&mut session, &cineris_testkit::Phases::new("the header"));
}

impl Ended {
    /// The one JSON object of `--output json`: the last line of the bytes
    /// read that is one, or else the last that the screen's rows make,
    /// joined as the terminal wrapped them. ConPTY re-renders (on Windows),
    /// and a record longer than a row then comes as rows, not as the line
    /// the binary wrote (try run 46007848036).
    pub fn json(&self) -> serde_json::Value {
        let parse = |line: &str| {
            let at = line.find("{\"")?;
            serde_json::from_str(line[at..].trim_end()).ok()
        };
        if let Some(record) = self.raw.lines().rev().find_map(parse) {
            return record;
        }
        let rows: Vec<&str> = self.screen.lines().collect();
        (0..rows.len())
            .rev()
            .filter(|&first| rows[first].contains("{\""))
            .find_map(|first| {
                // A row the record goes on from was full: its trailing
                // blanks, which the screen's text leaves out, were the
                // record's.
                let mut joined = String::new();
                rows[first..].iter().find_map(|row| {
                    joined.push_str(row);
                    parse(&joined).or_else(|| {
                        let short = self.cols.saturating_sub(row.chars().count());
                        joined.extend(std::iter::repeat_n(' ', short));
                        None
                    })
                })
            })
            .unwrap_or_else(|| panic!("no JSON record:\n{}", self.screen))
    }

    /// Whether the screen shows `text` whole, read across the rows a line
    /// was wrapped onto: what the person saw, where the bytes read are not
    /// what was written (ConPTY re-renders). A line cut at the window's
    /// edge does not show it. Runs of blanks count as one, so that the
    /// rows' blanks at their ends, which the screen's text leaves out, do
    /// not matter.
    pub fn says(&self, text: &str) -> bool {
        let squeeze = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
        let flowing: String = self
            .screen
            .lines()
            .map(|row| format!("{row:<width$}", width = self.cols))
            .collect();
        squeeze(&flowing).contains(&squeeze(text))
    }

    /// As a run's streams, the screen for both: for what reads a [`Run`].
    pub fn as_run(&self) -> crate::Run {
        crate::Run {
            code: self.code,
            stdout: self.screen.clone(),
            stderr: self.screen.clone(),
        }
    }
}

/// Whether the prompt's field takes keys: its row of keys is drawn.
pub fn field_ready(t: &VTerm) -> bool {
    [
        "enter approves",
        "enter goes on",
        "enter keeps it",
        "enter opens them",
    ]
    .iter()
    .any(|keys| t.shows(keys))
}

/// Types `password` at the prompt once its field takes keys, and `Enter`
/// once it has every character.
pub fn type_password(session: &mut Session, password: &str) {
    session.wait_for(LIMIT, "the password's field", field_ready);
    session.send(password.as_bytes());
    let count = format!("{} characters, hidden", password.chars().count());
    session.wait_for(LIMIT, "the characters typed", |t| t.shows(&count));
    session.send(b"\r");
}

/// Waits for the binary to end, and for the shell's word on the terminal.
pub fn ended(session: &mut Session) -> Ended {
    session.wait_for(LIMIT, "the shell's verdict", |t| {
        (t.shows(RESTORED) || t.shows(NOT_RESTORED)) && t.shows(")")
    });
    let screen = session.screen().history().join("\n");
    assert!(
        session.screen().shows(RESTORED),
        "the terminal was not put back:\n{screen}"
    );
    let code = ["exit status: ", "exit code: "].iter().find_map(|said| {
        let at = screen.find(said)?;
        screen[at + said.len()..]
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .ok()
    });
    let bytes: Vec<u8> = session
        .recording()
        .iter()
        .flat_map(|chunk| chunk.bytes.iter().copied())
        .collect();
    let raw = String::from_utf8_lossy(&bytes).into_owned();
    let cols = usize::from(session.screen().size().0);
    let _ = session.wait_exit(Duration::from_secs(30));
    Ended {
        code,
        screen,
        raw,
        cols,
    }
}

/// Whether `text` holds any eight characters of `password` in a row.
fn holds_any_of(text: &str, password: &str) -> Option<String> {
    let chars: Vec<char> = password.chars().collect();
    chars
        .windows(8)
        .map(|window| window.iter().collect::<String>())
        .find(|piece| text.contains(piece.as_str()))
}

/// `approvals setup` chooses the password at the terminal, typed twice and
/// never echoed: 11 characters are refused and 12 taken, a second typing
/// that differs asks again, and the key is written at the standard cost
/// (the one test that pays it for set-up). A second set-up is refused, and
/// with no terminal nothing is asked.
#[test]
#[cfg_attr(
    windows,
    ignore = "drives the password prompt through ConPTY, a fifth to a third of a second on a Windows runner; its logic is tested in-process on every system: the nightly runs it on Windows"
)]
fn sys_approvals_setup_chooses_a_password_twice_unechoed() {
    let mut machine = Machine::new("approvals_setup");
    machine.quick_dialogs();
    let short = "elevenchars";
    let chosen = "twelve chars";
    let mut session = machine.tui(&["approvals", "setup"]);
    session.wait_for(LIMIT, "the prompt", |t| t.shows("Choose a password"));
    type_password(&mut session, short);
    session.wait_for(LIMIT, "eleven refused", |t| t.shows("that one has fewer"));
    type_password(&mut session, chosen);
    session.wait_for(LIMIT, "the second typing", |t| {
        t.shows("Type the same password again")
    });
    type_password(&mut session, "twelve charz");
    session.wait_for(LIMIT, "a mismatch", |t| {
        t.shows("The two were not the same")
    });
    type_password(&mut session, chosen);
    type_password(&mut session, chosen);
    let setup = ended(&mut session);
    setup.expect_code(0);
    assert!(
        setup.screen.contains("Your approvals password is set (key"),
        "{}",
        setup.screen
    );
    for typed in [short, chosen] {
        assert_eq!(holds_any_of(&setup.raw, typed), None, "{typed} was written");
    }
    let file = std::fs::read_to_string(machine.key_file()).unwrap();
    assert!(file.contains("memory_kib = 65536"), "{file}");

    // A second set-up is refused, at a terminal, before anything is asked.
    let mut session = machine.tui(&["approvals", "setup"]);
    let again = ended(&mut session);
    again.expect_code(2);
    assert!(
        again
            .screen
            .contains("a password is set for your approvals already"),
        "{}",
        again.screen
    );
    // With no terminal, nothing is asked, and it says where to run it.
    let piped = machine.run(&["approvals", "setup"]);
    piped.expect_code(2);
    assert!(
        piped.stderr.contains("in your own terminal"),
        "{}",
        shown(&piped)
    );
}

/// What is typed before the prompt is drawn does not count, and is not
/// echoed: the terminal is taken before the core starts. The binary is held
/// just before its core (`cineris_base::hook::HOLD_CORE`), a password and
/// `Enter` typed then, and the core let go: the field is empty, and `Esc`
/// sets nothing. Unix only: Windows' console echoes nothing outside a read
/// in line mode.
#[cfg(unix)]
#[test]
fn sys_a_password_typed_ahead_of_the_prompt_does_not_count() {
    let mut machine = Machine::new("approvals_typed_ahead");
    machine.quick_dialogs();
    let hold = machine.home.join("hold");
    std::fs::create_dir_all(&hold).unwrap();
    machine.hold_the_core(&hold);
    let mut session = machine.tui(&["approvals", "setup"]);
    let deadline = std::time::Instant::now() + LIMIT;
    while !hold.join("held").exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "not held before its core"
        );
        session.step(Duration::from_millis(20));
    }
    session.send(format!("{PASSWORD}\r").as_bytes());
    while session.step(Duration::from_millis(200)).is_some() {}
    std::fs::write(hold.join("go"), b"").unwrap();
    session.wait_for(LIMIT, "the field", field_ready);
    assert!(
        session.screen().shows("0 characters, hidden"),
        "{}",
        session.screen().dump()
    );
    session.send_key("escape");
    let ended = ended(&mut session);
    ended.expect_code(2);
    assert_eq!(holds_any_of(&ended.raw, PASSWORD), None, "it was echoed");
    assert!(!machine.key_file().exists(), "a password was set");
}

/// Starts the binary with `arguments` at a terminal, held just before its
/// core starts (`cineris_base::hook::HOLD_CORE`), types the person's
/// password and `Enter` then, reads what the terminal shows of it, and
/// lets the core go: the session, with whatever was echoed.
#[cfg(unix)]
fn typed_while_held(machine: &mut Machine, arguments: &[&str]) -> Session {
    typed_while_held_saying(machine, arguments, false)
}

/// [`typed_while_held`], the shell saying, when `what_is_left`, how many
/// bytes the binary left unread on the terminal once it ended.
#[cfg(unix)]
fn typed_while_held_saying(
    machine: &mut Machine,
    arguments: &[&str],
    what_is_left: bool,
) -> Session {
    let hold = machine.home.join("hold");
    std::fs::create_dir_all(&hold).unwrap();
    // What an earlier hold left: held already, and let go.
    for left in ["held", "go"] {
        let _ = std::fs::remove_file(hold.join(left));
    }
    machine.hold_the_core(&hold);
    let mut session = if what_is_left {
        machine.tui_saying_what_is_left(arguments)
    } else {
        machine.tui(arguments)
    };
    let deadline = std::time::Instant::now() + LIMIT;
    while !hold.join("held").exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "not held before its core"
        );
        session.step(Duration::from_millis(20));
    }
    session.send(format!("{PASSWORD}\r").as_bytes());
    // Whatever the terminal echoes comes back at once.
    while session.step(Duration::from_millis(200)).is_some() {}
    std::fs::write(hold.join("go"), b"").unwrap();
    session
}

/// The bytes the session has shown so far, unparsed.
#[cfg(unix)]
fn raw_so_far(session: &Session) -> String {
    let bytes: Vec<u8> = session
        .recording()
        .iter()
        .flat_map(|chunk| chunk.bytes.iter().copied())
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// `ext add` and a headless run at a terminal take the terminal before
/// their core starts (and before the key file is read): a password typed
/// then is never echoed, and does not answer the prompt, which then takes
/// the password typed at it. Unix only: Windows' console echoes nothing
/// outside a read in line mode.
///
/// First, with a key file and nothing yet to use (the second review of
/// the signed approvals, finding 5): a password typed while a headless run
/// starts is thrown away, not left for the shell after it, and not sent;
/// and one typed while the application starts never reaches its input
/// box. The user's own file then widens nothing: the machine's provider
/// is given on the command line, since in the file it would wait for the
/// person's yes, and be something to use (the review of the signed
/// approvals' third pull request, finding 1).
#[cfg(all(unix, feature = "scripts"))]
#[test]
fn sys_a_password_typed_before_a_subcommand_or_a_run_asks_is_never_echoed() {
    let mut machine = Machine::new("approvals_typed_early");
    machine.quick_dialogs();
    machine.person_unapproved();
    machine.raw_user_config(&format!(
        "session.durability = \"never\"\nmodel.main = \"{}\"\nretry.attempts = 1\n",
        crate::MODEL
    ));
    let url = format!(
        "providers.anthropic.base_url=\"{}\"",
        machine.server.base_url()
    );
    let provider = ["-c", url.as_str(), "-c", "credentials.store=\"file\""];
    let with = |arguments: &[&'static str]| -> Vec<String> {
        provider
            .iter()
            .map(|argument| (*argument).to_owned())
            .chain(arguments.iter().map(|argument| (*argument).to_owned()))
            .collect()
    };
    let headless = with(&["-p", "hi"]);
    let headless: Vec<&str> = headless.iter().map(String::as_str).collect();
    let application = with(&[]);
    let application: Vec<&str> = application.iter().map(String::as_str).collect();

    // A headless run with nothing to use asks nothing: what was typed is
    // read and thrown away before the terminal is put back.
    machine.reply_text("Nothing to use.");
    let mut session = typed_while_held_saying(&mut machine, &headless, true);
    let ran = ended(&mut session);
    ran.expect_code(0);
    assert!(ran.screen.contains("Nothing to use."), "{}", ran.screen);
    assert!(
        ran.screen.contains(&format!(
            "{} 0 bytes",
            cineris_testkit::role::LEFT_ON_THE_TERMINAL
        )),
        "what was typed was left for the shell: {}",
        ran.screen
    );
    assert_eq!(holds_any_of(&ran.raw, PASSWORD), None, "it was echoed");
    let sent = machine.server.requests();
    assert_eq!(sent.len(), 1);
    assert_eq!(
        holds_any_of(&String::from_utf8_lossy(&sent[0].body), PASSWORD),
        None,
        "it was sent"
    );

    // The application with nothing to use opens with no dialog: what was
    // typed never reaches its input box, and nothing is sent.
    let mut session = typed_while_held(&mut machine, &application);
    session.wait_for(LIMIT, "the session's model", |t| {
        shows_ever(t, crate::MODEL)
    });
    let shown = session.screen().dump();
    assert_eq!(
        holds_any_of(&shown, PASSWORD),
        None,
        "what was typed is in the input box: {shown}"
    );
    super::tui::quit(
        &mut session,
        &cineris_testkit::Phases::new("the application with nothing to use"),
    );
    assert_eq!(
        machine.server.requests().len(),
        1,
        "what was typed was sent"
    );

    let path = tracker(&machine);
    let mut session = typed_while_held(&mut machine, &["ext", "add", &path]);
    assert_eq!(
        holds_any_of(&raw_so_far(&session), PASSWORD),
        None,
        "echoed while ext add's core started"
    );
    session.wait_for(LIMIT, "the field", field_ready);
    assert!(
        session.screen().shows("0 characters, hidden"),
        "{}",
        session.screen().dump()
    );
    type_password(&mut session, PASSWORD);
    let added = ended(&mut session);
    added.expect_code(0);
    assert_eq!(holds_any_of(&added.raw, PASSWORD), None);

    // The pin carries a signature: a headless run at a terminal asks.
    machine.reply_text("Ran.");
    let mut session = typed_while_held(&mut machine, &headless);
    assert_eq!(
        holds_any_of(&raw_so_far(&session), PASSWORD),
        None,
        "echoed while the run's core started"
    );
    session.wait_for(LIMIT, "the field", field_ready);
    assert!(
        session.screen().shows("0 characters, hidden"),
        "{}",
        session.screen().dump()
    );
    type_password(&mut session, PASSWORD);
    let ran = ended(&mut session);
    ran.expect_code(0);
    assert!(ran.screen.contains("Ran."), "{}", ran.screen);
    assert_eq!(holds_any_of(&ran.raw, PASSWORD), None);

    // The application takes the terminal before its core starts too (the
    // full review of the signed approvals: it took it only after).
    let sent = machine.server.requests().len();
    let mut session = typed_while_held(&mut machine, &application);
    assert_eq!(
        holds_any_of(&raw_so_far(&session), PASSWORD),
        None,
        "echoed while the application's core started"
    );
    session.wait_for(LIMIT, "the field", field_ready);
    assert!(
        session.screen().shows("0 characters, hidden"),
        "{}",
        session.screen().dump()
    );
    type_password(&mut session, PASSWORD);
    session.wait_for(LIMIT, "the session's model", |t| {
        shows_ever(t, crate::MODEL)
    });
    super::tui::quit(
        &mut session,
        &cineris_testkit::Phases::new("the application typed early"),
    );
    assert_eq!(
        machine.server.requests().len(),
        sent,
        "what was typed early was sent"
    );
}

/// What is typed while `permissions trust` holds the terminal, before its
/// question of the project's extensions, does not answer the question: a
/// `y` and `Enter` typed early, then `Enter` at the question, is no (the
/// full review of the signed approvals: the terminal's own line mode took
/// what was typed in raw mode as the start of the answer). Unix only, as
/// the tests of typing early above.
#[cfg(unix)]
#[test]
fn sys_a_yes_typed_before_the_question_does_not_answer_it() {
    let mut machine = Machine::new("approvals_yes_typed_early");
    machine.quick_dialogs();
    machine.person();
    probe_extension(&machine);
    let mut session = held_while_typing(&mut machine, &["permissions", "trust"], b"y\r");
    session.wait_for(LIMIT, "the question", |t| shows_ever(t, "[y/N]"));
    session.send(b"\r");
    type_password(&mut session, PASSWORD);
    let trusted = ended(&mut session);
    trusted.expect_code(0);
    assert!(
        trusted.screen.contains("left unapproved"),
        "{}",
        trusted.screen
    );
    let pinned = std::fs::read_to_string(machine.dirs().state.unwrap().join("trust.toml"))
        .unwrap_or_default();
    assert!(!pinned.contains("kind = \"extension\""), "{pinned}");
}

/// A project's extension, `probe`, which `permissions trust` asks about.
#[cfg(unix)]
fn probe_extension(machine: &Machine) {
    let folder = machine.workspace.join(".cineris/extensions/probe");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("extension.toml"),
        "api = 1\nname = \"probe\"\nversion = \"1\"\ndescription = \"A test extension\"\nmain = \
         \"main.js\"\n",
    )
    .unwrap();
    std::fs::write(folder.join("main.js"), "// nothing yet\n").unwrap();
}

/// Starts the binary with `arguments` at a terminal, held just before its
/// core starts, types `typed` then, and lets the core go.
#[cfg(unix)]
fn held_while_typing(machine: &mut Machine, arguments: &[&str], typed: &[u8]) -> Session {
    let hold = machine.home.join("hold");
    std::fs::create_dir_all(&hold).unwrap();
    for left in ["held", "go"] {
        let _ = std::fs::remove_file(hold.join(left));
    }
    machine.hold_the_core(&hold);
    let mut session = machine.tui(arguments);
    let deadline = std::time::Instant::now() + LIMIT;
    while !hold.join("held").exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "not held before its core"
        );
        session.step(Duration::from_millis(20));
    }
    session.send(typed);
    while session.step(Duration::from_millis(200)).is_some() {}
    std::fs::write(hold.join("go"), b"").unwrap();
    session
}

/// An extension folder, `tracker`, under the machine's home: what `ext add`
/// is given.
fn tracker(machine: &Machine) -> String {
    let folder = machine.home.join("src").join("tracker");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("extension.toml"),
        "api = 1\nname = \"tracker\"\nversion = \"1\"\ndescription = \"Tracks.\"\nmain = \
         \"main.js\"\n",
    )
    .unwrap();
    std::fs::write(
        folder.join("main.js"),
        "cineris.tool({ name: 'look', description: 'Looks around.', input: { type: 'object' }, \
         async run() { return {}; } });\n",
    )
    .unwrap();
    folder.to_string_lossy().into_owned()
}

/// The hexadecimal digits after `before` in `text`.
fn hash_after(text: &str, before: &str) -> String {
    let at = text
        .find(before)
        .unwrap_or_else(|| panic!("{before}: {text}"));
    text[at + before.len()..]
        .chars()
        .take_while(char::is_ascii_hexdigit)
        .collect()
}

fn pins(machine: &Machine) -> String {
    std::fs::read_to_string(machine.dirs().state.unwrap().join("pins.toml")).unwrap_or_default()
}

/// `ext add` at a terminal: once the extension is shown, the password is
/// the yes. One that is not the person's asks again and approves nothing;
/// theirs signs the pin. With no terminal it is refused, saying where to
/// run it, whatever hash is given.
#[cfg(feature = "scripts")]
#[test]
#[cfg_attr(
    windows,
    ignore = "drives the password prompt through ConPTY, a fifth to a third of a second on a Windows runner; its logic is tested in-process on every system: the nightly runs it on Windows"
)]
fn sys_ext_add_is_signed_with_the_password_at_a_terminal() {
    let mut machine = Machine::new("approvals_ext_add");
    machine.quick_dialogs();
    machine.person();
    let path = tracker(&machine);
    let piped = machine.run(&["ext", "add", &path]);
    piped.expect_code(2);
    let hash = hash_after(&piped.stdout, "(its hash is ");
    let hashed = machine.run(&["ext", "add", &path, "--hash", &hash]);
    hashed.expect_code(2);
    assert!(
        hashed.stderr.contains("in your own terminal")
            && hashed.stderr.contains("not an approval on its own"),
        "{}",
        shown(&hashed)
    );
    assert!(!pins(&machine).contains("tracker"), "{}", pins(&machine));

    let mut session = machine.tui(&["ext", "add", &path]);
    session.wait_for(LIMIT, "the prompt", |t| {
        shows_ever(t, "Type your approvals password to approve:")
    });
    type_password(&mut session, WRONG);
    session.wait_for(LIMIT, "asked again", |t| {
        shows_ever(t, "that is not the password of your approvals")
    });
    type_password(&mut session, PASSWORD);
    let added = ended(&mut session);
    added.expect_code(0);
    assert!(
        added.screen.contains("Approved `tracker`"),
        "{}",
        added.screen
    );
    assert!(
        pins(&machine).contains("tracker") && pins(&machine).contains("signature"),
        "{}",
        pins(&machine)
    );
    for typed in [PASSWORD, WRONG] {
        assert_eq!(holds_any_of(&added.raw, typed), None, "{typed} was written");
    }
}

/// `cineris config approve` (the signed approvals' third pull request):
/// with no terminal it lists what of the user's file waits, approves
/// nothing and names the command; at a terminal it lists it, asks the
/// password, `Esc` signing nothing, and signs the file as it is with the
/// person's password, saying what now applies; then nothing waits, and it
/// says so and asks nothing. The password is written nowhere.
#[test]
#[cfg_attr(
    windows,
    ignore = "drives the password prompt through ConPTY, a fifth to a third of a second on a Windows runner; its logic is tested in-process on every system: the nightly runs it on Windows"
)]
fn sys_config_approve_signs_the_users_own_file_at_a_terminal() {
    let mut machine = Machine::new("approvals_config_approve");
    machine.quick_dialogs();
    machine.person_unapproved();
    machine.user_config("usage.refresh = [\"anthropic\"]\n");
    let store = machine.key_file().with_file_name("user-config.toml");

    let piped = machine.run(&["config", "approve"]);
    piped.expect_code(2);
    assert!(
        piped.stdout.contains("usage.refresh")
            && piped.stderr.contains("nothing was approved")
            && piped
                .stderr
                .contains("config approve` in your own terminal"),
        "{}",
        shown(&piped)
    );
    assert!(!store.exists(), "{}", shown(&piped));

    let mut session = machine.tui(&["config", "approve"]);
    session.wait_for(LIMIT, "the prompt", |t| {
        shows_ever(t, "usage.refresh") && shows_ever(t, "Type your approvals password")
    });
    session.wait_for(LIMIT, "the password's field", field_ready);
    session.send_key("escape");
    let left = ended(&mut session);
    assert!(
        left.screen
            .contains("nothing of your configuration file was approved"),
        "{}",
        left.screen
    );
    assert!(!store.exists(), "{}", left.screen);

    let mut session = machine.tui(&["config", "approve"]);
    session.wait_for(LIMIT, "the prompt", |t| {
        shows_ever(t, "Type your approvals password")
    });
    type_password(&mut session, PASSWORD);
    let approved = ended(&mut session);
    approved.expect_code(0);
    assert!(
        approved
            .screen
            .contains("Approved: your configuration file as it is now"),
        "{}",
        approved.screen
    );
    assert_eq!(
        holds_any_of(&approved.raw, PASSWORD),
        None,
        "the password was written"
    );
    let signed = std::fs::read_to_string(&store).unwrap();
    assert!(
        signed.contains("signature") && signed.contains("usage"),
        "{signed}"
    );

    let mut session = machine.tui(&["config", "approve"]);
    let nothing = ended(&mut session);
    nothing.expect_code(0);
    assert!(
        nothing
            .screen
            .contains("Nothing of your configuration file waits for your approval")
            && !nothing.screen.contains("password"),
        "{}",
        nothing.screen
    );
}

/// `approvals reset` warns that every approval asks again, chooses a new
/// password twice, and says what it took the signature off. `status`
/// before and after reads what carries a signature, and checks nothing.
#[test]
#[cfg_attr(
    windows,
    ignore = "drives the password prompt through ConPTY, a fifth to a third of a second on a Windows runner; its logic is tested in-process on every system: the nightly runs it on Windows"
)]
fn sys_approvals_reset_and_status() {
    let mut machine = Machine::new("approvals_reset");
    machine.quick_dialogs();
    machine.person();
    machine.project_config("[model]\nmain = \"claude-opus-5-5\"\n");
    machine.trusted(false);
    let before = machine.run(&["approvals", "status"]);
    before.expect_code(0);
    assert!(
        before.stdout.contains("Approvals password: set, key")
            && before
                .stdout
                .contains("Projects' trust (trust.toml): 1 carrying a signature, not checked"),
        "{}",
        shown(&before)
    );

    let fresh = "a fresh password after a reset";
    let mut session = machine.tui(&["approvals", "reset"]);
    session.wait_for(LIMIT, "the warning", |t| {
        shows_ever(t, "Every approval you gave asks again")
    });
    type_password(&mut session, fresh);
    type_password(&mut session, fresh);
    let reset = ended(&mut session);
    reset.expect_code(0);
    assert!(
        reset.screen.contains("A new password is set")
            && reset
                .screen
                .contains("0 of your own pins, 1 projects' trust"),
        "{}",
        reset.screen
    );
    let after = machine.run(&["approvals", "status"]);
    after.expect_code(0);
    assert!(
        after
            .stdout
            .contains("Projects' trust (trust.toml): 0 carrying a signature, not checked; 1"),
        "{}",
        shown(&after)
    );
    // The old password no longer signs: the key it makes is refused as
    // not the password, as every prompt that signs asks for it (a prompt's
    // "asked again" is `sys_ext_add_is_signed_with_the_password_at_a_terminal`'s
    // at a terminal, and `cineris-tui`'s on its fake terminal; the
    // signed approvals' cost part, which took this start of the binary).
    let refused = machine.core_here().person_key(PASSWORD.as_bytes());
    assert!(
        matches!(
            refused,
            Err(cineris_core::KeyRefusal::NotThePassword { .. })
        ),
        "the old password: {:?}",
        refused.map(|_| "a key")
    );
}

/// A session of a trusted project has approvals to use: the application
/// asks for the password after its first frame; `Esc` opens it without
/// them (the default model, and it says so), and nothing is asked about
/// the project. That the password opens the session with them (the
/// project's model is used) is
/// `commands::sys_a_project_trusted_with_permissions_trust_is_trusted_on_the_next_start`'s
/// (`header_with_the_password`), since the signed approvals' cost part,
/// which took this test's start of the binary for it.
#[test]
#[cfg_attr(
    windows,
    ignore = "drives the password prompt through ConPTY, a fifth to a third of a second on a Windows runner; its logic is tested in-process on every system: the nightly runs it on Windows"
)]
fn sys_the_application_asks_for_the_password_when_a_session_has_approvals_to_use() {
    let mut machine = Machine::new("approvals_unlock");
    machine.quick_dialogs();
    machine.person();
    machine.project_config("[model]\nmain = \"claude-opus-5-5\"\n");
    machine.trusted(false);

    let mut session = machine.tui(&[]);
    session.wait_for(LIMIT, "the question", |t| {
        t.shows("to use this session's approvals")
    });
    session.wait_for(LIMIT, "the field", field_ready);
    session.send_key("escape");
    session.wait_for(LIMIT, "opened without", |t| {
        shows_ever(t, "opened without your approvals")
    });
    session.wait_for(LIMIT, "the default model", |t| shows_ever(t, crate::MODEL));
    assert!(
        !session
            .screen()
            .history()
            .iter()
            .any(|row| row.contains("Trust this project?")),
        "asked about a project whose trust is there"
    );
    super::tui::quit(&mut session, &cineris_testkit::Phases::new("without"));
}

/// A headless run with standard output piped asks nothing: it uses no
/// approvals, and says so once on standard error, naming why; the project's
/// trust is not used (its model waits). At a terminal, the same run asks
/// for the password before its session opens, and uses it.
#[test]
fn sys_a_headless_run_with_no_terminal_asks_nothing_and_says_why() {
    let mut machine = Machine::new("approvals_headless");
    machine.quick_dialogs();
    machine.person();
    machine.project_config("[model]\nmain = \"claude-opus-5-5\"\n");
    machine.trusted(false);
    machine.reply_text("Piped.");
    let piped = machine.run(&["-p", "hi", "--output", "jsonl"]);
    piped.expect_code(0);
    // With what of the user's own file is not used either (the owner's
    // call B4 ii, the signed approvals' third pull request).
    let said = "no terminal to ask your approvals' password at: your extensions, this \
                project's trust and what your own configuration widens";
    assert_eq!(piped.stderr.matches(said).count(), 1, "{}", shown(&piped));
    assert_eq!(crate::jsonl(&piped.stdout)[0]["model"], crate::MODEL);

    machine.reply_text("At a terminal.");
    let mut session = machine.tui(&["-p", "hi", "--output", "jsonl"]);
    session.wait_for(LIMIT, "the approvals' password", |t| {
        t.shows("to use this session's approvals")
    });
    type_password(&mut session, PASSWORD);
    let ended = ended(&mut session);
    ended.expect_code(0);
    assert!(
        ended.raw.contains("\"model\":\"claude-opus-5-5\""),
        "{}",
        ended.screen
    );
    assert!(!ended.screen.contains(said), "{}", ended.screen);
}

/// A headless run at a terminal, with approvals to use: `Esc` at the
/// password goes on without the approvals, and says so; `Ctrl+C` ends the
/// run as interrupted, its session never opened, and nothing sent (the full
/// review of the signed approvals: it went on without them, as `Esc`
/// does). These were the end of
/// `sys_a_headless_run_with_no_terminal_asks_nothing_and_says_why` until
/// small fixes IV: with its three runs at a terminal it took 39 to 60 s of its 60
/// on a Windows runner squeezed onto two cores beside six busy loops, each
/// through ConPTY 6 to 22 s.
#[test]
fn sys_a_headless_runs_approvals_password_answered_with_esc_or_ctrl_c() {
    let mut machine = Machine::new("approvals_headless_without");
    machine.quick_dialogs();
    machine.person();
    machine.project_config("[model]\nmain = \"claude-opus-5-5\"\n");
    machine.trusted(false);
    let sent = machine.server.requests().len();
    machine.reply_text("Without.");
    let mut session = machine.tui(&["-p", "hi", "--output", "jsonl"]);
    session.wait_for(LIMIT, "the field", field_ready);
    session.send_key("escape");
    let without = crate::approvals::ended(&mut session);
    without.expect_code(0);
    assert!(
        without
            .raw
            .contains("this run goes on without your approvals"),
        "{}",
        without.screen
    );
    assert!(
        without
            .raw
            .contains(&format!("\"model\":\"{}\"", crate::MODEL)),
        "{}",
        without.screen
    );
    let sent = sent + 1;
    assert_eq!(machine.server.requests().len(), sent);
    let mut session = machine.tui(&["-p", "hi", "--output", "jsonl"]);
    session.wait_for(LIMIT, "the field", field_ready);
    session.send(b"\x03");
    let interrupted = crate::approvals::ended(&mut session);
    interrupted.expect_code(130);
    assert!(
        interrupted.raw.contains("\"outcome\":\"interrupted\""),
        "{}",
        interrupted.screen
    );
    assert!(
        !interrupted.raw.contains("\"type\":\"session\""),
        "a session opened: {}",
        interrupted.screen
    );
    assert_eq!(machine.server.requests().len(), sent, "a turn was sent");
}

/// No password is asked while a debugger is attached, at any prompt of a
/// subcommand or a headless run: `approvals setup` refuses before anything
/// is asked, `permissions trust` refuses at its password and trusts
/// nothing, and a headless run at a terminal goes on without the approvals,
/// saying why (the full review of the signed approvals). The debugger is
/// the test's file (`Machine::traced_while`), which the binary's
/// `harden::traced` takes for one in a build for tests.
#[test]
#[cfg_attr(
    windows,
    ignore = "drives the password prompt through ConPTY, a fifth to a third of a second on a Windows runner; its logic is tested in-process on every system: the nightly runs it on Windows"
)]
fn sys_no_password_is_asked_at_a_subcommand_or_a_run_while_a_debugger_is_attached() {
    let mut machine = Machine::new("approvals_traced");
    machine.quick_dialogs();
    let debugger = machine.home.join("debugger");
    machine.traced_while(&debugger);
    let said = "a debugger is attached to Cineris";
    std::fs::write(&debugger, b"").unwrap();

    // `approvals setup`, before anything else: it would otherwise say that
    // standard input is not a terminal.
    let setup = machine.run(&["approvals", "setup"]);
    setup.expect_code(2);
    assert!(setup.stderr.contains(said), "{}", shown(&setup));
    assert!(!machine.key_file().exists());

    // `permissions trust` at a terminal: no password asked, nothing trusted.
    machine.person();
    machine.project_config("[model]\nmain = \"claude-opus-5-5\"\n");
    let mut session = machine.tui(&["permissions", "trust"]);
    let refused = ended(&mut session);
    refused.expect_code(2);
    assert!(
        refused.raw.contains(said) && refused.raw.contains("the project was not trusted"),
        "{}",
        refused.screen
    );
    assert!(
        !refused.raw.contains("Type your approvals password"),
        "{}",
        refused.screen
    );
    let trust = std::fs::read_to_string(machine.dirs().state.unwrap().join("trust.toml"))
        .unwrap_or_default();
    assert!(!trust.contains("signature"), "{trust}");

    // A headless run at a terminal, with approvals to use: it goes on
    // without them, says why once, and asks nothing.
    std::fs::remove_file(&debugger).unwrap();
    machine.trusted(false);
    std::fs::write(&debugger, b"").unwrap();
    machine.reply_text("Ran.");
    let mut session = machine.tui(&["-p", "hi", "--output", "jsonl"]);
    let ran = ended(&mut session);
    ran.expect_code(0);
    assert_eq!(ran.raw.matches(said).count(), 1, "{}", ran.screen);
    assert!(
        !ran.raw.contains("to use this session's approvals"),
        "{}",
        ran.screen
    );
    assert!(
        ran.raw.contains(&format!("\"model\":\"{}\"", crate::MODEL)),
        "{}",
        ran.screen
    );
}

/// No password is asked in the application while a debugger is attached:
/// one attached before the session opens keeps the password's dialog from
/// opening, and the session opens without the approvals, saying why. One
/// attached while the dialog is open is refused by the call made with what
/// it read, at the open (`unlock`), at the trust question's yes (`sign`),
/// and at a yes that sets the password up (`set_up`, which then writes no
/// key file): those are tested in the binary's own process
/// (`interactive::tests::approvals::no_call_made_with_a_password_goes_on_while_a_debugger_is_attached`),
/// and what the dialog says of a refusal on `cineris-tui`'s fake terminal,
/// since the signed approvals' cost of the tests, which took three starts
/// of the application from here. The full review of the signed approvals:
/// the application checked only after its dialog had read the password.
#[test]
fn sys_the_application_asks_no_password_while_a_debugger_is_attached() {
    use super::tui::quit;
    let mut machine = Machine::new("approvals_traced_app");
    machine.quick_dialogs();
    machine.person();
    machine.project_config("[model]\nmain = \"claude-opus-5-5\"\n");
    machine.trusted(false);
    let debugger = machine.home.join("debugger");
    machine.traced_while(&debugger);
    let phases = cineris_testkit::Phases::new("the application while a debugger is attached");

    // Attached before the session opens: no dialog.
    std::fs::write(&debugger, b"").unwrap();
    let mut session = machine.tui(&[]);
    session.wait_for(LIMIT, "opened without", |t| {
        shows_ever(t, "opened without your approvals")
    });
    assert!(
        shows_ever(session.screen(), "a debugger is attached"),
        "{}",
        session.screen().dump()
    );
    assert!(!shows_ever(
        session.screen(),
        "to use this session's approvals"
    ));
    quit(&mut session, &phases);
}

/// Guard A over a session's commands: `cin approvals reset` (and setup) is
/// refused at every level, `unrestricted` here, and `cin approvals status`
/// runs. The model asks for each in turn; what it is told is in the next
/// request.
#[test]
#[cfg_attr(
    windows,
    ignore = "starts PowerShell and the binary inside a session's command, a third of a second on a Windows runner; Guard A's refusal is tested in-process on every system: the nightly runs it on Windows"
)]
fn sys_a_sessions_command_may_read_the_status_and_not_reset_the_password() {
    let machine = Machine::with_config("approvals_guard_a", "");
    let binary = std::path::Path::new(crate::CINERIS).display().to_string();
    let line = |action: &str| {
        if cfg!(windows) {
            format!("& '{binary}' approvals {action}")
        } else {
            format!("'{binary}' approvals {action}")
        }
    };
    machine.reply_tool(
        "toolu_1",
        "shell",
        &serde_json::json!({"command": line("reset"), "timeout_ms": 60_000}),
    );
    machine.reply_tool(
        "toolu_2",
        "shell",
        &serde_json::json!({"command": line("status"), "timeout_ms": 60_000}),
    );
    machine.reply_text("Done.");
    let run = machine.run(&[
        "-p",
        "look",
        "--output",
        "json",
        "--permission-mode",
        "unrestricted",
    ]);
    let requests = machine.server.requests();
    assert_eq!(requests.len(), 3, "{}", shown(&run));
    let told = |at: usize| String::from_utf8_lossy(&requests[at].body).into_owned();
    assert!(
        told(1).contains("Cineris refuses `cineris approvals reset`"),
        "{}",
        told(1)
    );
    assert!(
        told(2).contains("Approvals password: not set"),
        "{}",
        told(2)
    );
    assert!(!machine.key_file().exists());
}
