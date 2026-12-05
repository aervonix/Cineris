//! The subcommands: sessions, configuration, permissions and credentials
//! (`docs/architecture/08-configuration.md`, `06-permissions-and-sandbox.md`).
//!
//! Each one starts a core, asks it what it needs, prints and exits. What
//! they print goes to standard output; problems go to standard error. The
//! exit codes are the headless table's: 2 for a mistake or an invalid
//! configuration, 1 for anything else that went wrong.

use std::io::{self, IsTerminal, Read};
use std::sync::Arc;

use cineris_base::Secret;
use cineris_config::{Diagnostic, Env, LayerKind, LoadOptions, Loaded, Platform};
use cineris_core::{ClientInfo, Core, CoreOptions, OpError, Project, TokioTimer, TrustState};
use cineris_protocol::ErrorKind;
use cineris_protocol::ProjectKey;
use cineris_protocol::methods::{
    Op, OpResult, SessionListParams, UsageRefreshParams, UsageReportParams,
};
use cineris_protocol::usage::{UsageGroup, UsageRange};

use crate::args::{
    AuthCommand, Common, ConfigCommand, PermissionsCommand, ProjectCommand, SessionsCommand,
    StatsCommand, UsageCommand,
};
use crate::exit;

/// Writes to standard output what a subcommand found, its control
/// characters made visible (a project's rules and settings are the
/// repository's text). A reader that has gone ends the output quietly.
macro_rules! out {
    ($($argument:tt)*) => {
        crate::print_out(&crate::visible(&format!($($argument)*)))
    };
}

/// The longest key `auth login` reads.
const KEY_LIMIT: u64 = 64 * 1024;

/// A finished subcommand: its exit code.
type Done = u8;

struct Context {
    env: Env,
    name: &'static str,
}

impl Context {
    fn new(name: &'static str) -> Self {
        Self {
            env: Env::from_process(),
            name,
        }
    }

    fn core(&self, common: &Common) -> Result<Core, Done> {
        self.start_core(common, None)
            .map_err(|error| self.fail(&error))
    }

    /// The core, given the configuration `loaded` when it is read already,
    /// saying nothing when it does not start.
    fn start_core(&self, common: &Common, loaded: Option<Loaded>) -> Result<Core, OpError> {
        let mut options = CoreOptions::new(self.env.clone(), Arc::new(TokioTimer));
        options.profile.clone_from(&common.profile);
        options.overrides = common
            .settings
            .iter()
            .map(|(key, value, flag)| cineris_config::Override {
                key: key.clone(),
                value: value.clone(),
                flag: flag.clone(),
            })
            .collect();
        // The launcher a session is given, which starts no command here: what
        // `permissions trust` says an extension's programs can do is then
        // what a session would let them do (the fresh review of step 28).
        options.launcher = std::env::current_exe()
            .ok()
            .map(|exe| (exe, vec![std::ffi::OsString::from(crate::args::SANDBOX)]));
        options.loaded = loaded;
        cineris_base::hook::hold_core();
        Core::start(options)
    }

    /// The project of the workspace root, found from the working directory
    /// by walking up, as a session's would be.
    fn project(&self, core: &Core) -> Result<Project, Done> {
        let here = crate::workspace::Here::now().map_err(|error| {
            self.say(&format!("the working directory could not be read: {error}"));
            exit::USAGE
        })?;
        for said in here.passed_over_said() {
            self.say(&said);
        }
        core.project(&here.root).map_err(|error| self.fail(&error))
    }

    fn say(&self, text: &str) {
        crate::print_err(&format!("{}: {}\n", self.name, crate::visible(text)));
    }

    /// Says what went wrong and gives the exit code of its kind.
    fn fail(&self, error: &OpError) -> Done {
        self.say(&error.message);
        match error.kind {
            ErrorKind::Usage | ErrorKind::Config => exit::USAGE,
            _ => exit::INTERNAL,
        }
    }

    fn warn(&self, diagnostics: &[Diagnostic]) {
        for diagnostic in diagnostics {
            eprintln!("{}", crate::visible(&diagnostic.render(&self.env)));
        }
    }
}

fn result(outcome: Result<Done, Done>) -> Done {
    match outcome {
        Ok(code) | Err(code) => code,
    }
}

/// `cineris sessions …`
pub(crate) fn sessions(command: SessionsCommand, name: &'static str) -> Done {
    let context = Context::new(name);
    result((|| {
        let SessionsCommand::List { all, limit, json } = command;
        let core = context.core(&Common::default())?;
        let workspace = if all {
            None
        } else {
            Some(context.project(&core)?.root)
        };
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .map_err(|error| {
                context.say(&format!("the runtime did not start: {error}"));
                exit::INTERNAL
            })?;
        let listed = runtime.block_on(async {
            let client = core.connect(ClientInfo::observer());
            core.handle(
                client.id,
                Op::SessionList(SessionListParams {
                    workspace: workspace.map(|path| path.to_string_lossy().into_owned()),
                    limit,
                    cursor: None,
                }),
            )
            .await
        });
        let sessions = match listed {
            Ok(OpResult::SessionList(list)) => list.sessions,
            Ok(_) => return Err(exit::INTERNAL),
            Err(error) => return Err(context.fail(&error)),
        };
        let listing = session_lines(&sessions, json);
        if sessions.is_empty() && !json {
            context.say(if all {
                "there are no stored sessions"
            } else {
                "there are no stored sessions in this workspace; --all lists every workspace's"
            });
        }
        if json {
            crate::print_out(&listing);
        } else {
            out!("{listing}");
        }
        Ok(exit::COMPLETED)
    })())
}

/// What `sessions list` prints: a line each, as JSON with `json`.
fn session_lines(sessions: &[cineris_protocol::session::SessionSummary], json: bool) -> String {
    let mut out = String::new();
    for session in sessions {
        if json {
            out.push_str(&crate::json::record(serde_json::to_string(session)));
        } else {
            out.push_str(&format!(
                "{}  {}  {:>3} turns  {}  {}\n",
                session.session_id,
                session.updated_at,
                session.turns,
                session.model.as_ref().map_or("-", |model| model.as_str()),
                session.title.as_deref().unwrap_or(""),
            ));
        }
    }
    out
}

/// `cineris models`
pub(crate) fn models(name: &'static str) -> Done {
    let context = Context::new(name);
    result((|| {
        let core = context.core(&Common::default())?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .map_err(|error| {
                context.say(&format!("the runtime did not start: {error}"));
                exit::INTERNAL
            })?;
        let listed = runtime.block_on(async {
            let client = core.connect(ClientInfo::observer());
            core.handle(
                client.id,
                Op::ModelsList(cineris_protocol::methods::Empty {}),
            )
            .await
        });
        let models = match listed {
            Ok(OpResult::ModelsList(list)) => list.models,
            Ok(_) => return Err(exit::INTERNAL),
            Err(error) => return Err(context.fail(&error)),
        };
        let mut out = String::new();
        for model in &models {
            out.push_str(&format!(
                "{}  {}  {} tokens\n",
                model.id, model.provider, model.context_window
            ));
        }
        out!("{out}");
        Ok(exit::COMPLETED)
    })())
}

/// `cineris usage …`
pub(crate) fn usage(command: UsageCommand, name: &'static str) -> Done {
    let context = Context::new(name);
    result((|| {
        let core = context.core(&Common::default())?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .enable_io()
            .build()
            .map_err(|error| {
                context.say(&format!("the runtime did not start: {error}"));
                exit::INTERNAL
            })?;
        let range = match command.range.as_str() {
            "today" => UsageRange::Today,
            "week" => UsageRange::Week,
            "all" => UsageRange::All,
            _ => UsageRange::Month,
        };
        let group_by: Vec<UsageGroup> = command
            .by
            .iter()
            .map(|group| UsageGroup::from_wire(group))
            .collect();
        let (refreshed, report) = runtime.block_on(async {
            // A refresh is the user's own request, at the keyboard.
            let client = core.connect(ClientInfo::user());
            let refreshed = if command.refresh {
                Some(
                    core.handle(client.id, Op::UsageRefresh(UsageRefreshParams::default()))
                        .await,
                )
            } else {
                None
            };
            let report = core
                .handle(
                    client.id,
                    Op::UsageReport(UsageReportParams {
                        range,
                        group_by,
                        session_id: None,
                        project: command.project.clone().map(ProjectKey::new),
                    }),
                )
                .await;
            (refreshed, report)
        });
        let mut failed = false;
        match refreshed {
            Some(Ok(OpResult::UsageRefresh(result))) => {
                if result.providers.is_empty() {
                    context.say(
                        "nothing to refresh: `usage.refresh` in your configuration names no \
                         provider",
                    );
                }
                for outcome in &result.providers {
                    if let Some(error) = &outcome.error {
                        failed = true;
                        context.say(&format!(
                            "the refresh of {} failed: {}",
                            outcome.provider, error.message
                        ));
                    }
                }
            }
            Some(Ok(_)) => return Err(exit::INTERNAL),
            Some(Err(error)) => return Err(context.fail(&error)),
            None => {}
        }
        let report = match report {
            Ok(OpResult::UsageReport(report)) => report,
            Ok(_) => return Err(exit::INTERNAL),
            Err(error) => return Err(context.fail(&error)),
        };
        if command.json {
            crate::print_out(&usage_json(&report));
        } else {
            out!("{}", crate::usage_view::usage(&report, now()));
        }
        // A failed refresh keeps the figures from before, which are shown;
        // the exit code says it failed.
        Ok(if failed {
            exit::INTERNAL
        } else {
            exit::COMPLETED
        })
    })())
}

/// `cineris stats …`
pub(crate) fn stats(command: StatsCommand, name: &'static str) -> Done {
    let context = Context::new(name);
    result((|| {
        // The statistics are the person's record of what their sessions
        // spent: a session's command may not wipe its own (the review of
        // step 28, finding 1, which left this to be decided with
        // `project`). Showing them only reads.
        if command == StatsCommand::Reset {
            crate::not_under_a_session(name, "stats reset")?;
        }
        let core = context.core(&Common::default())?;
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .map_err(|error| {
                context.say(&format!("the runtime did not start: {error}"));
                exit::INTERNAL
            })?;
        match command {
            StatsCommand::Reset => {
                let removed = runtime
                    .block_on(core.stats_reset())
                    .map_err(|error| context.fail(&error))?;
                out!("Removed {removed} statistics files.\n");
            }
            StatsCommand::Show { json } => {
                let summary = runtime
                    .block_on(core.stats_summary())
                    .map_err(|error| context.fail(&error))?;
                if json {
                    crate::print_out(&stats_json(&summary));
                } else {
                    out!("{}", crate::usage_view::stats(&summary));
                }
            }
        }
        Ok(exit::COMPLETED)
    })())
}

/// What `usage --json` prints.
fn usage_json(report: &cineris_protocol::usage::UsageReport) -> String {
    crate::json::record(serde_json::to_string(report))
}

/// What `stats show --json` prints.
fn stats_json(summary: &cineris_core::StatsSummary) -> String {
    let value = serde_json::json!({
        "enabled": summary.enabled,
        "dir": summary.dir,
        "retention_months": summary.retention,
        "months": summary.months,
        "bytes": summary.bytes,
        "requests": summary.requests,
        "turns": summary.turns,
        "tool_calls": summary.tool_calls,
        "dropped": summary.dropped,
        "unreadable": summary.unreadable,
        "aggregates": match &summary.aggregates {
            cineris_core::AggregatesFound::Newer { .. } => "newer",
            cineris_core::AggregatesFound::Unreadable => "unreadable",
            cineris_core::AggregatesFound::Missing => "missing",
            _ => "read",
        },
        "set_aside": summary.set_aside,
    });
    crate::json::record(serde_json::to_string(&value))
}

/// Now, for "as of" in what is printed.
fn now() -> cineris_base::UtcTime {
    cineris_base::UtcTime::from_system(std::time::SystemTime::now())
        .unwrap_or(cineris_base::UtcTime::UNIX_EPOCH)
}

/// `cineris config …`
pub(crate) fn config(command: ConfigCommand, name: &'static str) -> Done {
    if matches!(command, ConfigCommand::Approve) {
        return crate::user_config::approve(name);
    }
    let context = Context::new(name);
    result((|| match command {
        // Answered above, before anything is read.
        ConfigCommand::Approve => Ok(exit::COMPLETED),
        ConfigCommand::Defaults => {
            // The defaults alone: no file of the user's or the machine's.
            let mut options = LoadOptions::new(
                Env::empty(Platform::CURRENT),
                cineris_config::UserPinState::NoPin,
            );
            options.dirs.managed_config = None;
            let loaded = cineris_config::load(&options).map_err(|failure| {
                context.say(&failure.render(&context.env));
                exit::INTERNAL
            })?;
            out!("{}", loaded.show_layer(LayerKind::Default, &context.env));
            Ok(exit::COMPLETED)
        }
        ConfigCommand::Show {
            origin,
            layer,
            common,
        } => {
            let layer = match layer
                .as_deref()
                .map(|name| (name, LayerKind::from_name(name)))
            {
                Some((name, None)) => {
                    context.say(&format!(
                        "'{name}' is not a layer: default, managed, user, project, \
                         project-local, profile, environment or command-line"
                    ));
                    return Err(exit::USAGE);
                }
                Some((_, layer)) => layer,
                None => None,
            };
            let core = context.core(&common)?;
            let project = context.project(&core)?;
            let loaded = core
                .configuration(&project, false)
                .map_err(|error| context.fail(&error))?;
            context.warn(&loaded.diagnostics);
            match layer {
                Some(layer) => out!("{}", loaded.show_layer(layer, &context.env)),
                None => out!("{}", loaded.show(&context.env, origin)),
            }
            Ok(exit::COMPLETED)
        }
        ConfigCommand::Check { common } => {
            let core = context.core(&common)?;
            let project = context.project(&core)?;
            let loaded = core
                .configuration(&project, true)
                .map_err(|error| context.fail(&error))?;
            context.warn(&loaded.diagnostics);
            out!("The configuration is valid.\n");
            Ok(exit::COMPLETED)
        }
    })())
}

/// `cineris project …`
pub(crate) fn project(command: ProjectCommand, name: &'static str) -> Done {
    use cineris_protocol::methods::ProjectEntriesResult;
    use cineris_protocol::project::{
        CommandPurpose, EntryAction, EntryChange, EntryKind, NewCommand, NewEntry,
    };

    use crate::project_view::{self, Listing};

    let context = Context::new(name);
    result((|| {
        // Every change approves for the person: an accepted or added
        // command runs without asking once the project is trusted, and as
        // a check at every turn's end; a fact goes into later sessions'
        // system prompt; `accept --shared` takes every entry the
        // repository's file holds. Refused under a session's command
        // before anything is read (the review of step 28, finding 1); a
        // listing and the files' places only read.
        match &command {
            ProjectCommand::List { .. } | ProjectCommand::Path => {}
            ProjectCommand::Change { action, .. } => {
                crate::not_under_a_session(name, &format!("project {action}"))?;
            }
            ProjectCommand::Edit { .. } => crate::not_under_a_session(name, "project edit")?,
            ProjectCommand::Add { .. } => crate::not_under_a_session(name, "project add")?,
        }
        // A change that may grant (an accept, an edit, a promote, an add)
        // is signed with the person's password (the signed approvals'
        // second pull request): at a terminal, the terminal is taken before
        // the core starts, so that a password typed early is not echoed.
        let may_grant = match &command {
            ProjectCommand::Change { action, .. } => action == "accept" || action == "promote",
            ProjectCommand::Edit { .. } | ProjectCommand::Add { .. } => true,
            ProjectCommand::List { .. } | ProjectCommand::Path => false,
        };
        let (core, mut taken) = if may_grant {
            let loaded = cineris_config::load(&LoadOptions::new(
                context.env.clone(),
                cineris_config::UserPinState::NoPin,
            ))
            .map_err(|failure| {
                context.say(&failure.render(&context.env));
                exit::USAGE
            })?;
            let taken = crate::approvals::Taken::take(crate::interactive::overrides(
                &loaded.settings.terminal,
            ));
            match context.start_core(&Common::default(), Some(loaded)) {
                Ok(core) => (core, taken),
                Err(error) => {
                    drop(taken);
                    return Err(context.fail(&error));
                }
            }
        } else {
            (context.core(&Common::default())?, None)
        };
        let project = context.project(&core)?;
        let fail = |error: OpError| context.fail(&error);
        // The change `changes` and `add`, `command` its command line: made
        // as it is when it grants nothing; otherwise what it grants is
        // shown, each command that will run without asking with its line,
        // its folder and its purpose, the password is asked for at the
        // terminal, and the change is signed with the key it makes. With
        // no terminal nothing is changed, and the person is told to run it
        // in their own.
        let mut grant = |changes: &[EntryChange],
                         add: &[NewEntry],
                         command: &str|
         -> Result<ProjectEntriesResult, Done> {
            let preview = core
                .preview_project_entries(&project, changes, add)
                .map_err(fail)?;
            if !preview.grants {
                return core
                    .change_project_entries(&project, changes, add)
                    .map_err(fail);
            }
            let mut shown = String::from("This change lets commands run without asking:\n");
            for line in &preview.lines {
                shown.push_str(&format!("  {}\n", line.replace('\n', " ")));
            }
            crate::print_err(&crate::visible(&shown));
            let key = crate::by_hash::signed(
                name,
                &core,
                taken.as_mut(),
                &crate::by_hash::ToSign {
                    given: None,
                    shown: None,
                    lines: &preview.lines,
                    not_done: "Nothing was changed",
                    command,
                },
            )?;
            let signed = core
                .change_project_entries_signed(&project, changes, add, &preview.shown, &key)
                .map_err(fail)?;
            out!("{}", crate::approvals::signed_text(&signed.summary));
            Ok(signed.result)
        };
        let usage = |message: String| {
            context.say(&message);
            exit::USAGE
        };
        let now = now().to_timestamp();
        let now = now.as_str();
        // Whether the project is trusted as it is. A store that cannot say
        // is "not trusted", which is how a session would take it: it only
        // decides whether to say that an accepted command still asks.
        let trusted = || {
            core.project_trust(&project)
                .is_ok_and(cineris_core::TrustState::rules_trusted)
        };
        // What a change made, an entry a line, and then, where a command
        // was accepted or written, whether it still asks for want of trust.
        let changed = |result: &ProjectEntriesResult, what: &str| {
            let mut out = String::new();
            for entry in &result.entries {
                out.push_str(&format!("{what} {}\n", entry.id));
            }
            for problem in &result.problems {
                out.push_str(&format!("problem: {problem}\n"));
            }
            if result
                .entries
                .iter()
                .any(|entry| project_view::runs_once_trusted(entry, now))
                && !trusted()
            {
                out.push_str(&project_view::waits_for_trust(name));
                out.push('\n');
            }
            out
        };
        // The files that could not be read, said before a mistake that may
        // follow from them: an id of a file that was not read is "not
        // there".
        let problems = |listed: &ProjectEntriesResult| {
            for problem in &listed.problems {
                context.say(problem);
            }
        };
        match command {
            ProjectCommand::List { all, kind, json } => {
                let listed = core.project_entries(&project).map_err(fail)?;
                let kind = kind.as_deref().map(EntryKind::from_wire);
                if json {
                    // `project/list`'s result, with the listing's choice of
                    // entries.
                    let chosen = serde_json::json!({
                        "entries": project_view::chosen(&listed.entries, all, kind.as_ref()),
                        "problems": listed.problems,
                    });
                    crate::print_out(&crate::json::record(serde_json::to_string(&chosen)));
                    return Ok(exit::COMPLETED);
                }
                out!(
                    "{}\n{}",
                    project.shown,
                    project_view::listing(
                        &listed.entries,
                        &listed.problems,
                        Listing {
                            all,
                            kind: kind.as_ref(),
                            now,
                            trusted: trusted(),
                            name,
                        }
                    )
                );
                Ok(exit::COMPLETED)
            }
            ProjectCommand::Change {
                action,
                ids,
                shared,
            } => {
                let listed = core.project_entries(&project).map_err(fail)?;
                let ids = if shared {
                    project_view::waiting_shared(&listed.entries)
                } else {
                    let named = ids
                        .iter()
                        .map(|given| project_view::resolve(&listed.entries, given))
                        .collect::<Result<Vec<_>, _>>()
                        .map_err(|message| {
                            problems(&listed);
                            usage(message)
                        })?;
                    project_view::each_once(named)
                };
                if ids.is_empty() {
                    // Nothing waits; or the file that would say so could
                    // not be read, which is not "nothing".
                    if listed.problems.is_empty() {
                        out!("No entry of the repository's file waits for you.\n");
                        return Ok(exit::COMPLETED);
                    }
                    problems(&listed);
                    return Err(exit::USAGE);
                }
                let changes: Vec<EntryChange> = ids
                    .into_iter()
                    .map(|id| EntryChange {
                        id,
                        action: EntryAction::from_wire(&action),
                        text: None,
                    })
                    .collect();
                let done = if may_grant {
                    grant(&changes, &[], &format!("project {action}"))?
                } else {
                    core.change_project_entries(&project, &changes, &[])
                        .map_err(fail)?
                };
                let mut out = match action.as_str() {
                    "accept" => changed(&done, "Accepted"),
                    "disable" => changed(&done, "Turned off"),
                    "promote" => changed(&done, "Now in the repository's file, as"),
                    _ => String::new(),
                };
                if action == "delete" {
                    for change in &changes {
                        out.push_str(&format!("Deleted {}\n", change.id));
                    }
                }
                out!("{out}");
                Ok(exit::COMPLETED)
            }
            ProjectCommand::Edit { id, text } => {
                let listed = core.project_entries(&project).map_err(fail)?;
                let id = project_view::resolve(&listed.entries, &id).map_err(|message| {
                    problems(&listed);
                    usage(message)
                })?;
                let done = grant(
                    &[EntryChange {
                        id,
                        action: EntryAction::Edit,
                        text: Some(text),
                    }],
                    &[],
                    "project edit",
                )?;
                out!("{}", changed(&done, "Changed"));
                Ok(exit::COMPLETED)
            }
            ProjectCommand::Add {
                kind,
                text,
                purpose,
                command,
                cwd,
                read_only,
            } => {
                // The parser gives a purpose with every command.
                let command = command.zip(purpose).map(|(line, purpose)| NewCommand {
                    purpose: CommandPurpose::from_wire(&purpose),
                    command: line,
                    cwd,
                    read_only,
                });
                let done = grant(
                    &[],
                    &[NewEntry {
                        kind: EntryKind::from_wire(&kind),
                        text,
                        command,
                        check: None,
                    }],
                    "project add",
                )?;
                out!("{}", changed(&done, "Added"));
                Ok(exit::COMPLETED)
            }
            ProjectCommand::Path => {
                let files = core.project_files(&project).map_err(fail)?;
                let shown = |path: &std::path::Path| context.env.display_path(path);
                out!(
                    "your store:        {}\nthe repository's:  {}\n",
                    shown(&files.store),
                    shown(&files.shared)
                );
                Ok(exit::COMPLETED)
            }
        }
    })())
}

/// `cineris permissions …`
pub(crate) fn permissions(command: PermissionsCommand, name: &'static str) -> Done {
    let context = Context::new(name);
    result((|| {
        match &command {
            PermissionsCommand::List => {}
            PermissionsCommand::Revoke { .. } => {
                crate::not_under_a_session(name, "permissions revoke")?;
            }
            PermissionsCommand::Trust { .. } => {
                crate::not_under_a_session(name, "permissions trust")?;
            }
            PermissionsCommand::Untrust => {
                crate::not_under_a_session(name, "permissions untrust")?;
            }
            PermissionsCommand::Forget => {
                crate::not_under_a_session(name, "permissions forget")?;
            }
        }
        // The configuration first, for the `[terminal]` settings the
        // password's prompt honours; the core is given it.
        let loaded = cineris_config::load(&LoadOptions::new(
            context.env.clone(),
            cineris_config::UserPinState::NoPin,
        ))
        .map_err(|failure| {
            context.say(&failure.render(&context.env));
            exit::USAGE
        })?;
        // `trust` asks for the approvals' password: at a terminal, the
        // terminal is taken before the core starts, so that a password typed
        // early is not echoed.
        let mut taken = if matches!(command, PermissionsCommand::Trust { .. }) {
            crate::approvals::Taken::take(crate::interactive::overrides(&loaded.settings.terminal))
        } else {
            None
        };
        let core = match context.start_core(&Common::default(), Some(loaded)) {
            Ok(core) => core,
            Err(error) => {
                drop(taken);
                return Err(context.fail(&error));
            }
        };
        let project = context.project(&core)?;
        let fail = |error: OpError| context.fail(&error);
        match command {
            PermissionsCommand::List => {
                let trust = core.project_trust(&project).map_err(fail)?;
                let approvals = core.stored_approvals(&project).map_err(fail)?;
                // No password is typed here, so a signature is not checked:
                // an entry that carries one is said to (the signed
                // approvals step), rather than not trusted.
                let carries = trust == TrustState::Untrusted
                    && core
                        .approvals_held(Some(&project))
                        .is_ok_and(|held| held.project_carries);
                let mut out = format!(
                    "{}: {}\n",
                    project.shown,
                    match trust {
                        TrustState::Untrusted if carries => CARRIES,
                        TrustState::Untrusted => "not trusted",
                        TrustState::Trusted => "trusted",
                        TrustState::RulesChanged =>
                            "trusted, but its permission rules have changed since; approve them \
                             with `permissions trust`",
                        TrustState::Never =>
                            "never trusted: you said never to trust it, so it is not asked about; \
                             `permissions trust` trusts it, `permissions forget` asks again",
                        TrustState::GitNotTrusted =>
                            "trusted, but not its git: it is a repository whose git you were not \
                             shown when you trusted it, or kept out, so git does not read its \
                             configuration; `permissions trust` trusts it",
                    }
                );
                // Signed by the person since the signed approvals' second
                // pull request. No password is typed here, so a signature is
                // not checked: a set that carries one is said to, and one
                // that carries none, or was copied or changed, is said not to
                // count.
                let line = |approval: &cineris_protocol::methods::StoredApproval, said: &str| {
                    let said = if said.is_empty() {
                        String::new()
                    } else {
                        format!("  {said}")
                    };
                    format!(
                        "  {}  {} {} {}  (since {}){said}\n",
                        approval.id,
                        approval.rule.action.as_str(),
                        approval.rule.effect.as_str(),
                        approval.rule.pattern,
                        approval.created_at,
                    )
                };
                let counting = approvals.counting();
                let not_counting = approvals.not_counting();
                if counting.is_empty() && not_counting.is_empty() {
                    out.push_str("No stored approvals.\n");
                }
                if !counting.is_empty() {
                    out.push_str("Stored approvals:\n");
                    for approval in counting {
                        out.push_str(&line(approval, ""));
                    }
                }
                if !not_counting.is_empty() {
                    if approvals.unchecked() {
                        out.push_str(
                            "Stored approvals, carrying a signature, not checked here (no \
                             password is typed for a listing):\n",
                        );
                    } else {
                        out.push_str(&format!(
                            "Stored approvals that do not count ({}): your next \"always \
                             allow\" drops them, and none is signed again in bulk:\n",
                            approvals.why_not_counting()
                        ));
                    }
                    for approval in not_counting {
                        out.push_str(&line(approval, approvals.not_counting_note()));
                    }
                }
                out!("{out}");
                Ok(exit::COMPLETED)
            }
            PermissionsCommand::Revoke { ids } => {
                let ids: Vec<_> = ids.iter().map(|id| id.as_str().into()).collect();
                let removed = core.revoke_approvals(&project, &ids).map_err(fail)?;
                if removed == 0 {
                    context.say("no stored approval of this project has those ids");
                    return Err(exit::USAGE);
                }
                out!(
                    "Took back {removed} of {}: each is withdrawn in this project's stored \
                     approvals, which needs no password, and counts no more.\n",
                    ids.len()
                );
                Ok(exit::COMPLETED)
            }
            PermissionsCommand::Trust {
                extensions: named_extensions,
                hooks: named_hooks,
                mcp_servers: named_servers,
            } => {
                // Its extensions are shown as the trust question shows
                // them, each with its hash, and approved on a yes at a
                // terminal (since step 28). The trust is signed with the
                // person's key: the password is asked for once what it
                // trusts has been shown, and with no terminal nothing is
                // trusted, whatever is named (the signed approvals step).
                // What trusting it would turn the sandbox off with, said
                // first, in the trust question's words.
                for warning in core.project_sandbox_warnings(&project).map_err(fail)? {
                    out!("{warning}\n");
                }
                // Its rules and settings, read once and shown before the
                // password: what the password signs is this reading, which
                // the core pins as it is, and refuses when the project's
                // files hold other rules by the yes (the full review of
                // the signed approvals).
                let reading = core.trust_reading(&project).map_err(fail)?;
                out!("{}", reading_text(&reading));
                let extensions = core.project_extensions(&project).map_err(fail)?;
                // Its hook commands, shown and approved with its
                // extensions, as the trust question lists them (step 28).
                let hooks = core.project_hook_commands(&project).map_err(fail)?;
                // Its MCP servers, each entry whole, as the trust question
                // lists them (step 30): nothing is started.
                let servers = core.project_mcp_servers(&project).map_err(fail)?;
                // Each kind: what it is called, its flag, what was named
                // with the flag, and each one shown: its name, its words
                // and its hash.
                let row = |name: &str, detail: &str, hash: String| {
                    (name.to_owned(), detail.to_owned(), hash)
                };
                type Kind<'a> = (
                    &'a str,
                    &'a str,
                    &'a [(String, String)],
                    Vec<(String, String, String)>,
                );
                let kinds: [Kind<'_>; 3] = [
                    (
                        "extensions",
                        "--extension",
                        &named_extensions,
                        extensions
                            .iter()
                            .map(|one| row(&one.name, &one.detail, one.hash().to_string()))
                            .collect(),
                    ),
                    (
                        "hooks",
                        "--hook",
                        &named_hooks,
                        hooks
                            .iter()
                            .map(|one| row(&one.name, &one.detail, one.hash().to_string()))
                            .collect(),
                    ),
                    (
                        "MCP servers",
                        "--mcp-server",
                        &named_servers,
                        servers
                            .iter()
                            .map(|one| row(&one.name, &one.detail, one.hash().to_string()))
                            .collect(),
                    ),
                ];
                let listed: Vec<&str> = kinds
                    .iter()
                    .filter(|(_, _, _, shown)| !shown.is_empty())
                    .map(|(what, _, _, _)| *what)
                    .collect();
                let at_terminal = crate::approvals::at_terminal();
                let mut approving = cineris_core::Approving::default();
                if !listed.is_empty() {
                    // What the project's entry names already, signed or
                    // not: no signature is checked before the password, so
                    // each is shown again, and the line says that what the
                    // store names is not checked (the full review of the
                    // signed approvals: an entry the model wrote reads the
                    // same).
                    let held = core
                        .approvals_held(Some(&project))
                        .map(|held| held.project_pins)
                        .unwrap_or_default();
                    let before = |what: &str, name: &str, hash: &str| {
                        let kind = match what {
                            "extensions" => "extension",
                            "hooks" => "hook",
                            _ => "mcp_server",
                        };
                        if held
                            .iter()
                            .any(|(k, n, h)| k == kind && n == name && h.to_string() == hash)
                        {
                            NAMED_BEFORE
                        } else {
                            ""
                        }
                    };
                    let mut listing = String::new();
                    for (what, _, _, shown) in kinds.iter().filter(|kind| !kind.3.is_empty()) {
                        listing.push_str(&format!(
                            "Its {what}, which trusting them would let run, as they are now:\n"
                        ));
                        for (name, detail, hash) in shown {
                            // The author's words on a line of their own.
                            listing.push_str(&format!("  {}\n", detail.replace('\n', "\n    ")));
                            listing.push_str(&format!("    Its hash is {hash}.\n"));
                            listing.push_str(before(what, name, hash));
                        }
                    }
                    out!("{listing}");
                    let what = match listed.as_slice() {
                        [one] => (*one).to_owned(),
                        [first, second] => format!("{first} and {second}"),
                        _ => "extensions, hooks and MCP servers".to_owned(),
                    };
                    // Each one named must be one shown, at the hash shown,
                    // wherever it is named: otherwise nothing is trusted.
                    for (_, flag, named, shown) in &kinds {
                        let shown: Vec<(String, String)> = shown
                            .iter()
                            .map(|(name, _, hash)| (name.clone(), hash.clone()))
                            .collect();
                        if let Some(why) = named_not_shown(flag, named, &shown) {
                            context.say(&format!("the project was not trusted: {why}"));
                            return Err(exit::USAGE);
                        }
                    }
                    if !at_terminal {
                        context.say(&format!(
                            "the project was not trusted: {}",
                            crate::approvals::no_terminal(context.name, "permissions trust")
                        ));
                        return Err(exit::USAGE);
                    }
                    let yes = match taken.as_mut() {
                        Some(taken) => taken.confirm(&format!("Approve these {what} too?")),
                        None => {
                            out!("Approve these {what} too? [y/N] ");
                            crate::approvals::read_yes()
                        }
                    };
                    if yes {
                        approving = cineris_core::Approving {
                            extensions,
                            hooks,
                            servers,
                        };
                    }
                    let left = kinds.iter().map(|kind| kind.3.len()).sum::<usize>()
                        - approving.extensions.len()
                        - approving.hooks.len()
                        - approving.servers.len();
                    if left > 0 {
                        context.say(&format!(
                            "{left} of the project's {what} were left unapproved: `{} \
                             permissions trust` asks again",
                            context.name,
                        ));
                    }
                }
                // What the trust store names, signed or held, and is no
                // longer in the project as named: shown as removed before
                // the password, and taken out of the entry by the same
                // signed change as the rest, when the person says yes to
                // that (the review of step 28, finding 4; a removal is
                // signed, as a change of the whole entry). Read with no
                // key, since the password comes after: the store's word,
                // never said to be approved; the key, once opened, drops
                // only what the entry still names at the hash shown (the
                // third review of the signed approvals, finding 1: read
                // with the key this core does not have yet, nothing was
                // ever listed).
                let removed = core.project_removed_as_named(&project).map_err(fail)?;
                let mut dropping = Vec::new();
                if !removed.is_empty() {
                    // Named by the store, which no password checked here,
                    // and some held, approved by nothing: never "approved
                    // before" (the second review, finding 1).
                    let mut listing = String::from(
                        "Named by the trust store, and no longer in the project as named:\n",
                    );
                    for one in &removed {
                        listing.push_str(&format!("  {}\n", one.detail.replace('\n', "\n    ")));
                    }
                    out!("{listing}");
                    if at_terminal {
                        let yes = match taken.as_mut() {
                            Some(taken) => taken.confirm("Take these out of the trust store too?"),
                            None => {
                                out!("Take these out of the trust store too? [y/N] ");
                                crate::approvals::read_yes()
                            }
                        };
                        if yes {
                            dropping = removed;
                        } else {
                            context.say(&format!(
                                "{} named by the trust store and removed from the project were \
                                 left in it, and hold their gates: `{} permissions trust` asks \
                                 again, as does the project's trust question when a session \
                                 opens",
                                removed.len(),
                                context.name
                            ));
                        }
                    }
                }
                if !at_terminal {
                    context.say(&format!(
                        "the project was not trusted: {}",
                        crate::approvals::no_terminal(context.name, "permissions trust")
                    ));
                    return Err(exit::USAGE);
                }
                let key = match crate::approvals::key_at_terminal(
                    &core,
                    taken.as_mut(),
                    &trust_signed(&project.shown, reading.git, &approving, &dropping),
                ) {
                    Ok(key) => key,
                    Err(crate::approvals::NotSigned::Signal(code)) => return Err(code),
                    Err(
                        crate::approvals::NotSigned::Declined
                        | crate::approvals::NotSigned::Interrupted,
                    ) => {
                        context.say("the project was not trusted, and nothing was changed");
                        return Err(exit::USAGE);
                    }
                    Err(crate::approvals::NotSigned::Refused(why)) => {
                        context.say(&format!(
                            "the project was not trusted, and nothing was changed: {why}"
                        ));
                        return Err(exit::USAGE);
                    }
                };
                // The key goes when this arm ends, once it has signed. The
                // rules and settings pinned are the reading shown above.
                let (trusted, dropped) = core
                    .trust_project_dropping(&project, &reading, &approving, &dropping, &key)
                    .map_err(fail)?;
                out!("{}", trusted_text(&project.shown, &trusted));
                if dropped > 0 {
                    out!(
                        "Took out of the trust store what was removed: {}.\n",
                        dropping
                            .iter()
                            .map(|one| format!("`{}`", cineris_base::in_code(&one.name)))
                            .collect::<Vec<_>>()
                            .join(", ")
                    );
                }
                if dropped < dropping.len() {
                    // Listed without the key: what the entry, read with it,
                    // no longer names at the hash shown, or an entry that did
                    // not count, which this trust replaced, carrying what it
                    // named forward as held.
                    context.say(&format!(
                        "{} of what was shown as removed was not taken out of the trust store: \
                         its entry did not name it as shown, read with your key, or did not \
                         count. `{} permissions trust` shows what is left",
                        dropping.len().saturating_sub(dropped),
                        context.name
                    ));
                }
                Ok(exit::COMPLETED)
            }
            PermissionsCommand::Forget => {
                if core.forget_project(&project).map_err(fail)? {
                    out!(
                        "Forgot what you said of {}: the next session there asks again.\n",
                        project.shown
                    );
                } else {
                    out!("Nothing was kept about {}.\n", project.shown);
                }
                Ok(exit::COMPLETED)
            }
            PermissionsCommand::Untrust => {
                if core.untrust_project(&project).map_err(fail)? {
                    out!("{} is not trusted any more.\n", project.shown);
                } else {
                    out!("{} was not trusted.\n", project.shown);
                }
                Ok(exit::COMPLETED)
            }
        }
    })())
}

/// `cineris auth …`
pub(crate) fn auth(command: AuthCommand, name: &'static str) -> Done {
    let context = Context::new(name);
    if let AuthCommand::Login { provider } = &command
        && io::stdin().is_terminal()
        && io::stdout().is_terminal()
    {
        return result(login_at_terminal(&context, provider));
    }
    result((|| {
        // A key chooses the account every later session spends on and sends
        // its conversations to: a session's command may not store one for
        // the person, nor remove theirs (the review of step 28, finding 1,
        // which left this to be decided with `project`). The status only
        // reads.
        match &command {
            AuthCommand::Status => {}
            AuthCommand::Login { .. } => crate::not_under_a_session(name, "auth login")?,
            AuthCommand::Logout { .. } => crate::not_under_a_session(name, "auth logout")?,
        }
        let core = context.core(&Common::default())?;
        match command {
            AuthCommand::Status => {
                let mut out = String::new();
                for provider in core.credentials() {
                    let line = match &provider.status {
                        Ok(status) => {
                            let mut line = match &status.active {
                                Some(source) => format!("key from {source}"),
                                None => "no key".to_owned(),
                            };
                            if status.stored_but_unused {
                                line.push_str("; a stored key is not used");
                            }
                            if let Some(warning) = &status.store_warning {
                                line.push_str(&format!("; {warning}"));
                            }
                            line
                        }
                        Err(error) => format!("unknown: {error}"),
                    };
                    out.push_str(&format!("{}: {line}\n", provider.provider));
                }
                out!("{out}");
                Ok(exit::COMPLETED)
            }
            AuthCommand::Login { provider } => {
                known_provider(&context, &core, &provider)?;
                let stdin = io::stdin();
                // With a terminal on standard output too, the key is read
                // there without echo (`login_at_terminal`).
                if stdin.is_terminal() {
                    context.say(&format!(
                        "give the key on standard input, so that it is not echoed or kept in \
                         the shell's history: `{} auth login {provider} < key-file`",
                        context.name
                    ));
                    return Err(exit::USAGE);
                }
                let mut key = String::new();
                stdin
                    .lock()
                    .take(KEY_LIMIT + 1)
                    .read_to_string(&mut key)
                    .map_err(|error| {
                        context.say(&format!("standard input could not be read: {error}"));
                        exit::USAGE
                    })?;
                if key.len() as u64 > KEY_LIMIT {
                    context.say("standard input holds more than a key: 64 KiB at most");
                    return Err(exit::USAGE);
                }
                let key = key.trim();
                if key.is_empty() {
                    context.say("standard input held no key");
                    return Err(exit::USAGE);
                }
                core.store_credential(&provider, &Secret::new(key))
                    .map_err(|error| {
                        context.say(&error.message);
                        exit::AUTH
                    })?;
                out!("Stored the key of {provider}.\n");
                Ok(exit::COMPLETED)
            }
            AuthCommand::Logout { provider } => {
                known_provider(&context, &core, &provider)?;
                let removed = core.remove_credential(&provider).map_err(|error| {
                    context.say(&error.message);
                    exit::AUTH
                })?;
                if removed {
                    out!("Removed the stored key of {provider}.\n");
                } else {
                    out!("No key of {provider} was stored.\n");
                }
                Ok(exit::COMPLETED)
            }
        }
    })())
}

/// What `permissions trust` says under an extension or a hook the trust
/// store names already at the hash shown. Nothing is checked before the
/// password, so an entry the model wrote reads the same as the person's own
/// (the full review of the signed approvals).
const NAMED_BEFORE: &str = "    The trust store names it at this hash; this is not checked here: \
                            if you do not remember approving it, answer no.\n";

/// What `permissions list` says of an untrusted project whose entry carries
/// a signature, which no password checked here.
const CARRIES: &str = "its trust carries a signature, not checked here: it counts in a session \
                       opened with your approvals password";

/// What trusting a project pins of its rules and turns on of its settings,
/// as `reading` holds them: shown before the password, which signs this.
fn reading_text(reading: &cineris_core::TrustReading) -> String {
    let place = |profile: &Option<String>| {
        profile
            .as_deref()
            .map(|profile| format!("  (profile {profile})"))
            .unwrap_or_default()
    };
    let mut out = String::new();
    if reading.rules.is_empty() {
        out.push_str("It has no permission rules of its own.\n");
    } else {
        out.push_str("Its permission rules, which trusting it pins, as they are now:\n");
        for (profile, rule) in &reading.rules {
            out.push_str(&format!(
                "  {} {} {}{}\n",
                rule.action.as_str(),
                rule.effect.as_str(),
                rule.pattern,
                place(profile)
            ));
        }
    }
    // Git as read, which the password signs, and the trust is refused when
    // it is no longer so at the yes (the second review, finding 2).
    if reading.git {
        out.push_str(
            "It is a git repository: trusting it lets git read the repository's own \
             configuration, which can name programs for git to run.\n",
        );
    }
    if !reading.settings.is_empty() {
        out.push_str(
            "Its settings, which trusting it turns on, as they are now (not pinned: they apply \
             while it is trusted, and a change to them is not asked about):\n",
        );
        for (profile, setting) in &reading.settings {
            out.push_str(&format!(
                "  {} = {}{}\n",
                setting.key,
                setting.value,
                place(profile)
            ));
        }
    }
    out
}

/// What `permissions trust` says once the trust is signed and written: the
/// rules and settings it pinned were shown before the password.
fn trusted_text(shown: &str, trusted: &cineris_core::Trusted) -> String {
    let mut out = format!(
        "{} {shown}{}, with its permission rules and settings as shown above: the rules \
         pinned, and the settings applying while it is trusted, not asked about again when \
         they change.\n",
        if trusted.was_trusted && trusted.git {
            "Approved the permission rules and git of"
        } else if trusted.was_trusted {
            "Approved the permission rules of"
        } else {
            "Trusted"
        },
        if trusted.was_refused {
            ", which you had said never to trust"
        } else {
            ""
        }
    );
    if trusted.git {
        out.push_str(
            "Git may read this repository's own configuration, which can name programs for git \
             to run.\n",
        );
    }
    let names = |names: &[String]| {
        names
            .iter()
            .map(|name| format!("`{name}`"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if !trusted.extensions.is_empty() {
        out.push_str(&format!(
            "Approved its extensions: {}.\n",
            names(&trusted.extensions)
        ));
    }
    if !trusted.hooks.is_empty() {
        out.push_str(&format!("Approved its hooks: {}.\n", names(&trusted.hooks)));
    }
    if !trusted.servers.is_empty() {
        out.push_str(&format!(
            "Approved its MCP servers: {}. Each of their tools is asked about at its first \
             call.\n",
            names(&trusted.servers)
        ));
    }
    out.push_str(&crate::approvals::signed_text(&trusted.summary));
    out
}

/// What the password approves at `permissions trust`, under the prompt's
/// sentence: the project, with the rules shown before it, git where it was
/// shown, what its settings do, the extensions and hooks approved with it,
/// and what the trust store named and was removed that it takes out.
fn trust_signed(
    shown: &str,
    git: bool,
    approving: &cineris_core::Approving,
    removed: &[cineris_core::ProjectRemoved],
) -> Vec<String> {
    let cineris_core::Approving {
        extensions,
        hooks,
        servers,
    } = approving;
    let names = |names: Vec<&str>| {
        names
            .iter()
            .map(|name| format!("`{}`", cineris_base::in_code(name)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    // What is signed, and no more (the second review of the signed
    // approvals, findings 2 and 8): the rules are pinned, git is signed as
    // shown, and the settings are shown but not pinned.
    let mut lines = vec![format!(
        "trusting {shown}, with its permission rules as shown above, pinned"
    )];
    if git {
        lines
            .push("letting git read the repository's own configuration, as shown above".to_owned());
    }
    lines.push(
        "its settings, shown above, apply while it is trusted, and are not asked about again \
         when they change"
            .to_owned(),
    );
    if !extensions.is_empty() {
        lines.push(format!(
            "its extensions {}, as shown",
            names(extensions.iter().map(|one| one.name.as_str()).collect())
        ));
    }
    if !hooks.is_empty() {
        lines.push(format!(
            "its hooks {}, as shown",
            names(hooks.iter().map(|one| one.name.as_str()).collect())
        ));
    }
    if !servers.is_empty() {
        lines.push(format!(
            "its MCP servers {}, each entry as shown",
            names(servers.iter().map(|one| one.name.as_str()).collect())
        ));
    }
    if !removed.is_empty() {
        lines.push(format!(
            "taking {} out of the trust store, named there and removed from the project, as \
             shown",
            names(removed.iter().map(|one| one.name.as_str()).collect())
        ));
    }
    lines
}

/// Why a `NAME=HASH` named for `flag` is refused: a name not shown, or
/// one shown at another hash. `None` when each is one shown.
fn named_not_shown(
    flag: &str,
    named: &[(String, String)],
    shown: &[(String, String)],
) -> Option<String> {
    named.iter().find_map(|(name, hash)| {
        let code = cineris_base::in_code(name);
        match shown.iter().find(|(one, _)| one == name) {
            None => Some(format!("{flag} names `{code}`, which is not one shown")),
            Some((_, shown)) if !hash.trim().eq_ignore_ascii_case(shown) => Some(format!(
                "{flag} names `{code}` with {}, which is not the hash it is shown with ({shown})",
                crate::visible(hash)
            )),
            Some(_) => None,
        }
    })
}

/// `cineris auth login` with a terminal on standard input and output: the
/// key is read there without echo, and never drawn (since step 25).
///
/// **The terminal is taken before the core starts** (since the step 25
/// fixes): until it is, the terminal is in its ordinary mode, echo on, and
/// a key pasted straight after the command would be echoed by the terminal
/// itself, onto the screen and into the scrollback, while the core starts
/// and the credential store is asked where a key goes. What is typed then
/// waits for the key's row. Only the configuration is read before it, for
/// its `[terminal]` settings, which the key's input honours as the
/// interface does (`backspace`, `keyboard`, the paste's), and which the
/// core is then given rather than reading it again. Anything said before
/// the key is read is said once the terminal is put back.
fn login_at_terminal(context: &Context, provider: &str) -> Result<Done, Done> {
    let loaded = cineris_config::load(&LoadOptions::new(
        context.env.clone(),
        cineris_config::UserPinState::NoPin,
    ))
    .map_err(|failure| {
        context.say(&failure.render(&context.env));
        exit::USAGE
    })?;
    let overrides = crate::interactive::overrides(&loaded.settings.terminal);
    let terminal = cineris_tui::secret::KeyTerminal::enter(overrides);
    let core = match context.start_core(&Common::default(), Some(loaded)) {
        Ok(core) => core,
        Err(error) => {
            drop(terminal);
            return Err(context.fail(&error));
        }
    };
    if let Some(said) = unknown_provider(&core, provider) {
        drop(terminal);
        context.say(&said);
        return Err(exit::USAGE);
    }
    let key = read_at_terminal(context, &core, provider, terminal)?;
    core.store_credential(provider, &key).map_err(|error| {
        context.say(&error.message);
        exit::AUTH
    })?;
    out!("Stored the key of {provider}.\n");
    Ok(exit::COMPLETED)
}

/// Reads a key for `provider` on the terminal taken for it, without echo
/// (`cineris_tui::secret::KeyTerminal`): `Esc` or `Ctrl+C` stores nothing,
/// and a signal ends the command with its code.
fn read_at_terminal(
    context: &Context,
    core: &Core,
    provider: &str,
    terminal: io::Result<cineris_tui::secret::KeyTerminal>,
) -> Result<Secret, Done> {
    let (kind, described) = core.credential_store();
    let store = crate::setup::key_store(kind, &described);
    if let cineris_tui::app::setup::KeyStore::Unavailable(why) = &store {
        drop(terminal);
        context.say(&format!("no key can be stored here: {why}"));
        return Err(exit::AUTH);
    }
    let asking = cineris_tui::secret::Asking {
        provider: provider.to_owned(),
        kept: store.kept(),
        ascii_only: store.ascii_only(),
    };
    let read = terminal.and_then(|terminal| terminal.read(&asking));
    if let Some(code) = cineris_tui::app::signalled() {
        cineris_tui::app::signal_ended();
        return Err(code);
    }
    match read {
        Ok(Some(key)) => Ok(key),
        Ok(None) => {
            context.say("no key was stored");
            Err(exit::USAGE)
        }
        Err(error) => {
            context.say(&format!(
                "the terminal could not be used ({error}): give the key on standard input \
                 instead, `{} auth login {provider} < key-file`",
                context.name
            ));
            Err(exit::USAGE)
        }
    }
}

/// Refuses a provider the core does not know: a key stored under a typo
/// would be kept and never used.
fn known_provider(context: &Context, core: &Core, provider: &str) -> Result<(), Done> {
    match unknown_provider(core, provider) {
        None => Ok(()),
        Some(said) => {
            context.say(&said);
            Err(exit::USAGE)
        }
    }
}

/// What is said of a provider the core does not know; `None` for one it
/// knows.
fn unknown_provider(core: &Core, provider: &str) -> Option<String> {
    let known: Vec<String> = core
        .credentials()
        .into_iter()
        .map(|credential| credential.provider)
        .collect();
    (!known.iter().any(|name| name == provider)).then(|| {
        format!(
            "there is no provider `{provider}`. The providers are: {}",
            known.join(", ")
        )
    })
}

#[cfg(test)]
mod tests {
    use cineris_protocol::ids::Timestamp;
    use cineris_protocol::session::SessionSummary;
    use cineris_protocol::usage::{UsageReport, UsageRow, UsageTotals};
    use cineris_protocol::{ModelId, SessionId};

    use super::*;
    use crate::json::tests::parsed;

    /// With no terminal, `permissions trust` approves each extension and
    /// hook named with the hash it is shown with, and nothing named that
    /// is not shown, or is named with another hash: those refuse the trust
    /// whole (the owner's answer to the early review of step 28's third
    /// pull request).
    #[test]
    fn a_projects_extensions_are_named_by_the_hashes_shown() {
        let shown = vec![
            ("probe".to_owned(), "ab12".to_owned()),
            ("lint".to_owned(), "cd34".to_owned()),
        ];
        let named = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
            pairs
                .iter()
                .map(|(name, hash)| ((*name).to_owned(), (*hash).to_owned()))
                .collect()
        };
        assert_eq!(named_not_shown("--extension", &[], &shown), None);
        assert_eq!(
            named_not_shown("--extension", &named(&[("probe", " AB12 ")]), &shown),
            None
        );
        let why = named_not_shown("--extension", &named(&[("probe", "ab13")]), &shown).unwrap();
        assert!(
            why.contains("not the hash it is shown with (ab12)"),
            "{why}"
        );
        let why = named_not_shown("--hook", &named(&[("other", "ab12")]), &shown).unwrap();
        assert!(
            why.contains("--hook names `other`, which is not one shown"),
            "{why}"
        );
        // An MCP server's entry, by the hash of the entry shown (step 30).
        let why = named_not_shown("--mcp-server", &named(&[("lint", "cd35")]), &shown).unwrap();
        assert!(
            why.contains("--mcp-server names `lint` with cd35, which is not the hash"),
            "{why}"
        );
        assert_eq!(
            named_not_shown("--mcp-server", &named(&[("lint", "CD34")]), &shown),
            None
        );
    }

    /// What `permissions trust` says once it is signed: what it trusted,
    /// that its rules and settings are the ones shown before the password,
    /// and what the password signed, a pin kept as held among it (the full
    /// review of the signed approvals).
    #[test]
    fn a_trust_says_what_it_signed() {
        let trusted = cineris_core::Trusted {
            rules: Vec::new(),
            settings: Vec::new(),
            was_trusted: false,
            was_refused: false,
            git: false,
            extensions: vec!["tracker".to_owned()],
            hooks: Vec::new(),
            servers: Vec::new(),
            summary: vec![
                "trust the project at ~/src/app".to_owned(),
                "the hook `lint`, kept as held: it holds its gates".to_owned(),
            ],
        };
        let said = trusted_text("~/src/app", &trusted);
        assert!(
            said.starts_with(
                "Trusted ~/src/app, with its permission rules and settings as shown above: the \
                 rules pinned, and the settings applying while it is trusted, not asked about \
                 again when they change.\n"
            ),
            "{said}"
        );
        assert!(
            said.contains("Approved its extensions: `tracker`.\n"),
            "{said}"
        );
        assert!(
            said.ends_with(
                "What your password signed:\n  trust the project at ~/src/app\n  the hook \
                 `lint`, kept as held: it holds its gates\n"
            ),
            "{said}"
        );
    }

    /// The second review of the signed approvals, findings 2 and 8: the
    /// password's lines name git where it was shown, and say of the
    /// settings only what holds (shown, applying while trusted, not asked
    /// about again), never that they are signed.
    #[test]
    fn the_passwords_lines_say_what_a_trust_signs() {
        let lines = trust_signed("~/src/app", true, &cineris_core::Approving::default(), &[]);
        assert_eq!(
            lines,
            [
                "trusting ~/src/app, with its permission rules as shown above, pinned",
                "letting git read the repository's own configuration, as shown above",
                "its settings, shown above, apply while it is trusted, and are not asked about \
                 again when they change",
            ]
        );
        let lines = trust_signed("~/src/app", false, &cineris_core::Approving::default(), &[]);
        assert!(lines.iter().all(|line| !line.contains("git")), "{lines:?}");
    }

    /// Every hostile name, inside a text that is otherwise plain.
    fn hostile_texts() -> Vec<(String, String)> {
        cineris_testkit::hostile::all()
            .into_iter()
            .map(|name| (name.label, format!("x{}y", name.text)))
            .collect()
    }

    /// `sessions list --json` is JSON, safe at a terminal, whatever a
    /// session's title, workspace or model holds (the follow-ups of step
    /// 23: it printed `\u{202e}`, which is not JSON).
    #[test]
    fn sessions_list_json_is_json_for_every_hostile_name() {
        for (label, text) in hostile_texts() {
            let session = SessionSummary {
                session_id: SessionId::new("s_1"),
                workspace: text.clone(),
                title: Some(text.clone()),
                created_at: Timestamp::new("2026-11-16T10:00:00Z"),
                updated_at: Timestamp::new("2026-11-16T10:00:00Z"),
                parent: None,
                model: Some(ModelId::new(text.clone())),
                turns: 2,
            };
            let back = parsed(&session_lines(&[session.clone(), session], true));
            assert_eq!(back.len(), 2, "{label}");
            for line in back {
                assert_eq!(line["title"], text.as_str(), "{label}");
                assert_eq!(line["workspace"], text.as_str(), "{label}");
                assert_eq!(line["model"], text.as_str(), "{label}");
            }
        }
    }

    /// `usage --json` alike, with a project's label, a model and a zone.
    #[test]
    fn usage_json_is_json_for_every_hostile_name() {
        for (label, text) in hostile_texts() {
            let report = UsageReport {
                range: UsageRange::Month,
                from: None,
                to: None,
                group_by: vec![UsageGroup::Model],
                rows: vec![UsageRow {
                    model: Some(ModelId::new(text.clone())),
                    project_label: Some(text.clone()),
                    ..UsageRow::default()
                }],
                totals: UsageTotals::default(),
                limits: Vec::new(),
                sources: vec![text.clone()],
                recording: true,
                time: None,
                tools: Vec::new(),
                zone: Some(text.clone()),
                notes: vec![text.clone()],
            };
            let back = parsed(&usage_json(&report));
            assert_eq!(back[0]["rows"][0]["model"], text.as_str(), "{label}");
            assert_eq!(
                back[0]["rows"][0]["project_label"],
                text.as_str(),
                "{label}"
            );
            assert_eq!(back[0]["zone"], text.as_str(), "{label}");
            assert_eq!(back[0]["notes"][0], text.as_str(), "{label}");
        }
    }

    /// `stats show --json` alike, with the directory and a file set aside.
    #[test]
    fn stats_json_is_json_for_every_hostile_name() {
        for (label, text) in hostile_texts() {
            let summary = cineris_core::StatsSummary {
                enabled: true,
                dir: Some(text.clone()),
                retention: 12,
                months: vec![text.clone()],
                bytes: 1,
                requests: 2,
                turns: 3,
                tool_calls: 4,
                dropped: 0,
                unreadable: 0,
                aggregates: cineris_core::AggregatesFound::Missing,
                set_aside: vec![text.clone()],
            };
            let back = parsed(&stats_json(&summary));
            assert_eq!(back[0]["dir"], text.as_str(), "{label}");
            assert_eq!(back[0]["set_aside"][0], text.as_str(), "{label}");
            assert_eq!(back[0]["aggregates"], "missing", "{label}");
        }
    }
}
