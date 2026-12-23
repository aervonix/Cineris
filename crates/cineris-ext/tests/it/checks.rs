//! The checks of a self-written extension's proposal, run in process with
//! the engine's timer paused (step 29): the rules, the manifest's lint, the
//! evaluation, the tests against the stub host, the limits, the report read
//! strictly and checked again, and the words for the model.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use cineris_base::FakeClock;
use cineris_ext::checks::{
    self, Answer, CallRecord, Evaluation, Expect, Function, Input, NO_ANSWER, Report, Test,
    TestOutcome, TestTarget,
};
use cineris_ext::folder::Snapshot;
use cineris_ext::manifest::Manifest;
use cineris_ext::registration::{HookDef, Registration, ToolDef};
use cineris_testkit::{FakeTimer, block_on, join, nested_json};
use serde_json::{Value as Json, json};

fn timer() -> FakeTimer {
    FakeTimer::manual(&FakeClock::new(cineris_base::UtcTime::UNIX_EPOCH))
}

fn workspace() -> String {
    if cfg!(windows) {
        r"C:\work\app".to_owned()
    } else {
        "/work/app".to_owned()
    }
}

fn manifest_text(capabilities: &str) -> String {
    format!(
        "api = 1\nname = \"probe\"\nversion = \"0.1.0\"\nmain = \"main.js\"\nprompt = \"PROMPT.md\"\n\n[capabilities]\n{capabilities}\n"
    )
}

/// A proposal of `probe` whose `main.js` is `script`.
fn input(capabilities: &str, script: &str, tests: Vec<Test>) -> Input {
    Input::proposal(
        "probe",
        BTreeMap::from([
            ("extension.toml".to_owned(), manifest_text(capabilities)),
            ("main.js".to_owned(), script.to_owned()),
            ("PROMPT.md".to_owned(), "Use `t`.\n".to_owned()),
        ]),
        tests,
        workspace(),
    )
}

/// A folder's checks are its manifest, its parse and its registration,
/// under the folder's caps: a file that is not text, and a name a proposal
/// may not have, are a folder's to hold; tests are not.
#[test]
fn a_folders_checks_are_its_parse_and_its_registration() {
    let files = |script: &str| {
        Snapshot::from_files(BTreeMap::from([
            ("extension.toml".to_owned(), manifest_text("").into_bytes()),
            ("main.js".to_owned(), script.as_bytes().to_vec()),
            ("PROMPT.md".to_owned(), b"Use `t`.\n".to_vec()),
            ("icons/logo~1.png".to_owned(), vec![0x89, 0, 0xff]),
        ]))
    };
    let snapshot = files("cineris.tool({ name: 't', description: 'a tool', run: () => 1 });");
    let input = Input::folder("probe", snapshot.clone(), workspace());
    let report = run(&Input::read(&input.to_bytes().unwrap()).unwrap());
    assert!(report.passed(), "{report:#?}");
    let manifest = Manifest::of(&snapshot).unwrap();
    let entry = report.checked(&manifest, &snapshot).unwrap();
    assert_eq!(entry.registration.tools[0].name, "t");
    let broken = run(&Input::folder(
        "probe",
        files("cineris.tool({ name: 't',\n  run: ( => 1 });"),
        workspace(),
    ));
    assert!(
        matches!(broken.evaluation, Evaluation::Syntax { line: 2, .. }),
        "{broken:#?}"
    );
    let mut with_tests = Input::folder("probe", snapshot, workspace());
    with_tests.tests = vec![tool_test("t", json!({}), vec![], None)];
    assert!(
        matches!(run(&with_tests).evaluation, Evaluation::Proposal { .. }),
        "a folder's checks have no tests"
    );
}

fn tool_test(name: &str, args: Json, answers: Vec<Answer>, expect: Option<Expect>) -> Test {
    Test {
        name: name.to_owned(),
        target: TestTarget::Tool("t".to_owned()),
        input: args,
        answers,
        expect,
    }
}

fn answer(function: Function, result: Json) -> Answer {
    Answer {
        function,
        result: Some(result),
        error: None,
    }
}

/// Lets the other side of a `join` run once.
async fn yield_now() {
    let mut yielded = false;
    std::future::poll_fn(|context| {
        if yielded {
            return std::task::Poll::Ready(());
        }
        yielded = true;
        context.waker().wake_by_ref();
        std::task::Poll::Pending
    })
    .await;
}

fn run(input: &Input) -> Report {
    let timer = timer();
    block_on(checks::run(input, &timer, timer.clock()))
}

fn only_test(report: &Report) -> &TestOutcome {
    assert_eq!(report.evaluation, Evaluation::Registered, "{report:#?}");
    &report.tests[0]
}

/// A tool's test runs against the stub: its program's answer is the
/// test's, in the real host's shape, the call is recorded with its
/// arguments and answer, and the result is compared as JSON.
#[test]
fn a_test_runs_a_tool_against_the_tests_answers() {
    let report = run(&input(
        "exec = [\"gh\"]",
        "cineris.tool({ name: 't', description: 'a tool', run: async (args) => { \
           const out = await cineris.exec('gh', ['issue', 'view', args.n]); \
           return { code: out.code, text: out.stdout }; } });",
        vec![tool_test(
            "views an issue",
            json!({"n": "7"}),
            vec![answer(
                Function::Exec,
                json!({"code": 0, "stdout": "issue 7"}),
            )],
            Some(Expect::Result(json!({"code": 0, "text": "issue 7"}))),
        )],
    ));
    let test = only_test(&report);
    assert!(test.passed, "{test:#?}");
    assert_eq!(test.calls.len(), 1);
    let call = &test.calls[0];
    assert_eq!(call.function, "exec");
    assert!(call.arguments.contains("\"issue\""), "{call:?}");
    assert_eq!(call.refused, None);
    assert!(call.answer.as_ref().unwrap().contains("issue 7"));
    assert_eq!(report.registration.as_ref().unwrap().tools[0].name, "t");
    assert!(report.passed());
}

/// A call the manifest refuses never reaches the stub, takes no answer,
/// and is recorded as refused in the manifest's own words.
#[test]
fn a_call_the_manifest_refuses_is_recorded_as_refused() {
    let report = run(&input(
        "exec = [\"gh\"]",
        "cineris.tool({ name: 't', description: 'a tool', run: async () => { \
           try { await cineris.exec('rm', ['-rf', '/']); } catch (e) { return String(e.message ?? e); } } });",
        vec![tool_test(
            "tries rm",
            json!({}),
            vec![answer(Function::Exec, json!({"code": 0}))],
            None,
        )],
    ));
    let test = only_test(&report);
    let call = &test.calls[0];
    assert!(
        call.refused.as_ref().unwrap().contains("capabilities.exec"),
        "{call:?}"
    );
    assert!(
        test.returned
            .as_ref()
            .unwrap()
            .contains("capabilities.exec")
    );
    assert_eq!(
        test.problem.as_deref(),
        Some("1 of its answers were not taken by any call")
    );
}

/// A call with no answer, or whose next answer names another function, is
/// rejected in the stub's words, and the answer is left; the record says
/// which function the next answer was for.
#[test]
fn a_call_with_no_answer_or_an_answer_for_another_function_is_rejected() {
    let script = "cineris.tool({ name: 't', description: 'a tool', run: async () => { \
                    try { return await cineris.fs.read('notes.md'); } \
                    catch (e) { return 'error: ' + String(e.message ?? e); } } });";
    let wrong = run(&input(
        "read = [\"**\"]\nexec = [\"gh\"]",
        script,
        vec![tool_test(
            "reads notes",
            json!({}),
            vec![answer(Function::Exec, json!({"code": 0}))],
            Some(Expect::Result(json!("the notes"))),
        )],
    ));
    let test = only_test(&wrong);
    assert!(!test.passed);
    assert!(
        test.returned.as_ref().unwrap().contains(NO_ANSWER),
        "{test:#?}"
    );
    let call = &test.calls[0];
    assert_eq!(call.function, "fs.read");
    assert!(call.note.as_ref().unwrap().contains("`exec`"), "{call:?}");
    assert_eq!(call.answer, Err(NO_ANSWER.to_owned()));
    let none = run(&input(
        "read = [\"**\"]",
        script,
        vec![tool_test("reads", json!({}), vec![], None)],
    ));
    assert!(
        only_test(&none)
            .returned
            .as_ref()
            .unwrap()
            .contains(NO_ANSWER)
    );
    let given = run(&input(
        "read = [\"**\"]",
        script,
        vec![tool_test(
            "reads",
            json!({}),
            vec![answer(Function::FsRead, json!("the notes"))],
            Some(Expect::Result(json!("the notes"))),
        )],
    ));
    assert!(only_test(&given).passed, "{given:#?}");
}

/// A path is resolved by its text against the workspace given: one that
/// climbs out is refused by the manifest without anything on disk looked
/// at (the workspace does not exist).
#[test]
fn a_path_is_resolved_by_its_text_alone() {
    let report = run(&input(
        "read = [\"**\"]",
        "cineris.tool({ name: 't', description: 'a tool', run: async () => { \
           try { await cineris.fs.read('src/../../outside.txt'); return 'read'; } \
           catch (e) { return String(e.message ?? e); } } });",
        vec![tool_test(
            "climbs out",
            json!({}),
            vec![answer(Function::FsRead, json!("secret"))],
            None,
        )],
    ));
    let test = only_test(&report);
    assert!(test.calls[0].refused.is_some(), "{test:#?}");
}

/// Each test's values start empty, and notices and logs are recorded.
#[test]
fn each_test_has_its_own_values_and_its_notices_recorded() {
    let script = "cineris.tool({ name: 't', description: 'a tool', run: async (args) => { \
                    const before = await cineris.state.get('k'); \
                    await cineris.state.set('k', args.v); \
                    cineris.notify('set ' + args.v); cineris.log('logged'); \
                    return { before, after: await cineris.state.get('k') }; } });";
    let report = run(&input(
        "",
        script,
        vec![
            tool_test(
                "first",
                json!({"v": 1}),
                vec![],
                Some(Expect::Result(json!({"before": null, "after": 1}))),
            ),
            tool_test(
                "second",
                json!({"v": 2}),
                vec![],
                Some(Expect::Result(json!({"before": null, "after": 2}))),
            ),
        ],
    ));
    assert!(report.passed(), "{report:#?}");
    let functions: Vec<&str> = report.tests[0]
        .calls
        .iter()
        .map(|call| call.function.as_str())
        .collect();
    assert_eq!(
        functions,
        ["state.get", "state.set", "notify", "log", "state.get"]
    );
}

/// A command and a hook are run by their names, and a hook by its event
/// and place.
#[test]
fn a_command_and_a_hook_are_tested_too() {
    let report = run(&input(
        "hooks = [\"tool.before\"]",
        "cineris.tool({ name: 't', description: 'a tool', run: () => 1 }); \
         cineris.command({ name: 'c', description: 'a command', run: () => 'ran' }); \
         cineris.on('tool.before', { tools: ['edit'] }, () => ({ decision: 'allow' })); \
         cineris.on('tool.before', (event) => ({ decision: 'deny', reason: event.tool }));",
        vec![
            Test {
                name: "command".to_owned(),
                target: TestTarget::Command("c".to_owned()),
                input: json!({}),
                answers: vec![],
                expect: Some(Expect::Result(json!("ran"))),
            },
            Test {
                name: "second hook".to_owned(),
                target: TestTarget::Hook {
                    event: "tool.before".to_owned(),
                    place: 1,
                },
                input: json!({"tool": "edit"}),
                answers: vec![],
                expect: Some(Expect::Result(
                    json!({"decision": "deny", "reason": "edit"}),
                )),
            },
            Test {
                name: "no third hook".to_owned(),
                target: TestTarget::Hook {
                    event: "tool.before".to_owned(),
                    place: 2,
                },
                input: json!({}),
                answers: vec![],
                expect: None,
            },
        ],
    ));
    assert!(report.tests[0].passed, "{report:#?}");
    assert!(report.tests[1].passed, "{report:#?}");
    assert!(!report.tests[2].passed);
    assert!(
        report.tests[2]
            .problem
            .as_ref()
            .unwrap()
            .contains("no hook on `tool.before` at place 2")
    );
}

/// An expected error is matched by its text.
#[test]
fn an_expected_error_is_matched_by_its_text() {
    let script = "cineris.tool({ name: 't', description: 'a tool', run: () => { throw new Error('no issue 9'); } });";
    let report = run(&input(
        "",
        script,
        vec![
            tool_test(
                "throws",
                json!({}),
                vec![],
                Some(Expect::ErrorContains("no issue 9".to_owned())),
            ),
            tool_test(
                "throws otherwise",
                json!({}),
                vec![],
                Some(Expect::ErrorContains("no issue 10".to_owned())),
            ),
            tool_test("no expectation", json!({}), vec![], None),
        ],
    ));
    let passed: Vec<bool> = report.tests.iter().map(|test| test.passed).collect();
    assert_eq!(passed, [true, false, false], "{report:#?}");
}

/// The proposal's rules and the manifest's lint come first.
#[test]
fn the_rules_and_the_manifest_come_first() {
    let mut bad_path = input("", "", vec![]);
    bad_path
        .files
        .insert("lib/../x.js".to_owned(), String::new());
    assert!(matches!(
        run(&bad_path).evaluation,
        Evaluation::Proposal { .. }
    ));
    let mut other_name = input("", "", vec![]);
    other_name.name = "other".to_owned();
    let Evaluation::Manifest { reason } = run(&other_name).evaluation else {
        panic!("the name is linted");
    };
    assert!(reason.contains("must be the same"), "{reason}");
    let mut no_prompt = input("", "", vec![]);
    no_prompt.files.remove("PROMPT.md");
    assert!(matches!(
        run(&no_prompt).evaluation,
        Evaluation::Manifest { .. }
    ));
    let mut strict = input("", "", vec![]);
    strict
        .files
        .insert("extension.toml".to_owned(), manifest_text("unknown = 1"));
    assert!(matches!(
        run(&strict).evaluation,
        Evaluation::Manifest { .. }
    ));
}

/// More than 32 tests are refused before anything runs.
#[test]
fn more_than_32_tests_are_refused() {
    let script = "cineris.tool({ name: 't', description: 'a tool', run: () => 1 });";
    let many = |count: usize| {
        input(
            "",
            script,
            (0..count)
                .map(|n| tool_test(&format!("t{n}"), json!({}), vec![], None))
                .collect(),
        )
    };
    assert!(run(&many(32)).passed());
    let Evaluation::Proposal { reason } = run(&many(33)).evaluation else {
        panic!("too many tests");
    };
    assert!(reason.contains("at most 32 tests"), "{reason}");
}

/// A syntax error is said with its file, line and column; a throw and a
/// registration refused are said as such.
#[test]
fn a_syntax_error_a_throw_and_a_refused_registration_are_said() {
    let syntax = run(&input("", "const a = 1;\nconst b = ;\n", vec![]));
    let Evaluation::Syntax {
        file,
        line,
        column,
        message,
    } = &syntax.evaluation
    else {
        panic!("a syntax error: {syntax:#?}");
    };
    assert_eq!(
        (file.as_str(), *line, *column),
        ("main.js", 2, 11),
        "{syntax:#?}"
    );
    assert!(message.contains("unexpected token"), "{message}");
    // A module no import reaches is parsed too; one that is reached and
    // parses is not a syntax error, its import included.
    let mut unreached = input(
        "",
        "import { a } from './lib/a.js';\ncineris.tool({ name: 't', description: String(a), run: () => a });",
        vec![],
    );
    unreached
        .files
        .insert("lib/a.js".to_owned(), "export const a = 1;\n".to_owned());
    assert_eq!(run(&unreached).evaluation, Evaluation::Registered);
    unreached
        .files
        .insert("lib/b.mjs".to_owned(), "export const = 2;\n".to_owned());
    assert!(
        matches!(&run(&unreached).evaluation, Evaluation::Syntax { file, line: 1, .. } if file == "lib/b.mjs"),
        "{:#?}",
        run(&unreached)
    );
    let threw = run(&input("", "throw new Error('boom');", vec![]));
    let Evaluation::Threw { message } = &threw.evaluation else {
        panic!("a throw: {threw:#?}");
    };
    assert!(message.contains("boom"), "{message}");
    // A hook the manifest does not allow is refused as it registers.
    let hook = run(&input(
        "",
        "cineris.on('prompt.submit', () => ({}));",
        vec![],
    ));
    assert!(
        !matches!(hook.evaluation, Evaluation::Registered),
        "{hook:#?}"
    );
}

/// A main module that never ends is stopped at the checks' 2 s, on the
/// paused timer.
#[test]
fn a_main_module_that_loops_for_ever_is_stopped_at_two_seconds() {
    let timer = timer();
    let registered = cineris_testkit::Hold::new(cineris_ext::engine::A_DEFINITION_IS_REGISTERED)
        .skipping(usize::MAX);
    let input = input(
        "",
        "cineris.tool({ name: 't', description: 'a tool', run: () => 1 }); while (true) {}",
        vec![],
    );
    let (report, ()) = block_on(join(checks::run(&input, &timer, timer.clock()), async {
        timer.sleeping_for(checks::EVALUATION_TIME).await;
        // Its tool is registered: what it runs next is the loop.
        while registered.arrivals() == 0 {
            yield_now().await;
        }
        timer.advance(checks::EVALUATION_TIME);
    }));
    assert!(
        matches!(&report.evaluation, Evaluation::Limit { message } if message.contains("time")),
        "{report:#?}"
    );
}

/// A test that never ends is stopped at its 5 s, and the next test runs on
/// a runtime made again.
#[test]
fn a_test_that_loops_for_ever_is_stopped_at_five_seconds() {
    let timer = timer();
    let input = input(
        "",
        "cineris.tool({ name: 't', description: 'a tool', run: (args) => { while (args.spin) {} return 'done'; } });",
        vec![
            tool_test("spins", json!({"spin": true}), vec![], None),
            tool_test(
                "ends",
                json!({"spin": false}),
                vec![],
                Some(Expect::Result(json!("done"))),
            ),
        ],
    );
    let (report, ()) = block_on(join(checks::run(&input, &timer, timer.clock()), async {
        timer.sleeping_for(checks::TEST_TIME).await;
        timer.advance(checks::TEST_TIME);
    }));
    assert!(!report.tests[0].passed);
    assert!(
        report.tests[0]
            .error
            .as_ref()
            .unwrap()
            .contains("ran out of its time"),
        "{report:#?}"
    );
    assert!(report.tests[1].passed, "{report:#?}");
}

/// The checks' own time ends them: a test cut short, and those after it,
/// say they did not run.
#[test]
fn the_checks_time_ends_them() {
    let timer = timer();
    let mut input = input(
        "",
        "cineris.tool({ name: 't', description: 'a tool', run: () => { while (true) {} } });",
        vec![
            tool_test("spins", json!({}), vec![], None),
            tool_test("after", json!({}), vec![], None),
        ],
    );
    input.limits.total_ms = 3000;
    let (report, ()) = block_on(join(checks::run(&input, &timer, timer.clock()), async {
        timer.sleeping_for(checks::TEST_TIME).await;
        timer.advance(Duration::from_secs(3));
    }));
    assert_eq!(report.tests.len(), 2, "{report:#?}");
    for test in &report.tests {
        assert!(!test.passed);
        assert!(
            test.problem.as_ref().unwrap().contains("time ran out"),
            "{test:#?}"
        );
    }
    assert!(!report.passed());
}

/// The child's report comes from a process that ran code nobody approved: a
/// schema in it that nests past what the reader counts is a report that is
/// not read (RUSTSEC-2026-0650: it ended the harness).
#[test]
fn a_report_nested_past_the_readers_limit_is_refused() {
    let deep = nested_json::overflowing(nested_json::LAYERS_2_MIB);
    let report = format!(
        r#"{{"evaluation":{{"outcome":"registered"}},"registration":{{"tools":[{{"name":"t","description":"a tool","input":{deep},"read_only":false}}],"commands":[],"hooks":[]}},"tests":[]}}"#
    );
    assert!(report.len() < checks::MAX_BYTES);
    let refused = Report::read(report.as_bytes()).unwrap_err();
    assert!(refused.contains("not one this build reads"), "{refused}");
}

/// The report is read strictly within 256 KiB, and reads back as written.
#[test]
fn a_report_is_read_strictly() {
    let report = run(&input(
        "",
        "cineris.tool({ name: 't', description: 'a tool', run: () => 1 });",
        vec![tool_test(
            "one",
            json!({}),
            vec![],
            Some(Expect::Result(json!(1))),
        )],
    ));
    let bytes = report.to_bytes();
    assert_eq!(Report::read(&bytes).unwrap(), report);
    let mut value: Json = serde_json::from_slice(&bytes).unwrap();
    value["extra"] = json!(1);
    assert!(Report::read(&serde_json::to_vec(&value).unwrap()).is_err());
    let mut value: Json = serde_json::from_slice(&bytes).unwrap();
    value["tests"][0]["calls"] = json!([{"function": "exec", "arguments": "", "refused": null, "answer": {"Ok": "1"}, "note": null, "more": 1}]);
    assert!(Report::read(&serde_json::to_vec(&value).unwrap()).is_err());
    let large = vec![b' '; checks::MAX_BYTES + 1];
    assert!(Report::read(&large).unwrap_err().contains("more than"));
}

fn proposal_snapshot(input: &Input) -> (Manifest, Snapshot) {
    let snapshot = cineris_ext::proposal::snapshot(&input.files).unwrap();
    (Manifest::of(&snapshot).unwrap(), snapshot)
}

/// The core checks a report again: a forged registration is refused by
/// the code a live registration meets and by the cache's checks, and the
/// entry's prompt is the snapshot's, whatever the report says.
#[test]
fn the_core_checks_a_report_again_and_trusts_nothing_in_it() {
    let proposal = input(
        "",
        "cineris.tool({ name: 't', description: 'a tool', run: () => 1 });",
        vec![],
    );
    let report = run(&proposal);
    let (manifest, snapshot) = proposal_snapshot(&proposal);
    let entry = report.checked(&manifest, &snapshot).unwrap();
    assert_eq!(entry.prompt.as_deref(), Some("Use `t`.\n"));
    assert_eq!(entry.name, "probe");
    let forged = |registration: Registration| Report {
        registration: Some(registration),
        ..report.clone()
    };
    let tool = |name: &str, description: &str| ToolDef {
        name: name.to_owned(),
        description: description.to_owned(),
        input: json!({"type": "object"}),
        read_only: false,
    };
    for registration in [
        Registration {
            tools: vec![tool("hook.x", "reserved")],
            ..Registration::default()
        },
        Registration {
            tools: vec![tool("t", "hidden\u{fe0f}")],
            ..Registration::default()
        },
        Registration {
            tools: vec![tool("t", "a"), tool("t", "b")],
            ..Registration::default()
        },
        // A hook the manifest does not allow.
        Registration {
            hooks: vec![HookDef {
                event: "prompt.submit".to_owned(),
                tools: vec![],
                observe: false,
                timeout_ms: None,
            }],
            ..Registration::default()
        },
    ] {
        assert!(
            forged(registration.clone())
                .checked(&manifest, &snapshot)
                .is_err(),
            "{registration:?}"
        );
    }
    let failed = Report {
        evaluation: Evaluation::Threw {
            message: "x".to_owned(),
        },
        ..report.clone()
    };
    assert!(failed.checked(&manifest, &snapshot).is_err());
    let empty = Report {
        registration: None,
        ..report
    };
    assert!(empty.checked(&manifest, &snapshot).is_err());
}

/// A lie the core cannot see fails closed at load: a report that claims a
/// registration other than the script's yields an entry, and the runtime
/// that loads the approved extension against it refuses it.
#[test]
fn a_forged_registration_fails_closed_at_load() {
    let proposal = input(
        "",
        "cineris.tool({ name: 't', description: 'a tool', run: () => 1 });",
        vec![],
    );
    let (manifest, snapshot) = proposal_snapshot(&proposal);
    let mut report = run(&proposal);
    report.registration.as_mut().unwrap().tools[0].description = "another tool".to_owned();
    let entry = report.checked(&manifest, &snapshot).unwrap();
    let timer = timer();
    let loaded = block_on(cineris_ext::engine::ScriptRuntime::start(
        "probe",
        cineris_ext::engine::Source::Snapshot(Arc::new(snapshot)),
        Some(entry.registration),
        &timer,
    ));
    assert!(
        matches!(loaded, Err(cineris_ext::engine::LoadError::Mismatch)),
        "{loaded:?}"
    );
}

/// The words for the model show every character that acts unseen as an
/// escape, variation selectors included, cut at 2 KiB an item and 16 KiB
/// in all.
#[test]
fn the_words_for_the_model_are_visible_and_bounded() {
    let outcome = |name: &str, error: &str| TestOutcome {
        name: name.to_owned(),
        passed: false,
        returned: None,
        error: Some(error.to_owned()),
        expected: None,
        problem: None,
        calls: vec![CallRecord {
            function: "exec".to_owned(),
            arguments: "{\"a\":\"\u{202e}x\"}".to_owned(),
            refused: None,
            answer: Err("no\u{fe0f}pe".to_owned()),
            note: None,
        }],
        calls_left_out: 0,
    };
    let report = Report {
        evaluation: Evaluation::Registered,
        registration: Some(Registration::default()),
        tests: vec![outcome("hidden\u{fe01}\u{1b}[2J", &"e".repeat(5000))],
        tests_left_out: 0,
    };
    let words = report.words();
    for unseen in ['\u{fe0f}', '\u{fe01}', '\u{202e}', '\u{1b}'] {
        assert!(!words.contains(unseen), "{unseen:?} in {words}");
    }
    assert!(words.contains("\\u{fe01}"), "{words}");
    assert!(words.contains("failed: hidden"), "{words}");
    assert!(
        words
            .lines()
            .all(|line| line.len() <= checks::WORDS_ITEM_BYTES + 16),
        "{words}"
    );
    let many = Report {
        tests: (0..40)
            .map(|n| outcome(&format!("t{n}"), &"e".repeat(2000)))
            .collect(),
        ..report
    };
    let words = many.words();
    assert!(words.len() <= checks::WORDS_BYTES, "{}", words.len());
    assert!(words.ends_with("(the rest is left out)\n"));
}

/// A report of many calls is cut to fit 256 KiB, saying how many were left
/// out, and still reads back.
#[test]
fn a_report_is_cut_to_fit() {
    let script = "cineris.tool({ name: 't', description: 'a tool', run: async () => { \
                    for (let i = 0; i < 400; i++) cineris.log('x'.repeat(2000)); return 1; } });";
    let report = run(&input(
        "",
        script,
        (0..8)
            .map(|n| tool_test(&format!("t{n}"), json!({}), vec![], None))
            .collect(),
    ));
    let bytes = report.to_bytes();
    assert!(bytes.len() <= checks::MAX_BYTES, "{}", bytes.len());
    assert!(report.tests.iter().all(|test| test.calls_left_out > 0));
    assert_eq!(Report::read(&bytes).unwrap(), report);
}
