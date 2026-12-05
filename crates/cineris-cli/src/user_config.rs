//! The user's own configuration file's approval at a terminal (the signed
//! approvals' third pull request; `docs/architecture/06-permissions-and-sandbox.md`,
//! "The user's own grants").
//!
//! - **`cineris config approve`** ([`approve`]) lists what of the file
//!   waits for the person's yes, as the application's question lists it,
//!   asks for the approvals' password (chosen, typed twice, when none is
//!   set up yet), and signs the file as it is now. With nothing waiting it
//!   says so and asks nothing; with no terminal it approves nothing and
//!   names the command to run at one. It is one of the approving
//!   subcommands: guards A and B refuse it under a session's command.
//! - **The harness's own writers of the file** say what of it waits, and
//!   where it can be approved ([`waits_text`]): `cineris ext disable`,
//!   which signs at its own yes when the approvals are set up, and
//!   `cineris setup`'s answers, which set up no approvals.

use cineris_core::{Core, UserConfigApproved, UserConfigWaiting};
use cineris_tui::view::dialog::{
    USER_CONFIG_ASKS, USER_CONFIG_FIRST, USER_CONFIG_UNVERIFIED, user_config_after,
};

use crate::exit;

/// A finished subcommand: its exit code.
type Done = u8;

fn say(name: &str, text: &str) {
    crate::print_err(&format!("{name}: {}\n", crate::visible(text)));
}

fn out(text: &str) {
    crate::print_out(&crate::visible(text));
}

/// The list of what waits, as the question shows it: the heading (where a
/// key is set up and no approval verifies, that one may have been lost;
/// the first question's, after the upgrade; or the question's own), each
/// change on a line of its own, and what narrows, with where the first
/// question's can be approved later.
pub(crate) fn question_text(waiting: &UserConfigWaiting) -> String {
    let heading = if waiting.unverified {
        USER_CONFIG_UNVERIFIED
    } else if waiting.first {
        USER_CONFIG_FIRST
    } else {
        USER_CONFIG_ASKS
    };
    let mut text = format!("{heading}\n");
    for resource in &waiting.resources {
        text.push_str(&format!("  - {}\n", resource.detail.replace('\n', " ")));
    }
    text.push_str(&format!("{}\n", user_config_after(heading)));
    text
}

/// The lines under the password prompt's sentence: what the yes signs.
pub(crate) fn signed_lines(waiting: &UserConfigWaiting) -> Vec<String> {
    let mut lines = vec![format!(
        "Approves your configuration file ({}) as it is now, every profile it defines \
         included:",
        waiting.file
    )];
    lines.extend(
        waiting
            .resources
            .iter()
            .map(|resource| format!("  {}", resource.detail.replace('\n', " "))),
    );
    lines
}

/// What the harness's own writer of the file says after writing it, of what
/// waits now and where it can be approved: `set_up` is whether a key is
/// set up. Nothing when nothing waits.
pub(crate) fn waits_text(waiting: Option<&UserConfigWaiting>, set_up: bool, name: &str) -> String {
    let Some(waiting) = waiting else {
        return String::new();
    };
    let mut text = "These settings of your configuration file wait for your approval, and what \
                    you approved before, or the default, applies until then:\n"
        .to_owned();
    for resource in &waiting.resources {
        text.push_str(&format!("  - {}\n", resource.detail.replace('\n', " ")));
    }
    if set_up {
        text.push_str(&format!(
            "Approve them in the application, or with `{name} config approve` in your own \
             terminal.\n"
        ));
    } else {
        text.push_str(&format!(
            "Set up your approvals' password with `{name} approvals setup`, then approve them \
             with `{name} config approve`, in your own terminal.\n"
        ));
    }
    text
}

/// What a signed yes did.
pub(crate) fn approved_text(revision: u64) -> String {
    format!(
        "Approved: your configuration file as it is now, as revision {revision} of its approval. \
         Each change takes effect when its setting does: at once in a running session's next \
         look at its files, or at your next session.\n"
    )
}

/// Why nothing was approved with no terminal.
pub(crate) fn no_terminal(name: &str) -> String {
    format!(
        "nothing was approved: your configuration file is approved with your approvals' \
         password, typed at a terminal, and standard input and output are not both one here. Run \
         `{name} config approve` in your own terminal"
    )
}

/// `cineris config approve`.
pub(crate) fn approve(name: &'static str) -> Done {
    if let Err(code) = crate::not_under_a_session(name, "config approve") {
        return code;
    }
    let run = || -> Result<Done, Done> {
        let (core, mut taken) = crate::ext::core(name, true)?;
        let project = crate::ext::project(name, &core)?;
        let waiting = core
            .user_config_waiting(&project.root)
            .map_err(|error| crate::ext::fail(name, &error))?;
        let Some(waiting) = waiting else {
            drop(taken);
            out(
                "Nothing of your configuration file waits for your approval: what it says applies.\n",
            );
            return Ok(exit::COMPLETED);
        };
        out(&question_text(&waiting));
        if !crate::approvals::at_terminal() {
            drop(taken);
            say(name, &no_terminal(name));
            return Err(exit::USAGE);
        }
        let key = signed_key(
            name,
            &core,
            taken.as_mut(),
            &signed_lines(&waiting),
            "nothing of your configuration file was approved",
            "config approve",
        )?;
        drop(taken);
        finish(name, &core, &project.root, Some(&waiting), &[], &key)
    };
    match run() {
        Ok(code) | Err(code) => code,
    }
}

/// The person's key, from the password typed at the terminal taken, after
/// what it signs was shown; `Err` with the exit code, said.
pub(crate) fn signed_key(
    name: &str,
    core: &Core,
    taken: Option<&mut crate::approvals::Taken>,
    lines: &[String],
    not_done: &str,
    command: &str,
) -> Result<cineris_core::signed::PersonKey, Done> {
    crate::by_hash::signed(
        name,
        core,
        taken,
        &crate::by_hash::ToSign {
            given: None,
            shown: None,
            lines,
            not_done,
            command,
        },
    )
}

/// What is said when what waits, listed with the key, is not what was
/// shown before the password: the list as it is now, before it is asked
/// about once more.
pub(crate) fn differs_text(now: &UserConfigWaiting) -> String {
    let mut text = "What of your configuration file waits is not what was shown before your \
                    password (the file or its approval changed, or the approval shown was not \
                    signed by your key). As it is now:\n"
        .to_owned();
    for resource in &now.resources {
        text.push_str(&format!("  - {}\n", resource.detail.replace('\n', " ")));
    }
    text
}

/// Signs the file as it is now with `key` when what waits is what was
/// shown (`also`: the keys the command itself wrote since), and says how it
/// ended. When what waits, listed with the key, differs from what was
/// shown, it is shown as it is and asked about once more, at the terminal;
/// a second difference approves nothing.
pub(crate) fn finish(
    name: &str,
    core: &Core,
    workspace: &std::path::Path,
    shown: Option<&UserConfigWaiting>,
    also: &[String],
    key: &cineris_core::signed::PersonKey,
) -> Result<Done, Done> {
    let mut shown = shown.cloned();
    let mut asked_again = false;
    loop {
        match core
            .approve_user_config(workspace, shown.as_ref(), also, key)
            .map_err(|error| crate::ext::fail(name, &error))?
        {
            UserConfigApproved::Approved { revision } => {
                out(&approved_text(revision));
                return Ok(exit::COMPLETED);
            }
            UserConfigApproved::Nothing => {
                out("Nothing of your configuration file waits for your approval any more.\n");
                return Ok(exit::COMPLETED);
            }
            UserConfigApproved::Differs(now) if !asked_again => {
                asked_again = true;
                out(&differs_text(&now));
                crate::print_out("Approve them as they are now? [y/N] ");
                if !crate::approvals::read_yes() {
                    say(name, "nothing of your configuration file was approved");
                    return Err(exit::USAGE);
                }
                shown = Some(*now);
            }
            UserConfigApproved::Differs(_) | UserConfigApproved::Changed => {
                say(
                    name,
                    &format!(
                        "nothing was approved: what of your configuration file waits is not what \
                         was shown (the file or its approval changed since). Run `{name} config \
                         approve` to see it as it is now"
                    ),
                );
                return Err(exit::USAGE);
            }
        }
    }
}
