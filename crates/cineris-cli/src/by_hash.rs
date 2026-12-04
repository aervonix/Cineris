//! Approval by the hash shown (`docs/architecture/06-permissions-and-sandbox.md`,
//! "C: approval by the hash shown"): what the subcommands that approve ask
//! and take, shared by `cineris ext` (since step 28) and `cineris mcp`
//! (step 30).
//!
//! A question is put only at a terminal: a yes (`y` or `yes`) approves,
//! anything else, an empty line included, does not. With no terminal to
//! ask at, only `--hash H` approves, and only what has that hash: what was
//! shown (the owner's answer to the early review of step 28's third pull
//! request, which took `--yes` away: a bare yes named nothing, and the hash
//! names what was shown). A `--hash` given at a terminal must be the hash
//! too, and the question is still asked.
//!
//! **What is signed** (since the signed approvals step) is asked for with
//! the person's password at a terminal, after what it changes is shown
//! ([`signed`]): with no terminal there is no approval, and a `--hash`
//! stays a check of what is shown.

use std::io::{self, IsTerminal};

/// What the person answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    Yes,
    No,
    /// A `--hash` was given that is not the hash of what was shown, or
    /// where there is none to name it by: nothing is asked or done.
    HashDiffers,
}

/// Whether the person approved what was shown with the hash `shown`: a
/// `--hash` given must be it, wherever it is given; then at a terminal only
/// the question decides, and with no terminal to ask at the hash given is
/// the approval, nothing read.
pub(crate) fn approved(
    at_terminal: bool,
    given: Option<&str>,
    shown: Option<&str>,
    answer: impl FnOnce() -> io::Result<String>,
) -> Answer {
    match (given, shown) {
        (Some(given), Some(shown)) if !given.trim().eq_ignore_ascii_case(shown) => {
            Answer::HashDiffers
        }
        (Some(_), None) => Answer::HashDiffers,
        _ if at_terminal => {
            if answer()
                .is_ok_and(|line| matches!(line.trim().to_ascii_lowercase().as_str(), "y" | "yes"))
            {
                Answer::Yes
            } else {
                Answer::No
            }
        }
        (Some(_), Some(_)) => Answer::Yes,
        (None, _) => Answer::No,
    }
}

/// Asks `question` at the terminal, on the one taken for the approvals'
/// password when there is one (raw, so asked by keys), or takes the hash
/// given where there is none; and whether there was a terminal.
pub(crate) fn asked(
    question: &str,
    given: Option<&str>,
    shown: Option<&str>,
    taken: Option<&mut crate::approvals::Taken>,
) -> (Answer, bool) {
    let at_terminal = io::stdin().is_terminal() && io::stdout().is_terminal();
    let answer = approved(at_terminal, given, shown, || match taken {
        Some(taken) => Ok(if taken.confirm(question) { "y" } else { "n" }.to_owned()),
        // Read into a buffer that is written over once judged, never
        // standard input's own (the second review of the signed approvals,
        // finding 5).
        None => {
            crate::print_out(&crate::visible(&format!("{question} [y/N] ")));
            Ok(if crate::approvals::read_yes() {
                "y"
            } else {
                "n"
            }
            .to_owned())
        }
    });
    (answer, at_terminal)
}

/// What is said when the answer was not a yes: `what` is what was not
/// done, `how` the flag that does it with no terminal.
pub(crate) fn not_done(
    answer: Answer,
    at_terminal: bool,
    given: Option<&str>,
    shown: Option<&str>,
    what: &str,
) -> String {
    match (answer, shown) {
        (Answer::HashDiffers, Some(shown)) => format!(
            "{what}: --hash {} is not the hash of what is shown ({shown})",
            crate::visible(given.unwrap_or_default())
        ),
        (Answer::HashDiffers, None) => {
            format!(
                "{what}: it has no hash to name it by here, so only a yes at a terminal does it"
            )
        }
        _ if at_terminal => what.to_owned(),
        (_, Some(shown)) => format!(
            "{what}: with no terminal to ask at, `--hash {shown}` does it, naming exactly what is \
             shown"
        ),
        (_, None) => format!("{what}: with no terminal to ask at, nothing can say yes to it"),
    }
}

fn say(name: &str, text: &str) {
    crate::print_err(&format!("{name}: {}\n", crate::visible(text)));
}

/// Whether a signed change of what was shown with the hash `shown` is
/// asked for: a `--hash` given must be that hash, wherever it is given;
/// then the password is asked for at a terminal, and with none there is no
/// approval, whatever hash was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Signing {
    /// Ask for the password.
    Ask,
    /// The `--hash` given is not the hash of what is shown, or there is
    /// none to name it by: nothing is asked or done.
    HashDiffers,
    /// No terminal to ask at: nothing is approved.
    NoTerminal,
}

pub(crate) fn signing(at_terminal: bool, given: Option<&str>, shown: Option<&str>) -> Signing {
    match (given, shown) {
        (Some(given), Some(shown)) if !given.trim().eq_ignore_ascii_case(shown) => {
            Signing::HashDiffers
        }
        (Some(_), None) => Signing::HashDiffers,
        _ if at_terminal => Signing::Ask,
        _ => Signing::NoTerminal,
    }
}

/// What a signed change is of: the hash a `--hash` given must be, the
/// lines that name it under the prompt's sentence, what is said when it is
/// not done, and the command line to run at a terminal.
pub(crate) struct ToSign<'a> {
    pub(crate) given: Option<&'a str>,
    pub(crate) shown: Option<&'a str>,
    pub(crate) lines: &'a [String],
    pub(crate) not_done: &'a str,
    pub(crate) command: &'a str,
}

/// The person's key for a signed change, after what it approves was shown.
/// `Err` with the exit code, said.
pub(crate) fn signed(
    name: &str,
    core: &cineris_core::Core,
    taken: Option<&mut crate::approvals::Taken>,
    change: &ToSign<'_>,
) -> Result<cineris_core::signed::PersonKey, u8> {
    use crate::approvals::NotSigned;
    let what = change.not_done;
    match signing(crate::approvals::at_terminal(), change.given, change.shown) {
        Signing::HashDiffers => {
            say(
                name,
                &not_done(Answer::HashDiffers, true, change.given, change.shown, what),
            );
            Err(crate::exit::USAGE)
        }
        Signing::NoTerminal => {
            say(
                name,
                &format!(
                    "{what}: {}",
                    crate::approvals::no_terminal(name, change.command)
                ),
            );
            Err(crate::exit::USAGE)
        }
        Signing::Ask => match crate::approvals::key_at_terminal(core, taken, change.lines) {
            Ok(key) => Ok(key),
            Err(NotSigned::Declined | NotSigned::Interrupted) => {
                say(name, what);
                Err(crate::exit::USAGE)
            }
            Err(NotSigned::Refused(why)) => {
                say(name, &format!("{what}: {why}"));
                Err(crate::exit::USAGE)
            }
            Err(NotSigned::Signal(code)) => Err(code),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A yes is `y` or `yes` at a terminal, which the hash given does not
    /// replace; with no terminal only the hash of what was shown, and nothing
    /// is read; a hash given that is not that one refuses, at a terminal too,
    /// before anything is asked.
    #[test]
    fn a_yes_is_the_persons_at_a_terminal_and_the_shown_hash_without_one() {
        let said = |line: &str| {
            let line = line.to_owned();
            move || Ok(line)
        };
        let shown = Some("ab12");
        for yes in ["y\n", "YES\n", " yes "] {
            assert_eq!(
                approved(true, None, shown, said(yes)),
                Answer::Yes,
                "{yes:?}"
            );
            assert_eq!(
                approved(true, shown, shown, said(yes)),
                Answer::Yes,
                "{yes:?}"
            );
        }
        for no in ["", "\n", "n\n", "yess\n"] {
            assert_eq!(approved(true, shown, shown, said(no)), Answer::No, "{no:?}");
        }
        let unread = || -> io::Result<String> { panic!("nothing is asked here") };
        assert_eq!(approved(false, None, shown, unread), Answer::No);
        assert_eq!(approved(false, Some(" AB12 "), shown, unread), Answer::Yes);
        for (at_terminal, given, shown) in [
            (false, Some("ab13"), Some("ab12")),
            (true, Some("ab13"), Some("ab12")),
            (false, Some("ab12"), None),
            (true, Some("ab12"), None),
        ] {
            assert_eq!(
                approved(at_terminal, given, shown, unread),
                Answer::HashDiffers,
                "{given:?} {shown:?}"
            );
        }
        assert_eq!(approved(false, None, None, unread), Answer::No);
        // What is said names the hash that does it, or why none can.
        let said = not_done(Answer::No, false, None, shown, "`x` was not added");
        assert!(said.contains("`--hash ab12`"), "{said}");
        let said = not_done(
            Answer::HashDiffers,
            false,
            Some("ab13"),
            shown,
            "`x` was not added",
        );
        assert!(
            said.contains("--hash ab13 is not the hash") && said.contains("(ab12)"),
            "{said}"
        );
        let said = not_done(Answer::No, true, None, shown, "`x` was not added");
        assert_eq!(said, "`x` was not added");
    }

    /// A signed change (`ext add`, `ext remove` of a pinned extension, `mcp
    /// approve`'s second yes, `mcp remove` of what something pins) is asked for
    /// only at a terminal, where the password is the yes; a hash given that is
    /// not the one shown refuses before anything is asked; and with no
    /// terminal, the right hash approves nothing (the signed approvals step:
    /// the owner accepted that scripted approval stops working without a
    /// person).
    #[test]
    fn a_signed_change_is_asked_only_at_a_terminal_and_no_hash_replaces_it() {
        let shown = Some("ab12");
        assert_eq!(signing(true, None, shown), Signing::Ask);
        assert_eq!(signing(true, Some(" AB12 "), shown), Signing::Ask);
        assert_eq!(signing(false, Some("ab12"), shown), Signing::NoTerminal);
        assert_eq!(signing(false, None, shown), Signing::NoTerminal);
        for at_terminal in [true, false] {
            assert_eq!(
                signing(at_terminal, Some("ab13"), shown),
                Signing::HashDiffers
            );
            assert_eq!(
                signing(at_terminal, Some("ab12"), None),
                Signing::HashDiffers
            );
        }
    }
}
