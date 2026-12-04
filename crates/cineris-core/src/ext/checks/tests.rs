//! The parent's side of the checks, through the seam that runs them in
//! this process, and through children that answer what a test gives them
//! or never answer, with the timer paused: no process is started.

use std::collections::BTreeMap;
use std::sync::Arc;

use cineris_base::FakeClock;
use cineris_ext::checks::{Evaluation, Expect, Input, Report, Test, TestTarget};
use cineris_ext::folder::Snapshot;
use cineris_ext::manifest::Manifest;
use cineris_ext::registration::{Registration, ToolDef};
use cineris_testkit::timer::FakeTimer;
use cineris_testkit::{block_on, join};
use serde_json::json;

use super::{Checks, DEADLINE, Refused};

fn timer() -> Arc<FakeTimer> {
    Arc::new(FakeTimer::manual(&FakeClock::new(
        cineris_base::UtcTime::UNIX_EPOCH,
    )))
}

fn workspace() -> String {
    if cfg!(windows) {
        r"C:\work\app".to_owned()
    } else {
        "/work/app".to_owned()
    }
}

/// A proposal of `probe` whose `main.js` is `script`, with `tests`.
fn proposal(script: &str, tests: Vec<Test>) -> Input {
    Input::proposal(
        "probe",
        BTreeMap::from([
            (
                "extension.toml".to_owned(),
                "api = 1\nname = \"probe\"\nversion = \"0.1.0\"\nmain = \"main.js\"\n".to_owned(),
            ),
            ("main.js".to_owned(), script.to_owned()),
        ]),
        tests,
        workspace(),
    )
}

/// The core's own manifest and snapshot of `input`, as the parent holds
/// them.
fn held(input: &Input) -> (Manifest, Snapshot) {
    let snapshot = cineris_ext::proposal::snapshot(&input.files).unwrap();
    (Manifest::of(&snapshot).unwrap(), snapshot)
}

const ONE_TOOL: &str = "cineris.tool({ name: 't', description: 'a tool', run: () => 1 });";

fn in_process(timer: &Arc<FakeTimer>) -> Checks {
    Checks::in_process(
        Arc::clone(timer) as cineris_base::SharedTimer,
        Arc::new(timer.clock().clone()),
    )
}

fn checked(checks: &Checks, input: &Input) -> Result<super::Passed, Refused> {
    let (manifest, snapshot) = held(input);
    block_on(checks.run(input, &manifest, &snapshot))
}

/// A proposal that passes comes back with the cache's entry built in the
/// core, its hash, and the report to show.
#[test]
fn a_passing_proposal_comes_back_with_its_entry_and_its_hash() {
    let timer = timer();
    let input = proposal(
        ONE_TOOL,
        vec![Test {
            name: "returns one".to_owned(),
            target: TestTarget::Tool("t".to_owned()),
            input: json!({}),
            answers: Vec::new(),
            expect: Some(Expect::Result(json!(1))),
        }],
    );
    let passed = checked(&in_process(&timer), &input).unwrap();
    assert_eq!(passed.entry.name, "probe");
    assert_eq!(passed.entry.registration.tools[0].name, "t");
    assert_eq!(passed.registration, passed.entry.hash());
    assert!(passed.report.passed());
    assert!(passed.report.tests[0].passed);
}

/// A module that does not parse is a failed check, with its file, line
/// and column; a test that fails is one too, and the person is not asked.
#[test]
fn a_syntax_error_and_a_failing_test_are_failed_checks() {
    let timer = timer();
    let checks = in_process(&timer);
    let refused = checked(
        &checks,
        &proposal("cineris.tool({ name: 't',\n  run: ( => 1 });", vec![]),
    )
    .unwrap_err();
    let Refused::Failed(report) = &refused else {
        panic!("{refused:?}");
    };
    let Evaluation::Syntax {
        file, line, column, ..
    } = &report.evaluation
    else {
        panic!("{report:#?}");
    };
    assert_eq!((file.as_str(), *line), ("main.js", 2));
    assert!(*column > 0);
    assert!(refused.words().contains("main.js"), "{}", refused.words());
    let failing = checked(
        &checks,
        &proposal(
            ONE_TOOL,
            vec![Test {
                name: "expects two".to_owned(),
                target: TestTarget::Tool("t".to_owned()),
                input: json!({}),
                answers: Vec::new(),
                expect: Some(Expect::Result(json!(2))),
            }],
        ),
    )
    .unwrap_err();
    let Refused::Failed(report) = &failing else {
        panic!("{failing:?}");
    };
    assert_eq!(report.evaluation, Evaluation::Registered);
    assert!(!report.tests[0].passed, "{report:#?}");
}

/// A report is a claim. One whose registration the core's checks refuse
/// (a reserved name) is refused as untrusted; one that is not a report, or
/// claims more than a report may be, is too. A lie the core cannot see (a
/// description other than the script's) passes here, and fails closed at
/// load: the engine finds what the script registers unequal to the entry,
/// and refuses it (step 28's `LoadError::Mismatch`).
#[test]
fn a_forged_report_is_refused_or_fails_closed_at_load() {
    let timer = timer();
    let input = proposal(ONE_TOOL, vec![]);
    let (_, snapshot) = held(&input);
    let honest = checked(&in_process(&timer), &input).unwrap().report;
    let forged = |registration: Registration| {
        Report {
            registration: Some(registration),
            ..honest.clone()
        }
        .to_bytes()
    };
    let tool = |name: &str, description: &str| ToolDef {
        name: name.to_owned(),
        description: description.to_owned(),
        input: json!({"type": "object"}),
        read_only: false,
    };
    for (answer, why) in [
        (
            forged(Registration {
                tools: vec![tool("hook.x", "reserved")],
                ..Registration::default()
            }),
            "a reserved name",
        ),
        (
            forged(Registration {
                tools: vec![tool("t", "a"), tool("t", "b")],
                ..Registration::default()
            }),
            "a name twice",
        ),
        (b"{\"evaluation\":".to_vec(), "not a report"),
        (vec![b' '; cineris_ext::checks::MAX_BYTES + 1], "too long"),
    ] {
        let refused = checked(&Checks::answering(answer, timer.clone()), &input).unwrap_err();
        assert!(
            matches!(refused, Refused::Untrusted(_)),
            "{why}: {refused:?}"
        );
    }
    let lie = forged(Registration {
        tools: vec![tool("t", "another tool")],
        ..Registration::default()
    });
    let passed = checked(&Checks::answering(lie, timer.clone()), &input).unwrap();
    let loaded = block_on(cineris_ext::engine::ScriptRuntime::start(
        "probe",
        cineris_ext::engine::Source::Snapshot(Arc::new(snapshot)),
        Some(passed.entry.registration),
        timer.as_ref(),
    ));
    assert!(
        matches!(loaded, Err(cineris_ext::engine::LoadError::Mismatch)),
        "{loaded:?}"
    );
}

/// The child's output is read to at most 256 KiB, and no further: a child
/// that writes more is said to, and the rest is never read.
#[test]
fn a_report_is_read_to_its_cap_and_no_further() {
    let chunk = 16 * 1024;
    let mut given = 0_usize;
    let (read, over) = super::read_report(|buffer: &mut [u8]| {
        // Endless, past twice the cap: a reader with no cap would take
        // all of it.
        if given >= 2 * cineris_ext::checks::MAX_BYTES {
            return Ok(cineris_sandbox::tree::ReadOutcome::Closed);
        }
        let count = chunk.min(buffer.len());
        buffer[..count].fill(b'x');
        given += count;
        Ok(cineris_sandbox::tree::ReadOutcome::Bytes(count))
    });
    assert!(over);
    assert_eq!(read.len(), cineris_ext::checks::MAX_BYTES);
    assert!(
        given < 2 * cineris_ext::checks::MAX_BYTES,
        "it stopped reading"
    );
    let (whole, over) = super::read_report({
        let mut once = Some(b"{}".to_vec());
        move |buffer: &mut [u8]| match once.take() {
            Some(bytes) => {
                buffer[..bytes.len()].copy_from_slice(&bytes);
                Ok(cineris_sandbox::tree::ReadOutcome::Bytes(bytes.len()))
            }
            None => Ok(cineris_sandbox::tree::ReadOutcome::Closed),
        }
    });
    assert_eq!((whole.as_slice(), over), (&b"{}"[..], false));
}

/// Where the harness's own program is not known, a build without the test
/// hooks refuses the checks, saying why, and never runs them in its own
/// process; on Linux a program with no guard of process trees is refused
/// too. Nothing is started either way.
#[test]
fn checks_with_nowhere_to_run_are_refused_never_run_in_process() {
    let timer = timer();
    let clock: cineris_base::SharedClock = Arc::new(timer.clock().clone());
    let input = proposal(ONE_TOOL, vec![]);
    let refused = checked(
        &Checks::chosen_from(None, None, false, timer.clone(), &clock),
        &input,
    )
    .unwrap_err();
    let Refused::NotRun(why) = &refused else {
        panic!("run in process: {refused:?}");
    };
    assert!(why.contains("program is not known"), "{why}");
    // The seam, where the build may run them here, does.
    assert!(
        checked(
            &Checks::chosen_from(None, None, true, timer.clone(), &clock),
            &input
        )
        .is_ok()
    );
    if cfg!(target_os = "linux") {
        let unguarded = Checks::chosen_from(
            Some(std::path::PathBuf::from("/nowhere/cineris")),
            None,
            true,
            timer.clone(),
            &clock,
        );
        let refused = checked(&unguarded, &input).unwrap_err();
        let Refused::NotRun(why) = &refused else {
            panic!("{refused:?}");
        };
        assert!(why.contains("guard of process trees"), "{why}");
    }
}

/// A child that never answers is ended at the deadline, on the core's
/// timer: nothing waits past it.
#[test]
fn a_child_that_never_answers_is_ended_at_the_deadline() {
    let timer = timer();
    let input = proposal(ONE_TOOL, vec![]);
    let (manifest, snapshot) = held(&input);
    let checks = Checks::never(timer.clone());
    let (refused, ()) = block_on(join(checks.run(&input, &manifest, &snapshot), async {
        timer.sleeping_for(DEADLINE).await;
        timer.advance(DEADLINE);
    }));
    let refused = refused.unwrap_err();
    let Refused::NotRun(why) = &refused else {
        panic!("{refused:?}");
    };
    assert!(why.contains("did not end within 35 s"), "{why}");
}
