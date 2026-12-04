//! The checks run: the proposal's rules, its manifest, its evaluation and
//! its tests, in that order, the first failure ending them.

use std::future::poll_fn;
use std::pin::pin;
use std::sync::Arc;
use std::task::Poll;

use cineris_base::path::{AbsPath, PathStyle};
use cineris_base::{CancelToken, Clock, Timer};
use serde_json::Value as Json;

use super::report::{Evaluation, ITEM_BYTES, Report, TestOutcome, shown_expectation};
use super::stub::{StubHost, prepare};
use super::{
    Expect, Input, Kind, Limits, MAX_REGISTRATION_BYTES, MAX_TESTS, Test, TestTarget, cut,
};
use crate::capability::Capabilities;
use crate::engine::{
    CallContext, LoadError, ScriptRuntime, Source, SyntaxError, Target, parse_modules,
};
use crate::event::Event;
use crate::folder::Snapshot;
use crate::manifest::Manifest;
use crate::proposal;
use crate::registration::Registration;

/// What a test that never ran says.
const NOT_RUN: &str = "not run: the checks' time ran out";

/// Runs the checks of `input`, on `timer` and `clock`: the proposal's rules
/// ([`crate::proposal`]); its manifest, read strictly and with its `name`
/// the proposal's; its main module evaluated once, within
/// [`super::EVALUATION_TIME`] (a folder's within the engine's own
/// [`super::FOLDER_EVALUATION_TIME`]), and what it registered checked; then each
/// test, within [`super::TEST_TIME`], all of it within
/// [`super::TOTAL_TIME`]. The report is cut to fit [`super::MAX_BYTES`].
pub async fn run(input: &Input, timer: &dyn Timer, clock: &dyn Clock) -> Report {
    let limits = input.limits;
    let mut report = Report {
        evaluation: Evaluation::OutOfTime,
        registration: None,
        tests: Vec::new(),
        tests_left_out: 0,
    };
    {
        let mut total = timer.sleep(limits.total());
        let mut work = pin!(checks(input, &limits, timer, clock, &mut report));
        poll_fn(|context| {
            if work.as_mut().poll(context).is_ready() || total.as_mut().poll(context).is_ready() {
                Poll::Ready(())
            } else {
                Poll::Pending
            }
        })
        .await;
    }
    // A test the checks' time cut short, and those after it, did not run.
    if report.evaluation == Evaluation::Registered {
        report.tests.truncate(input.tests.len());
        for test in &input.tests[report.tests.len()..] {
            report
                .tests
                .push(failed_before_it_ran(test, NOT_RUN.to_owned()));
        }
    }
    report.fit();
    report
}

/// The checks, each writing what it found into `report` as it goes, so
/// that what was found before the checks' time ran out is kept.
async fn checks(
    input: &Input,
    limits: &Limits,
    timer: &dyn Timer,
    clock: &dyn Clock,
    report: &mut Report,
) {
    let Some((manifest, snapshot, capabilities)) = prepared(input, report) else {
        return;
    };
    if let Err(error) = parse_modules(&snapshot) {
        report.evaluation = syntax_error(&error);
        return;
    }
    let snapshot = Arc::new(snapshot);
    let started = ScriptRuntime::start_within(
        &manifest.name,
        Source::Snapshot(Arc::clone(&snapshot)),
        None,
        timer,
        limits.evaluation(input.kind),
    )
    .await;
    let mut runtime = match started {
        Ok(runtime) => runtime,
        Err(error) => {
            report.evaluation = evaluation_failed(error);
            return;
        }
    };
    let registration = runtime.registration().clone();
    if let Err(reason) = registered(&registration, &manifest) {
        report.evaluation = Evaluation::Refused { reason };
        return;
    }
    report.evaluation = Evaluation::Registered;
    report.registration = Some(registration.clone());
    for test in &input.tests {
        // A runtime a limit tore down is made again for the next test, and
        // must register what it did the first time.
        if !runtime.is_alive() {
            match ScriptRuntime::start_within(
                &manifest.name,
                Source::Snapshot(Arc::clone(&snapshot)),
                Some(registration.clone()),
                timer,
                limits.evaluation(input.kind),
            )
            .await
            {
                Ok(again) => runtime = again,
                Err(error) => {
                    report.tests.push(failed_before_it_ran(
                        test,
                        format!(
                            "not run: the extension's runtime could not be made again: {error}"
                        ),
                    ));
                    continue;
                }
            }
        }
        // Pushed first, so that a test the checks' time cuts short is
        // known to have begun.
        report
            .tests
            .push(failed_before_it_ran(test, NOT_RUN.to_owned()));
        let outcome = one_test(
            test,
            &runtime,
            &registration,
            &capabilities,
            input,
            limits,
            timer,
            clock,
        )
        .await;
        if let Some(last) = report.tests.last_mut() {
            *last = outcome;
        }
    }
}

/// The proposal made into a snapshot (or the folder's taken as it was
/// read), its manifest read and linted, and its capabilities compiled for
/// the workspace; or what was wrong, in `report`.
fn prepared(input: &Input, report: &mut Report) -> Option<(Manifest, Snapshot, Capabilities)> {
    if input.tests.len() > MAX_TESTS {
        report.evaluation = Evaluation::Proposal {
            reason: format!(
                "a proposal carries at most {MAX_TESTS} tests, and this one carries {}",
                input.tests.len()
            ),
        };
        return None;
    }
    let made = match (input.kind, &input.folder) {
        (Kind::Proposal, None) => proposal::snapshot(&input.files).map_err(|error| error.0),
        // A folder's files were read within the folder's caps; its checks
        // have no tests.
        (Kind::Folder, Some(folder)) if input.files.is_empty() && input.tests.is_empty() => {
            Ok(folder.clone())
        }
        (Kind::Folder, _) => {
            Err("a folder's checks carry its files as bytes, and no tests".to_owned())
        }
        (Kind::Proposal, Some(_)) => Err("a proposal's checks carry no folder".to_owned()),
    };
    let snapshot = match made {
        Ok(snapshot) => snapshot,
        Err(reason) => {
            report.evaluation = Evaluation::Proposal { reason };
            return None;
        }
    };
    let manifest = match Manifest::of(&snapshot) {
        Ok(manifest) => manifest,
        Err(error) => {
            report.evaluation = Evaluation::Manifest {
                reason: error.to_string(),
            };
            return None;
        }
    };
    if manifest.name != input.name {
        report.evaluation = Evaluation::Manifest {
            reason: format!(
                "the manifest's `name` is `{}`, and the proposal's name is `{}`: they must be the \
                 same",
                manifest.name,
                cineris_base::in_code(&input.name)
            ),
        };
        return None;
    }
    let workspace = match AbsPath::parse(&input.workspace, PathStyle::NATIVE) {
        Ok(workspace) => workspace,
        Err(error) => {
            report.evaluation = Evaluation::Refused {
                reason: format!("the workspace's path is not one: {error}"),
            };
            return None;
        }
    };
    let capabilities = match Capabilities::compile(&manifest.capabilities, &workspace) {
        Ok(capabilities) => capabilities,
        Err(error) => {
            report.evaluation = Evaluation::Manifest {
                reason: error.to_string(),
            };
            return None;
        }
    };
    Some((manifest, snapshot, capabilities))
}

/// What a registration is checked with as the core will check it again:
/// the code a live registration meets, the manifest's hooks, and its size
/// in the report.
fn registered(registration: &Registration, manifest: &Manifest) -> Result<(), String> {
    registration.check()?;
    registration.check_hooks(&manifest.capabilities.hooks)?;
    let bytes = serde_json::to_vec(registration).map_or(usize::MAX, |bytes| bytes.len());
    if bytes > MAX_REGISTRATION_BYTES {
        return Err(format!(
            "what it registered is {bytes} bytes of JSON, more than the {} KiB the checks can \
             report: register fewer tools, or shorter schemas and descriptions",
            MAX_REGISTRATION_BYTES / 1024
        ));
    }
    Ok(())
}

/// Why the main module's evaluation failed, as the report says it.
fn evaluation_failed(error: LoadError) -> Evaluation {
    match error {
        LoadError::Evaluation(message) => Evaluation::Threw {
            message: cut(&message, ITEM_BYTES),
        },
        LoadError::Manifest(error) => Evaluation::Manifest {
            reason: error.to_string(),
        },
        LoadError::Limit(limit) => Evaluation::Limit {
            message: limit.to_string(),
        },
        LoadError::Abandoned => Evaluation::Limit {
            message: "it did not stop when its time was up".to_owned(),
        },
        other => Evaluation::Refused {
            reason: other.to_string(),
        },
    }
}

/// A module that does not parse, with the line and column the engine gave
/// in its message (`at main.js:2:11`), or 0 where it gave none.
fn syntax_error(error: &SyntaxError) -> Evaluation {
    let first = error.message.lines().next().unwrap_or_default().trim();
    let place = format!("{}:", error.file);
    let (line, column) = error
        .message
        .lines()
        .filter_map(|line| {
            let at = line.find(&place)?;
            let mut numbers = line[at + place.len()..]
                .trim_end_matches(')')
                .splitn(2, ':')
                .map(|number| number.trim().parse::<u32>().ok());
            Some((numbers.next()??, numbers.next()??))
        })
        .next()
        .unwrap_or((0, 0));
    Evaluation::Syntax {
        file: error.file.clone(),
        line,
        column,
        message: cut(first, ITEM_BYTES),
    }
}

/// The outcome of a test that did not run, for `why`.
fn failed_before_it_ran(test: &Test, why: String) -> TestOutcome {
    TestOutcome {
        name: cut(&test.name, ITEM_BYTES),
        passed: false,
        returned: None,
        error: None,
        expected: test.expect.as_ref().map(shown_expectation),
        problem: Some(why),
        calls: Vec::new(),
        calls_left_out: 0,
    }
}

/// Runs one test on `runtime`.
#[expect(
    clippy::too_many_arguments,
    reason = "one test's run needs the check's whole state, passed as it is"
)]
async fn one_test(
    test: &Test,
    runtime: &ScriptRuntime,
    registration: &Registration,
    capabilities: &Capabilities,
    input: &Input,
    limits: &Limits,
    timer: &dyn Timer,
    clock: &dyn Clock,
) -> TestOutcome {
    let answers = match test
        .answers
        .iter()
        .map(prepare)
        .collect::<Result<Vec<_>, _>>()
    {
        Ok(answers) => answers,
        Err(why) => return failed_before_it_ran(test, format!("not run: {why}")),
    };
    let target = match &test.target {
        TestTarget::Tool(name) => Target::Tool(name.clone()),
        TestTarget::Command(name) => Target::Command(name.clone()),
        TestTarget::Hook { event, place } => {
            let Some(parsed) = Event::parse(event) else {
                return failed_before_it_ran(
                    test,
                    format!(
                        "not run: `{}` is not an event",
                        cineris_base::in_code(event)
                    ),
                );
            };
            let index = registration
                .hooks
                .iter()
                .enumerate()
                .filter(|(_, hook)| Event::parse(&hook.event) == Some(parsed))
                .nth(*place)
                .map(|(index, _)| index);
            match index {
                Some(index) => Target::Hook(index),
                None => {
                    return failed_before_it_ran(
                        test,
                        format!(
                            "not run: the extension registered no hook on `{}` at place {place}",
                            parsed.as_str()
                        ),
                    );
                }
            }
        }
    };
    let Ok(workspace) = AbsPath::parse(&input.workspace, PathStyle::NATIVE) else {
        return failed_before_it_ran(test, "not run: the workspace's path is not one".to_owned());
    };
    let host = StubHost::new(workspace, answers);
    let cancel = CancelToken::new();
    let observe = |call: &crate::host::HostCall, answer: &crate::host::HostAnswer| {
        host.observe(call, answer);
    };
    let result = runtime
        .call_observed(
            target,
            test.input.clone(),
            CallContext {
                host: &host,
                capabilities,
                time: limits.test(),
                asked: None,
                timer,
                clock,
                cancel: &cancel,
            },
            &observe,
        )
        .await;
    let (returned, error) = match &result {
        Ok(value) => (Some(value), None),
        Err(error) => (None, Some(error.to_string())),
    };
    let passed = match (&test.expect, &result) {
        (None, Ok(_)) => true,
        (None, Err(_)) => false,
        (Some(Expect::Result(expected)), Ok(value)) => expected == value,
        (Some(Expect::ErrorContains(text)), Err(_)) => error
            .as_deref()
            .is_some_and(|error| error.contains(text.as_str())),
        (Some(_), _) => false,
    };
    let left = host.answers_left();
    TestOutcome {
        name: cut(&test.name, ITEM_BYTES),
        passed,
        returned: returned.map(|value: &Json| cut(&value.to_string(), ITEM_BYTES)),
        error: error.map(|error| cut(&error, ITEM_BYTES)),
        expected: test.expect.as_ref().map(shown_expectation),
        problem: (left > 0).then(|| format!("{left} of its answers were not taken by any call")),
        calls: host.calls(),
        calls_left_out: 0,
    }
}
