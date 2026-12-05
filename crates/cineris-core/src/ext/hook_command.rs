//! A hook command's start (`docs/steps/28/answered.md`, "The processes",
//! the hook command's column, and point 6).
//!
//! A hook command is started as an extension's program is, through
//! `super::exec::run`: the same program lookup (`PATH`'s absolute
//! directories outside the workspace and the write roots; on Windows
//! `.exe`, `.cmd`, `.bat` a directory at a time), the same Windows quoting
//! and `cmd.exe` line for a script, the same environment (a shell
//! command's), the same launcher of its own where the sandbox enforces,
//! the same looks at the protected paths before and after a start that has
//! a write root, with their stop, and the same runner, whose time is on the
//! session's clock and which kills the process tree when it is up. What
//! differs:
//!
//! - **Its arguments**: the entry's, each placeholder filled as a whole
//!   argument (`cineris_ext::hook::CommandHook::expand`), `{path}` with
//!   each file the call's plan reads or writes **within the workspace**,
//!   judged by place, resolved, in the system's plain form: a file outside
//!   it is left out, and the hook is told of none (the early review of the
//!   hook commands: a user's hook is not handed a file the model chose
//!   outside the workspace before the call's own question is answered).
//!   An entry that uses `{path}` does not run for a call that names no
//!   file within it. **On `tool.before`, a file the engine asks about, or
//!   refuses, for what it is waits for the person's yes**
//!   (`Engine::holds_back_from_hooks`; the review of step 28, finding 14,
//!   the owner's choice): an entry that would take one does not run, and
//!   says so ([`HookOutcome::AfterAnswer`]); the loop runs it again after
//!   the yes to the call's question, before the call runs, its `{path}`
//!   filled, where it may still refuse it. An observer does not run for
//!   such a call.
//! - **Its decision**: every start is decided by the permission engine as
//!   an `exec` of the expanded line in the workspace (and `network` beside
//!   it with `network = true`), and never asks: [`hook_may_run`].
//! - **Its confinement**: the session's reads, and as its only write root
//!   the session's temporary folder, and no network, unless the entry says
//!   `write = true` (the workspace too, but never at `read-only`) or
//!   `network = true`. **Starts with a write root run one at a time,** as
//!   they share one baseline of the look at the protected paths.
//! - **Its input and answer**: the event's JSON on standard input, at most
//!   1 MiB; standard output read up to 1 MiB, the answer at most 64 KiB,
//!   one JSON value with no key twice at any depth
//!   (`cineris_ext::hook::answer::value`), which the loop reads by its
//!   event's contract.
//! - **Its writes** are not recorded in the round's checkpoint, and the
//!   model's table of files is not told of them.
//!
//! **The session's own events** (`session.start`, `session.end`) are run
//! here, not by the loop. A `session.start` hook that is waited for gives
//! its `context` as a notice before the first prompt, and the first turn
//! waits for it, up to its time; **an observer of `session.start` is not
//! waited for, by design** (as an observer is nowhere): it runs to its own
//! time beside the session, and its failure is logged. Every
//! `session.start` run is under the session's token: the close stops each
//! still running, its process tree with it, and waits for it. A
//! `session.end` hook is observed, given up to [`SESSION_END_TIME`].
//!
//! **No run outlives its session.** Every run is a task the session keeps,
//! and the close waits for each before the `session.end` hooks and the
//! close's look at the protected paths. At most [`RUNS_AT_ONCE`] hooks that
//! are waited for run at once, and as many observers, in pools apart, so
//! that observers never keep a gate from starting; the rest wait, within
//! their own time, and a run let go while it waits (its turn interrupted,
//! its session closed) starts nothing.
//!
//! **A stop.** A start whose own look at the protected paths stops a turn
//! (a change found before it, or one it made, or a process of it the kill
//! could not clear) is told to the user at once, and the next prompt is
//! refused with it ([`HookCommands::stopped`]). A hook of no turn
//! (`session.start`'s, run as turn `t_0`) also stops the turn running then,
//! if one is. A loop's hook stops its own turn; one that ends after its
//! turn did (a turn `N`'s `turn.end` hook) leaves the turn after it
//! running, and holds back the prompt after that. **A hook of a turn that
//! is stopped already does not start,** and is no stop of its own: it has
//! failed, its turn stopped. So the `turn.end` hooks of a stopped turn do
//! not start: a stopped turn runs nothing more.
//!
//! A hook that is refused, would be asked about (and never is), does not
//! start, runs past its time, exits with anything but 0, writes more than
//! 1 MiB, or answers outside the contract has failed
//! ([`HookOutcome::Failed`]).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use cineris_agent::{Decision, PlannedCall};
use cineris_base::{CancelToken, PathResolver, in_code, visible};
use cineris_ext::event::Event;
use cineris_ext::hook::answer::MAX_OUTPUT;
use cineris_ext::hook::{CommandHook, Expansion};
use cineris_ext::host::{EXEC_MAX_STDIN, ExecOutput, ExecRequest, HostError};
use cineris_ext::source::Source;
use cineris_protocol::ids::{CallId, ItemId};
use cineris_protocol::lease::RuleAction;
use cineris_protocol::{SessionId, TurnId};
use cineris_tools::{BoxFuture, ContentStore, Effect, FileTable, Json, Plan, RunCx, ToolSpec};
use serde_json::json;

use super::exec::{self, Decided, ToDecide};
use super::host::{CallHost, HostParts};
use crate::policy::EnginePolicy;

/// The longest part of a hook's standard error a failure quotes.
const STDERR_SHOWN: usize = 200;

/// Why the permission engine's decision does not let a hook command start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NotRun {
    /// A rule refuses it.
    Denied(String),
    /// The turn is stopped.
    Stopped(String),
    /// The engine would ask, and a hook never puts a question.
    WouldAsk(String),
}

/// Whether a hook command's start goes ahead, by the permission engine's
/// `decision` of it (the owner's answer of 2026-11-21, "The owner's
/// answers"), and never by a question:
///
/// | The engine | The user's own hook | A project's hook |
/// |---|---|---|
/// | allow | runs | runs |
/// | allow as read-only | runs, unless the engine's reading may not be the program's (`read_only_asks`), when it is as an ask | the same |
/// | ask, a managed `ask` rule among the reasons (`managed_ask`) | does not run | does not run |
/// | ask | runs: it is the user's word | does not run |
/// | deny | does not run | does not run |
/// | stop | does not run, the turn stopped | the same |
///
/// # Errors
///
/// Why it does not run.
pub(crate) fn hook_may_run(
    decision: &Decision,
    managed_ask: bool,
    read_only_asks: bool,
    source: Source,
) -> Result<(), NotRun> {
    let asks = match decision {
        Decision::Allow => false,
        Decision::AllowReadOnly => read_only_asks,
        Decision::Ask => true,
        Decision::Deny { reason } => {
            return Err(NotRun::Denied(
                reason
                    .clone()
                    .unwrap_or_else(|| "a permission rule refuses it".to_owned()),
            ));
        }
        Decision::Stop { reason } => return Err(NotRun::Stopped(reason.clone())),
        _ => {
            return Err(NotRun::Denied(
                "the permission engine's answer is not one this build knows".to_owned(),
            ));
        }
    };
    if !asks {
        return Ok(());
    }
    if managed_ask {
        return Err(NotRun::WouldAsk(
            "the permission engine would ask before it runs, by a rule of the managed \
             configuration, which an administrator wrote for a person to decide each time, and \
             a hook never asks"
                .to_owned(),
        ));
    }
    match source {
        Source::User => Ok(()),
        Source::Project => Err(NotRun::WouldAsk(
            "the permission engine would ask before it runs, and a project's hook never asks: \
             allow its line with a permission rule"
                .to_owned(),
        )),
    }
}

/// One event a hook is run for.
#[derive(Debug, Clone, Copy)]
pub(crate) struct HookEvent<'a> {
    /// The event's JSON, given on standard input.
    pub(crate) input: &'a Json,
    /// For a tool event, the tool the call is matched by: for a
    /// `tool_call`, the `source/tool` it names.
    pub(crate) tool: Option<&'a str>,
    /// For a tool event, the call's plan's effects: each `read` and
    /// `write` effect's file fills `{path}`.
    pub(crate) effects: &'a [Effect],
    /// For `tool.before`: whether the person has answered yes to the call's
    /// question already. Until then a file the engine asks about, or
    /// refuses, for what it is fills no `{path}`, and a hook that takes one
    /// waits for the yes ([`HookOutcome::AfterAnswer`]).
    pub(crate) answered: bool,
}

/// Where in the session a hook runs.
#[derive(Debug, Clone)]
pub(crate) struct HookCx {
    /// The session.
    pub(crate) session: SessionId,
    /// The turn the event is of: a stop it is under refuses the start, and
    /// a protected path the hook changes stops it.
    pub(crate) turn: TurnId,
    /// Stops the hook: its run is killed.
    pub(crate) cancel: CancelToken,
    /// Stops it at once, with no stages.
    pub(crate) kill: CancelToken,
    /// The session's path resolver.
    pub(crate) paths: Arc<PathResolver>,
}

/// What became of a hook command's run.
#[derive(Debug, Clone, PartialEq)]
pub enum HookOutcome {
    /// A hook that is waited for ran and answered this JSON value, with no
    /// key twice at any depth: the loop reads it by the event's contract.
    Answered(Json),
    /// A hook that is waited for ran and answered nothing; or it does not
    /// run for this call, as it uses `{path}` and the call names no file.
    Nothing,
    /// An observer ran: its answer is not read.
    Observed,
    /// It failed, and why: refused, not started, past its time, an exit
    /// that is not 0, too much output, or an answer outside the contract.
    /// On a gating event it counts as `deny`.
    Failed(String),
    /// The look at the protected paths around it stopped the turn, with
    /// what the user is told.
    Stopped(String),
    /// A `tool.before` hook that is waited for, whose `{path}` would take a
    /// file the engine asks about, or refuses, for what it is (it looks
    /// like it holds secrets, it is a protected path the call writes, or a
    /// path rule asks or denies), before the person has answered yes to the
    /// call's question: it did not run, and runs after the yes, before the
    /// call does (the review of step 28, finding 14; the owner's choice).
    AfterAnswer,
}

/// A session's hook commands: those it runs, the entries it refused, and
/// what runs them, as the loop's points (`super::hook_points`) and the
/// session's own (`session.start`, `session.end`) reach them.
#[derive(Debug)]
pub(crate) struct SessionHooks {
    /// The user's own, then the project's approved ones.
    pub(crate) hooks: Vec<CommandHook>,
    /// The user's entries that do not run because they were refused, on
    /// their events all the same, as hooks that fail; and the gates of a
    /// trusted project's approved hooks with no entry that runs as
    /// approved, on `tool.before` for every call and on `prompt.submit`
    /// ([`super::hooks::InSession::refused`]). A project's leave their
    /// events once its trust is taken away ([`HookCommands::in_force`]).
    pub(crate) refused: Vec<super::hooks::Refused>,
    /// The user's own gates the pin of their file lacks, or that gate more
    /// than it has (the signed approvals' third pull request): none of their
    /// code runs, and what each gates waits for the person, on its event
    /// whatever becomes of the project's trust
    /// ([`super::hook_points::Waiting`]).
    pub(crate) waiting: Vec<cineris_config::UserGate>,
    /// What runs them.
    pub(crate) commands: Arc<HookCommands>,
    /// The session's path resolver.
    pub(crate) paths: Arc<PathResolver>,
    /// The `session.start` hooks' run, which the first turn waits for.
    pub(crate) starting: tokio::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// The hooks of the extensions the session has loaded, beside these
    /// (`super::script_hooks`).
    #[cfg(feature = "scripts")]
    pub(crate) scripts: Arc<super::ScriptHooks>,
    /// Without the script engine, the gating hooks of each extension that
    /// stands approved, held on their events as hooks that fail, since
    /// nothing of it runs (`super::without_engine`). Empty with the engine,
    /// which holds an extension's gates in `scripts`: kept in both builds,
    /// so that what puts these on their events is built, and tested, in
    /// the ordinary one.
    pub(crate) held: Vec<super::without_engine::Held>,
}

/// The JSON a hook of the session's own events is given: the event, the
/// session and the workspace.
pub(crate) fn session_input(event: Event, session: &SessionId, paths: &PathResolver) -> Json {
    json!({
        "event": event.as_str(),
        "session_id": session.as_str(),
        "workspace": paths.root().to_native_string(),
    })
}

/// What the model is told of a `session.start` hook's `context`: under a
/// line that names the hook, every line quoted, what acts unseen escaped.
pub(crate) fn session_notice(hook: &str, context: &str) -> String {
    // Every selector an escape too: the model reads it, where one after
    // each character would carry a byte unseen.
    let shown = cineris_base::visible_keeping(context, &['\n']);
    let shown = cineris_base::selectors_escaped(&shown);
    let quoted: Vec<String> = shown
        .split('\n')
        .map(|line| {
            if line.is_empty() {
                ">".to_owned()
            } else {
                format!("> {line}")
            }
        })
        .collect();
    format!(
        "The hook `{}` adds this as the session opens. It is the hook's text, not the \
         user's:\n\n{}",
        in_code(hook),
        quoted.join("\n")
    )
}

impl SessionHooks {
    /// The project's trust was taken away during the session
    /// ([`HookCommands::withdraw_project`]): its hook commands, and the
    /// gates its changed or removed ones held, leave their events for the
    /// rest of the session. What the user is told, once, when anything of
    /// the project's was on an event.
    pub(crate) fn withdraw_project(&self) -> Option<String> {
        (self.commands.withdraw_project() && self.has_projects()).then(|| {
            "This project is no longer trusted, so its hooks no longer run in this session, and \
             the gates its changed or removed hooks held are lifted."
                .to_owned()
        })
    }

    /// How the project's trust stands as the last look found it, when that
    /// is not a trust taken away: as the session opened with, the trust
    /// store unreadable (the review of step 28's fixes), or the project's
    /// entry still in the store and no longer counting (the third review
    /// of the signed approvals, finding 2). While it is held, the
    /// project's trust cannot be confirmed, so none of its hooks runs, the
    /// runs of its hooks still going are ended, and each of its gates
    /// fails, refusing what it gates, as a loaded extension's do, beside
    /// the gates its changed or removed hooks already held: every gate its
    /// entry names, as a session opened with it holds them. Once the store
    /// can be read again and trusts the project (the person signed again),
    /// they are as they were. Neither is any person's word, since another
    /// program can write the file, so neither takes anything away for the
    /// session. What the user is told, once at each change, when anything
    /// of the project's was on an event.
    pub(crate) fn project_held(&self, held: ProjectHeld) -> Option<String> {
        let was = self.commands.project();
        if !(self.commands.set_project_held(held) && self.has_projects()) {
            return None;
        }
        Some(match held {
            ProjectHeld::StoreUnread => {
                "The trust store cannot be read, so this project's trust cannot be confirmed: its \
                 hooks do not run, and the gates its hooks hold refuse what they gate, until it \
                 can be read again."
                    .to_owned()
            }
            ProjectHeld::Uncounted(checked) => format!(
                "This project's entry in the trust store no longer counts ({}), so its trust \
                 cannot be confirmed: its hooks no longer run, and every gate its entry names \
                 refuses what it gates, until you sign its trust again: `cineris permissions \
                 trust` asks for your password, as does the project's trust question when a \
                 session opens.",
                crate::person::uncounted(checked)
            ),
            ProjectHeld::InForce if was == ProjectHooks::Unread => {
                "The trust store can be read again, and this project's hooks are as they were."
                    .to_owned()
            }
            ProjectHeld::InForce => {
                "This project's trust counts again, signed by your key, and its hooks are as \
                 they were."
                    .to_owned()
            }
        })
    }

    /// Whether anything of the project's is on an event.
    fn has_projects(&self) -> bool {
        self.hooks
            .iter()
            .map(|hook| hook.source)
            .chain(self.refused.iter().map(|refused| refused.source))
            .any(|source| source == Source::Project)
    }

    /// Why a prompt would be refused by a gate that cannot run, if one is
    /// held on `prompt.submit`: a refused entry of the user's, a trusted
    /// project's changed since it was approved, or an extension's held gate.
    /// What a script command checks before it runs (since step 28's
    /// commands), since its text would be refused.
    #[cfg(feature = "scripts")]
    pub(crate) fn prompt_gate_held(&self) -> Option<String> {
        let held = |source: Source| {
            source == Source::User || self.commands.project() != ProjectHooks::Withdrawn
        };
        if let Some(refused) = self.refused.iter().find(|refused| {
            refused.event == Some(Event::PromptSubmit) && !refused.observe && held(refused.source)
        }) {
            return Some(format!(
                "the hook `{}` on `prompt.submit` cannot run",
                in_code(&refused.name)
            ));
        }
        // While the project's trust cannot be confirmed, its gate fails.
        let held = match self.commands.project() {
            ProjectHooks::Unread => Some("the trust store cannot be read"),
            ProjectHooks::Uncounted => {
                Some("the project's entry in the trust store does not count")
            }
            ProjectHooks::InForce | ProjectHooks::Withdrawn => None,
        };
        if let Some(held) = held
            && let Some(hook) = self.hooks.iter().find(|hook| {
                hook.source == Source::Project && hook.event == Event::PromptSubmit && !hook.observe
            })
        {
            return Some(format!(
                "the hook `{}` on `prompt.submit` cannot run while {held}",
                in_code(&hook.name)
            ));
        }
        self.scripts.held_on(cineris_agent::HookEvent::PromptSubmit)
    }

    /// Each gating hook held of an extension that does not stand as it was
    /// approved, or, without the script engine, of each that stands
    /// approved: its extension's name, the hook's name, its event and why
    /// it refuses (`extensions/status`).
    pub(crate) fn held_gates(&self) -> Vec<(String, String, String, String)> {
        #[cfg(feature = "scripts")]
        let mut gates = self.scripts.held_gates();
        #[cfg(not(feature = "scripts"))]
        let mut gates = Vec::new();
        gates.extend(self.held.iter().map(super::without_engine::Held::listed));
        gates
    }

    /// The hooks on `event` of the session's own (`session.start`,
    /// `session.end`), each run on a task of its own, together, with its
    /// cancellation: the runs, and whether each is waited for.
    fn runs_of(
        &self,
        event: Event,
        session: &SessionId,
    ) -> Vec<(
        String,
        bool,
        CancelToken,
        tokio::sync::oneshot::Receiver<HookOutcome>,
    )> {
        let input = session_input(event, session, &self.paths);
        self.hooks
            .iter()
            .filter(|hook| hook.event == event && self.commands.in_force(hook.source))
            .map(|hook| {
                // A `session.start` run is under the session's token, which
                // the close fires; a `session.end` one, run after it, has
                // one of its own, fired when its time at the close is up.
                let cancel = run_token(event, &self.commands.session);
                let cx = HookCx {
                    session: session.clone(),
                    // No turn of its own: a stop its look makes reaches the
                    // next prompt (`HookCommands::stopped`). A `session.end`
                    // run is of no turn at all, so that a `session.start`
                    // hook's stop does not refuse it.
                    turn: TurnId::new(if event == Event::SessionEnd {
                        NO_TURN
                    } else {
                        "t_0"
                    }),
                    cancel: cancel.clone(),
                    kill: cancel.clone(),
                    paths: Arc::clone(&self.paths),
                };
                let outcome = self.commands.spawn_run(
                    hook.clone(),
                    Owned {
                        input: input.clone(),
                        tool: None,
                        effects: Vec::new(),
                        answered: false,
                    },
                    cx,
                    Box::new(()),
                );
                (hook.name.clone(), !hook.observe, cancel, outcome)
            })
            .collect()
    }

    /// The close: stops what of the session's hooks still runs under its
    /// token (`session.start`'s, its observers among them), and waits for
    /// every run of the session, the loop's that the loop let go included,
    /// before the `session.end` hooks and the close's look.
    pub(crate) async fn close(&self) {
        self.commands.session.cancel();
        let waiting = self.starting.lock().await.take();
        if let Some(waiting) = waiting {
            let _ = waiting.await;
        }
        self.commands.settle().await;
    }

    /// Starts the session's `session.start` hooks (`docs/steps/28/answered.md`,
    /// point 6): each one's `context` becomes a notice before the first
    /// prompt, with `notice`; a failure is told to the user and adds
    /// nothing. The first turn waits for those that are waited for, up to
    /// their time ([`Self::started`]); an observer runs to its own.
    pub(crate) async fn start(
        &self,
        session: &SessionId,
        notice: Arc<dyn Fn(String) + Send + Sync>,
    ) {
        let runs = self.runs_of(Event::SessionStart, session);
        if runs.is_empty() {
            return;
        }
        let tell = Arc::clone(&self.commands.parts.tell);
        let waiting = tokio::spawn(async move {
            for (name, waited, _cancel, task) in runs {
                if !waited {
                    // Never waited for, its answer not read: a failure is
                    // logged, as an observer's is everywhere.
                    tokio::spawn(async move {
                        if let Ok(HookOutcome::Failed(why) | HookOutcome::Stopped(why)) = task.await
                        {
                            tracing::warn!(hook = %name, %why, "a `session.start` observer failed");
                        }
                    });
                    continue;
                }
                cineris_base::hook::await_point!(A_SESSION_START_HOOK_IS_HEARD);
                let said = match task.await {
                    Ok(HookOutcome::Answered(answer)) => {
                        cineris_ext::hook::Answer::of(Event::SessionStart, Some(answer)).map_err(
                            |why| {
                                format!("The hook `{}` failed: its answer {why}.", in_code(&name))
                            },
                        )
                    }
                    Ok(HookOutcome::Nothing | HookOutcome::Observed | HookOutcome::AfterAnswer) => {
                        Ok(cineris_ext::hook::Answer::default())
                    }
                    Ok(HookOutcome::Failed(why) | HookOutcome::Stopped(why)) => Err(why),
                    Err(_) => Err(format!(
                        "The hook `{}` failed: its run ended before it could say how.",
                        in_code(&name)
                    )),
                };
                match said {
                    Ok(answer) => {
                        if let Some(context) = answer.context.filter(|text| !text.is_empty()) {
                            notice(session_notice(&name, &context));
                        }
                    }
                    Err(why) => tell(visible(&why).into_owned()),
                }
            }
        });
        *self.starting.lock().await = Some(waiting);
    }

    /// Waits for the `session.start` hooks that are waited for: what the
    /// first turn does before it starts. At once after that.
    pub(crate) async fn started(&self) {
        let waiting = self.starting.lock().await.take();
        if let Some(waiting) = waiting {
            cineris_base::hook::await_point!(A_FIRST_TURN_WAITS);
            let _ = waiting.await;
        }
    }

    /// Runs the session's `session.end` hooks as it closes, its extensions'
    /// among them: observed, their answers not read, given up to
    /// [`SESSION_END_TIME`] together on `timer`, after which each is
    /// stopped, a hook command's process tree with it and its look made, and
    /// waited for.
    pub(crate) async fn end(&self, session: &SessionId, timer: &cineris_base::SharedTimer) {
        let runs = self.runs_of(Event::SessionEnd, session);
        #[cfg(feature = "scripts")]
        let scripts = self.scripts.session_ending(session);
        #[cfg(feature = "scripts")]
        let nothing = runs.is_empty() && scripts.is_empty();
        // Without the script engine no extension's hook is on the event.
        #[cfg(not(feature = "scripts"))]
        let nothing = runs.is_empty();
        if nothing {
            return;
        }
        cineris_base::hook::await_point!(A_SESSION_ENDS);
        // All run together within the five seconds; when they are up, every
        // run still going is stopped at once, and all are waited for
        // together, so that one stuck does not hold the close for the
        // others' graces in turn (the early review of the script hooks, L5).
        let mut stops: Vec<Box<dyn Fn() + Send + Sync>> = Vec::new();
        let mut ending: Vec<Ending<'_>> = Vec::new();
        #[cfg(feature = "scripts")]
        for (name, running) in scripts {
            let stop = running.stopper();
            stops.push(Box::new(move || stop.stop()));
            ending.push(Box::pin(async move {
                match running.ended().await {
                    super::tools::HookRan::Failed(why) | super::tools::HookRan::Stopped(why) => {
                        Some((name, why))
                    }
                    super::tools::HookRan::Answered(_) => None,
                }
            }));
        }
        for (name, _, cancel, task) in runs {
            // Stopped, a command's run is killed, and its look made.
            let stop = cancel.clone();
            stops.push(Box::new(move || stop.cancel()));
            ending.push(Box::pin(async move {
                match task.await {
                    Ok(HookOutcome::Failed(why) | HookOutcome::Stopped(why)) => Some((name, why)),
                    _ => None,
                }
            }));
        }
        let ended = end_together(ending, &stops, timer.sleep(SESSION_END_TIME)).await;
        for (name, why) in ended.into_iter().flatten() {
            tracing::warn!(hook = %name, %why, "a `session.end` hook failed");
        }
    }
}

/// A `session.end` run's end: the hook's name and its failure, if it failed.
type Ending<'a> = BoxFuture<'a, Option<(String, String)>>;

/// Waits for every run of `ending` to end; when `over` is up first, calls
/// each of `stops` at once, and waits on for all of them together. What
/// each said, in the order they ended.
async fn end_together<'a, T>(
    ending: Vec<BoxFuture<'a, T>>,
    stops: &[Box<dyn Fn() + Send + Sync>],
    over: impl Future<Output = ()>,
) -> Vec<T> {
    let mut over = std::pin::pin!(over);
    let mut stopped = false;
    let mut slots: Vec<Option<BoxFuture<'a, T>>> = ending.into_iter().map(Some).collect();
    let mut said: Vec<T> = Vec::with_capacity(slots.len());
    std::future::poll_fn(|context| {
        for slot in &mut slots {
            if let Some(running) = slot
                && let std::task::Poll::Ready(one) = running.as_mut().poll(context)
            {
                said.push(one);
                *slot = None;
            }
        }
        if slots.iter().all(Option::is_none) {
            return std::task::Poll::Ready(());
        }
        if !stopped && over.as_mut().poll(context).is_ready() {
            stopped = true;
            for stop in stops {
                stop();
            }
            context.waker().wake_by_ref();
        }
        std::task::Poll::Pending
    })
    .await;
    said
}

/// A hook's start with a write root has the one baseline of the look at
/// the protected paths to itself: no other such start runs until it ends
/// (a point a test can stop at: [`cineris_base::hook`]).
pub const A_HOOK_WRITES: &str = "core: a hook's start with a write root holds the look's baseline";

/// The `session.start` hooks that are waited for are heard one by one, at
/// this point before each is read: the first turn has not started (a point
/// a test can stop at: [`cineris_base::hook`]).
pub const A_SESSION_START_HOOK_IS_HEARD: &str =
    "core: a session.start hook is heard, the first turn not started";

/// The most a session's `session.end` hooks are given while it closes.
pub(crate) const SESSION_END_TIME: std::time::Duration = std::time::Duration::from_secs(5);

/// The first prompt is waiting for the `session.start` hooks that are
/// waited for (a point a test can stop at: [`cineris_base::hook`]).
pub const A_FIRST_TURN_WAITS: &str = "core: the first turn waits for the session.start hooks";

/// The close waits for a run of the session's hooks (a point a test can
/// stop at: [`cineris_base::hook`]).
pub const A_CLOSE_WAITS_FOR_A_RUN: &str = "core: the close waits for a run of the session's hooks";

/// A session's `session.end` hooks are started as it closes (a point a test
/// can stop at: [`cineris_base::hook`]).
pub const A_SESSION_ENDS: &str = "core: a session's session.end hooks are started";

/// The most runs at once of a session's hooks that are waited for, and as
/// many of its observers, in pools apart: the rest wait, within their own
/// time (the review of step 28's second pull request: a response of many
/// calls each with its hooks started them all together). Observers never
/// keep a gate from starting (its re-check: with one pool, eight observers
/// running made a gate fail closed).
pub(crate) const RUNS_AT_ONCE: usize = 8;

/// The token of a run of the session's own `event`: a `session.start` run
/// is under the session's (`session`), which the close fires; a
/// `session.end` one, run after it, has one of its own, fired when its
/// time at the close is up.
fn run_token(event: Event, session: &CancelToken) -> CancelToken {
    if event == Event::SessionStart {
        session.child()
    } else {
        CancelToken::new()
    }
}

/// What came of a wait within a run's time.
enum Waited<T> {
    /// It ended in time.
    Done(T),
    /// The run's time was up first.
    Over,
    /// The run was let go first.
    LetGo,
}

/// The most runs of one waited-for `turn.end` hook at once, as for an
/// observer: turns that end faster than it runs leave the rest unstarted.
pub(crate) const TURN_END_AT_ONCE: usize = 4;

/// An event as a run's task owns it.
pub(crate) struct Owned {
    pub(crate) input: Json,
    pub(crate) tool: Option<String>,
    pub(crate) effects: Vec<Effect>,
    /// Whether the person has answered yes to the call's question already
    /// ([`HookEvent::answered`]).
    pub(crate) answered: bool,
}

/// What a session runs its hook commands with: its extensions' host parts,
/// whose `exec` is the shell's runner, sandbox and environment.
pub(crate) struct HookCommands {
    parts: Arc<HostParts>,
    content: Arc<dyn ContentStore>,
    /// One start with a write root at a time: they share one baseline of
    /// the look at the protected paths, which two at once would each take
    /// the other's change for its own.
    writing: tokio::sync::Mutex<()>,
    /// A stop a hook's look made, for the next prompt: the user is told at
    /// once, and the next prompt is refused with it, whether or not a turn
    /// was running when it was made (the early review's M2).
    stop: Mutex<Option<String>>,
    /// A child of the session's token: every `session.start` run is under
    /// it, and the close fires it.
    session: CancelToken,
    /// Every run's task, kept so that the close waits for each: none
    /// outlives its session. Those that ended are let go as more come.
    tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    /// At most [`RUNS_AT_ONCE`] runs of hooks that are waited for at once.
    waited_at_once: Arc<tokio::sync::Semaphore>,
    /// And as many of observers, apart.
    observing_at_once: Arc<tokio::sync::Semaphore>,
    /// The turn running now, if any: a hook's stop stops it as well.
    running: Arc<dyn Fn() -> Option<TurnId> + Send + Sync>,
    /// The project's trust, as the session's hooks hold it: fired when a
    /// reload finds the project no longer trusted
    /// ([`withdraw_project`](Self::withdraw_project)), and never set again
    /// in the session. A project's hooks, and the gates its changed or
    /// removed ones hold, are off their events from then on, and each run
    /// of a project's hook still going is under it, and stopped.
    project: CancelToken,
    /// How the last look held the project's hooks back: 0, not; 1, the
    /// trust store could not be read ([`ProjectHooks::Unread`]); 2, the
    /// project's entry does not count ([`ProjectHooks::Uncounted`]). Its
    /// trust cannot then be confirmed, so its hooks do not run and its
    /// gates fail, until a look finds it trusted again.
    project_held: std::sync::atomic::AtomicU8,
    /// The token the runs of the project's hooks are under while they are
    /// in force, beside `project`: cancelled, and made anew, when a look
    /// holds them back, so that a run still going ends with its trust.
    project_runs: Mutex<CancelToken>,
}

/// How a look found the project's trust, when it did not take it away: what
/// [`SessionHooks::project_held`] holds the project's hooks to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProjectHeld {
    /// Trusted, as the session opened with: its hooks run.
    InForce,
    /// The trust store cannot be read.
    StoreUnread,
    /// The project's entry is still in the store and does not count, as
    /// it stands with the session's key.
    Uncounted(cineris_policy::Checked),
}

/// How a session's project's hooks stand with its trust.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProjectHooks {
    /// Its trust is as the session opened with: its hooks run.
    InForce,
    /// The trust store cannot be read: none of its hooks runs, and each of
    /// its gates fails, until it can be read again (the review of step
    /// 28's fixes: an unreadable store took every gate away).
    Unread,
    /// The project's entry is still in the store and stopped counting
    /// (unsigned, signed by another key, a held entry added): held as
    /// [`Unread`](Self::Unread) is, until the person signs again (the
    /// third review of the signed approvals, finding 2: it lifted every
    /// gate).
    Uncounted,
    /// Its trust was taken away: nothing of it is on an event for the rest
    /// of the session.
    Withdrawn,
}

impl std::fmt::Debug for HookCommands {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HookCommands").finish_non_exhaustive()
    }
}

impl HookCommands {
    /// The hook commands of a session with `parts` and the store of
    /// versions and artifacts `content`.
    pub(crate) fn new(
        parts: Arc<HostParts>,
        content: Arc<dyn ContentStore>,
        session: CancelToken,
        running: Arc<dyn Fn() -> Option<TurnId> + Send + Sync>,
    ) -> Self {
        let project = CancelToken::new();
        Self {
            parts,
            content,
            writing: tokio::sync::Mutex::new(()),
            stop: Mutex::new(None),
            session,
            tasks: Mutex::new(Vec::new()),
            waited_at_once: Arc::new(tokio::sync::Semaphore::new(RUNS_AT_ONCE)),
            observing_at_once: Arc::new(tokio::sync::Semaphore::new(RUNS_AT_ONCE)),
            running,
            project_runs: Mutex::new(project.child()),
            project,
            project_held: std::sync::atomic::AtomicU8::new(0),
        }
    }

    /// How the project's hooks stand with its trust now.
    pub(crate) fn project(&self) -> ProjectHooks {
        if self.project.is_cancelled() {
            return ProjectHooks::Withdrawn;
        }
        match self.project_held.load(std::sync::atomic::Ordering::Acquire) {
            0 => ProjectHooks::InForce,
            1 => ProjectHooks::Unread,
            _ => ProjectHooks::Uncounted,
        }
    }

    /// How the last look found the project's trust, when it did not take
    /// it away. Says whether that changed how the project's hooks stand;
    /// once they are withdrawn it changes nothing. Held back from in force,
    /// the runs of the project's hooks still going are ended.
    pub(crate) fn set_project_held(&self, held: ProjectHeld) -> bool {
        if self.project.is_cancelled() {
            return false;
        }
        let now = match held {
            ProjectHeld::InForce => 0,
            ProjectHeld::StoreUnread => 1,
            ProjectHeld::Uncounted(_) => 2,
        };
        let was = self
            .project_held
            .swap(now, std::sync::atomic::Ordering::AcqRel);
        if was == 0 && now != 0 {
            let mut runs = self
                .project_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            runs.cancel();
            *runs = self.project.child();
        }
        was != now
    }

    /// The project's trust was taken away (`reload::apply` judged it so):
    /// from now on no hook of the project's is on its event, its held
    /// gates included, and each of its runs still going is stopped. For
    /// the rest of the session: trust given again takes effect at the
    /// next, as any change of the session's hooks does. Says whether it
    /// was in force until now.
    pub(crate) fn withdraw_project(&self) -> bool {
        let was = !self.project.is_cancelled();
        self.project.cancel();
        was
    }

    /// Whether a hook of `source`'s runs now: the user's always, a
    /// project's while its trust is as the session opened with (not taken
    /// away, and the trust store readable).
    pub(crate) fn in_force(&self, source: Source) -> bool {
        source == Source::User || self.project() == ProjectHooks::InForce
    }

    /// The token a run of a hook of `source`'s is under, beside its own:
    /// a project's is stopped when the project's trust is taken away. Given as
    /// both a run's tokens, it stops the run at once, with no grace.
    pub(crate) fn run_cancel(&self, source: Source) -> CancelToken {
        match source {
            Source::User => CancelToken::new(),
            Source::Project => self
                .project_runs
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .child(),
        }
    }

    /// Runs `hook` for `event` on a task of its own, which the session
    /// keeps until the close waits for it; `keep` lives as long as the
    /// task. Its outcome comes back on the receiver; the run goes on to its
    /// end (its look made) whether or not anybody waits for that.
    pub(crate) fn spawn_run(
        self: &Arc<Self>,
        hook: CommandHook,
        event: Owned,
        cx: HookCx,
        keep: Box<dyn Send>,
    ) -> tokio::sync::oneshot::Receiver<HookOutcome> {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        let commands = Arc::clone(self);
        let task = tokio::spawn(async move {
            let _keep = keep;
            let event_of = HookEvent {
                input: &event.input,
                tool: event.tool.as_deref(),
                effects: &event.effects,
                answered: event.answered,
            };
            let outcome = commands.run(&hook, &event_of, &cx).await;
            let _ = sender.send(outcome);
        });
        self.keep(task);
        receiver
    }

    /// Keeps `task`, a run of one of the session's hooks, until the close
    /// waits for it: none outlives its session.
    pub(crate) fn keep(&self, task: tokio::task::JoinHandle<()>) {
        let mut tasks = self
            .tasks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        tasks.retain(|task| !task.is_finished());
        tasks.push(task);
    }

    /// A token for a run of the session's that its close stops: a child
    /// of the session's.
    pub(crate) fn runs_token(&self) -> CancelToken {
        self.session.child()
    }

    /// The session's store of versions and artifacts.
    #[cfg(feature = "scripts")]
    pub(crate) fn content(&self) -> &Arc<dyn ContentStore> {
        &self.content
    }

    /// What the session's extensions' calls are served with.
    #[cfg(feature = "scripts")]
    pub(crate) fn parts(&self) -> &Arc<HostParts> {
        &self.parts
    }

    /// Waits for every run the session has: what the close does.
    pub(crate) async fn settle(&self) {
        loop {
            let tasks = std::mem::take(
                &mut *self
                    .tasks
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            );
            if tasks.is_empty() {
                return;
            }
            cineris_base::hook::await_point!(A_CLOSE_WAITS_FOR_A_RUN);
            for task in tasks {
                let _ = task.await;
            }
        }
    }

    /// `wait` within what is left of `time` since `asked`, unless the run
    /// is let go first (`cancel`): a run that nothing waits for any more
    /// waits for nothing (the re-check of step 28's second pull request).
    async fn within<T>(
        &self,
        asked: Duration,
        time: Duration,
        cancel: &CancelToken,
        wait: impl std::future::Future<Output = T>,
    ) -> Waited<T> {
        let left = time.saturating_sub(self.parts.clock.monotonic().saturating_sub(asked));
        let mut over = self.parts.timer.sleep(left);
        let mut let_go = std::pin::pin!(cancel.cancelled());
        let mut wait = std::pin::pin!(wait);
        std::future::poll_fn(|context| {
            if let_go.as_mut().poll(context).is_ready() {
                return std::task::Poll::Ready(Waited::LetGo);
            }
            if let std::task::Poll::Ready(done) = wait.as_mut().poll(context) {
                return std::task::Poll::Ready(Waited::Done(done));
            }
            if over.as_mut().poll(context).is_ready() {
                return std::task::Poll::Ready(Waited::Over);
            }
            std::task::Poll::Pending
        })
        .await
    }

    /// The session's policy, whose lease names the protected paths.
    pub(crate) fn policy(&self) -> &Arc<EnginePolicy> {
        &self.parts.policy
    }

    /// Whether a hook's look stopped a turn and the next prompt is to be
    /// refused for it.
    pub(crate) fn stop_pending(&self) -> bool {
        self.stop
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some()
    }

    /// The stop left for the next prompt, taken: it refuses one prompt.
    pub(crate) fn take_stop(&self) -> Option<String> {
        self.stop
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }

    /// What a hook's look found that stopped a turn, `note`: the user is
    /// told at once, and the next prompt is refused with it. On any event,
    /// observer or not, so that a stop made outside a running turn (an
    /// observer that ends late, `turn.end`, `session.start`) is not lost on
    /// a turn that is over or has not begun. One made by a hook of no turn
    /// (`session.start`'s, `turn` being `t_0`) also stops the turn running
    /// then, if one is: nothing of it that has not started runs. Only a stop
    /// this start's own look made comes here: a hook not started because
    /// its turn was stopped already has failed (`decide`).
    pub(crate) fn stopped(&self, hook: &str, turn: &TurnId, note: &str) {
        (self.parts.tell)(format!(
            "The hook `{}` was stopped by the look at the protected paths: {note}",
            in_code(hook)
        ));
        // A hook with no turn of its own (`session.start`'s) stops the turn
        // running now, if one is, as a call of its own would: nothing of it
        // that has not started does. A loop's hook's look stopped its own
        // turn already.
        if turn_number(turn) == 0
            && let Some(running) = (self.running)()
        {
            self.parts
                .policy
                .stop_turn(turn_number(&running), note.to_owned());
        }
        *self
            .stop
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(format!(
            "The hook `{}` stopped a turn: {note} The prompt was not sent, so that you can look \
             first. Send it again to go on.",
            in_code(hook)
        ));
    }

    /// The turn running now, if one is.
    #[cfg(feature = "scripts")]
    pub(crate) fn running_turn(&self) -> Option<TurnId> {
        (self.running)()
    }

    /// An extension's command `shown` (`/tracker:deploy`) was stopped by a
    /// stop of its own (since step 28's commands): the user is told at once,
    /// the turn running now, if one is, stops, and the next prompt is
    /// refused once, as for a hook of no turn.
    #[cfg(feature = "scripts")]
    pub(crate) fn command_stopped(&self, shown: &str, note: &str) {
        (self.parts.tell)(format!(
            "The command `{}` was stopped: {note}",
            in_code(shown)
        ));
        if let Some(running) = (self.running)() {
            self.parts
                .policy
                .stop_turn(turn_number(&running), note.to_owned());
        }
        *self
            .stop
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(format!(
            "The command `{}` was stopped: {note} The prompt was not sent, so that you can look \
             first. Send it again to go on.",
            in_code(shown)
        ));
    }

    /// Runs `hook` for `event`, in the session and turn its context names.
    pub(crate) async fn run(
        &self,
        hook: &CommandHook,
        event: &HookEvent<'_>,
        cx: &HookCx,
    ) -> HookOutcome {
        let name = in_code(&hook.name).into_owned();
        let failed = |why: String| HookOutcome::Failed(format!("The hook `{name}` failed: {why}."));
        // Matched while it was in force, run after: a project's hook starts
        // nothing once its trust cannot be confirmed, and fails, as its
        // gate does then.
        if !self.in_force(hook.source) {
            return failed(
                "it was not started: this project's trust cannot be confirmed now (it was taken \
                 away, or the trust store cannot be read)"
                    .to_owned(),
            );
        }
        // Its time began when it was asked: what it waits for here, its
        // turn among the runs at once and the baseline of the look, is
        // within it.
        let asked = self.parts.clock.monotonic();
        let not_in_time = |behind: &str| {
            failed(format!(
                "it did not start within its {} ms: {behind}",
                hook.timeout.as_millis()
            ))
        };
        let let_go = || failed("it was let go before it started".to_owned());
        let pool = if hook.observe {
            &self.observing_at_once
        } else {
            &self.waited_at_once
        };
        let _permit = match self
            .within(
                asked,
                hook.timeout,
                &cx.cancel,
                Arc::clone(pool).acquire_owned(),
            )
            .await
        {
            Waited::Done(Ok(permit)) => permit,
            Waited::Done(Err(_)) | Waited::Over => {
                return not_in_time("other hooks were running");
            }
            Waited::LetGo => return let_go(),
        };
        // Its trust looked at again once its turn has come: a reload may
        // have found the store unreadable while it waited for a place.
        if !self.in_force(hook.source) {
            return failed(
                "it was not started: this project's trust cannot be confirmed now (it was taken \
                 away, or the trust store cannot be read)"
                    .to_owned(),
            );
        }
        // A file the engine asks about for what it is is no hook's before
        // the person's yes to the call's question (the review of step 28,
        // finding 14): a hook that would take one waits for the yes, and an
        // observer, which decides nothing, does not run for the call.
        if hook.event == Event::ToolBefore
            && !event.answered
            && hook.uses_path()
            && held_back(&self.parts.policy, event.effects)
        {
            return if hook.observe {
                HookOutcome::Nothing
            } else {
                HookOutcome::AfterAnswer
            };
        }
        // `{path}`: each file the call reads or writes, once, by place, in
        // the system's plain form (never `\\?\C:\…`).
        let mut keys = Vec::new();
        let mut candidates = Vec::new();
        for effect in event.effects {
            if let Effect::Read(path) | Effect::Write(path) = effect
                && path.is_inside_workspace()
                && !keys.contains(&path.abs().key().to_owned())
            {
                keys.push(path.abs().key().to_owned());
                candidates.push(path.clone());
            }
        }
        // Files, not folders: a listing's read of a folder is no file.
        let paths: Vec<String> = if candidates.is_empty() {
            Vec::new()
        } else {
            let files = cineris_tools::run_blocking(&cx.cancel, move |_| {
                candidates
                    .into_iter()
                    .filter(|path| !is_folder(&path.to_fs_path()))
                    .map(|path| path.abs().to_native_string())
                    .collect::<Vec<_>>()
            })
            .await;
            match files {
                Ok(files) => files,
                Err(error) => return failed(error.to_string()),
            }
        };
        let workspace = cx.paths.root().to_native_string();
        let args = match hook.expand(&Expansion {
            tool: event.tool,
            paths: &paths,
            workspace: &workspace,
        }) {
            Ok(Some(args)) => args,
            // It uses `{path}`, and the call names no file: it does not run.
            Ok(None) => return HookOutcome::Nothing,
            Err(why) => return failed(why),
        };
        let input = match serde_json::to_vec(event.input) {
            Ok(input) if input.len() <= EXEC_MAX_STDIN => input,
            Ok(input) => {
                return failed(format!(
                    "the event is {} bytes, and a hook is given at most {} MiB",
                    input.len(),
                    EXEC_MAX_STDIN / (1024 * 1024)
                ));
            }
            Err(error) => return failed(format!("the event could not be written: {error}")),
        };
        let mut request = ExecRequest {
            program: hook.program.clone(),
            args,
            cwd: None,
            stdin: Some(input),
            timeout: hook.timeout,
            // Its decision and the looks before it are within its time.
            call_left: hook.timeout,
            network: hook.network,
            // Never at `read-only`, where nothing writes the workspace.
            write_roots: if hook.write
                && *self.parts.policy.engine().level() != cineris_protocol::lease::Level::ReadOnly
            {
                vec![cx.paths.root().clone()]
            } else {
                Vec::new()
            },
        };
        // One start with a write root at a time: the wait is within the
        // hook's own time, which began when it was asked.
        let _writing = if request.write_roots.is_empty() {
            None
        } else {
            match self
                .within(asked, hook.timeout, &cx.cancel, self.writing.lock())
                .await
            {
                Waited::Done(writing) => Some(writing),
                Waited::Over => return not_in_time("another hook with a write root was running"),
                Waited::LetGo => return let_go(),
            }
        };
        // What is left of its time, for its decision, its looks and its run.
        let left = hook
            .timeout
            .saturating_sub(self.parts.clock.monotonic().saturating_sub(asked));
        request.timeout = left;
        request.call_left = left;
        if !request.write_roots.is_empty() {
            cineris_base::hook::await_point!(A_HOOK_WRITES);
        }
        let run_cx = RunCx::new(
            Arc::clone(&cx.paths),
            Arc::clone(&self.content),
            Arc::new(FileTable::new()),
        )
        .with_cancel(cx.cancel.clone())
        .with_kill(cx.kill.clone())
        .with_turn(turn_number(&cx.turn));
        let files = Arc::new(FileTable::new());
        let full_name = format!("hook.{}", hook.name);
        let progress = Mutex::new(Vec::new());
        // The extension's call it is not: a host of no extension, whose
        // only use is the start's own context (its run, its turn, the
        // session's policy, sandbox and front ends).
        let host = CallHost {
            parts: &self.parts,
            cx: &run_cx,
            files: &files,
            full_name: &full_name,
            extension: "",
            source: hook.source,
            progress: &progress,
            // A hook's, though its start is decided apart, unasked.
            phase: cineris_ext::host::Phase::Hook,
            found_stopped: std::sync::atomic::AtomicBool::new(false),
        };
        let policy = Arc::clone(&self.parts.policy);
        let decide = |start: ToDecide<'_>| decide(&policy, hook, cx, start);
        let ran = exec::run(&self.parts.exec, request, &host, &Decided::Unasked(&decide)).await;
        match ran {
            Ok(output) => outcome(hook, &output).unwrap_or_else(failed),
            Err(HostError::Stopped(note)) => {
                self.stopped(&hook.name, &cx.turn, &note);
                HookOutcome::Stopped(note)
            }
            Err(HostError::Denied(why) | HostError::Failed(why) | HostError::NotHere(why)) => {
                failed(why.trim_end_matches('.').to_owned())
            }
            Err(other) => failed(other.to_string()),
        }
    }
}

/// One event to run a session's hook command for, as the tests of a hook
/// command's start give it until the loop's points call hooks (the step's
/// next part replaces them by turns).
#[doc(hidden)]
#[derive(Debug, Clone, Default)]
pub struct HookRun {
    /// The event's JSON, given on standard input.
    pub input: Json,
    /// For a tool event, the tool the call is matched by.
    pub tool: Option<String>,
    /// The files the call reads, as the model named them: resolved by the
    /// session's resolver, they fill `{path}`.
    pub paths: Vec<String>,
    /// The turn the event is of: `t_1` when not given.
    pub turn: Option<String>,
}

impl crate::Core {
    /// The prompt tickets the session `session` has handed out, and the
    /// senders it keeps now (`SessionSink::sent_by`): for the tests that a
    /// session with no `prompt.submit` hook keeps none.
    ///
    /// # Errors
    ///
    /// When the session is not open.
    #[doc(hidden)]
    pub fn prompt_tickets(&self, session: &SessionId) -> Result<(u64, usize), crate::OpError> {
        Ok(self.live(session)?.sink.tickets())
    }

    /// Runs the hook command `name` of the session `session` for one
    /// event, as the loop's points will, and says how it ended: for the
    /// tests of a hook command's start, until the loop calls hooks.
    ///
    /// # Errors
    ///
    /// When the session is not open, it runs no hook of that name, or a
    /// path cannot be resolved.
    #[doc(hidden)]
    pub async fn run_hook_command(
        &self,
        session: &SessionId,
        name: &str,
        run: HookRun,
    ) -> Result<HookOutcome, crate::OpError> {
        let live = self.live(session)?;
        let hooks = Arc::clone(&live.command_hooks);
        let usage = |message: String| {
            Box::new(cineris_protocol::error::ErrorData::new(
                cineris_protocol::error::ErrorKind::Usage,
                "no_such_hook",
                message,
            ))
        };
        let hook = hooks
            .hooks
            .iter()
            .find(|hook| hook.name == name && hooks.commands.in_force(hook.source))
            .ok_or_else(|| usage(format!("The session runs no hook `{name}`.")))?;
        let effects = run
            .paths
            .iter()
            .map(|path| {
                hooks
                    .paths
                    .resolve(path)
                    .map(Effect::Read)
                    .map_err(|error| usage(error.to_string()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let cx = HookCx {
            session: session.clone(),
            turn: TurnId::new(run.turn.as_deref().unwrap_or("t_1")),
            cancel: self.inner.options.cancel.child(),
            kill: CancelToken::new(),
            paths: Arc::clone(&hooks.paths),
        };
        let event = HookEvent {
            input: &run.input,
            tool: run.tool.as_deref(),
            effects: &effects,
            answered: false,
        };
        Ok(hooks.commands.run(hook, &event, &cx).await)
    }
}

/// Whether `path` is a folder, looked at itself. Blocks: called on the
/// blocking pool.
#[allow(
    clippy::disallowed_methods,
    reason = "looking at the file system blocks; it runs on the blocking pool"
)]
fn is_folder(path: &std::path::Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|found| found.is_dir())
}

/// The number of turn `turn` (`t_7` is 7): 0 when it has none.
/// The turn of a `session.end` hook's run: none. A number no turn has and
/// no stop names, so that a stop of a turn, the `session.start` hooks'
/// (`t_0`) among them, refuses none of them (the full review of the script
/// hooks, L8: both had `t_0`).
pub(crate) const NO_TURN: &str = "t_4294967295";

pub(crate) fn turn_number(turn: &TurnId) -> u32 {
    cineris_base::IdCounter::new("t_")
        .number_of(turn.as_str())
        .and_then(|number| u32::try_from(number).ok())
        .unwrap_or(0)
}

/// Whether any file of `effects` within the workspace, that would fill a
/// `{path}`, is one the engine asks about, or refuses, for what it is
/// before the call's question is answered
/// (`cineris_policy::Engine::holds_back_from_hooks`).
fn held_back(policy: &EnginePolicy, effects: &[Effect]) -> bool {
    let engine = policy.engine();
    effects.iter().any(|effect| match effect {
        Effect::Read(path) if path.is_inside_workspace() => {
            engine.holds_back_from_hooks(&cineris_protocol::lease::Effect::Read, path.abs())
        }
        Effect::Write(path) if path.is_inside_workspace() => {
            engine.holds_back_from_hooks(&cineris_protocol::lease::Effect::Write, path.abs())
        }
        _ => false,
    })
}

/// The engine's decision of a hook command's start, as an `exec` of its
/// line in the workspace under the tool name `hook.<name>`, with the
/// built-in tools' default; then [`hook_may_run`].
fn decide(
    policy: &EnginePolicy,
    hook: &CommandHook,
    cx: &HookCx,
    start: ToDecide<'_>,
) -> Result<(), HostError> {
    let spec = ToolSpec::new(format!("hook.{}", hook.name), "", json!({"type": "object"}))
        .permission(RuleAction::Allow);
    let mut plan = Plan::new(
        format!(
            "hook `{}`: run `{}`",
            in_code(&hook.name),
            in_code(start.line)
        ),
        (),
    );
    plan.effects.extend(start.effects);
    let arguments = json!({"command": start.line, "cwd": start.cwd.data()});
    let call_id = CallId::new(format!("hook_{}", hook.name));
    let item = ItemId::new(format!("hook_{}_{}", hook.name, cx.turn.as_str()));
    let planned = PlannedCall {
        session: &cx.session,
        turn: &cx.turn,
        call_id: &call_id,
        item: &item,
        spec: &spec,
        arguments: &arguments,
        plan: &plan,
        preview: None,
        hooks: None,
    };
    // One answer of the engine, of which everything is read: whether the
    // turn is stopped, then the outcome, and of a question whether an `ask`
    // rule of the managed configuration is among what asks, which holds
    // the user's own hook back too, as the user's own check (step 19). No
    // second asking could answer otherwise (the early review's L4).
    let (decision, managed) = match policy.stopped_for_hooks(turn_number(&cx.turn)) {
        Some(reason) => (Decision::Stop { reason }, false),
        None => match policy.outcome(&planned) {
            cineris_policy::Outcome::Allow { read_only: true } => (Decision::AllowReadOnly, false),
            cineris_policy::Outcome::Allow { read_only: false } => (Decision::Allow, false),
            cineris_policy::Outcome::Ask(question) => (Decision::Ask, question.managed),
            cineris_policy::Outcome::Deny { reason } => (
                Decision::Deny {
                    reason: Some(reason),
                },
                false,
            ),
        },
    };
    hook_may_run(&decision, managed, start.read_only_asks, hook.source).map_err(|not| match not {
        // Its turn was stopped before it: it starts nothing, and is no stop
        // of its own, which `HookCommands::stopped` would tell again.
        NotRun::Stopped(_) => {
            HostError::Failed("it was not started: its turn was stopped".to_owned())
        }
        // The engine's own refusal of the harness's approving commands is
        // no rule's, and says so itself (the early review's L5).
        NotRun::Denied(reason) if reason.starts_with(cineris_policy::approving::REFUSED) => {
            HostError::Denied(format!("it was not started: {}", visible(&reason)))
        }
        NotRun::Denied(reason) => HostError::Denied(format!(
            "it was not started: a permission rule refuses it: {}",
            visible(&reason)
        )),
        NotRun::WouldAsk(why) => {
            HostError::Denied(format!("it was not started: {why}{}", needs_network(hook)))
        }
    })
}

/// What a hook's start, refused because the engine would ask, says it
/// needs: for a project's hook that may reach the network, an `allow`
/// rule of `network` too.
fn needs_network(hook: &CommandHook) -> &'static str {
    if hook.network {
        " and, as it may reach the network, a rule that allows `network` too"
    } else {
        ""
    }
}

/// What a hook's run comes to: an observer's is not read; a waited-for
/// hook's answer is read strictly once it ended by itself with 0 and wrote
/// no more than [`MAX_OUTPUT`].
fn outcome(hook: &CommandHook, output: &ExecOutput) -> Result<HookOutcome, String> {
    if output.timed_out {
        return Err(format!(
            "it ran past its {} ms and was stopped, its processes with it",
            hook.timeout.as_millis()
        ));
    }
    match output.code {
        Some(0) => {}
        Some(code) => {
            return Err(format!(
                "it exited with {code}{}",
                said(&output.stderr, output.stderr_cut)
            ));
        }
        None => {
            return Err(format!(
                "it was ended by the system{}",
                said(&output.stderr, output.stderr_cut)
            ));
        }
    }
    if hook.observe {
        return Ok(HookOutcome::Observed);
    }
    if output.stdout_cut || output.stdout.len() > MAX_OUTPUT {
        return Err(format!(
            "it wrote more than {} MiB to its standard output",
            MAX_OUTPUT / (1024 * 1024)
        ));
    }
    match cineris_ext::hook::answer::value(&output.stdout) {
        Ok(Some(answer)) => Ok(HookOutcome::Answered(answer)),
        Ok(None) => Ok(HookOutcome::Nothing),
        Err(why) => Err(format!("its answer {why}")),
    }
}

/// What a failure quotes of a hook's standard error: its first line, cut,
/// every character that acts unseen escaped. Nothing when it wrote none.
fn said(stderr: &[u8], cut: bool) -> String {
    let text = String::from_utf8_lossy(stderr);
    let Some(first) = text.lines().map(str::trim).find(|line| !line.is_empty()) else {
        return String::new();
    };
    let shown = cineris_base::text::truncate_bytes(first, STDERR_SHOWN);
    let more = if shown.len() < text.trim_end().len() || cut {
        "…"
    } else {
        ""
    };
    format!(", saying: {}{more}", visible(shown))
}

#[cfg(test)]
mod tests {
    /// When the close's five seconds are up, every `session.end` run still
    /// going is stopped at once, and all are waited for together (the early
    /// review of the script hooks, L5): one stuck does not hold the others'
    /// stops back in turn.
    #[test]
    fn the_closes_runs_are_all_stopped_at_once_when_its_time_is_up() {
        use std::future::Future as _;
        type Stop = Box<dyn Fn() + Send + Sync>;
        let mut ending: Vec<super::BoxFuture<'static, u8>> = Vec::new();
        let mut stops: Vec<Stop> = Vec::new();
        for which in 0..3_u8 {
            let (sender, receiver) = tokio::sync::oneshot::channel::<()>();
            let sender = std::sync::Mutex::new(Some(sender));
            stops.push(Box::new(move || {
                if let Some(sender) = sender
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .take()
                {
                    let _ = sender.send(());
                }
            }));
            ending.push(Box::pin(async move {
                let _ = receiver.await;
                which
            }));
        }
        let mut together =
            std::pin::pin!(super::end_together(ending, &stops, std::future::ready(())));
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        // The first poll finds the time up and stops them all; the next
        // finds them all ended.
        assert!(together.as_mut().poll(&mut context).is_pending());
        let std::task::Poll::Ready(mut said) = together.as_mut().poll(&mut context) else {
            panic!("a run was not stopped with the others");
        };
        said.sort_unstable();
        assert_eq!(said, [0, 1, 2]);
    }

    /// A `session.start` run is under the session's token, which the close
    /// fires; a `session.end` run, made after it, is not (the review of
    /// step 28's second pull request, M1: one outlived its session).
    #[test]
    fn a_session_start_run_is_under_the_sessions_token_and_a_session_end_one_is_not() {
        let session = CancelToken::new();
        let start = super::run_token(Event::SessionStart, &session);
        let end = super::run_token(Event::SessionEnd, &session);
        session.cancel();
        assert!(start.is_cancelled());
        assert!(!end.is_cancelled());
    }

    use std::time::Duration;

    use cineris_ext::hook::command::Entry;

    use super::*;

    /// A `session.start` hook's context reaches the model quoted, with
    /// every variation selector as its escape (the fixes to step 28).
    #[test]
    fn a_session_hooks_context_has_its_selectors_as_escapes() {
        let told = session_notice("greet", "Hi\u{e0152}\u{e0155} \u{2764}\u{fe0f}\nthere");
        assert!(
            !told.chars().any(cineris_base::visible::is_selector),
            "{told}"
        );
        assert!(
            told.contains("> Hi\\u{e0152}\\u{e0155} \u{2764}\\u{fe0f}\n> there"),
            "{told}"
        );
    }

    /// `hook_may_run` across the engine's answers, for the user's own hook
    /// and a project's.
    #[test]
    fn a_hooks_start_follows_the_engine_and_a_project_never_passes_a_question() {
        use Source::{Project, User};
        let allow = Decision::Allow;
        let read_only = Decision::AllowReadOnly;
        let ask = Decision::Ask;
        let deny = Decision::Deny {
            reason: Some("a rule".to_owned()),
        };
        let stop = Decision::Stop {
            reason: "stopped".to_owned(),
        };
        // (decision, managed ask, read-only may not be the program's, source) → runs
        let table = [
            (&allow, false, false, User, true),
            (&allow, false, false, Project, true),
            (&read_only, false, false, User, true),
            (&read_only, false, false, Project, true),
            (&read_only, false, true, User, true),
            (&read_only, false, true, Project, false),
            (&ask, false, false, User, true),
            (&ask, false, false, Project, false),
            (&ask, true, false, User, false),
            (&ask, true, false, Project, false),
            (&deny, false, false, User, false),
            (&deny, false, false, Project, false),
            (&stop, false, false, User, false),
            (&stop, false, false, Project, false),
        ];
        for (decision, managed, read_only_asks, source, runs) in table {
            let decided = hook_may_run(decision, managed, read_only_asks, source);
            assert_eq!(
                decided.is_ok(),
                runs,
                "{decision:?} managed {managed} read-only-asks {read_only_asks} {source:?}: \
                 {decided:?}"
            );
        }
        assert_eq!(
            hook_may_run(&deny, false, false, User),
            Err(NotRun::Denied("a rule".to_owned()))
        );
        assert_eq!(
            hook_may_run(&stop, false, false, User),
            Err(NotRun::Stopped("stopped".to_owned()))
        );
        let Err(NotRun::WouldAsk(managed)) = hook_may_run(&ask, true, false, User) else {
            panic!("a managed ask holds the user's hook back");
        };
        assert!(managed.contains("managed configuration"), "{managed}");
        let Err(NotRun::WouldAsk(project)) = hook_may_run(&ask, false, false, Project) else {
            panic!("a project's hook never passes a question");
        };
        assert!(project.contains("a project's hook never asks"), "{project}");
    }

    fn hook(observe: bool) -> CommandHook {
        CommandHook::compile(
            "gate",
            Source::User,
            &Entry {
                event: Some("tool.before".to_owned()),
                command: vec!["gate".to_owned()],
                observe,
                timeout: Some(Duration::from_secs(5)),
                ..Entry::default()
            },
        )
        .unwrap()
    }

    fn ran(code: Option<i32>, stdout: &str, stderr: &str) -> ExecOutput {
        ExecOutput {
            code,
            stdout: stdout.as_bytes().to_vec(),
            stderr: stderr.as_bytes().to_vec(),
            ..ExecOutput::default()
        }
    }

    /// A run that ended with 0 is read strictly; any other end, a late one,
    /// or output past its cap, is a failure, quoting the start of what the
    /// hook said on standard error with nothing unseen.
    #[test]
    fn a_runs_end_and_output_decide_its_outcome() {
        let gate = hook(false);
        let answered = outcome(
            &gate,
            &ran(Some(0), r#"{"decision":"deny","reason":"no"}"#, ""),
        );
        let Ok(HookOutcome::Answered(answer)) = answered else {
            panic!("{answered:?}");
        };
        assert_eq!(answer["decision"], "deny");
        assert_eq!(
            outcome(&gate, &ran(Some(0), " \n", "")),
            Ok(HookOutcome::Nothing)
        );
        // A key given twice is refused here: the loop is handed one value.
        let strict = outcome(
            &gate,
            &ran(Some(0), r#"{"decision":"deny","decision":"allow"}"#, ""),
        )
        .unwrap_err();
        assert!(
            strict.starts_with("its answer is not one JSON value"),
            "{strict}"
        );
        assert!(
            strict.contains("the key `decision` is given twice"),
            "{strict}"
        );
        let exited =
            outcome(&gate, &ran(Some(2), "", "\n  bad \u{1b}[31m thing\nmore")).unwrap_err();
        assert_eq!(exited, "it exited with 2, saying: bad \\u{1b}[31m thing…");
        let killed = outcome(&gate, &ran(None, "", "")).unwrap_err();
        assert_eq!(killed, "it was ended by the system");
        let late = outcome(
            &gate,
            &ExecOutput {
                timed_out: true,
                ..ran(None, "", "")
            },
        )
        .unwrap_err();
        assert!(late.contains("ran past its 5000 ms"), "{late}");
        let flooded = outcome(
            &gate,
            &ExecOutput {
                stdout_cut: true,
                ..ran(Some(0), "{}", "")
            },
        )
        .unwrap_err();
        assert!(flooded.contains("more than 1 MiB"), "{flooded}");
        // An observer's answer is not read, whatever it is.
        assert_eq!(
            outcome(&hook(true), &ran(Some(0), "not json", "")),
            Ok(HookOutcome::Observed)
        );
        assert!(outcome(&hook(true), &ran(Some(1), "", "")).is_err());
    }

    #[test]
    fn a_turns_number_is_read_from_its_id() {
        assert_eq!(turn_number(&TurnId::new("t_7")), 7);
        assert_eq!(turn_number(&TurnId::new("none")), 0);
    }
}
