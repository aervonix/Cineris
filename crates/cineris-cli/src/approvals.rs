//! `cineris approvals …`, and the password typed at a terminal for the
//! subcommands that sign (the signed approvals step;
//! `docs/architecture/06-permissions-and-sandbox.md`, "Signed approvals").
//!
//! Every approval the harness keeps for the person is signed with a key
//! made from their password, each time they type it, and dropped once it
//! has signed (`cineris_core::signed`). Here it is typed:
//!
//! - **At a terminal, never anywhere else.** The password is read with the
//!   terminal's prompt (`cineris_tui::secret::PasswordTerminal`): echo off,
//!   type-ahead dropped, the terminal closed to other programs while it
//!   asks. Standard input and standard output must both be terminals: with
//!   either redirected nothing is asked and nothing approved, and the
//!   refusal names the command to run at a terminal. A password is never
//!   read from standard input, an argument or a variable.
//! - **Not while a debugger is attached** ([`traced`], the process
//!   hardening's check): it could read the password as it is typed.
//! - **`setup` and `reset` take the terminal before anything slow** (the
//!   core's start), as `auth login` does, so that a password typed early is
//!   not echoed by the terminal's own line mode.
//! - **A subcommand that signs** ([`key_at_terminal`]) shows what it
//!   approves first, then asks for the password with lines that name it:
//!   `Enter` is the yes, `Esc` the no. With no key set up, the yes sets one
//!   up: a password chosen, typed twice. A password that is not the
//!   person's asks again, [`TRIES`] times in all.
//! - **`status` only reads:** it types no password and checks nothing.

use std::io::{self, IsTerminal};
use std::sync::Arc;

use cineris_base::Password;
use cineris_config::{Env, LoadOptions};
use cineris_core::signed::PersonKey;
use cineris_core::{ApprovalsHeld, Core, CoreOptions, HeldKey, KeyRefusal, TokioTimer};
use cineris_tui::secret::{PasswordAsk, PasswordTerminal, Purpose};

use crate::args::ApprovalsCommand;
use crate::exit;

mod anchor;

/// A finished subcommand: its exit code.
type Done = u8;

/// How many passwords a subcommand that signs takes before it gives up.
pub(crate) const TRIES: usize = 3;

/// Whether the password may be asked in this process now: refused while a
/// debugger or a tracer is attached, which could read it as it is typed
/// (the process hardening's check, `cineris_sandbox::harden::traced`, which
/// on Linux also fails closed when the process's status cannot be read);
/// and on Windows while the process is not closed to the user's other
/// programs (`cineris_sandbox::harden::hardened`): its threads then keep
/// the user's default access list, so any program of the user's could read
/// the password, or the key it makes, out of the memory of the thread that
/// holds it. Every prompt for the password asks it first, before anything
/// is asked or drawn: the subcommands ([`key_at_terminal`], `approvals
/// setup` and `reset`), the headless run ([`open_at_start`]), and the
/// application, before its dialog opens and again in each call made with
/// what it read (`interactive::CoreApprovals`).
///
/// # Errors
///
/// Why it may not, as a sentence: [`TRACED`] or [`NOT_CLOSED`].
pub(crate) fn may_ask() -> Result<(), String> {
    may_ask_with(
        cineris_sandbox::harden::traced(),
        cfg!(windows) && !cineris_sandbox::harden::hardened(),
    )
}

/// Why no password is asked while a debugger is attached.
pub(crate) const TRACED: &str = "a debugger is attached to Cineris, and could read the password \
                                 as it is typed: no password is asked while one is";

/// Why no password is asked on Windows when the process could not close
/// itself.
pub(crate) const NOT_CLOSED: &str = "Cineris could not close its own process to your other \
     programs, so its threads keep your default access list and any program of yours could read \
     the password from its memory: no password is asked in this process";

/// [`may_ask`], of a process that is `traced`, and whose threads are
/// `open` to the user's other programs.
pub(crate) fn may_ask_with(traced: bool, open: bool) -> Result<(), String> {
    if traced {
        Err(TRACED.to_owned())
    } else if open {
        Err(NOT_CLOSED.to_owned())
    } else {
        Ok(())
    }
}

/// Whether standard input and standard output are both terminals: where
/// the password can be asked.
pub(crate) fn at_terminal() -> bool {
    io::stdin().is_terminal() && io::stdout().is_terminal()
}

/// Why nothing is approved without a terminal, for the command `command`
/// run as `name`: what is said after "was not …:".
pub(crate) fn no_terminal(name: &str, command: &str) -> String {
    format!(
        "an approval is signed with your approvals password, typed at a terminal, and standard \
         input and output are not both one here. Run `{name} {command}` in your own terminal. A \
         hash given with --hash, --extension or --hook checks what is shown, and is not an \
         approval on its own"
    )
}

/// Why the person's key was not made at the terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NotSigned {
    /// `Esc`, or at a subcommand `Ctrl+C`: no.
    Declined,
    /// `Ctrl+C` at the prompt: no, and for a headless run an interrupt,
    /// which ends it.
    Interrupted,
    /// It could not be asked or made: why, after a colon.
    Refused(String),
    /// A signal came while it was asked: the code to end with.
    Signal(u8),
}

/// The person's key, from the password typed at the terminal, for a
/// change of their approvals that is signed, after what it approves has
/// been shown: `lines` name it under the prompt's sentence. With no key
/// set up, the yes sets one up first (a password chosen, typed twice); a
/// password that is not the person's asks again, [`TRIES`] in all. Asked
/// on the terminal the subcommand took before anything slow ([`Taken`]),
/// which stays taken. Drop the key as soon as it has signed.
///
/// # Errors
///
/// [`NotSigned`]: declined, refused (no terminal, a debugger, the key file,
/// too many tries), or a signal.
pub(crate) fn key_at_terminal(
    core: &Core,
    taken: Option<&mut Taken>,
    lines: &[String],
) -> Result<PersonKey, NotSigned> {
    let prompt = taken
        .and_then(|taken| taken.terminal.as_mut())
        .map(|terminal| terminal as &mut dyn Prompt);
    key_with(core, may_ask, prompt, lines)
}

/// [`key_at_terminal`], asked on `prompt` when `may_ask` lets it.
fn key_with(
    core: &Core,
    may_ask: MayAsk,
    prompt: Option<&mut dyn Prompt>,
    lines: &[String],
) -> Result<PersonKey, NotSigned> {
    may_ask().map_err(NotSigned::Refused)?;
    let Some(terminal) = prompt else {
        return Err(NotSigned::Refused(
            "the terminal could not be taken to ask for your approvals' password".to_owned(),
        ));
    };
    let set_up = core
        .approval_key()
        .map_err(|why| NotSigned::Refused(why.to_string()))?
        .is_none();
    let key = (|| {
        if set_up {
            let mut lines = lines.to_vec();
            lines.push(cineris_tui::app::approvals::SETS_UP.to_owned());
            let password = read(terminal, &PasswordAsk::new(Purpose::Choose, lines))?;
            // A key set up at a yes is held to the administrator's anchor
            // as every yes's is: a new key is not the anchor's.
            return core
                .set_up_approvals(password.expose_bytes())
                .and_then(|key| core.anchor_refuses(&key).map(|()| key))
                .map_err(|why| NotSigned::Refused(why.to_string()));
        }
        let mut warning: Option<String> = None;
        for _ in 0..TRIES {
            let mut ask = PasswordAsk::new(Purpose::Sign, lines.to_vec());
            if let Some(warning) = warning.take() {
                ask = ask.warning(warning);
            }
            let password = read(terminal, &ask)?;
            match core.person_key(password.expose_bytes()) {
                Ok(key) => return Ok(key),
                Err(refusal @ (KeyRefusal::NotThePassword { .. } | KeyRefusal::NotTheOpenKey)) => {
                    warning = Some(refusal.to_string());
                }
                Err(other) => return Err(NotSigned::Refused(other.to_string())),
            }
        }
        Err(NotSigned::Refused(format!(
            "{TRIES} passwords were typed, and none was the password of your approvals"
        )))
    })();
    if let Some(code) = cineris_tui::app::signalled() {
        cineris_tui::app::signal_ended();
        return Err(NotSigned::Signal(code));
    }
    // A subcommand's `Ctrl+C` is its no.
    key.map_err(|not| match not {
        NotSigned::Interrupted => NotSigned::Declined,
        other => other,
    })
}

/// Whether the terminal is taken for the approvals' password, in raw mode:
/// what the subcommand writes meanwhile goes with `\r\n` for each line
/// break ([`crate::print_out`], [`crate::print_err`]).
static RAW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the terminal is taken in raw mode now.
pub(crate) fn raw() -> bool {
    RAW.load(std::sync::atomic::Ordering::SeqCst)
}

/// The terminal a subcommand that may ask for the approvals' password took
/// before anything slow (the core's start, the key file's read), so that a
/// password typed early is never echoed by the terminal's own line mode.
/// While it is taken, the terminal echoes nothing, and what the subcommand
/// writes is written as raw mode needs. Dropped, it is put back.
pub(crate) struct Taken {
    terminal: Option<PasswordTerminal>,
    overrides: cineris_tui::app::Overrides,
}

impl Taken {
    /// The terminal, taken with `overrides`, when standard input and
    /// standard output are both terminals; `None` otherwise, or when it
    /// cannot be taken.
    pub(crate) fn take(overrides: cineris_tui::app::Overrides) -> Option<Self> {
        if !at_terminal() {
            return None;
        }
        let terminal = PasswordTerminal::enter(overrides).ok()?;
        RAW.store(true, std::sync::atomic::Ordering::SeqCst);
        Some(Self {
            terminal: Some(terminal),
            overrides,
        })
    }

    /// A yes or no that comes before the password (`permissions trust`'s, of
    /// a project's extensions): asked in the terminal's own line mode, its
    /// answer echoed, since it is no secret, and the terminal taken again
    /// before anything else is read (the key file, the password). A yes is
    /// `y` or `yes`; anything else, an empty line included, is no.
    ///
    /// What was typed while the terminal was taken (a password typed early,
    /// a `y` and `Enter` typed before the question) is read and thrown away
    /// before it is asked, so that it is never taken as the answer; and the
    /// line read is written over once it is judged, since a password typed
    /// at the wrong prompt is in it (the full review of the signed
    /// approvals).
    pub(crate) fn confirm(&mut self, question: &str) -> bool {
        if let Some(mut terminal) = self.terminal.take() {
            let _ = terminal.drain();
            let _ = terminal.leave();
        }
        RAW.store(false, std::sync::atomic::Ordering::SeqCst);
        crate::print_out(&format!("{question} [y/N] "));
        let yes = read_yes();
        self.terminal = PasswordTerminal::enter(self.overrides).ok();
        RAW.store(self.terminal.is_some(), std::sync::atomic::Ordering::SeqCst);
        yes
    }
}

/// Whether `line` is a yes (`y` or `yes`, in any case, with spaces around
/// it): the line is written over before it is freed (`forget_line`).
#[cfg(test)]
pub(crate) fn yes_of(line: String) -> bool {
    let yes = is_yes(line.as_bytes());
    forget_line(line);
    yes
}

/// Whether `answer` is a yes, compared in place: a lowercase copy would be
/// a copy left unwiped.
fn is_yes(answer: &[u8]) -> bool {
    let answer = answer.trim_ascii();
    answer.eq_ignore_ascii_case(b"y") || answer.eq_ignore_ascii_case(b"yes")
}

/// The most one answer read by [`read_yes`] takes: more than standard
/// input's own buffer holds (8 KiB), so that each read passes it by.
const ANSWER_BYTES: usize = 64 * 1024;

/// A yes or no read at the terminal in its own line mode, after the
/// question: one line, read straight into a buffer of this function's own
/// that is written over once judged (`forget_line`). Standard input's own
/// buffer is passed by, since a read larger than it goes straight to the
/// caller's while it holds nothing, so no copy of the line is left there:
/// a password typed at the wrong prompt is in it (the second review of the
/// signed approvals, finding 5). Every yes or no a command that may sign
/// asks is read here, so standard input's buffer holds nothing before it.
pub(crate) fn read_yes() -> bool {
    use std::io::Read;
    let mut stdin = io::stdin().lock();
    let mut answer = vec![0u8; ANSWER_BYTES];
    let mut len = 0;
    while len < answer.len() {
        match stdin.read(&mut answer[len..]) {
            Ok(0) => break,
            Ok(read) => {
                len += read;
                if answer[..len].contains(&b'\n') {
                    break;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => {
                len = 0;
                break;
            }
        }
    }
    let line = &answer[..len];
    let line = line.split(|byte| *byte == b'\n').next().unwrap_or_default();
    let yes = is_yes(line);
    answer.fill(0);
    forget_line(String::from_utf8(answer).unwrap_or_default());
    yes
}

/// A line read at the terminal and done with, written over before it is
/// freed: every line `yes_of` judges goes through here, which a test counts
/// ([`LINES_WIPED`]).
fn forget_line(line: String) {
    #[cfg(test)]
    LINES_WIPED.with(|wiped| wiped.set(wiped.get() + 1));
    cineris_base::secret_buf::wipe_string(line);
}

#[cfg(test)]
thread_local! {
    /// How many lines [`forget_line`] wrote over on this thread.
    pub(crate) static LINES_WIPED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Drop for Taken {
    fn drop(&mut self) {
        // Nothing typed while it was taken is left for the shell, a
        // password typed where nothing asked for one included.
        if let Some(terminal) = self.terminal.take() {
            let _ = terminal.put_back();
        }
        RAW.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

/// What a signed change did, once it is written: the proposal's lines
/// (`summary`, as the core gives them with what it wrote), each on a line
/// of its own, among them the pins it kept as held, which it approved
/// nothing of (the full review of the signed approvals: a change signed
/// said only what the person asked for). Nothing when there is none.
pub(crate) fn signed_text(summary: &[String]) -> String {
    if summary.is_empty() {
        return String::new();
    }
    let mut text = "What your password signed:\n".to_owned();
    for line in summary {
        text.push_str(&format!("  {}\n", line.replace('\n', " ")));
    }
    text
}

/// Takes the terminal for the approvals' password, when standard input and
/// standard output are both terminals: `None` otherwise, or when it cannot
/// be taken (the run then asks nothing). The configuration is read for its
/// `[terminal]` settings, as `auth login` reads it. A headless run and
/// `serve --socket` take it before anything slow, with the signals left to
/// their own watch, which starts once it is put back.
pub(crate) fn taken_for_the_password(env: &Env) -> Option<PasswordTerminal> {
    if !at_terminal() {
        return None;
    }
    // With no key file there are no approvals to use: the terminal is left
    // as it is, and the run costs nothing more. Only whether it is there is
    // asked; it is read once the terminal is taken.
    let key_file = cineris_config::StateDir::from_dirs(&cineris_config::Dirs::from_env(env))
        .map(|state| state.root().join(cineris_core::signed::KEY_FILE))?;
    if std::fs::symlink_metadata(&key_file).is_err() {
        return None;
    }
    let overrides = cineris_config::load(&LoadOptions::new(
        env.clone(),
        cineris_config::UserPinState::NoPin,
    ))
    .map(|loaded| crate::interactive::overrides(&loaded.settings.terminal))
    .unwrap_or_default();
    PasswordTerminal::enter_leaving_signals(overrides).ok()
}

/// What a headless run says when it has approvals to use and no terminal to
/// ask for the password at, where the user's own file is judged against
/// the defaults there (the owner's call B4 ii, the signed approvals' third
/// pull request).
pub(crate) const NO_TERMINAL: &str = "no terminal to ask your approvals' password at: your \
     extensions, this project's trust and what your own configuration widens (its allow rules, a \
     raised level, the sandbox, the shell, its checks, its hooks, its data folder and its \
     profile) are not used in this run, and a tool or prompt a hook of yours would decide is \
     refused; its deny and ask rules, a lower level, its protected paths and its providers are \
     used";

/// [`NO_TERMINAL`], where the user's own file is taken as it is with no
/// terminal (the other answer to B4 ii).
pub(crate) const NO_TERMINAL_AS_IS: &str = "no terminal to ask your approvals' password at: your \
     extensions and this project's trust are not used in this run";

/// What a headless run with no terminal says, as it judges the user's own
/// file there (`without`, the one switch of B4 ii in `crate::headless`).
pub(crate) fn no_terminal_said(without: cineris_core::UserFileWithoutPin) -> &'static str {
    match without {
        cineris_core::UserFileWithoutPin::Defaults => NO_TERMINAL,
        cineris_core::UserFileWithoutPin::AsIs => NO_TERMINAL_AS_IS,
    }
}

/// What a headless run says when the person went on without their
/// approvals.
pub(crate) const WITHOUT: &str = "this run goes on without your approvals: your extensions and \
     this project's trust are not used in it";

/// What `serve` says when it has approvals to use and no terminal to ask
/// for the password at.
pub(crate) const SERVE_NO_TERMINAL: &str = "no terminal to ask your approvals' password at: this \
     server runs without your approvals, so your extensions and your projects' trust are not used \
     in its sessions, and no approval can be signed in them";

/// What `serve --stdio` says when there are approvals to use: its standard
/// input and output are the protocol, so it asks nothing.
pub(crate) const SERVE_STDIO: &str = "`serve --stdio` speaks the protocol on standard input and \
     output, so it asks no password: this server runs without your approvals, so your extensions \
     and your projects' trust are not used in its sessions, and no approval can be signed in \
     them. `serve --socket`, started in your own terminal, asks for it";

/// What `serve` says when the person went on without their approvals.
pub(crate) const SERVE_WITHOUT: &str = "this server goes on without your approvals: your \
     extensions and your projects' trust are not used in its sessions, and no approval can be \
     signed in them";

/// The words of a start that asks for the approvals' password: a headless
/// run's or a server's.
#[derive(Debug, Clone, Copy)]
struct Words {
    /// What it says when it goes on without them.
    without: &'static str,
    /// What follows a refusal to ask, after a colon.
    not_used: &'static str,
}

/// A headless run's words.
const RUN: Words = Words {
    without: WITHOUT,
    not_used: "your extensions and this project's trust are not used in this run",
};

/// A server's words.
const SERVER: Words = Words {
    without: SERVE_WITHOUT,
    not_used: "your extensions and your projects' trust are not used in this server's sessions",
};

/// Whether a server asks for the approvals' password (`serve`, which has
/// no project of its own): a key is set up, or its file cannot be read,
/// whether or not anything carries a signature yet. A headless run asks
/// only when something does ([`ApprovalsHeld::to_use`]), since a run with
/// nothing signed has nothing to open; a server's every signed yes is
/// typed in another process, `attach`, and checked by the key the server's
/// own password made, so a server that did not ask could sign nothing,
/// started again or not (the signed approvals' second pull request, its
/// calls' record, call 8, settled by the maintainers).
pub(crate) fn serves_with(held: &ApprovalsHeld) -> bool {
    !matches!(held.key, HeldKey::None)
}

/// A server's approvals, once its core has started and before it serves
/// (the signed approvals' second pull request): `serve --socket` asks for
/// the password on the terminal it took before anything slow
/// (`terminal`), under [`serves_with`], as a headless run asks
/// ([`open_at_start`]) but with a key set up alone; `serve --stdio`
/// (`over_stdio`), whose standard
/// input and output are the protocol, asks nothing and says so. The
/// terminal is put back before this returns. What to say on standard error
/// once, when it goes on without them; or that `Ctrl+C` ends the server.
pub(crate) fn open_for_serve(
    core: &Core,
    terminal: Option<PasswordTerminal>,
    over_stdio: bool,
) -> AtStart {
    // Open already, by the administrator's anchor: nothing is asked, with
    // a terminal or without. Open is never that the person is here: each
    // yes in an attached client still asks for the password.
    if core.approvals_open() {
        if let Some(terminal) = terminal {
            let _ = terminal.put_back();
        }
        return AtStart::GoesOn(core.anchor_warning().map(str::to_owned));
    }
    // A store that cannot be read is said, once: the server goes on
    // without the approvals, as with no terminal (the security review of
    // the part, L2: it said nothing).
    let to_use = match core.approvals_held(None) {
        Ok(held) => serves_with(&held),
        Err(why) => {
            if let Some(terminal) = terminal {
                let _ = terminal.put_back();
            }
            return AtStart::GoesOn(Some(format!(
                "your approvals could not be read ({why}): {SERVE_WITHOUT}"
            )));
        }
    };
    let mut terminal = match terminal {
        Some(terminal) if !to_use => {
            let _ = terminal.put_back();
            return AtStart::GoesOn(None);
        }
        _ if !to_use => return AtStart::GoesOn(None),
        None if over_stdio => return AtStart::GoesOn(Some(SERVE_STDIO.to_owned())),
        None => return AtStart::GoesOn(Some(SERVE_NO_TERMINAL.to_owned())),
        Some(terminal) => terminal,
    };
    let at_start = unlock_with(core, None, may_ask, &mut terminal, SERVER);
    let _ = terminal.put_back();
    warned(core, at_start)
}

/// `at_start`, with the administrator's anchor's warning said first when
/// one found is not used (`Core::anchor_warning`): said once, at the start.
fn warned(core: &Core, at_start: AtStart) -> AtStart {
    let Some(warning) = core.anchor_warning() else {
        return at_start;
    };
    match at_start {
        AtStart::GoesOn(None) => AtStart::GoesOn(Some(warning.to_owned())),
        AtStart::GoesOn(Some(said)) => AtStart::GoesOn(Some(format!("{warning}\n{said}"))),
        AtStart::Interrupted => AtStart::Interrupted,
    }
}

/// Whether a front end at a terminal asks for the approvals' password as it
/// starts, the application and a headless run alike, so that the two never
/// drift: not when the approvals are open; when a store carries a signature
/// to use ([`ApprovalsHeld::to_use`]); and when what the user's own file
/// widens waits for a yes and a key to sign it with is set up (the signed
/// approvals' third pull request), whether or not any store carries a
/// signature. That last is so for a store deleted, unsigned or spoiled by
/// the model's code: the run is asked, and the file is judged with the
/// approvals open, not as if nobody could approve (its second review, A).
pub(crate) fn asks_at_start(
    core: &Core,
    project: Option<&cineris_core::Project>,
    workspace: &std::path::Path,
) -> bool {
    if core.approvals_open() {
        return false;
    }
    if core.approvals_held(project).is_ok_and(|held| held.to_use()) {
        return true;
    }
    matches!(core.approval_key(), Ok(Some(_)))
        && core
            .user_config_waiting(workspace)
            .is_ok_and(|waiting| waiting.is_some())
}

/// How a headless run's asking for the approvals' password ended
/// ([`open_at_start`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AtStart {
    /// The run goes on: with the approvals open, or, with what to say on
    /// standard error once, without them.
    GoesOn(Option<String>),
    /// `Ctrl+C` at the prompt: the run ends as interrupted, before its
    /// session opens (the full review of the signed approvals: it went on
    /// without the approvals, as `Esc` does).
    Interrupted,
}

/// A headless run's approvals, once its core has started and before its
/// session opens (the signed approvals step): when something carries a
/// signature to use ([`ApprovalsHeld::to_use`]) and the run took the
/// terminal for it (`terminal`, taken before anything slow), the password
/// is asked for with `Unlock` and the approvals opened with the key it
/// makes. The terminal is put back before this returns. What to say on
/// standard error once, when the run goes on without them: no terminal,
/// `Esc`, a debugger, or the passwords typed were not the person's; or
/// that `Ctrl+C` ends the run.
pub(crate) fn open_at_start(
    core: &Core,
    project: Option<&cineris_core::Project>,
    workspace: &std::path::Path,
    terminal: Option<PasswordTerminal>,
    without: cineris_core::UserFileWithoutPin,
) -> AtStart {
    // With no terminal, said as before: only when a store carries a
    // signature and the approvals are not open (by the administrator's
    // anchor, which needs no terminal).
    let to_use = if terminal.is_some() {
        asks_at_start(core, project, workspace)
    } else {
        !core.approvals_open() && core.approvals_held(project).is_ok_and(|held| held.to_use())
    };
    let mut terminal = match terminal {
        // Nothing to ask: what was typed while the terminal was taken is
        // thrown away as it is put back (the second review of the signed
        // approvals, finding 5).
        Some(terminal) if !to_use => {
            let _ = terminal.put_back();
            return warned(core, AtStart::GoesOn(None));
        }
        _ if !to_use => return warned(core, AtStart::GoesOn(None)),
        None => {
            return warned(
                core,
                AtStart::GoesOn(Some(no_terminal_said(without).to_owned())),
            );
        }
        Some(terminal) => terminal,
    };
    let at_start = unlock_at_start(core, project, may_ask, &mut terminal);
    // Whether or not a password was asked (one refused by `may_ask` asked
    // nothing), nothing typed is left for the shell.
    let _ = terminal.put_back();
    warned(core, at_start)
}

/// [`open_at_start`]'s asking, with approvals to use and `prompt` to ask
/// on, when `may_ask` lets it.
fn unlock_at_start(
    core: &Core,
    project: Option<&cineris_core::Project>,
    may_ask: MayAsk,
    terminal: &mut dyn Prompt,
) -> AtStart {
    unlock_with(core, project, may_ask, terminal, RUN)
}

/// [`unlock_at_start`], saying what it says in `words`.
fn unlock_with(
    core: &Core,
    project: Option<&cineris_core::Project>,
    may_ask: MayAsk,
    terminal: &mut dyn Prompt,
    words: Words,
) -> AtStart {
    let Words { without, not_used } = words;
    let mut interrupted = false;
    let said = (|| {
        may_ask().map_err(|why| format!("{why}: {not_used}"))?;
        // Asked at the open where the administrator's anchor holds only
        // because a store does not check with its key: said first.
        let mut warning: Option<String> = core.anchor_fallback().map(str::to_owned);
        for _ in 0..TRIES {
            let mut ask = PasswordAsk::new(
                Purpose::Unlock,
                vec![cineris_tui::app::approvals::UNLOCKS.to_owned()],
            );
            if let Some(warning) = warning.take() {
                ask = ask.warning(warning);
            }
            let password = match read(terminal, &ask) {
                Ok(password) => password,
                Err(NotSigned::Interrupted) => {
                    interrupted = true;
                    return Err(without.to_owned());
                }
                Err(NotSigned::Declined | NotSigned::Signal(_)) => return Err(without.to_owned()),
                Err(NotSigned::Refused(why)) => return Err(format!("{why}; {without}")),
            };
            // To open, not to sign: after the fallback, the typed key alone
            // checks every store, the anchor's or not; each yes is still
            // held to the anchor (`Core::person_key`).
            match core.key_to_open(password.expose_bytes()) {
                Ok(key) => {
                    core.open_approvals(&key)
                        .map_err(|why| format!("{why}; {without}"))?;
                    // The fold at the person's password: what they took
                    // back in this project is taken out for good, and its
                    // session, opening next, says so.
                    if let Some(project) = project {
                        core.fold_at_password(&key, project, None);
                    }
                    return Ok(());
                }
                Err(refusal @ (KeyRefusal::NotThePassword { .. } | KeyRefusal::NotTheOpenKey)) => {
                    warning = Some(refusal.to_string());
                }
                Err(other) => return Err(format!("{other}; {without}")),
            }
        }
        Err(format!(
            "{TRIES} passwords were typed, and none was the password of your approvals; \
             {without}"
        ))
    })()
    .err();
    if interrupted {
        AtStart::Interrupted
    } else {
        AtStart::GoesOn(said)
    }
}

/// Where a prompt for the approvals' password reads it: the terminal taken
/// for it ([`PasswordTerminal`]), or in a test a script of what was typed,
/// so that what each prompt asks, and what it does with each answer, is
/// tested in this process on every system, ConPTY's starts left to the
/// system tests.
pub(crate) trait Prompt {
    /// One password read for `ask`: `None` for `Esc`, `Ctrl+C` or a signal.
    ///
    /// # Errors
    ///
    /// When the terminal cannot be read or written.
    fn read(&mut self, ask: &PasswordAsk) -> io::Result<Option<Password>>;
    /// The code a signal that ended the last read asks the program to end
    /// with.
    fn ending(&self) -> Option<u8>;
    /// Whether the last read ended with `Ctrl+C`, and not `Esc`.
    fn interrupted(&self) -> bool;
}

impl Prompt for PasswordTerminal {
    fn read(&mut self, ask: &PasswordAsk) -> io::Result<Option<Password>> {
        PasswordTerminal::read(self, ask)
    }

    fn ending(&self) -> Option<u8> {
        PasswordTerminal::ending(self)
    }

    fn interrupted(&self) -> bool {
        PasswordTerminal::interrupted(self)
    }
}

/// Whether the password may be asked now: [`may_ask`] in the product, a
/// test's answer in a test.
pub(crate) type MayAsk = fn() -> Result<(), String>;

/// One password read on `prompt`: `Esc` is no, and `Ctrl+C` is no that
/// interrupts.
fn read(prompt: &mut dyn Prompt, ask: &PasswordAsk) -> Result<Password, NotSigned> {
    match prompt.read(ask) {
        Ok(Some(password)) => Ok(password),
        Ok(None) => match prompt.ending() {
            Some(code) => Err(NotSigned::Signal(code)),
            None if prompt.interrupted() => Err(NotSigned::Interrupted),
            None => Err(NotSigned::Declined),
        },
        Err(error) => Err(NotSigned::Refused(format!(
            "the terminal could not be read: {error}"
        ))),
    }
}

fn say(name: &str, text: &str) {
    eprintln!("{name}: {}", crate::visible(text));
}

/// `cineris approvals …`
pub(crate) fn approvals(command: ApprovalsCommand, name: &'static str) -> Done {
    let done =
        match command {
            ApprovalsCommand::Status => status(name),
            ApprovalsCommand::Setup => crate::not_under_a_session(name, "approvals setup")
                .and_then(|()| choose(name, false)),
            ApprovalsCommand::Reset => crate::not_under_a_session(name, "approvals reset")
                .and_then(|()| choose(name, true)),
        };
    match done {
        Ok(code) | Err(code) => code,
    }
}

/// A core as the other subcommands start one, given `loaded` when the
/// configuration was read already (held just before it starts by
/// `cineris_base::hook::hold_core`, for the tests of type-ahead).
fn core(name: &str, loaded: Option<cineris_config::Loaded>) -> Result<Core, Done> {
    let mut options = CoreOptions::new(Env::from_process(), Arc::new(TokioTimer));
    options.loaded = loaded;
    cineris_base::hook::hold_core();
    Core::start(options).map_err(|error| {
        say(name, &error.message);
        exit::USAGE
    })
}

/// `approvals setup`, or with `reset` `approvals reset`: a password chosen
/// at the terminal, taken before the core starts.
fn choose(name: &str, reset: bool) -> Result<Done, Done> {
    let what = if reset {
        "approvals reset"
    } else {
        "approvals setup"
    };
    let refused = |why: &str| {
        say(
            name,
            &format!(
                "{}: {why}",
                if reset {
                    "no new password was set, and nothing was changed"
                } else {
                    "no password was set"
                }
            ),
        );
        exit::USAGE
    };
    before_asking(may_ask, at_terminal(), name, what).map_err(|why| refused(&why))?;
    let env = Env::from_process();
    let loaded = cineris_config::load(&LoadOptions::new(
        env.clone(),
        cineris_config::UserPinState::NoPin,
    ))
    .map_err(|failure| {
        say(name, &failure.render(&env));
        exit::USAGE
    })?;
    let overrides = crate::interactive::overrides(&loaded.settings.terminal);
    // Taken before the core starts: from here the terminal echoes nothing.
    let mut terminal =
        Taken::take(overrides).ok_or_else(|| refused("the terminal could not be taken"))?;
    let core = match core(name, Some(loaded)) {
        Ok(core) => core,
        Err(code) => {
            drop(terminal);
            return Err(code);
        }
    };
    let read = chosen(
        &core,
        terminal
            .terminal
            .as_mut()
            .map(|terminal| terminal as &mut dyn Prompt),
        reset,
    );
    drop(terminal);
    if let Some(code) = cineris_tui::app::signalled() {
        cineris_tui::app::signal_ended();
        return Err(code);
    }
    let password = match read {
        Ok(password) => password,
        Err(NotSigned::Signal(code)) => return Err(code),
        Err(NotSigned::Declined | NotSigned::Interrupted) => return Err(refused("you went back")),
        Err(NotSigned::Refused(why)) => return Err(refused(&why)),
    };
    let anchor_file = cineris_core::anchor::anchor_file(&env).ok();
    if reset {
        // Neither the key nor the password is kept past the reset.
        let (verifier, report) = core
            .reset_approvals(password.expose_bytes())
            .map(|(key, report)| (key.verifier(), report))
            .map_err(|why| refused(&why.to_string()))?;
        drop(password);
        crate::print_out(&reset_text(&key_said(&core), &report));
        // Where an anchor is set, whether or not it holds here: it still
        // names the old key.
        if let Some(file) = anchor_file.filter(|file| std::fs::symlink_metadata(file).is_ok()) {
            let install = made_at(&core).and_then(|made_at| {
                anchor::install_command(
                    &file,
                    &cineris_core::signed::anchor::anchor_text(&verifier, &made_at),
                    cfg!(windows),
                )
            });
            crate::print_out(&anchor::after_reset(
                &file,
                install.as_deref(),
                cfg!(windows),
            ));
        }
    } else {
        let verifier = core
            .set_up_approvals(password.expose_bytes())
            .map(|key| key.verifier())
            .map_err(|why| refused(&why.to_string()))?;
        drop(password);
        crate::print_out(&format!(
            "Your approvals password is set ({}). Each approval you give from now on asks for \
             it, and a session that has approvals to use asks for it when it opens.\n",
            key_said(&core)
        ));
        if let (Some(file), Some(made_at)) = (anchor_file, made_at(&core)) {
            offer_anchor(&file, &verifier, &made_at);
        }
    }
    Ok(exit::COMPLETED)
}

/// When the key file says it was made: what the anchor of its key says.
fn made_at(core: &Core) -> Option<cineris_protocol::ids::Timestamp> {
    match core.approval_key() {
        Ok(Some(file)) => Some(file.made_at().clone()),
        _ => None,
    }
}

/// `approvals setup`'s offer of the administrator's anchor at `file`, of
/// the key just set up (`verifier`, its key file made at `made_at`): where
/// it does not hold, why, and nothing offered; where it does, a yes or no
/// whose no is the default, and on yes the command to run, a wait for
/// `Enter`, and the anchor read back through the administrator's check.
fn offer_anchor(
    file: &std::path::Path,
    verifier: &cineris_core::signed::Verifier,
    made_at: &cineris_protocol::ids::Timestamp,
) {
    let holding = cineris_core::signed::anchor::holds_here();
    if let Err(why) = anchor::offer(&holding, &anchor::id_groups()) {
        crate::print_out(&format!(
            "An administrator's anchor, which would let a session open your approvals without \
             your password, is not offered: it would not hold here, since {why}.\n"
        ));
        return;
    }
    let Some(command) = anchor::install_command(
        file,
        &cineris_core::signed::anchor::anchor_text(verifier, made_at),
        cfg!(windows),
    ) else {
        return;
    };
    crate::print_out(
        "An administrator's anchor is your public key in a file only an administrator can \
         change: with it a session opens your approvals without your password. Each approval you \
         give still asks for your password.\n",
    );
    for warning in &holding.warnings {
        crate::print_out(&format!("Warning: {warning}.\n"));
    }
    if let Some(warning) = cineris_core::signed::anchor::sudo_warning(anchor::nopasswd()) {
        crate::print_out(&format!("Warning: {warning}.\n"));
    }
    if let Some(caution) = anchor::sudo_caution(cfg!(windows)) {
        crate::print_out(&format!("{caution}\n"));
    }
    crate::print_out("Install one now? [y/N] ");
    if !read_yes() {
        return;
    }
    crate::print_out(&format!(
        "Run this {}:\n\n{command}\nPress Enter here once it has run. ",
        anchor::where_to_run(cfg!(windows))
    ));
    let _ = read_yes();
    crate::print_out(&anchor::installed(
        cineris_core::signed::Anchor::read(file),
        verifier,
        made_at,
    ));
}

/// Whether `approvals setup` or `reset` (`what`, run as `name`) may ask
/// for a password at all, before anything is read or started: not while
/// `may_ask` refuses (a debugger, asked first, whatever else holds), and
/// not with no terminal to ask at (`at_terminal`). Why not, after a colon.
fn before_asking(may_ask: MayAsk, at_terminal: bool, name: &str, what: &str) -> Result<(), String> {
    may_ask()?;
    if !at_terminal {
        return Err(format!(
            "the password is typed at a terminal, never read from standard input or an \
             argument, and standard input and output are not both one here. Run `{name} {what}` \
             in your own terminal"
        ));
    }
    Ok(())
}

/// The password chosen on `prompt` for `approvals setup`, or with `reset`
/// for `approvals reset`, which warns first what a reset does. A set-up
/// with a key set up already is refused before anything is asked.
fn chosen(
    core: &Core,
    prompt: Option<&mut dyn Prompt>,
    reset: bool,
) -> Result<Password, NotSigned> {
    if !reset {
        match core.approval_key() {
            Ok(None) => {}
            Ok(Some(_)) => return Err(NotSigned::Refused(KeyRefusal::KeyExists.to_string())),
            Err(why) => return Err(NotSigned::Refused(why.to_string())),
        }
    }
    let ask = if reset {
        PasswordAsk::new(
            Purpose::Choose,
            vec!["A new password for your approvals, for one you have forgotten.".to_owned()],
        )
        .warning(RESET_WARNING)
    } else {
        PasswordAsk::new(
            Purpose::Choose,
            vec![
                "Every approval you give from now on is signed with it: a project's trust, and \
                 each extension you add."
                    .to_owned(),
            ],
        )
    };
    match prompt {
        Some(prompt) => read(prompt, &ask),
        None => Err(NotSigned::Refused(
            "the terminal could not be taken".to_owned(),
        )),
    }
}

/// What `approvals reset` warns of before the new password is chosen.
pub(crate) const RESET_WARNING: &str = "Every approval you gave asks again: each project's trust \
     and each extension you approved. What they let run stays held back, and each extension or \
     hook they pinned keeps its gates, until you approve it again.";

/// The key the file is of, as `key 0123abcd…, made …`.
fn key_said(core: &Core) -> String {
    match core.approval_key() {
        Ok(Some(file)) => format!("key {}, made {}", file.fingerprint(), file.made_at()),
        _ => "its key could not be read back".to_owned(),
    }
}

/// What `approvals reset` says it did: and each store it left as it was
/// (`ResetReport::left`, a sentence of the core's that names its file and
/// why), shown as text, which counts for nothing under the new key.
fn reset_text(key: &str, report: &cineris_core::ResetReport) -> String {
    let mut text = format!(
        "A new password is set for your approvals ({key}). The signature was taken off {} of \
         your own pins, {} projects' trust and {} projects' stored approvals: each asks again \
         when it is next used, and what it let run stays held back, and what it pinned keeps \
         its gates, until you approve it again.\n",
        report.pins, report.projects, report.stored
    );
    if report.learned > 0 {
        text.push_str(&format!(
            "The acceptance was taken off {} projects' accepted commands (knowledge.toml): each \
             asks again until you accept it again, and every entry is kept.\n",
            report.learned
        ));
    }
    if let Some(aside) = &report.user_config_set_aside {
        text.push_str(&format!("{}\n", crate::visible(aside)));
    }
    for left in &report.left {
        text.push_str(&format!("Left as it was: {}\n", crate::visible(left)));
    }
    text
}

/// `approvals status`: what the key file and the stores hold, checking
/// nothing.
fn status(name: &str) -> Result<Done, Done> {
    let core = core(name, None)?;
    let held = core.approvals_held(None).map_err(|why| {
        say(name, &why.to_string());
        exit::INTERNAL
    })?;
    let file = cineris_core::anchor::anchor_file(&Env::from_process()).ok();
    let anchor = anchor::AnchorStatus::read(file.as_deref()).of_core(&core);
    crate::print_out(&crate::visible(&format!(
        "{}{}",
        status_text(&held, name),
        anchor::status_lines(&anchor)
    )));
    Ok(exit::COMPLETED)
}

/// What `approvals status` prints, run as `name`.
pub(crate) fn status_text(held: &ApprovalsHeld, name: &str) -> String {
    let mut text = match &held.key {
        HeldKey::None => format!(
            "Approvals password: not set. `{name} approvals setup` sets one, and so does the \
             first approval you give.\n"
        ),
        HeldKey::Made {
            fingerprint,
            made_at,
        } => format!("Approvals password: set, key {fingerprint}, made {made_at}.\n"),
        HeldKey::Unreadable(why) => {
            format!("Approvals password: its key file could not be read: {why}\n")
        }
    };
    text.push_str(&match (held.pins, held.pins_carry_signature) {
        (0, _) => "Your own pins (pins.toml): none.\n".to_owned(),
        (pins, true) => {
            format!("Your own pins (pins.toml): {pins}, carrying a signature, not checked.\n")
        }
        (pins, false) => {
            format!("Your own pins (pins.toml): {pins}, carrying no signature: each asks again.\n")
        }
    });
    // The held list apart, never counted as carrying a signature or shown
    // as approved (the second review of the signed approvals, finding 1).
    for (kind, name) in &held.pins_held {
        text.push_str(&format!(
            "Held in pins.toml: the {kind} `{}`: {}.\n",
            cineris_base::in_code(name),
            cineris_core::HELD
        ));
    }
    text.push_str(
        &match (held.projects_carrying, held.projects_not_carrying) {
            (0, 0) => "Projects' trust (trust.toml): none.\n".to_owned(),
            (carrying, not) => format!(
                "Projects' trust (trust.toml): {carrying} carrying a signature, not checked; {not} \
             carrying none, which ask again.\n"
            ),
        },
    );
    text.push_str(&match (held.stored_carrying, held.stored_not_carrying) {
        (0, 0) => "Projects' stored approvals (approvals/): none.\n".to_owned(),
        (carrying, not) => format!(
            "Projects' stored approvals (approvals/): {carrying} carrying a signature, not \
             checked; {not} carrying none, which count for nothing.\n"
        ),
    });
    text.push_str(&match held.learned_carrying {
        0 => "Projects' accepted commands (knowledge.toml): none signed.\n".to_owned(),
        carrying => format!(
            "Projects' accepted commands (knowledge.toml): {carrying} project(s) carrying a \
             signature, not checked.\n"
        ),
    });
    text.push_str(
        "This status types no password and checks no signature: a signature counts only when \
         the key your password makes checks it, in a session or at an approval.\n",
    );
    text
}

#[cfg(test)]
mod tests;
