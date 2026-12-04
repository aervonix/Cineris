//! The `cineris` binary, also installed under the alias `cin`.
//!
//! It parses the command line, chooses a mode, drives the core and exits
//! with the code of the table in `docs/architecture/10-headless.md`.
//!
//! | Module | What it does |
//! |---|---|
//! | [`args`] | The command line, read into what to do. |
//! | [`help`] | The help, in the name the program was started with. |
//! | [`headless`] | A prompt run to completion, with standard output for the result. |
//! | [`interactive`] | The terminal UI on a session: the core's thread, the in-process link, start-up. |
//! | [`report`] | The result record and what each output format writes. |
//! | [`exit`] | The exit codes. |
//! | [`signals`] | Ctrl-C, SIGTERM and the console's events. |
//! | [`commands`] | The subcommands: sessions, configuration, permissions, credentials. |
//! | [`approvals`] | `cineris approvals`, and the password typed at a terminal for the subcommands that sign. |
//! | [`serve`] | The RPC server over standard input and output. |
//!
//! The program behaves identically under both names. It reads the name it
//! was started with only to echo it in usage, help and error text
//! (`docs/decisions/0038-the-project-is-named-cineris.md`).

#![allow(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "the binary is the one place that writes to the user's terminal"
)]
#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "the binary's own threads read standard input, the working directory and the \
              environment, outside the core's runtime"
)]

mod approvals;
mod args;
mod attach;
mod by_hash;
mod commands;
mod exit;
mod export;
mod ext;
mod headless;
mod help;
mod history;
mod interactive;
mod json;
mod mcp;
mod nested;
mod project_view;
mod report;
#[cfg(feature = "scripts")]
mod review;
mod serve;
mod setup;
mod signals;
#[cfg(test)]
mod test_home;
mod usage_view;
mod user_config;
mod workspace;

use std::env;
use std::ffi::{OsStr, OsString};
use std::io::IsTerminal;
use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use crate::args::{Command, Run};

/// The command's own name. `--version` prints it under either name.
const COMMAND: &str = "cineris";
/// The short alias: the same executable under a second name.
const ALIAS: &str = "cin";
const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> ExitCode {
    // Before anything is read: the process is closed to the user's other
    // programs (`cineris_sandbox::harden`), in every process of the binary,
    // the guard's and the sandbox launcher's too. Only the arguments are
    // looked at first, and only to leave out the two commands that read
    // nothing and start nothing: `--version` and help, which print text
    // built into the binary and end (`needs_closing`).
    let mut arguments = env::args_os();
    let name = invoked_name(arguments.next().as_deref());
    let rest: Vec<OsString> = arguments.collect();
    let hardened = if needs_closing(&rest) {
        cineris_sandbox::harden::harden()
    } else {
        Ok(())
    };
    let started = Instant::now();

    // The guard of process trees is started by the harness itself, and is
    // started for every command: nothing else is done before it.
    if rest.first().is_some_and(|first| first == args::GUARD) {
        cineris_sandbox::tree::run_guard();
        return ExitCode::SUCCESS;
    }
    // The sandbox launcher: it confines itself and becomes the command, and
    // returns only when it could not.
    if rest.first().is_some_and(|first| first == args::SANDBOX) {
        let code = cineris_sandbox::launch::run(rest.into_iter().skip(1).collect());
        return ExitCode::from(u8::try_from(code).unwrap_or(1));
    }
    // The checks of an extension nobody has approved yet: the child sheds
    // what it can before anything else, and takes no argument.
    if rest.first().is_some_and(|first| first == args::EXT_CHECK) {
        if rest.len() > 1 {
            return ExitCode::from(cineris_core::ext::checks::NOT_RUN);
        }
        return ExitCode::from(cineris_core::ext::checks::child_main());
    }
    // Said once, where the person sees it; it does not stop the program
    // (on Linux the call cannot fail).
    if let Err(error) = hardened {
        eprintln!(
            "{name}: this process could not close itself to your other programs ({error}): a \
             program of yours could read its memory."
        );
    }

    let command = match args::parse(rest) {
        Ok(command) => command,
        Err(error) => {
            eprintln!("{name}: {}", error.0);
            eprintln!("Try '{name} --help'.");
            return ExitCode::from(exit::USAGE);
        }
    };
    ExitCode::from(dispatch(command, name, started))
}

/// Whether a process given `rest` closes itself
/// (`cineris_sandbox::harden`): every one but `--version` and help. Those
/// two print text built into the binary and end: they read no
/// configuration, no state, no key file and no password, open no session
/// and start no process, so nothing secret is ever in them to keep, and
/// nothing they could start inherits a handle. Leaving them out keeps
/// their start as fast as before the hardening, which on Windows costs a
/// list set on the process and on each of its threads. The arguments are
/// already readable to the user's other programs (a process's command
/// line is among the limited questions), so reading them first opens
/// nothing.
fn needs_closing(rest: &[OsString]) -> bool {
    !matches!(
        args::parse(rest.to_vec()),
        Ok(Command::Help(_) | Command::Version)
    )
}

fn dispatch(command: Command, name: &'static str, started: Instant) -> u8 {
    match command {
        Command::Help(topic) => {
            print_out(&help::help(topic, name));
            exit::COMPLETED
        }
        Command::Version => {
            print_out(&format!("{COMMAND} {VERSION}\n"));
            exit::COMPLETED
        }
        Command::Run(run) => match mode(&run, std::io::stdout().is_terminal()) {
            Mode::Headless => headless::run(*run, name, started),
            Mode::Interactive => interactive::run(*run, name, started),
        },
        Command::Sessions(command) => commands::sessions(command, name),
        Command::Config(command) => commands::config(command, name),
        Command::Permissions(command) => commands::permissions(command, name),
        Command::Auth(command) => commands::auth(command, name),
        Command::Approvals(command) => approvals::approvals(command, name),
        Command::Models => commands::models(name),
        Command::Usage(command) => commands::usage(command, name),
        Command::Stats(command) => commands::stats(command, name),
        Command::Project(command) => commands::project(command, name),
        Command::Ext(command) => ext::ext(command, name),
        Command::Mcp(command) => mcp::mcp(command, name),
        Command::Setup(command) => setup::command(command, name),
        Command::Serve(serve) => serve::run(*serve, name),
        Command::Attach(attach) => attach::run(*attach, name),
    }
}

/// Marks this process as one that runs sessions, before it starts any
/// process (`cineris_sandbox::session`): on Windows it joins a job of its
/// own for its sessions' commands, which the approving subcommands look
/// for. Where it cannot, it does not run unmarked at full width: its
/// sessions are held at [`UNMARKED_LEVEL`] at most, and what it says of that
/// is returned, for the run to show (the full review of the third part).
pub(crate) fn mark_sessions() -> Option<String> {
    let error = cineris_sandbox::session::mark().err()?;
    tracing::warn!(
        %error,
        "this process could not make a job of its own for its sessions' commands"
    );
    Some(format!("{UNMARKED} ({error})"))
}

/// The widest level of a harness that could not mark its commands.
pub(crate) const UNMARKED_LEVEL: cineris_protocol::lease::Level =
    cineris_protocol::lease::Level::Supervised;

/// What a harness that could not mark its commands says.
pub(crate) const UNMARKED: &str = "this harness holds its sessions at `supervised` at most, \
                                   whatever its configuration says: it could not make a job of \
                                   its own for its commands, so the subcommands that approve \
                                   extensions and trust projects could not see them as a \
                                   session's";

/// `Err` with the exit code when `what`, a subcommand that approves,
/// trusts or answers for the person, runs under a session's command, or
/// where that cannot be told: it is refused before anything is read
/// (since step 28's third pull request, the owner's answer).
pub(crate) fn not_under_a_session(name: &str, what: &str) -> Result<(), u8> {
    match cineris_sandbox::session::under_a_session().refusal() {
        None => Ok(()),
        Some(why) => {
            let named = if what.is_empty() {
                format!("`{name}`")
            } else {
                format!("`{name} {what}`")
            };
            eprintln!(
                "{name}: {named} was refused, and nothing was read or written: {why}. It \
                 approves extensions, trusts projects or answers for you, so a session's command \
                 may not run it: run it in your own terminal."
            );
            Err(exit::USAGE)
        }
    }
}

/// What a headless run held to `read-only` under a session's command is
/// said to be, on standard error and in its result.
pub(crate) const CAPPED: &str = "this run is held to `read-only`, whatever its configuration \
                                 says, because it runs under a session's command, whose own \
                                 level is not known to it";

/// Why a harness that could not mark its commands refuses a raise of a
/// session past [`UNMARKED_LEVEL`] (`CoreOptions::level_at_most_why`).
pub(crate) const UNMARKED_WHY: &str = "it could not mark its commands as a session's, so the \
                                       subcommands that approve extensions and trust projects \
                                       could not see them";

/// Why a headless run held to `read-only` under a session's command
/// refuses a raise past it.
pub(crate) const CAPPED_WHY: &str = "it runs under a session's command, whose own level is not \
                                     known to it";

/// The open item that names the precise cap, by its file's name.
pub(crate) const CAPPED_ITEM: &str = "a-nested-run-under-a-session-is-capped-at-read-only";

/// Under a session's command, a headless run carries no flag the CLI's
/// grammar refuses there, and its level is at most `read-only`: the
/// session that started it may be at no more, and is not known (the
/// owner's answer to the early review, B). `Err` with the exit code when it
/// carries one; `Ok(true)` when it runs capped.
pub(crate) fn nested_run(name: &str, run: &crate::args::Run) -> Result<bool, u8> {
    if cineris_sandbox::session::under_a_session()
        .refusal()
        .is_none()
    {
        return Ok(false);
    }
    let command = crate::args::Command::Run(Box::new(run.clone()));
    if let cineris_core::approving::Standing::Refused(refusal) = crate::nested::standing(&command) {
        eprintln!(
            "{name}: `{}` was refused under a session's command: {}",
            refusal.what,
            cineris_core::approving::reason(&refusal)
        );
        return Err(exit::USAGE);
    }
    // Its configuration and its approvals are read where the session's
    // are, or it does not run (the re-look at the early review, B); and
    // where the session's are cannot be told, it does not run either (the
    // review of the harness's word, W2).
    match cineris_sandbox::session::moved_stores() {
        None => Ok(true),
        Some(cineris_sandbox::session::Moved::Variable(moved)) => {
            eprintln!(
                "{name}: `{name} -p` was refused under a session's command: {moved} is set \
                 otherwise than for the session that started it, and moves where its \
                 configuration and its approvals are read from. If you mean it, run it in your \
                 own terminal."
            );
            Err(exit::USAGE)
        }
        Some(cineris_sandbox::session::Moved::NotKnown(why)) => {
            eprintln!(
                "{name}: `{name} -p` was refused under a session's command: it reads its \
                 configuration and its approvals where the session that started it reads its \
                 own, or does not run, and where that is could not be told ({why}). If you mean \
                 it, run it in your own terminal."
            );
            Err(exit::USAGE)
        }
    }
}

/// Writes `text` to standard output. A reader that has gone (`| head`)
/// ends the output quietly, where `print!` would panic. While the terminal
/// is taken for the approvals' password, in raw mode, each line break is
/// written as the terminal needs it there ([`approvals::raw`]).
pub(crate) fn print_out(text: &str) {
    use std::io::Write as _;
    let text = for_the_terminal(text);
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
}

/// Writes `text` to standard error, as [`print_out`] writes standard
/// output.
pub(crate) fn print_err(text: &str) {
    use std::io::Write as _;
    let text = for_the_terminal(text);
    let mut err = std::io::stderr().lock();
    let _ = err.write_all(text.as_bytes()).and_then(|()| err.flush());
}

/// `text` as the terminal needs it while it is taken in raw mode: each line
/// break a carriage return and a line feed, since raw mode writes a line
/// feed alone as a step down; and with automatic wrap on while it is
/// written, and off again after it, as the terminal layer keeps it while
/// taken, so that a line longer than the window goes on to the next row
/// and is not cut at its edge (try run 46007848036, where ConPTY showed
/// each long line cut). Outside raw mode, as it is.
fn for_the_terminal(text: &str) -> std::borrow::Cow<'_, str> {
    if approvals::raw() {
        std::borrow::Cow::Owned(in_raw_mode(text))
    } else {
        std::borrow::Cow::Borrowed(text)
    }
}

/// [`for_the_terminal`]'s text in raw mode.
fn in_raw_mode(text: &str) -> String {
    /// Automatic wrap on, and off (DECAWM).
    const WRAP: &str = "\x1b[?7h";
    const NO_WRAP: &str = "\x1b[?7l";
    format!(
        "{WRAP}{}{NO_WRAP}",
        text.replace("\r\n", "\n").replace('\n', "\r\n")
    )
}

/// Text as it is safe to show at a terminal: every character that would act
/// unseen but a line break and a tab (a control character, a bidirectional
/// control, a tag character) is written as an escape (`\u{1b}`), so that
/// text a repository or a model wrote cannot move the cursor, clear a line,
/// reorder what is next to it or hide text: `cineris_base::visible`'s set,
/// since the fixes of the independent review of step 18 found this one
/// passing the format characters.
pub(crate) fn visible(text: &str) -> std::borrow::Cow<'_, str> {
    cineris_base::visible_keeping(text, &['\n', '\t'])
}

/// How a run is carried out.
#[derive(Debug, PartialEq, Eq)]
enum Mode {
    Headless,
    Interactive,
}

/// Headless with `-p`, or when a prompt is given and standard output is
/// not a terminal (`docs/architecture/10-headless.md`, "Invocation").
fn mode(run: &Run, stdout_is_terminal: bool) -> Mode {
    if run.print || (run.prompt.is_some() && !stdout_is_terminal) {
        Mode::Headless
    } else {
        Mode::Interactive
    }
}

/// The name to show in usage and error text: `cin` when the program was
/// started under its alias, `cineris` otherwise.
///
/// Only the file name counts, without its directory or extension, and without
/// regard to case, so `C:\tools\CIN.EXE` is `cin`. An unexpected or missing
/// name is treated as `cineris`.
fn invoked_name(arg0: Option<&OsStr>) -> &'static str {
    let stem = arg0
        .map(Path::new)
        .and_then(Path::file_stem)
        .and_then(OsStr::to_str);
    match stem {
        Some(stem) if stem.eq_ignore_ascii_case(ALIAS) => ALIAS,
        _ => COMMAND,
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::{Mode, Run, in_raw_mode, invoked_name, mode, needs_closing, visible};

    /// Every command closes its process but `--version` and help, which
    /// read nothing and start nothing.
    #[test]
    fn only_version_and_help_leave_the_process_open() {
        let closes = |words: &[&str]| {
            needs_closing(
                &words
                    .iter()
                    .map(std::ffi::OsString::from)
                    .collect::<Vec<_>>(),
            )
        };
        for open in [
            &["--version"][..],
            &["--help"],
            &["-h"],
            &["approvals", "--help"],
        ] {
            assert!(!closes(open), "{open:?}");
        }
        for closed in [
            &[][..],
            &["-p", "go"],
            &["approvals", "status"],
            &["serve", "--stdio"],
            &["permissions", "trust"],
            &["--no-such-flag"],
        ] {
            assert!(closes(closed), "{closed:?}");
        }
    }

    /// Text written while the terminal is taken wraps, and the terminal is
    /// left as its layer keeps it: a long line is not cut at the window's
    /// edge.
    #[test]
    fn text_in_raw_mode_wraps_and_steps_to_each_line_start() {
        assert_eq!(
            in_raw_mode("one\ntwo\r\nthree"),
            "\u{1b}[?7hone\r\ntwo\r\nthree\u{1b}[?7l"
        );
    }

    #[test]
    fn control_characters_are_shown_as_escapes() {
        assert_eq!(visible("plain\ttext\nnext"), "plain\ttext\nnext");
        assert_eq!(visible("a\u{1b}[2Kb"), "a\\u{1b}[2Kb");
        assert_eq!(visible("\r\u{7}\u{9b}"), "\\r\\u{7}\\u{9b}");
        assert_eq!(visible("a\u{202E}b\u{E0041}c"), "a\\u{202e}b\\u{e0041}c");
    }

    fn name_for(arg0: &str) -> &'static str {
        invoked_name(Some(OsStr::new(arg0)))
    }

    #[test]
    fn the_alias_is_recognised_by_file_name() {
        assert_eq!(name_for("cin"), "cin");
        assert_eq!(name_for("./cin"), "cin");
        assert_eq!(name_for("bin/cin"), "cin");
        assert_eq!(name_for("cin.exe"), "cin");
        assert_eq!(name_for("CIN.EXE"), "cin");
    }

    #[cfg(windows)]
    #[test]
    fn the_alias_is_recognised_in_a_windows_path() {
        assert_eq!(name_for(r"C:\tools\CIN.EXE"), "cin");
        assert_eq!(name_for(r"C:\tools\cineris.exe"), "cineris");
    }

    #[test]
    fn every_other_name_is_cineris() {
        assert_eq!(name_for("cineris"), "cineris");
        assert_eq!(name_for("target/debug/cineris"), "cineris");
        assert_eq!(name_for("cineris.exe"), "cineris");
        assert_eq!(name_for("renamed-by-the-user"), "cineris");
        assert_eq!(name_for("cinx"), "cineris");
        assert_eq!(name_for(""), "cineris");
        assert_eq!(invoked_name(None), "cineris");
    }

    #[test]
    fn a_run_is_headless_with_print_or_a_prompt_and_no_terminal() {
        let with = |print: bool, prompt: Option<&str>| Run {
            print,
            prompt: prompt.map(str::to_owned),
            ..Run::default()
        };
        assert_eq!(mode(&with(true, None), true), Mode::Headless);
        assert_eq!(mode(&with(true, Some("x")), true), Mode::Headless);
        assert_eq!(mode(&with(false, Some("x")), false), Mode::Headless);
        assert_eq!(mode(&with(false, Some("x")), true), Mode::Interactive);
        assert_eq!(mode(&with(false, None), false), Mode::Interactive);
        assert_eq!(mode(&with(false, None), true), Mode::Interactive);
    }
}
