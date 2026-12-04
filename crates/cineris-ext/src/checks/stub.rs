//! The host behind a check's script: it does nothing (`docs/steps/29/answered.md`,
//! section 2, "No host function does anything").

use std::collections::VecDeque;
use std::sync::{Mutex, PoisonError};

use cineris_base::path::{AbsPath, ResolvedPath};
use serde::Deserialize;
use serde_json::Value as Json;

use super::report::CallRecord;
use super::{Answer, Function, cut};
use crate::host::{
    ExecOutput, ExecRequest, FetchOutput, FetchRequest, Host, HostAnswer, HostCall, HostError,
    HostFuture, Listing, ManifestGate, STATE_MAX_BYTES, Scope,
};

/// A test's values: the session's and the project's.
type Values = [serde_json::Map<String, Json>; 2];

fn slot(scope: Scope) -> usize {
    match scope {
        Scope::Session => 0,
        Scope::Project => 1,
    }
}

/// What a host function that acts says when the test gave no answer for
/// it, or its next answer is for another function: the call is not made.
pub const NO_ANSWER: &str = "not performed in a check: the test gave no answer for this call";

/// The most bytes of a call's arguments, or of its answer, a record keeps.
pub const RECORD_BYTES: usize = 1024;

/// The host of a check: behind [`crate::host::serve`], unchanged, so that
/// the manifest is asked first, exactly as at run time.
///
/// - `exec`, `fs.*`, `http.fetch` and `ask` take the test's next answer,
///   which must name that function; otherwise the call is rejected with
///   [`NO_ANSWER`], and the answer is left for the next call.
/// - `notify`, `progress` and `log` do nothing; they are recorded, as every
///   call is ([`StubHost::observe`]).
/// - `state.get` and `state.set` use a map of the test's own, empty at its
///   start, with the real host's cap.
/// - A path is resolved by its text alone, against the workspace's path as
///   written: nothing on disk is looked at.
#[derive(Debug)]
pub struct StubHost {
    workspace: AbsPath,
    answers: Mutex<VecDeque<Prepared>>,
    state: Mutex<Values>,
    /// Set as a call is rejected for an answer of another function: taken
    /// by the call's record.
    mismatch: Mutex<Option<Function>>,
    calls: Mutex<Vec<CallRecord>>,
}

/// An answer read into the shape the real host gives.
#[derive(Debug, Clone)]
pub(crate) struct Prepared {
    function: Function,
    outcome: Result<Given, String>,
}

#[derive(Debug, Clone)]
enum Given {
    Exec(ExecOutput),
    Read(String),
    Write,
    Listing(Listing),
    Fetch(FetchOutput),
    Ask(Option<String>),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ExecShape {
    #[serde(default)]
    code: Option<i32>,
    #[serde(default)]
    stdout: String,
    #[serde(default)]
    stderr: String,
    #[serde(default)]
    stdout_cut: bool,
    #[serde(default)]
    stderr_cut: bool,
    #[serde(default)]
    timed_out: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListingShape {
    #[serde(default)]
    text: String,
    #[serde(default)]
    details: Json,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FetchShape {
    #[serde(default = "ok_status")]
    status: u16,
    #[serde(default)]
    headers: Vec<(String, String)>,
    #[serde(default)]
    body: String,
    #[serde(default)]
    cut: bool,
}

fn ok_status() -> u16 {
    200
}

/// Reads an answer into the shape its function gives, or says why it is
/// not one: what the test is told, before it runs.
pub(crate) fn prepare(answer: &Answer) -> Result<Prepared, String> {
    let outcome = match (&answer.result, &answer.error) {
        (Some(_), Some(_)) => {
            return Err(format!(
                "an answer for `{}` gives both `result` and `error`: give one",
                answer.function.as_str()
            ));
        }
        (None, Some(error)) => Err(error.clone()),
        (result, None) => {
            let result = result.clone().unwrap_or(Json::Null);
            let shape = |error: serde_json::Error| {
                format!(
                    "an answer for `{}` is not the shape it gives: {error}",
                    answer.function.as_str()
                )
            };
            Ok(match answer.function {
                Function::Exec => {
                    let exec: ExecShape = serde_json::from_value(result).map_err(shape)?;
                    Given::Exec(ExecOutput {
                        code: exec.code,
                        stdout: exec.stdout.into_bytes(),
                        stderr: exec.stderr.into_bytes(),
                        stdout_cut: exec.stdout_cut,
                        stderr_cut: exec.stderr_cut,
                        timed_out: exec.timed_out,
                    })
                }
                Function::FsRead => Given::Read(serde_json::from_value(result).map_err(shape)?),
                Function::FsWrite => {
                    let () = serde_json::from_value(result).map_err(shape)?;
                    Given::Write
                }
                Function::FsList | Function::FsSearch => {
                    let listing: ListingShape = serde_json::from_value(result).map_err(shape)?;
                    Given::Listing(Listing {
                        text: listing.text,
                        payload: listing.details,
                    })
                }
                Function::HttpFetch => {
                    let fetch: FetchShape = serde_json::from_value(result).map_err(shape)?;
                    Given::Fetch(FetchOutput {
                        status: fetch.status,
                        headers: fetch.headers,
                        body: fetch.body.into_bytes(),
                        cut: fetch.cut,
                    })
                }
                Function::Ask => Given::Ask(serde_json::from_value(result).map_err(shape)?),
            })
        }
    };
    Ok(Prepared {
        function: answer.function,
        outcome,
    })
}

impl StubHost {
    /// A stub for one test: its answers, read with [`super::Test`]'s
    /// rules, and the workspace's path, against which paths are resolved
    /// by their text.
    pub(crate) fn new(workspace: AbsPath, answers: Vec<Prepared>) -> Self {
        Self {
            workspace,
            answers: Mutex::new(answers.into()),
            state: Mutex::new(Values::default()),
            mismatch: Mutex::new(None),
            calls: Mutex::new(Vec::new()),
        }
    }

    /// A stub with no answers: every call that acts is rejected.
    #[must_use]
    pub fn empty(workspace: AbsPath) -> Self {
        Self::new(workspace, Vec::new())
    }

    /// Records a call the script made and the answer [`crate::host::serve`]
    /// gave it: its function, its arguments cut at [`RECORD_BYTES`],
    /// whether the manifest refused it, and the answer.
    pub fn observe(&self, call: &HostCall, answer: &HostAnswer) {
        let (function, arguments) = describe(call);
        let note = lock(&self.mismatch).take().map(|other| {
            format!(
                "the test's next answer is for `{}`, not this call",
                other.as_str()
            )
        });
        let (refused, answer) = match answer {
            Ok(value) => (None, Ok(cut(&value.to_string(), RECORD_BYTES))),
            Err(HostError::Refused(refusal)) => (
                Some(cut(&refusal.to_string(), RECORD_BYTES)),
                Err(cut(&refusal.to_string(), RECORD_BYTES)),
            ),
            Err(error) => (None, Err(cut(&error.to_string(), RECORD_BYTES))),
        };
        lock(&self.calls).push(CallRecord {
            function: function.to_owned(),
            arguments: cut(&arguments.to_string(), RECORD_BYTES),
            refused,
            answer,
            note,
        });
    }

    /// The calls recorded, in order.
    #[must_use]
    pub fn calls(&self) -> Vec<CallRecord> {
        lock(&self.calls).clone()
    }

    /// How many of the test's answers no call took.
    #[must_use]
    pub fn answers_left(&self) -> usize {
        lock(&self.answers).len()
    }

    /// The test's next answer, if it is for `function`.
    fn next(&self, function: Function) -> Result<Given, HostError> {
        let mut answers = lock(&self.answers);
        match answers.front() {
            Some(next) if next.function == function => {
                let Some(next) = answers.pop_front() else {
                    return Err(HostError::Failed(NO_ANSWER.to_owned()));
                };
                next.outcome.map_err(HostError::Failed)
            }
            Some(other) => {
                *lock(&self.mismatch) = Some(other.function);
                Err(HostError::Failed(NO_ANSWER.to_owned()))
            }
            None => Err(HostError::Failed(NO_ANSWER.to_owned())),
        }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A call's function, as the script names it, and its arguments as JSON.
fn describe(call: &HostCall) -> (&'static str, Json) {
    use serde_json::json;
    match call {
        HostCall::Exec {
            program,
            args,
            cwd,
            stdin,
            timeout_ms,
        } => (
            "exec",
            json!({"program": program, "args": args, "cwd": cwd, "stdin": stdin, "timeout": timeout_ms}),
        ),
        HostCall::Read {
            path,
            offset,
            limit,
        } => (
            "fs.read",
            json!({"path": path, "offset": offset, "limit": limit}),
        ),
        HostCall::Write { path, text } => ("fs.write", json!({"path": path, "text": text})),
        HostCall::List { path, glob } => ("fs.list", json!({"path": path, "glob": glob})),
        HostCall::Search {
            pattern,
            path,
            glob,
        } => (
            "fs.search",
            json!({"pattern": pattern, "path": path, "glob": glob}),
        ),
        HostCall::Fetch(fetch) => (
            "http.fetch",
            json!({
                "url": fetch.url,
                "method": fetch.method,
                "headers": fetch.headers,
                "body": fetch.body,
                "timeout": fetch.timeout_ms,
            }),
        ),
        HostCall::Ask { question, choices } => {
            ("ask", json!({"question": question, "choices": choices}))
        }
        HostCall::Notify(text) => ("notify", json!({"text": text})),
        HostCall::Progress(text) => ("progress", json!({"text": text})),
        HostCall::StateGet { key, scope } => (
            "state.get",
            json!({"key": key, "scope": scope_name(*scope)}),
        ),
        HostCall::StateSet { key, value, scope } => (
            "state.set",
            json!({"key": key, "value": value, "scope": scope_name(*scope)}),
        ),
        HostCall::Log(line) => ("log", json!({"line": line})),
    }
}

fn scope_name(scope: Scope) -> &'static str {
    match scope {
        Scope::Session => "session",
        Scope::Project => "project",
    }
}

impl Host for StubHost {
    fn resolve<'a>(&'a self, path: &'a str) -> HostFuture<'a, Result<ResolvedPath, HostError>> {
        Box::pin(async move {
            ResolvedPath::by_text(&self.workspace, None, path)
                .map_err(|error| HostError::Failed(error.to_string()))
        })
    }

    fn exec(&self, _request: ExecRequest) -> HostFuture<'_, Result<ExecOutput, HostError>> {
        Box::pin(async move {
            match self.next(Function::Exec)? {
                Given::Exec(output) => Ok(output),
                _ => Err(HostError::Failed(NO_ANSWER.to_owned())),
            }
        })
    }

    fn read(
        &self,
        _path: ResolvedPath,
        _offset: u64,
        _limit: Option<u64>,
    ) -> HostFuture<'_, Result<String, HostError>> {
        Box::pin(async move {
            match self.next(Function::FsRead)? {
                Given::Read(text) => Ok(text),
                _ => Err(HostError::Failed(NO_ANSWER.to_owned())),
            }
        })
    }

    fn write(&self, _path: ResolvedPath, _text: String) -> HostFuture<'_, Result<(), HostError>> {
        Box::pin(async move {
            match self.next(Function::FsWrite)? {
                Given::Write => Ok(()),
                _ => Err(HostError::Failed(NO_ANSWER.to_owned())),
            }
        })
    }

    fn list(
        &self,
        _path: ResolvedPath,
        _glob: Option<String>,
        _gate: ManifestGate,
    ) -> HostFuture<'_, Result<Listing, HostError>> {
        Box::pin(async move {
            match self.next(Function::FsList)? {
                Given::Listing(listing) => Ok(listing),
                _ => Err(HostError::Failed(NO_ANSWER.to_owned())),
            }
        })
    }

    fn search(
        &self,
        _pattern: String,
        _path: ResolvedPath,
        _glob: Option<String>,
        _gate: ManifestGate,
    ) -> HostFuture<'_, Result<Listing, HostError>> {
        Box::pin(async move {
            match self.next(Function::FsSearch)? {
                Given::Listing(listing) => Ok(listing),
                _ => Err(HostError::Failed(NO_ANSWER.to_owned())),
            }
        })
    }

    fn fetch(
        &self,
        _request: FetchRequest,
        _host: String,
        _literal: Vec<String>,
    ) -> HostFuture<'_, Result<FetchOutput, HostError>> {
        Box::pin(async move {
            match self.next(Function::HttpFetch)? {
                Given::Fetch(output) => Ok(output),
                _ => Err(HostError::Failed(NO_ANSWER.to_owned())),
            }
        })
    }

    fn ask(
        &self,
        _question: String,
        _choices: Vec<String>,
    ) -> HostFuture<'_, Result<Option<String>, HostError>> {
        Box::pin(async move {
            match self.next(Function::Ask)? {
                Given::Ask(answer) => Ok(answer),
                _ => Err(HostError::Failed(NO_ANSWER.to_owned())),
            }
        })
    }

    fn notify(&self, _text: String) {}

    fn progress(&self, _text: String) {}

    fn state_get(
        &self,
        key: String,
        scope: Scope,
    ) -> HostFuture<'_, Result<Option<Json>, HostError>> {
        Box::pin(async move { Ok(lock(&self.state)[slot(scope)].get(&key).cloned()) })
    }

    fn state_set(
        &self,
        key: String,
        value: Option<Json>,
        scope: Scope,
    ) -> HostFuture<'_, Result<(), HostError>> {
        Box::pin(async move {
            let mut state = lock(&self.state);
            let before = &mut state[slot(scope)];
            let mut after = before.clone();
            match value {
                Some(value) => {
                    after.insert(key, value);
                }
                None => {
                    after.remove(&key);
                }
            }
            // The real host's cap, in its words.
            let bytes = |values: &serde_json::Map<String, Json>| {
                serde_json::to_vec(values).map_or(usize::MAX, |bytes| bytes.len())
            };
            let (was, would_be) = (bytes(before), bytes(&after));
            if would_be > STATE_MAX_BYTES && would_be > was {
                return Err(HostError::Failed(format!(
                    "the value is not kept: the extension's values in this scope would be \
                     {would_be} bytes of JSON, more than the {} KiB it may keep",
                    STATE_MAX_BYTES / 1024
                )));
            }
            *before = after;
            Ok(())
        })
    }

    fn log(&self, _line: String) {}
}
