//! `cineris ext …`: the user's extensions and the project's (since step
//! 28's third pull request; `docs/architecture/12-extensions.md`, "As built
//! in step 28: managing extensions").
//!
//! The core decides; this prints and asks, by the hash shown
//! (`crate::by_hash`, shared with `cineris mcp`). A question is put only
//! at a terminal, as `cineris permissions trust` puts its own.
//!
//! - **What is signed** (since the signed approvals step): `add`, and
//!   `remove` of a pinned extension, change the person's pins, which are
//!   signed with the key their password makes. After what it approves is
//!   shown, the password is asked for at the terminal, with lines that
//!   name it (`crate::approvals::key_at_terminal`): `Enter` is the yes,
//!   `Esc` the no, and with no key set up the yes sets one up. With no
//!   terminal there is no approval: `--hash` stays a check of what is
//!   shown, and is not enough on its own (the owner accepted that scripted
//!   approval stops working without a person).
//! - **What is not signed:** `disable`, which writes the user's
//!   configuration, and `remove` of a folder nothing pins. A yes (`y` or
//!   `yes`) at a terminal does it, anything else, an empty line included,
//!   does not; with no terminal to ask at, only `--hash H`, the hash of
//!   what was shown (the owner's answer to the early review of step 28's
//!   third pull request, which took `--yes` away).
//! - **A `--hash` given** must be the hash of what is shown wherever it is
//!   given: otherwise nothing is asked or done.
//!
//! **Under a session's command** each of `add`, `remove` and `disable` is
//! refused before anything is read (`cineris_sandbox::session`).
//!
//! **In a build without the script engine** (this crate's `scripts`
//! feature off; decision 0005), `add` says so and changes nothing: an
//! extension is approved only as it was evaluated, and there is nothing to
//! evaluate it with.

#[cfg(feature = "scripts")]
use std::path::Path;
use std::sync::Arc;

use cineris_base::in_code;
use cineris_config::Env;
#[cfg(feature = "scripts")]
use cineris_core::{Added, ToAdd};
use cineris_core::{
    Core, CoreOptions, DisableOutcome, ExtensionListed, ExtensionSource, ExtensionsListing, Gates,
    OpError, Project, Removal, Removed, TokioTimer,
};
use cineris_protocol::ErrorKind;

use crate::args::ExtCommand;
use crate::by_hash::{Answer, ToSign, asked, not_done, signed};
use crate::exit;

/// A finished subcommand: its exit code.
type Done = u8;

fn say(name: &str, text: &str) {
    crate::print_err(&format!("{name}: {}\n", crate::visible(text)));
}

fn out(text: &str) {
    crate::print_out(&crate::visible(text));
}

pub(crate) fn fail(name: &str, error: &OpError) -> Done {
    say(name, &error.message);
    match error.kind {
        ErrorKind::Usage | ErrorKind::Config => exit::USAGE,
        _ => exit::INTERNAL,
    }
}

/// A core as the other subcommands start one, with the launcher a session
/// is given, so that what an extension's programs are said to be able to do
/// is what a session would let them do, and the guard of process trees,
/// which the checks' child of `ext add` is started under. With `asks`, at
/// a terminal, the terminal for the approvals' password too, taken before
/// the core starts (and before anything else slow), with the `[terminal]`
/// settings of the configuration the core is given: a password typed early
/// is not echoed (`crate::approvals::Taken`).
pub(crate) fn core(
    name: &str,
    asks: bool,
) -> Result<(Core, Option<crate::approvals::Taken>), Done> {
    let env = Env::from_process();
    let loaded = cineris_config::load(&cineris_config::LoadOptions::new(
        env.clone(),
        cineris_config::UserPinState::NoPin,
    ))
    .map_err(|failure| {
        say(name, &failure.render(&env));
        exit::USAGE
    })?;
    let taken = if asks {
        crate::approvals::Taken::take(crate::interactive::overrides(&loaded.settings.terminal))
    } else {
        None
    };
    let mut options = CoreOptions::new(env, Arc::new(TokioTimer));
    options.loaded = Some(loaded);
    let exe = std::env::current_exe().ok();
    options.launcher = exe
        .clone()
        .map(|exe| (exe, vec![std::ffi::OsString::from(crate::args::SANDBOX)]));
    options.guard = exe.map(|exe| (exe, vec![std::ffi::OsString::from(crate::args::GUARD)]));
    cineris_base::hook::hold_core();
    match Core::start(options) {
        Ok(core) => Ok((core, taken)),
        Err(error) => {
            // Put back first, so that what is said is said as usual.
            drop(taken);
            Err(fail(name, &error))
        }
    }
}

/// The project of the working directory, as a session's would be.
pub(crate) fn project(name: &str, core: &Core) -> Result<Project, Done> {
    let here = crate::workspace::Here::now().map_err(|error| {
        say(
            name,
            &format!("the working directory could not be read: {error}"),
        );
        exit::USAGE
    })?;
    for said in here.passed_over_said() {
        say(name, &said);
    }
    core.project(&here.root).map_err(|error| fail(name, &error))
}

/// A current-thread runtime, for what the core evaluates and writes.
#[cfg(feature = "scripts")]
fn runtime(name: &str) -> Result<tokio::runtime::Runtime, Done> {
    tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .map_err(|error| {
            say(name, &format!("the runtime did not start: {error}"));
            exit::INTERNAL
        })
}

/// `path` with a leading `~` (alone, or before a `/`, or a `\` on Windows)
/// as the home directory: a shell expands it, PowerShell and `cmd` do not
/// for a program's argument (the early review of step 28's third pull
/// request).
#[cfg(feature = "scripts")]
fn expanded(path: &str, home: Option<&Path>) -> std::path::PathBuf {
    let rest = path.strip_prefix('~').filter(|rest| {
        rest.is_empty() || rest.starts_with('/') || (cfg!(windows) && rest.starts_with('\\'))
    });
    match (rest, home) {
        (Some(rest), Some(home)) => home.join(rest.trim_start_matches(['/', '\\'])),
        _ => std::path::PathBuf::from(path),
    }
}

/// `cineris ext …`
pub(crate) fn ext(command: ExtCommand, name: &'static str) -> Done {
    let run = || -> Result<Done, Done> {
        match &command {
            ExtCommand::Add { .. } => crate::not_under_a_session(name, "ext add")?,
            ExtCommand::Remove { .. } => crate::not_under_a_session(name, "ext remove")?,
            ExtCommand::Disable { .. } => crate::not_under_a_session(name, "ext disable")?,
            ExtCommand::List | ExtCommand::Inspect { .. } => {}
        }
        // `add`, `remove` and `disable` may ask for the approvals' password:
        // the terminal is taken before the core starts.
        let asks = matches!(
            command,
            ExtCommand::Add { .. } | ExtCommand::Remove { .. } | ExtCommand::Disable { .. }
        );
        let (core, mut taken) = core(name, asks)?;
        let project = project(name, &core)?;
        let fail = |error: OpError| fail(name, &error);
        match command {
            ExtCommand::List => {
                let listing = core.extensions(&project).map_err(fail)?;
                out(&listing_text(&listing, &project.shown));
                Ok(exit::COMPLETED)
            }
            ExtCommand::Inspect { name: wanted } => {
                let listing = core.extensions(&project).map_err(fail)?;
                let matching: Vec<&ExtensionListed> = listing
                    .extensions
                    .iter()
                    .filter(|one| one.name == wanted)
                    .collect();
                if matching.is_empty() {
                    say(
                        name,
                        &format!(
                            "no extension is named `{}`: `{name} ext list` lists them",
                            in_code(&wanted)
                        ),
                    );
                    return Err(exit::USAGE);
                }
                let text: Vec<String> = matching.into_iter().map(inspected_text).collect();
                out(&text.join("\n"));
                Ok(exit::COMPLETED)
            }
            ExtCommand::Disable { name: wanted, hash } => {
                // One that holds gates is turned off only on a yes naming
                // them (the early review's M1).
                let gates = core.extension_gates(&project, &wanted).map_err(fail)?;
                let gated = !gates.held.is_empty() || gates.unknown;
                // Turning it off is a change of the user's own file that
                // waits for the person's yes (the signed approvals' third
                // pull request): with the approvals set up and a terminal,
                // the password is the yes, and signs the file with it, what
                // else of the file waits shown with it.
                let set_up = matches!(core.approval_key(), Ok(Some(_)));
                if set_up && crate::approvals::at_terminal() {
                    return disable_signed(
                        name,
                        &core,
                        &project,
                        (&wanted, hash.as_deref()),
                        &gates,
                        taken.as_mut(),
                    );
                }
                if gated {
                    out(&gates_text(&wanted, &gates));
                    let shown = gates.hash.map(|hash| hash.to_string());
                    let (answer, at_terminal) = asked(
                        &format!("Turn `{}` off, letting its gates go?", in_code(&wanted)),
                        hash.as_deref(),
                        shown.as_deref(),
                        taken.as_mut(),
                    );
                    if answer != Answer::Yes {
                        say(
                            name,
                            &not_done(
                                answer,
                                at_terminal,
                                hash.as_deref(),
                                shown.as_deref(),
                                &format!("`{}` was not turned off", in_code(&wanted)),
                            ),
                        );
                        return Err(exit::USAGE);
                    }
                }
                drop(taken);
                let outcome = core.disable_extension(&project, &wanted).map_err(fail)?;
                let (text, done) = disabled_text(&outcome, &wanted, name);
                if !done {
                    say(name, &text);
                    return Err(exit::USAGE);
                }
                out(&text);
                // What of the user's file waits now, and where it is
                // approved: setting up the password first, when none is.
                let waiting = core.user_config_waiting(&project.root).ok().flatten();
                out(&crate::user_config::waits_text(
                    waiting.as_ref(),
                    set_up,
                    name,
                ));
                Ok(exit::COMPLETED)
            }
            ExtCommand::Remove { name: wanted, hash } => {
                let removal = core.extension_removal(&project, &wanted).map_err(fail)?;
                if removal.project_only {
                    // The core refuses it, naming the commands for a
                    // project's extensions.
                    return match core.remove_extension(&removal, false, None) {
                        Err(error) => Err(fail(error)),
                        Ok(_) => Err(exit::USAGE),
                    };
                }
                out(&removal_text(&removal));
                // Its pin and its folder go on one yes that names both (the
                // early review's M1), and nothing goes without it.
                let shown = removal.hash.map(|hash| hash.to_string());
                let not_removed = format!(
                    "`{}` was not removed, and nothing was changed",
                    in_code(&removal.name)
                );
                // Taking a pin away is signed with the person's key: the
                // password is the yes. A folder with no pin is deleted on a
                // plain yes.
                let key = if removal.pin.is_some() {
                    Some(signed(
                        name,
                        &core,
                        taken.as_mut(),
                        &ToSign {
                            given: hash.as_deref(),
                            shown: shown.as_deref(),
                            lines: &[removal_signed(&removal)],
                            not_done: &not_removed,
                            command: &format!("ext remove {wanted}"),
                        },
                    )?)
                } else {
                    let (answer, at_terminal) = asked(
                        &removal_question(&removal),
                        hash.as_deref(),
                        shown.as_deref(),
                        taken.as_mut(),
                    );
                    if answer != Answer::Yes {
                        say(
                            name,
                            &not_done(
                                answer,
                                at_terminal,
                                hash.as_deref(),
                                shown.as_deref(),
                                &not_removed,
                            ),
                        );
                        return Err(exit::USAGE);
                    }
                    None
                };
                // The key goes when this arm ends, once it has signed.
                let removed =
                    core.remove_extension(&removal, removal.folder.is_some(), key.as_ref());
                out(&removed_text(&removal, removed.map_err(fail)?));
                Ok(exit::COMPLETED)
            }
            // Without the script engine nothing can be evaluated, and an
            // extension is approved only as it was: nothing is read from
            // where it is, written or pinned.
            #[cfg(not(feature = "scripts"))]
            ExtCommand::Add { .. } => {
                say(name, &no_script_engine(name));
                Err(exit::USAGE)
            }
            #[cfg(feature = "scripts")]
            ExtCommand::Add { path, hash } => {
                let home = Env::from_process().home();
                let source = expanded(&path, home.as_deref());
                let mut to_add = core.extension_to_add(&project, &source).map_err(fail)?;
                // Evaluated before the question, so that what it registers
                // is shown with the rest (the early review's M2): one that
                // cannot be is not asked about.
                let runtime = runtime(name)?;
                runtime
                    .block_on(core.evaluate_extension(&mut to_add))
                    .map_err(fail)?;
                out(&to_add_text(&to_add));
                out(&diff_text(&to_add));
                if let Some(said) = nothing_to_do(&to_add) {
                    out(&said);
                    return Ok(exit::COMPLETED);
                }
                // The password is the yes: the pin is signed with the key it
                // makes (the signed approvals step).
                let ask = |to_add: &ToAdd, taken: Option<&mut crate::approvals::Taken>| {
                    let shown = to_add.hash.to_string();
                    signed(
                        name,
                        &core,
                        taken,
                        &ToSign {
                            given: hash.as_deref(),
                            shown: Some(&shown),
                            lines: &add_signed(to_add),
                            not_done: &format!(
                                "`{}` was not added, and nothing was written or pinned",
                                in_code(&to_add.name)
                            ),
                            command: &format!("ext add {path}"),
                        },
                    )
                };
                let mut key = ask(&to_add, taken.as_mut())?;
                // Read while the approvals were locked, a change of a
                // version they approve was shown with no diff: the key opens
                // them, the change is read and shown again against that
                // version, and the password is asked once more, the first
                // key let go first. Once only: a second refusal is said.
                if let Err(refused) = core.approved_version_shown(&to_add, &key) {
                    if !asks_again(&refused) {
                        return Err(fail(refused));
                    }
                    match after_the_key(&core, &project, &source, to_add, key, &runtime)
                        .map_err(fail)?
                    {
                        ReadAgain::NothingToDo(said) => {
                            out(&said);
                            return Ok(exit::COMPLETED);
                        }
                        ReadAgain::AskAgain(again, shown) => {
                            out(&shown);
                            to_add = *again;
                            key = ask(&to_add, taken.as_mut())?;
                        }
                    }
                }
                // The key goes when this arm ends, once it has signed.
                let added = runtime.block_on(core.add_extension(to_add, &key));
                out(&added_text(&added.map_err(fail)?));
                Ok(exit::COMPLETED)
            }
        }
    };
    match run() {
        Ok(code) | Err(code) => code,
    }
}

/// What `ext add` says before it shows a change again, now against the
/// version the person approved, which their password opened.
#[cfg(feature = "scripts")]
pub(crate) const SHOWN_AGAIN: &str = "Your approvals are open now, and this changes a version you \
     approved, which was not known before your password: here is the change again, against \
     that version. Type your password once more to approve it.";

/// What `ext add` says when what it read is pinned already and its folder
/// holds it: nothing is asked or done.
#[cfg(feature = "scripts")]
fn nothing_to_do(to_add: &ToAdd) -> Option<String> {
    (to_add.pinned && to_add.unchanged).then(|| {
        format!(
            "It is approved as it is already, at `{}`: nothing to do.\n",
            to_add.destination
        )
    })
}

/// Whether `ext add` reads the extension again and asks once more on
/// `refused`: a change of an approved version that was not shown against it
/// ([`cineris_core::APPROVED_VERSION_NOT_SHOWN`]).
#[cfg(feature = "scripts")]
fn asks_again(refused: &OpError) -> bool {
    refused.code == cineris_core::APPROVED_VERSION_NOT_SHOWN
}

/// `earlier`, read again from `source` with the approvals opened with
/// `key`, which goes here, before the password is asked again, so that
/// the version their pins approve is found and the change is diffed
/// against it; `earlier`'s evaluation is kept when the folder still holds
/// the same snapshot.
#[cfg(feature = "scripts")]
fn read_again(
    core: &cineris_core::Core,
    project: &Project,
    source: &Path,
    earlier: ToAdd,
    key: cineris_core::signed::PersonKey,
) -> Result<ToAdd, OpError> {
    core.open_approvals(&key).map_err(|refusal| {
        Box::new(cineris_protocol::ErrorData::new(
            ErrorKind::Usage,
            "key_refused",
            format!(
                "`{}` was not added, and nothing was written or pinned: {refusal}",
                in_code(&earlier.name)
            ),
        ))
    })?;
    let mut again = core.extension_to_add(project, source)?;
    again.evaluated_as(earlier);
    Ok(again)
}

/// What `ext add` does with a change read again once the approvals are
/// open: nothing, or ask once more.
#[cfg(feature = "scripts")]
#[derive(Debug)]
enum ReadAgain {
    /// Approved as it is already: what to print, and nothing is asked.
    NothingToDo(String),
    /// The change read again, and what to print before the password is
    /// asked once more.
    AskAgain(Box<ToAdd>, String),
}

/// `earlier`, read again with the approvals opened with `key` (which goes
/// here) and evaluated where its folder changed: approved as it is already
/// (the folder changed meanwhile to the version approved), nothing is asked
/// (the independent review of the fourth pull request); otherwise the change
/// is shown again, against the version approved.
#[cfg(feature = "scripts")]
fn after_the_key(
    core: &cineris_core::Core,
    project: &Project,
    source: &Path,
    earlier: ToAdd,
    key: cineris_core::signed::PersonKey,
    runtime: &tokio::runtime::Runtime,
) -> Result<ReadAgain, OpError> {
    let mut to_add = read_again(core, project, source, earlier, key)?;
    if !to_add.evaluated {
        runtime.block_on(core.evaluate_extension(&mut to_add))?;
    }
    if let Some(said) = nothing_to_do(&to_add) {
        return Ok(ReadAgain::NothingToDo(format!(
            "{}{said}",
            to_add_text(&to_add)
        )));
    }
    let shown = format!(
        "\n{SHOWN_AGAIN}\n\n{}{}",
        to_add_text(&to_add),
        diff_text(&to_add)
    );
    Ok(ReadAgain::AskAgain(Box::new(to_add), shown))
}

/// What `ext add` says in a build without the script engine (decision
/// 0005), run as `name`.
#[cfg(any(test, not(feature = "scripts")))]
fn no_script_engine(name: &str) -> String {
    format!(
        "This build of Cineris has no script engine, so `{name} ext add` cannot evaluate or \
         approve an extension."
    )
}

fn whose(source: ExtensionSource) -> &'static str {
    match source {
        ExtensionSource::User => "yours",
        ExtensionSource::Project => "this project's",
    }
}

/// What a registration holds, on one line: its tools, commands and hooks.
fn registered_line(registered: &cineris_core::Registered) -> String {
    let list = |items: &[String]| {
        if items.is_empty() {
            "none".to_owned()
        } else {
            items
                .iter()
                .map(|item| format!("`{}`", in_code(item)))
                .collect::<Vec<_>>()
                .join(", ")
        }
    };
    format!(
        "tools {}; commands {}; hooks {}",
        list(&registered.tools),
        list(&registered.commands),
        list(&registered.hooks)
    )
}

/// What `ext list` prints.
fn listing_text(listing: &ExtensionsListing, project: &str) -> String {
    let mut text = String::new();
    for (source, heading) in [
        (ExtensionSource::User, "Your extensions:".to_owned()),
        (
            ExtensionSource::Project,
            format!(
                "This project's extensions ({project}, {}):",
                if listing.project_trusted {
                    "trusted"
                } else {
                    "not trusted"
                }
            ),
        ),
    ] {
        let ones: Vec<&ExtensionListed> = listing
            .extensions
            .iter()
            .filter(|one| one.source == source)
            .collect();
        text.push_str(&heading);
        text.push('\n');
        if ones.is_empty() {
            text.push_str("  none\n");
        }
        for one in ones {
            text.push_str(&format!(
                "  `{}`{}: {}\n",
                in_code(&one.name),
                one.folder
                    .as_deref()
                    .map(|folder| format!(" (`{folder}`)"))
                    .unwrap_or_default(),
                one.standing.words()
            ));
            if let Some(registered) = &one.registered {
                text.push_str(&format!("      {}\n", registered_line(registered)));
            }
        }
    }
    if !listing.problems.is_empty() {
        text.push_str("Could not be read:\n");
        for problem in &listing.problems {
            text.push_str(&format!("  {problem}\n"));
        }
    }
    text.push_str("Skills:\n");
    if listing.skills.is_empty() {
        text.push_str("  none found\n");
    }
    for (skill, path) in &listing.skills {
        text.push_str(&format!("  {skill}  ({path})\n"));
    }
    if !listing.skills_left_out.is_empty() {
        text.push_str("Skills left out:\n");
        for (path, why) in &listing.skills_left_out {
            text.push_str(&format!("  {path}: {why}\n"));
        }
    }
    text
}

/// What `ext inspect` prints of one extension.
fn inspected_text(one: &ExtensionListed) -> String {
    let mut text = format!("`{}`, {}\n", in_code(&one.name), whose(one.source));
    text.push_str(&format!(
        "  folder:   {}\n",
        one.folder
            .as_deref()
            .map_or_else(|| "gone".to_owned(), |folder| format!("`{folder}`"))
    ));
    text.push_str(&format!(
        "  hash:     {}\n",
        one.hash
            .map_or_else(|| "not read".to_owned(), |hash| hash.to_string())
    ));
    text.push_str(&format!(
        "  pin:      {}\n",
        one.pin
            .as_ref()
            .map_or_else(|| "none".to_owned(), |(hash, at)| format!("{hash}, {at}"))
    ));
    text.push_str(&format!("  standing: {}\n", one.standing.words()));
    text.push_str(&format!(
        "  registered: {}\n",
        one.registered.as_ref().map_or_else(
            || "not in the registration cache".to_owned(),
            registered_line
        )
    ));
    if let Some(words) = &one.words {
        text.push_str("  What it may do:\n");
        for line in words.lines() {
            text.push_str(&format!("    {line}\n"));
        }
    }
    if let Some(prompt) = &one.prompt {
        text.push_str(&format!("  {}\n", cineris_core::ext::PROMPT_SHOWN));
        for line in prompt.lines() {
            text.push_str(&format!("    {line}\n"));
        }
    }
    text
}

/// What `ext add` shows before its question: the snapshot's manifest in
/// words, and every file with its size.
#[cfg(feature = "scripts")]
fn to_add_text(to_add: &ToAdd) -> String {
    let mut text = format!(
        "The extension `{}`, read from `{}` (its hash is {}):\n",
        in_code(&to_add.name),
        to_add.source,
        to_add.hash
    );
    for line in to_add.words.lines() {
        text.push_str(&format!("  {line}\n"));
    }
    for (heading, items) in [
        ("Its tools:", &to_add.tools),
        ("Its commands:", &to_add.commands),
    ] {
        if items.is_empty() {
            continue;
        }
        text.push_str(&format!("{heading}\n"));
        for (item, description) in items {
            text.push_str(&format!("  `{item}`, which its author describes as:\n"));
            for line in description.lines() {
                text.push_str(&format!("    {line}\n"));
            }
        }
    }
    if let Some(prompt) = &to_add.prompt {
        text.push_str(&format!("{}\n", cineris_core::ext::PROMPT_SHOWN));
        for line in prompt.lines() {
            text.push_str(&format!("  {line}\n"));
        }
    }
    let total: u64 = to_add.files.iter().map(|(_, size)| size).sum();
    text.push_str(&format!(
        "Its files, {} in all, {total} bytes:\n",
        to_add.files.len()
    ));
    for (path, size) in &to_add.files {
        text.push_str(&format!("  `{path}`  {size} bytes\n"));
    }
    if to_add.in_place {
        text.push_str(&format!(
            "It is approved where it is kept, `{}`, as it was read: anything changed there since \
             is put back as shown.\n",
            to_add.destination
        ));
    } else if to_add.unchanged {
        text.push_str(&format!(
            "`{}` holds it as shown already.\n",
            to_add.destination
        ));
    } else {
        text.push_str(&format!(
            "It is written to `{}`{}.\n",
            to_add.destination,
            to_add
                .replaces
                .as_deref()
                .map(|what| format!(", replacing {what}"))
                .unwrap_or_default()
        ));
    }
    if let Some((hash, at)) = &to_add.pinned_before {
        text.push_str(&format!(
            "You approved another version of it ({hash}, {at}): this approval takes its place.\n"
        ));
    }
    for note in &to_add.notes {
        text.push_str(note);
        text.push('\n');
    }
    text
}

/// What `ext add` says where the version the person's pins approve has no
/// approved copy to diff against (step 29's design, section 5).
#[cfg(feature = "scripts")]
pub(crate) const NOT_KEPT: &str =
    "The approved version's files are not kept; the new version is shown whole.";

/// What `ext add` shows, beside the rest, of a folder whose name the
/// person's pins approve at another version (step 29's design, section 5,
/// "At a terminal"): each changed file's diff against that version's
/// approved copy, as the review of a change shows it (`crate::review`);
/// where no copy is kept, [`NOT_KEPT`] and every file whole. Nothing for a
/// name pinned at no other version. Every character that acts unseen in a
/// line is written as its escape, and counted for each file.
#[cfg(feature = "scripts")]
fn diff_text(to_add: &ToAdd) -> String {
    use cineris_protocol::methods::ReviewFile;
    let Some(before) = &to_add.approved_before else {
        return String::new();
    };
    let files = |texts: Vec<(String, String)>| -> Vec<ReviewFile> {
        texts
            .into_iter()
            .map(|(path, text)| ReviewFile { path, text })
            .collect()
    };
    let after = files(to_add.texts());
    let mut text = String::new();
    match before {
        cineris_core::ApprovedBefore::Kept(approved) => {
            // Two versions at two hashes differ in some file, so there is
            // a diff of at least one.
            let diffs = crate::review::diffs(&files(approved.clone()), &after, to_add.main());
            for diff in diffs {
                section(
                    &mut text,
                    &format!("Against the version you approved, {}", diff.title),
                    &diff.lines,
                    diff.unseen,
                );
            }
        }
        cineris_core::ApprovedBefore::NotKept => {
            text.push_str(NOT_KEPT);
            text.push('\n');
            for file in crate::review::in_order(&after, to_add.main()) {
                let (lines, unseen) = crate::review::file_lines(&file.text);
                section(
                    &mut text,
                    &format!("`{}`", in_code(&file.path)),
                    &lines,
                    unseen,
                );
            }
        }
    }
    text
}

/// One section of [`diff_text`]: its title, then its lines indented, then
/// how many characters its lines write as escapes, where any do.
#[cfg(feature = "scripts")]
fn section(text: &mut String, title: &str, lines: &[String], unseen: usize) {
    text.push_str(&format!("{title}:\n"));
    for line in lines {
        text.push_str(&format!("  {line}\n"));
    }
    if unseen > 0 {
        text.push_str(&format!(
            "  ({unseen} {} that would act unseen written as {})\n",
            if unseen == 1 {
                "character"
            } else {
                "characters"
            },
            if unseen == 1 {
                "its escape"
            } else {
                "their escapes"
            }
        ));
    }
}

/// What the password approves at `ext add`, under the prompt's sentence:
/// the extension as shown, where it goes (naming what it replaces), and
/// its hash.
#[cfg(feature = "scripts")]
fn add_signed(to_add: &ToAdd) -> Vec<String> {
    let code = in_code(&to_add.name);
    let first = match &to_add.replaces {
        Some(what) => format!("`{code}` as shown, replacing {what}"),
        None if to_add.in_place => format!("`{code}` as shown, in `{}`", to_add.destination),
        None => format!("`{code}` as shown, written to `{}`", to_add.destination),
    };
    vec![first, format!("its hash {}", to_add.hash)]
}

/// What `ext add` says once it is approved.
#[cfg(feature = "scripts")]
fn added_text(added: &Added) -> String {
    let mut text = format!(
        "Approved `{}`{}, and pinned it: sessions opened from now on load it, and a session \
         running now loads it at its next turn.\n",
        in_code(&added.name),
        if added.written {
            format!(", written to `{}`", added.destination)
        } else {
            format!(" in `{}`", added.destination)
        },
    );
    text.push_str(&format!(
        "It registered {}.\n",
        registered_line(&added.registered)
    ));
    if let Some(why) = &added.left_aside {
        text.push_str(&format!("It is in place; {why}.\n"));
    }
    if let Some(why) = &added.not_cached {
        text.push_str(&format!(
            "What it registered was not kept in the registration cache ({why}): the next session \
             registers it again.\n"
        ));
    }
    text.push_str(&crate::approvals::signed_text(&added.summary));
    text
}

/// `name` as a key of a TOML table's header: bare when it can be, quoted
/// otherwise.
fn table(name: &str) -> String {
    let bare = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if bare {
        format!("[extensions.{name}]")
    } else {
        format!(
            "[extensions.\"{}\"]",
            name.replace('\\', "\\\\").replace('"', "\\\"")
        )
    }
}

/// What `ext disable` says, and whether it was done.
fn disabled_text(outcome: &DisableOutcome, wanted: &str, name: &str) -> (String, bool) {
    let code = in_code(wanted);
    match outcome {
        DisableOutcome::Project => (
            format!(
                "`{code}` is this project's extension, which your configuration does not turn \
                 off: a project's extension is kept out by its trust. `{name} permissions trust` \
                 shows the project's extensions and approves them, and `{name} permissions \
                 untrust` takes the project's trust away"
            ),
            false,
        ),
        DisableOutcome::Done {
            file,
            written,
            made,
            effect,
            in_force,
            waits,
        } => {
            let key = format!("`{} enabled = false`", table(wanted));
            let mut text = if *written {
                format!("Turned `{code}` off: {key} in `{file}`.\n")
            } else {
                format!(
                    "Your configuration turns `{code}` off already ({key} in `{file}`): nothing was written.\n"
                )
            };
            if *made {
                text.push_str(&format!(
                    "`{file}` was not there, and was made with this alone, so Cineris's first \
                     run, which starts only while that file is not there, does not start.\n"
                ));
            }
            text.push_str(&match effect {
                cineris_config::Effect::NextSession | cineris_config::Effect::Restart => format!(
                    "It takes effect {}: sessions running now keep the extension until their \
                     next session, and `config/reload` (`/reload`) does not apply it to them, as \
                     the key takes effect {}.\n",
                    effect.as_str(),
                    effect.as_str()
                ),
                other => format!(
                    "It takes effect {}: `config/reload` (`/reload`) applies it to sessions \
                     running now.\n",
                    other.as_str()
                ),
            });
            if *waits {
                text.push_str(
                    "It waits for your approval of your configuration file: until you give it, \
                     the extension stays on, and its gates hold.\n",
                );
            } else if !in_force {
                text.push_str(
                    "But the configuration in force here does not turn it off: a managed file \
                     holds it on, and the managed file's word stands.\n",
                );
            }
            (text, true)
        }
    }
}

/// What `ext remove` takes away, said before its question, with the hash
/// that `--hash` names it by.
fn removal_text(removal: &Removal) -> String {
    let code = in_code(&removal.name);
    let pin = removal.pin.as_ref().map_or_else(
        || "it is not pinned".to_owned(),
        |(hash, at)| {
            format!(
                "its pin ({hash}, {at}) is taken away, so no session loads it and its gates no \
                 longer hold"
            )
        },
    );
    let folder = match &removal.folder {
        None => "its folder is gone already".to_owned(),
        Some((folder, false)) => format!("its folder `{folder}` is deleted"),
        Some((folder, true)) => {
            format!("`{folder}`, a link, is unlinked, and what it leads to is left as it is")
        }
    };
    let hash = match (&removal.pin, removal.hash) {
        (Some(_), _) => String::new(),
        (None, Some(hash)) => format!(" Its folder's hash is {hash}."),
        (None, None) => String::new(),
    };
    format!("Removing your extension `{code}`: {pin}, and {folder}.{hash}\n")
}

/// `ext remove`'s one question, naming the pin and the folder under `~`.
fn removal_question(removal: &Removal) -> String {
    let code = in_code(&removal.name);
    let folder = match &removal.folder {
        None => None,
        Some((folder, true)) => Some(format!(
            "unlink `{folder}`, which is a link, leaving what it leads to"
        )),
        Some((folder, false)) => Some(format!("delete `{folder}` and everything in it")),
    };
    match (removal.pin.is_some(), folder) {
        (true, Some(folder)) => format!("Unpin `{code}` and {folder}?"),
        (true, None) => format!("Unpin `{code}`?"),
        (false, Some(folder)) => {
            let mut chars = folder.chars();
            let first = chars
                .next()
                .map(|c| c.to_ascii_uppercase())
                .unwrap_or_default();
            format!("{first}{}?", chars.as_str())
        }
        (false, None) => format!("Remove `{code}`?"),
    }
}

/// What the password approves at `ext remove` of a pinned extension, under
/// the prompt's sentence.
fn removal_signed(removal: &Removal) -> String {
    let code = in_code(&removal.name);
    match &removal.folder {
        None => format!("taking away your approval of `{code}`"),
        Some((folder, true)) => format!(
            "taking away your approval of `{code}`, and unlinking `{folder}`, which is a link, \
             leaving what it leads to"
        ),
        Some((folder, false)) => format!(
            "taking away your approval of `{code}`, and deleting `{folder}` and everything in it"
        ),
    }
}

/// What `ext remove` says it did.
fn removed_text(removal: &Removal, removed: Removed) -> String {
    let code = in_code(&removal.name);
    let mut text = if removed.unpinned {
        format!("Unpinned `{code}`: no session loads it, and its gates no longer hold.\n")
    } else {
        format!("`{code}` was not pinned.\n")
    };
    if let (Some((folder, link)), true) = (&removal.folder, removed.deleted) {
        text.push_str(&if *link {
            format!("Unlinked `{folder}`.\n")
        } else {
            format!("Deleted `{folder}`.\n")
        });
    }
    // What a removal of a pin signed: nothing when there was none.
    text.push_str(&crate::approvals::signed_text(&removed.summary));
    text
}

/// `ext disable` at a terminal with the approvals set up: what its gates
/// are, and what else of the user's own file waits, are shown; the
/// password is the yes; the file is written, and signed as it then is,
/// when what waits is what was shown but for the extension's own entry.
/// A `--hash` given must be the gates' hash, as at a plain yes.
fn disable_signed(
    name: &str,
    core: &Core,
    project: &Project,
    (wanted, hash): (&str, Option<&str>),
    gates: &Gates,
    taken: Option<&mut crate::approvals::Taken>,
) -> Result<Done, Done> {
    let fail = |error: OpError| fail(name, &error);
    let code = in_code(wanted);
    let not_off = format!("`{code}` was not turned off, and nothing was changed");
    let gated = !gates.held.is_empty() || gates.unknown;
    let shown = gates.hash.map(|hash| hash.to_string());
    if let Some(given) = hash
        && shown
            .as_deref()
            .is_none_or(|shown| !given.trim().eq_ignore_ascii_case(shown))
    {
        say(
            name,
            &not_done(Answer::HashDiffers, true, hash, shown.as_deref(), &not_off),
        );
        return Err(exit::USAGE);
    }
    if gated {
        out(&gates_text(wanted, gates));
    }
    let before = core.user_config_waiting(&project.root).map_err(fail)?;
    let mut lines = vec![format!(
        "Turn `{code}` off{}, and approve your configuration file with it as it then is.",
        if gated { ", letting its gates go" } else { "" }
    )];
    if let Some(before) = &before {
        out(&format!(
            "Your configuration file has other changes that wait for your yes, which this \
             approves with it:\n{}",
            before
                .resources
                .iter()
                .map(|resource| format!("  - {}\n", resource.detail.replace('\n', " ")))
                .collect::<String>()
        ));
        lines.extend(crate::user_config::signed_lines(before).into_iter().skip(1));
    }
    let key = crate::user_config::signed_key(
        name,
        core,
        taken,
        &lines,
        &not_off,
        &format!("ext disable {wanted}"),
    )?;
    let outcome = core.disable_extension(project, wanted).map_err(fail)?;
    let (text, done) = disabled_text(&outcome, wanted, name);
    if !done {
        say(name, &text);
        return Err(exit::USAGE);
    }
    out(&text);
    let enabled = cineris_config::KeyPath::new(["extensions", wanted, "enabled"]).to_string();
    crate::user_config::finish(name, core, &project.root, before.as_ref(), &[enabled], &key)
}

/// What `ext disable` says of the gates it would let go, before asking.
fn gates_text(wanted: &str, gates: &Gates) -> String {
    let code = in_code(wanted);
    let hash = gates
        .hash
        .map(|hash| format!(" (its approved version's hash is {hash})"))
        .unwrap_or_default();
    if gates.held.is_empty() {
        format!(
            "What `{code}`{hash} registered is not known, and it may hold gates: hooks that can \
             refuse a prompt or a tool call. Turned off, none of them holds.\n"
        )
    } else {
        format!(
            "`{code}`{hash} holds gates, hooks that can refuse what they are on: {}. Turned off, \
             they no longer hold, and what they would refuse goes ahead.\n",
            gates.held.join(", ")
        )
    }
}

#[cfg(test)]
mod tests;
