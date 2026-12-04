//! The parent's side of the checks, through the seam that runs them in
//! this process, and through children that answer what a test gives them
//! or never answer, with the timer paused; and, in the `sys_` tests, with
//! a real child that never answers: this test binary, entered as a child.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use cineris_base::FakeClock;
use cineris_ext::checks::{
    Evaluation, Expect, Input, MAX_CALLS, MAX_TESTS, Report, Test, TestTarget, WORDS_BYTES,
};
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

/// What a forged report says reaches the words only made visible and cut:
/// the reader's refusal quotes none of it, and a reason the core gives is
/// shown as the report's own texts are.
#[test]
fn untrusted_words_are_made_visible_and_cut() {
    let field = format!("\u{202e}\u{fe0f}{}", "x".repeat(100 * 1024));
    let mut object = serde_json::Map::new();
    object.insert(field, json!(1));
    let forged = serde_json::to_vec(&serde_json::Value::Object(object)).unwrap();
    let why = Report::read(&forged).unwrap_err();
    assert!(!why.contains("xxx"), "the refusal quotes the report: {why}");
    let said = format!("\u{202e}\u{fe0f}{}", "y".repeat(100 * 1024));
    for refused in [
        Refused::Untrusted(why),
        Refused::Untrusted(said.clone()),
        Refused::NotRun(said),
    ] {
        let words = refused.words();
        assert!(!words.contains('\u{202e}'), "{refused:?}");
        assert!(!words.contains('\u{fe0f}'), "{refused:?}");
        assert!(words.len() <= WORDS_BYTES, "{} bytes", words.len());
    }
}

/// A report whose counts of tests or calls left out are more than a run of
/// the checks can give is refused when read; one within them is counted
/// without overflowing.
#[test]
fn a_forged_count_left_out_is_refused_when_read() {
    let test = json!({"name": "t", "passed": true, "returned": null, "error": null,
        "expected": null, "problem": null, "calls": []});
    let report = |tests_left_out: serde_json::Value, calls_left_out: serde_json::Value| {
        let mut test = test.clone();
        test["calls_left_out"] = calls_left_out;
        serde_json::to_vec(&json!({
            "evaluation": {"outcome": "registered"},
            "registration": null,
            "tests": [test],
            "tests_left_out": tests_left_out,
        }))
        .unwrap()
    };
    for (tests, calls) in [
        (json!(u64::MAX), json!(0)),
        (json!(MAX_TESTS), json!(0)),
        (json!(0), json!(u64::MAX)),
        (json!(0), json!(MAX_CALLS + 1)),
    ] {
        let why = Report::read(&report(tests.clone(), calls.clone())).unwrap_err();
        assert!(why.contains("counts more"), "{tests} {calls}: {why}");
    }
    // A registration that counts other tests than were given is a lie.
    let given = proposal(
        ONE_TOOL,
        vec![Test {
            name: "t".to_owned(),
            target: TestTarget::Tool("t".to_owned()),
            input: json!({}),
            answers: Vec::new(),
            expect: None,
        }],
    );
    for counted in [json!(0), json!(1)] {
        let forged = serde_json::to_vec(&json!({
            "evaluation": {"outcome": "registered"},
            "registration": null,
            "tests": [],
            "tests_left_out": counted,
        }))
        .unwrap();
        let checks = Checks::answering(forged, timer());
        let refused = checked(&checks, &given).unwrap_err();
        if counted == 0 {
            let Refused::Untrusted(why) = &refused else {
                panic!("{refused:?}");
            };
            assert!(why.contains("counts 0 tests, and 1 were given"), "{why}");
        } else {
            assert!(matches!(refused, Refused::Failed(_)), "{refused:?}");
        }
    }
    let most = Report::read(&report(json!(MAX_TESTS - 1), json!(MAX_CALLS - 1))).unwrap();
    let words = Refused::Failed(Box::new(most)).words();
    assert!(
        words.contains(&format!("1 of {MAX_TESTS} passed")),
        "{words}"
    );
}

/// The argument that makes this test binary a child that never reads its
/// input and never answers.
const HANG: &str = "cin-ext-check-hang";

/// The test that becomes that child.
const ENTRY: &str = "ext::checks::tests::child_entry";

/// What the test runner runs as an ordinary test, which passes at once, and
/// what the `sys_` tests below start again as a child that hangs.
#[test]
fn child_entry() {
    if std::env::args().any(|argument| argument == HANG) {
        hang();
    }
}

fn hang() -> ! {
    loop {
        std::thread::park();
    }
}

/// How long a process test lets the child's thread take to end it, reap
/// it and remove its folder. It bounds a mistake; no test that passes
/// waits it out.
const LIMIT: Duration = Duration::from_secs(5);

/// Checks whose child is this test binary, hanging, with its folder made
/// in `scratch`; and what the child's thread says when it is done.
fn hanging(
    scratch: &cineris_testkit::scratch::Scratch,
    timer: &Arc<FakeTimer>,
) -> (Checks, std::sync::mpsc::Receiver<bool>) {
    let (done, finished) = std::sync::mpsc::channel();
    let checks = Checks::child_running(
        std::env::current_exe().unwrap(),
        ["--exact", ENTRY, "--nocapture", HANG]
            .map(std::ffi::OsString::from)
            .to_vec(),
        scratch.path().to_path_buf(),
        done,
        timer.clone(),
    );
    (checks, finished)
}

/// The child's thread is done, it had started the child, and nothing of
/// the child's folder is left.
#[expect(
    clippy::disallowed_methods,
    reason = "a test's look at its own scratch folder, which nothing else writes"
)]
fn ended_and_removed(finished: &std::sync::mpsc::Receiver<bool>, scratch: &std::path::Path) {
    let started = finished
        .recv_timeout(LIMIT)
        .expect("the child's tree was ended and reaped, and its folder removed");
    assert!(started, "the child was never started");
    let left: Vec<_> = std::fs::read_dir(scratch)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert!(left.is_empty(), "{left:?}");
}

/// A real child that never answers is ended at the deadline on the core's
/// timer, reaped, and its folder removed.
#[test]
fn sys_a_child_past_the_deadline_is_ended_and_its_folder_removed() {
    let scratch =
        cineris_testkit::scratch::Scratch::outside("cineris-core-unit", "ext_check_deadline");
    let timer = timer();
    let (checks, finished) = hanging(&scratch, &timer);
    let input = proposal(ONE_TOOL, vec![]);
    let (manifest, snapshot) = held(&input);
    let (refused, ()) = block_on(join(checks.run(&input, &manifest, &snapshot), async {
        // The deadline is waited for only once the child has started.
        timer.sleeping_for(DEADLINE).await;
        timer.advance(DEADLINE);
    }));
    let refused = refused.unwrap_err();
    let Refused::NotRun(why) = &refused else {
        panic!("{refused:?}");
    };
    assert!(why.contains("did not end within 35 s"), "{why}");
    ended_and_removed(&finished, scratch.path());
}

/// A caller that stops waiting while the child starts (an interrupt) leaves
/// nothing running: the child it never took is ended, reaped, and its
/// folder removed.
#[test]
fn sys_a_start_nobody_waits_for_is_ended_and_its_folder_removed() {
    let scratch =
        cineris_testkit::scratch::Scratch::outside("cineris-core-unit", "ext_check_abandoned");
    let timer = timer();
    let (checks, finished) = hanging(&scratch, &timer);
    let input = proposal(ONE_TOOL, vec![]);
    let (manifest, snapshot) = held(&input);
    {
        let mut run = std::pin::pin!(checks.run(&input, &manifest, &snapshot));
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(run.as_mut().poll(&mut context).is_pending());
    }
    ended_and_removed(&finished, scratch.path());
}
