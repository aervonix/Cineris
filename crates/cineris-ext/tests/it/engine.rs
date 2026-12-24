//! The engine: a script runs and reaches nothing but the host functions,
//! registers only while it is first evaluated, and is stopped by its
//! limits without taking anything else down. No test waits: a call's time
//! is the fake timer's, moved on by the test.

use std::sync::Arc;
use std::time::Duration;

use cineris_base::path::{AbsPath, PathStyle};
use cineris_base::{CancelToken, Clock as _, FakeClock};
use cineris_ext::capability::Capabilities;
use cineris_ext::engine::{
    CallContext, CallError, Failure, Limit, LoadError, ScriptRuntime, Source, Target, register,
};
use cineris_ext::folder::Snapshot;
use cineris_ext::manifest::Manifest;
use cineris_testkit::{FakeTimer, block_on, join, nested_json};
use serde_json::{Value as Json, json};

use crate::{FakeHost, extension, snapshot};

const TIME: Duration = Duration::from_secs(7);

fn timer() -> FakeTimer {
    FakeTimer::manual(&FakeClock::new(cineris_base::UtcTime::UNIX_EPOCH))
}

fn workspace() -> AbsPath {
    AbsPath::parse("/work/app", PathStyle::Posix).unwrap()
}

fn capabilities(snapshot: &Snapshot) -> Capabilities {
    let manifest = Manifest::of(snapshot).unwrap();
    Capabilities::compile(&manifest.capabilities, &workspace()).unwrap()
}

fn start(snapshot: &Arc<Snapshot>, timer: &FakeTimer) -> Result<ScriptRuntime, LoadError> {
    block_on(ScriptRuntime::start(
        "probe",
        Source::Snapshot(Arc::clone(snapshot)),
        None,
        timer,
    ))
}

/// A tool `t` whose `run` is `body`, with these capabilities.
fn tool(capabilities: &str, body: &str) -> Arc<Snapshot> {
    extension(
        capabilities,
        &format!("cineris.tool({{ name: \"t\", description: \"a tool\", run: {body} }});"),
    )
}

fn call(
    runtime: &ScriptRuntime,
    snapshot: &Snapshot,
    host: &FakeHost,
    timer: &FakeTimer,
    input: Json,
) -> Result<Json, CallError> {
    let capabilities = capabilities(snapshot);
    let cancel = CancelToken::new();
    block_on(runtime.call(
        Target::Tool("t".to_owned()),
        input,
        CallContext {
            host,
            capabilities: &capabilities,
            time: TIME,
            timer,
            clock: timer.clock(),
            cancel: &cancel,
            asked: None,
        },
    ))
}

/// Runs the tool, moving the clock past its time once its time is
/// running: the call must end on its deadline, however it runs.
fn call_out_of_time(runtime: &ScriptRuntime, snapshot: &Snapshot, timer: &FakeTimer) -> CallError {
    let capabilities = capabilities(snapshot);
    let host = FakeHost::new();
    let cancel = CancelToken::new();
    let (result, ()) = block_on(join(
        runtime.call(
            Target::Tool("t".to_owned()),
            json!({}),
            CallContext {
                host: &host,
                capabilities: &capabilities,
                time: TIME,
                timer,
                clock: timer.clock(),
                cancel: &cancel,
                asked: None,
            },
        ),
        async {
            timer.sleeping_for(TIME).await;
            timer.advance(TIME);
            // The grace given to the thread, should it need it.
            timer.advance(Duration::from_secs(5));
        },
    ));
    result.unwrap_err()
}

#[test]
fn a_tool_runs_with_its_arguments_and_gives_json() {
    let timer = timer();
    let snapshot = tool(
        "",
        "(args) => ({ doubled: args.x * 2, words: 'a b c'.split(' ') })",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    assert_eq!(runtime.registration().tools[0].name, "t");
    let result = call(
        &runtime,
        &snapshot,
        &FakeHost::new(),
        &timer,
        json!({"x": 21}),
    )
    .unwrap();
    assert_eq!(result, json!({"doubled": 42, "words": ["a", "b", "c"]}));
}

#[test]
fn an_async_tool_awaits_host_functions_the_manifest_allows() {
    let timer = timer();
    let snapshot = tool(
        "exec = [\"gh\"]",
        "async () => { const r = await cineris.exec('gh', ['issue', 'list']); \
         const kept = await cineris.state.set('k', {n: 1}); \
         return { code: r.code, out: r.stdout, err: r.stderr, kept, back: await cineris.state.get('k') } }",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let host = FakeHost::new();
    let result = call(&runtime, &snapshot, &host, &timer, json!({})).unwrap();
    assert_eq!(
        result,
        json!({"code": 0, "out": "out", "err": "err", "kept": null, "back": {"n": 1}})
    );
    assert_eq!(
        host.asked(),
        ["exec gh issue list network=false roots=0 timeout=7000"]
    );
}

#[test]
fn a_program_the_manifest_does_not_list_never_reaches_the_host() {
    let timer = timer();
    let snapshot = tool(
        "exec = [\"gh\"]",
        "async () => { try { await cineris.exec('curl', ['https://example.com']); return 'ran' } \
         catch (e) { return String(e.message) } }",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let host = FakeHost::new();
    let result = call(&runtime, &snapshot, &host, &timer, json!({})).unwrap();
    let text = result.as_str().unwrap();
    assert!(
        text.contains("capabilities.exec") && text.contains("curl"),
        "{text}"
    );
    assert!(host.asked().is_empty(), "{:?}", host.asked());
    // `gh` by another spelling is another program.
    let snapshot = tool(
        "exec = [\"gh\"]",
        "async () => { try { await cineris.exec('/usr/bin/gh', []); return 'ran' } \
         catch (e) { return String(e.message) } }",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let result = call(&runtime, &snapshot, &host, &timer, json!({})).unwrap();
    assert!(result.as_str().unwrap().contains("capabilities.exec"));
    assert!(host.asked().is_empty());
}

#[test]
fn nothing_ambient_is_on_the_global_object() {
    let names = [
        "require",
        "process",
        "module",
        "exports",
        "std",
        "os",
        "print",
        "setTimeout",
        "setInterval",
        "setImmediate",
        "fetch",
        "XMLHttpRequest",
        "WebSocket",
        "Deno",
        "Bun",
        "performance",
        "Proxy",
        "scriptArgs",
        "gc",
        "navigator",
        "__cineris_host",
        "__cineris_register",
        "__loadScript",
    ];
    let timer = timer();
    let snapshot = tool(
        "",
        &format!(
            "() => [{}].map(([n, t]) => n + ':' + t)",
            names
                .iter()
                .map(|name| format!("['{name}', typeof globalThis['{name}']]"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let result = call(&runtime, &snapshot, &FakeHost::new(), &timer, json!({})).unwrap();
    for entry in result.as_array().unwrap() {
        let entry = entry.as_str().unwrap();
        assert!(entry.ends_with(":undefined"), "reachable: {entry}");
    }
    // What is there is the host functions and their names for `console`.
    let snapshot = tool(
        "",
        "() => [typeof cineris.exec, typeof console.log, Object.isFrozen(cineris), \
         Object.getOwnPropertyDescriptor(globalThis, 'cineris').configurable]",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let result = call(&runtime, &snapshot, &FakeHost::new(), &timer, json!({})).unwrap();
    assert_eq!(result, json!(["function", "function", true, false]));
}

#[test]
fn code_made_by_eval_and_by_function_reaches_no_more() {
    let timer = timer();
    let snapshot = tool(
        "",
        "() => [eval('typeof require'), new Function('return typeof process')(), \
         (0, eval)('typeof globalThis.__cineris_host')]",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let result = call(&runtime, &snapshot, &FakeHost::new(), &timer, json!({})).unwrap();
    assert_eq!(result, json!(["undefined", "undefined", "undefined"]));
}

#[test]
fn imports_load_only_the_extensions_own_files() {
    let timer = timer();
    let manifest = crate::manifest("");
    let files = [
        ("extension.toml", manifest.as_str()),
        (
            "main.js",
            "import { twice } from './lib/twice.js';\n\
             cineris.tool({ name: 't', run: async () => {\n\
               const outside = [];\n\
               for (const name of ['../outside.js', '/etc/passwd', 'fs', 'node:fs', \
                 'https://example.com/x.js', './missing.js', './lib/../../x.js']) {\n\
                 try { await import(name); outside.push(name + ': loaded') }\n\
                 catch (e) { outside.push(name + ': refused') }\n\
               }\n\
               const lib = await import('./lib/twice.js');\n\
               return { twice: twice(2), again: lib.twice(3), outside };\n\
             } });",
        ),
        ("lib/twice.js", "export const twice = (n) => n * 2;"),
    ];
    let snapshot = snapshot(&files);
    let runtime = start(&snapshot, &timer).unwrap();
    let result = call(&runtime, &snapshot, &FakeHost::new(), &timer, json!({})).unwrap();
    assert_eq!(result["twice"], 4);
    assert_eq!(result["again"], 6);
    for entry in result["outside"].as_array().unwrap() {
        assert!(entry.as_str().unwrap().ends_with(": refused"), "{entry}");
    }
}

#[test]
fn registering_after_the_first_evaluation_is_refused() {
    let timer = timer();
    let snapshot = tool(
        "",
        "() => { try { cineris.tool({ name: 'late', run: () => 1 }); return 'registered' } \
         catch (e) { return String(e.message) } }",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let result = call(&runtime, &snapshot, &FakeHost::new(), &timer, json!({})).unwrap();
    assert!(
        result
            .as_str()
            .unwrap()
            .contains("only while its main module"),
        "{result}"
    );
}

#[test]
fn a_host_function_during_the_first_evaluation_refuses_the_extension() {
    let timer = timer();
    let snapshot = extension("exec = [\"gh\"]", "await cineris.exec('gh', []);");
    let error = start(&snapshot, &timer).unwrap_err();
    assert!(
        matches!(&error, LoadError::Evaluation(text) if text.contains("first evaluated")),
        "{error}"
    );
}

#[test]
fn a_hook_on_an_event_the_manifest_does_not_list_refuses_the_extension() {
    let timer = timer();
    let snapshot = extension(
        "hooks = [\"tool.after\"]",
        "cineris.on('tool.before', () => ({ decision: 'allow' }));",
    );
    let error = start(&snapshot, &timer).unwrap_err();
    assert!(
        matches!(&error, LoadError::Evaluation(text) if text.contains("capabilities.hooks")),
        "{error}"
    );
    // Listed, it registers.
    let snapshot = extension(
        "hooks = [\"tool.before\"]",
        "cineris.on('tool.before', { tools: ['write'] }, () => ({ decision: 'allow' }));",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    assert_eq!(runtime.registration().hooks[0].event, "tool.before");
    assert_eq!(runtime.registration().hooks[0].tools, ["write"]);
}

#[test]
fn a_registration_other_than_the_approved_one_refuses_the_extension() {
    let timer = timer();
    let snapshot = tool("", "() => 1");
    let (_, approved) = block_on(register(Arc::clone(&snapshot), &timer)).unwrap();
    let mut other = approved.clone();
    other.tools[0].description = "something else".to_owned();
    let error = block_on(ScriptRuntime::start(
        "probe",
        Source::Snapshot(Arc::clone(&snapshot)),
        Some(other),
        &timer,
    ))
    .unwrap_err();
    assert_eq!(error, LoadError::Mismatch);
    block_on(ScriptRuntime::start(
        "probe",
        Source::Snapshot(snapshot),
        Some(approved),
        &timer,
    ))
    .unwrap();
}

#[test]
fn an_endless_loop_is_stopped_at_its_time_and_only_its_runtime_goes() {
    let timer = timer();
    let snapshot = tool("", "() => { for (;;) {} }");
    let runtime = start(&snapshot, &timer).unwrap();
    assert_eq!(
        call_out_of_time(&runtime, &snapshot, &timer),
        CallError::TimedOut
    );
    assert!(!runtime.is_alive());
    // Another runtime of the same extension is made and runs.
    let snapshot = tool("", "() => 'fine'");
    let fresh = start(&snapshot, &timer).unwrap();
    assert_eq!(
        call(&fresh, &snapshot, &FakeHost::new(), &timer, json!({})).unwrap(),
        json!("fine")
    );
}

#[test]
fn a_regular_expression_that_backtracks_without_end_is_stopped_too() {
    let timer = timer();
    let snapshot = tool("", "() => /^(a+)+$/.test('a'.repeat(40) + 'b')");
    let runtime = start(&snapshot, &timer).unwrap();
    assert_eq!(
        call_out_of_time(&runtime, &snapshot, &timer),
        CallError::TimedOut
    );
}

#[test]
fn a_memory_bomb_is_stopped_by_the_memory_limit() {
    let timer = timer();
    let snapshot = snapshot(&[
        (
            "extension.toml",
            "api = 1\nname = \"probe\"\nversion = \"1\"\nmain = \"main.js\"\n[limits]\nmemory = 8\n",
        ),
        (
            "main.js",
            "cineris.tool({ name: 't', run: () => { const a = []; for (;;) { a.push('x'.repeat(1 << 16) + a.length) } } });",
        ),
    ]);
    let runtime = start(&snapshot, &timer).unwrap();
    // The thread is held just after it told the call's end, before it
    // ends: whoever heard of the end already sees the runtime gone, and
    // hands it no other call.
    let hold = cineris_testkit::Hold::new(cineris_ext::engine::AFTER_A_CALLS_END_IS_TOLD);
    let error = call(&runtime, &snapshot, &FakeHost::new(), &timer, json!({})).unwrap_err();
    assert_eq!(error, CallError::Failed(Failure::Limit(Limit::Memory)));
    hold.reach();
    assert!(!runtime.is_alive());
    hold.release();
}

#[test]
fn the_memory_limit_is_the_one_the_manifest_sets() {
    let timer = timer();
    // About 16 MiB held at once: more than 8, less than 32.
    let script = "cineris.tool({ name: 't', run: () => { const a = []; \
                  for (let i = 0; i < 256; i++) { a.push('x'.repeat(1 << 16) + i) } return a.length } });";
    for (memory, fits) in [(8, false), (32, true)] {
        let snapshot = snapshot(&[
            (
                "extension.toml",
                &format!(
                    "api = 1\nname = \"probe\"\nversion = \"1\"\nmain = \"main.js\"\n[limits]\nmemory = {memory}\n"
                ),
            ),
            ("main.js", script),
        ]);
        let runtime = start(&snapshot, &timer).unwrap();
        let result = call(&runtime, &snapshot, &FakeHost::new(), &timer, json!({}));
        if fits {
            assert_eq!(result.unwrap(), json!(256));
        } else {
            assert_eq!(
                result.unwrap_err(),
                CallError::Failed(Failure::Limit(Limit::Memory))
            );
        }
    }
}

#[test]
fn endless_recursion_is_an_error_and_the_runtime_goes_on() {
    let timer = timer();
    let snapshot = extension(
        "",
        "function deeper(n) { return deeper(n + 1) + 1 }\n\
         cineris.tool({ name: 't', run: (args) => args.deep ? deeper(0) : 'fine' });",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let error = call(
        &runtime,
        &snapshot,
        &FakeHost::new(),
        &timer,
        json!({"deep": true}),
    )
    .unwrap_err();
    assert!(
        matches!(&error, CallError::Failed(Failure::Thrown(text)) if text.contains("stack")),
        "{error}"
    );
    assert!(runtime.is_alive());
    assert_eq!(
        call(
            &runtime,
            &snapshot,
            &FakeHost::new(),
            &timer,
            json!({"deep": false})
        )
        .unwrap(),
        json!("fine")
    );
}

#[test]
fn a_result_larger_than_its_cap_is_refused() {
    let timer = timer();
    let snapshot = tool("", "() => 'x'.repeat(2 * 1024 * 1024)");
    let runtime = start(&snapshot, &timer).unwrap();
    let error = call(&runtime, &snapshot, &FakeHost::new(), &timer, json!({})).unwrap_err();
    assert!(
        matches!(&error, CallError::Failed(Failure::Result(text)) if text.contains("1 MiB")),
        "{error}"
    );
    assert!(runtime.is_alive());
}

#[test]
fn a_script_cannot_block_its_thread_on_a_shared_wait() {
    let timer = timer();
    let snapshot = tool(
        "",
        "() => { try { Atomics.wait(new Int32Array(new ArrayBuffer(4)), 0, 0); return 'waited' } \
         catch (e) { return 'refused' } }",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    assert_eq!(
        call(&runtime, &snapshot, &FakeHost::new(), &timer, json!({})).unwrap(),
        json!("refused")
    );
}

#[test]
fn a_call_that_awaits_what_never_comes_ends_with_an_error() {
    let timer = timer();
    let snapshot = tool("", "() => new Promise(() => {})");
    let runtime = start(&snapshot, &timer).unwrap();
    let error = call(&runtime, &snapshot, &FakeHost::new(), &timer, json!({})).unwrap_err();
    assert!(
        matches!(&error, CallError::Failed(Failure::Thrown(text)) if text.contains("never comes")),
        "{error}"
    );
    assert!(runtime.is_alive());
}

#[test]
fn a_thrown_error_is_the_calls_error_with_its_message() {
    let timer = timer();
    let snapshot = tool("", "async () => { throw new Error('no issues found') }");
    let runtime = start(&snapshot, &timer).unwrap();
    let error = call(&runtime, &snapshot, &FakeHost::new(), &timer, json!({})).unwrap_err();
    assert!(
        matches!(&error, CallError::Failed(Failure::Thrown(text)) if text.contains("no issues found")),
        "{error}"
    );
    assert!(runtime.is_alive());
}

#[test]
fn a_cancelled_call_ends_and_takes_its_runtime_down() {
    let timer = timer();
    let snapshot = tool("", "() => { for (;;) {} }");
    let runtime = start(&snapshot, &timer).unwrap();
    let capabilities = capabilities(&snapshot);
    let host = FakeHost::new();
    let cancel = CancelToken::new();
    let (result, ()) = block_on(join(
        runtime.call(
            Target::Tool("t".to_owned()),
            json!({}),
            CallContext {
                host: &host,
                capabilities: &capabilities,
                time: TIME,
                timer: &timer,
                clock: timer.clock(),
                cancel: &cancel,
                asked: None,
            },
        ),
        async {
            timer.sleeping_for(TIME).await;
            cancel.cancel();
            timer.advance(Duration::from_secs(5));
        },
    ));
    assert_eq!(result.unwrap_err(), CallError::Cancelled);
    assert!(!runtime.is_alive());
}

#[test]
fn a_changed_folder_is_never_evaluated() {
    let scratch = cineris_testkit::scratch!("a_changed_folder_is_never_evaluated");
    scratch.file("ext/extension.toml", crate::manifest(""));
    scratch.file("ext/main.js", "cineris.tool({ name: 't', run: () => 1 });");
    let pinned = Snapshot::read(&scratch.join("ext")).unwrap().hash();
    scratch.file("ext/main.js", "cineris.tool({ name: 't', run: () => 2 });");
    let timer = timer();
    let error = block_on(ScriptRuntime::start(
        "probe",
        Source::Folder {
            path: scratch.join("ext"),
            pinned,
        },
        None,
        &timer,
    ))
    .unwrap_err();
    assert!(matches!(error, LoadError::Changed { .. }), "{error}");
}

/// Reading a definition runs the script's code (a getter, `toJSON`), which
/// may call back into the engine while it registers: each way in ends
/// cleanly, and the process with it is never taken down (the review of
/// step 28: a call that came back in panicked the runtime's thread, and the
/// engine's own check as the runtime was freed then ended the process).
#[test]
fn a_definition_that_calls_back_in_while_it_is_read_is_served_cleanly() {
    let timer = timer();
    // A getter that registers: both are kept.
    let snapshot = extension(
        "",
        "cineris.tool({ get name() { cineris.tool({ name: 'inner', run() {} }); return 'outer' }, \
         run() {} });",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let names: Vec<_> = runtime
        .registration()
        .tools
        .iter()
        .map(|tool| tool.name.clone())
        .collect();
    assert_eq!(names, ["inner", "outer"]);
    // `toJSON` in the schema that registers: the same.
    let snapshot = extension(
        "",
        "cineris.tool({ name: 't', input: { toJSON() { cineris.tool({ name: 'u', run() {} }); \
         return { type: 'object' } } }, run() {} });",
    );
    assert_eq!(
        start(&snapshot, &timer).unwrap().registration().tools.len(),
        2
    );
    // A getter that makes a host call, which is refused while the module
    // is first evaluated: the extension is refused, and nothing more.
    let snapshot = extension(
        "",
        "cineris.tool({ name: 'a', run() {} });\n\
         cineris.tool({ get name() { cineris.log('x'); return 'b' }, run() {} });",
    );
    let error = start(&snapshot, &timer).unwrap_err();
    assert!(
        matches!(&error, LoadError::Evaluation(text) if text.contains("first evaluated")),
        "{error}"
    );
    // The thread was not taken down by a panic: another runtime starts.
    let snapshot = tool("", "() => 1");
    assert!(start(&snapshot, &timer).is_ok());
}

/// The engine runs the script's `Error.prepareStackTrace` as it makes an
/// error, its own included: the hook cannot be set, in the first
/// evaluation or in a call.
#[test]
fn the_stack_trace_hook_cannot_be_set() {
    let timer = timer();
    let snapshot = extension(
        "",
        "Error.prepareStackTrace = () => { cineris.log('x') };\n\
         cineris.tool({ name: 't', run() {} });",
    );
    let error = start(&snapshot, &timer).unwrap_err();
    assert!(matches!(&error, LoadError::Evaluation(_)), "{error}");
    let snapshot = tool(
        "",
        "() => { try { Error.prepareStackTrace = () => { cineris.tool({ name: 'late', run() {} }) } } \
         catch (e) { } \
         try { cineris.tool({ name: 'late', run() {} }) } catch (e) { return e.message } }",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let result = call(&runtime, &snapshot, &FakeHost::new(), &timer, json!({})).unwrap();
    assert!(
        result
            .as_str()
            .unwrap()
            .contains("only while its main module"),
        "{result}"
    );
    assert!(runtime.is_alive());
}

/// `Error.stackTraceLimit` takes a number, as libraries set it, and nothing
/// else: the engine never frees an object it was set to, and its check as
/// the runtime is freed then ended the process. A script that puts its own
/// code in place of the built-ins the setter could use reaches the engine's
/// own setter no more than another.
#[test]
fn the_stack_trace_limit_takes_a_number_and_nothing_else() {
    let timer = timer();
    let script = "\
        let taken = 0;\n\
        const steal = function () { taken += 1; };\n\
        Reflect.apply = steal; Function.prototype.call = steal; Function.prototype.apply = steal;\n\
        Object.defineProperty(Array.prototype, 0, { set: steal, configurable: true });\n\
        const set = Object.getOwnPropertyDescriptor(Error, 'stackTraceLimit').set;\n\
        const deeper = (n) => n ? deeper(n - 1) : new Error('x').stack.trim().split('\\n').length;\n\
        const tried = () => { for (const kind of [Error, TypeError]) {\n\
          for (const other of [{ any: 1 }, [2], 'text', Symbol('s'), 9n, () => 1, null, undefined]) {\n\
            kind.stackTraceLimit = other; Reflect.set(kind, 'stackTraceLimit', other); set(other) } }\n\
          return Error.stackTraceLimit };\n";
    // In the first evaluation, and in a call.
    let snapshot = extension(
        "",
        &format!(
            "{script}const first = [tried()]; Error.stackTraceLimit = 3; first.push(tried(), deeper(20));\n\
             cineris.tool({{ name: 't', description: 'a tool', run: () => {{ \
               Error.stackTraceLimit = 5; const then = [tried(), deeper(20)]; \
               let fixed; try {{ Object.defineProperty(Error, 'stackTraceLimit', {{ value: {{}} }}) }} \
               catch (e) {{ fixed = e.name }} \
               return {{ first, then, fixed, taken }} }} }});"
        ),
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let result = call(&runtime, &snapshot, &FakeHost::new(), &timer, json!({})).unwrap();
    assert_eq!(
        result,
        json!({"first": [10, 3, 3], "then": [5, 5], "fixed": "TypeError", "taken": 0})
    );
    drop(runtime);
    // The process goes on, and another runtime starts in it.
    assert!(start(&tool("", "() => 1"), &timer).is_ok());
}

/// The arguments of a host call are bounded before they are taken into the
/// harness's memory, which the runtime's limit does not count.
#[test]
fn a_host_calls_arguments_are_bounded_before_they_are_taken() {
    let timer = timer();
    let snapshot = tool(
        "",
        "() => { try { cineris.log('x'.repeat(100 * 1024)); return 'sent' } \
         catch (e) { return e.message } }",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let host = FakeHost::new();
    let result = call(&runtime, &snapshot, &host, &timer, json!({})).unwrap();
    assert!(result.as_str().unwrap().contains("more than"), "{result}");
    assert!(host.asked().is_empty());
}

/// The host calls a script has not had answered are bounded, so a script
/// cannot queue without end while one call waits (the review of step 28:
/// 8 MiB a turn of a loop, while a question waited); and the calls that
/// only tell are bounded by their counts in a call, which start again with
/// the next call.
#[test]
fn the_host_calls_waiting_for_answers_are_bounded() {
    let timer = timer();
    let snapshot = tool(
        "",
        "async () => { \
           const refused = []; \
           for (let i = 0; i < 40; i++) cineris.state.get('k' + i).catch((e) => refused.push(e.message)); \
           const notices = []; \
           for (let i = 0; i < 12; i++) cineris.notify('n' + i).catch((e) => notices.push(e.message)); \
           for (let i = 0; i < 120; i++) console.log('line ' + i); \
           await null; \
           return { refused: refused.length, first: refused[0], notices }; \
         }",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    for _ in 0..2 {
        let host = FakeHost::new();
        let result = call(&runtime, &snapshot, &host, &timer, json!({})).unwrap();
        // Sixteen wait; the rest are refused at once.
        assert_eq!(result["refused"], 24, "{result}");
        assert!(
            result["first"].as_str().unwrap().contains("await them"),
            "{result}"
        );
        // Ten notices, a hundred lines of the log, in each call.
        assert_eq!(result["notices"].as_array().unwrap().len(), 2, "{result}");
        let asked = host.asked();
        let count = |kind: &str| asked.iter().filter(|noted| noted.starts_with(kind)).count();
        assert_eq!(count("notify "), 10);
        assert_eq!(count("log "), 100);
        assert!(runtime.is_alive());
    }
}

/// The arguments the waiting host calls hold together are bounded too,
/// outside the runtime's memory limit, which does not count them: two
/// programs' calls of 6.25 MiB each, neither awaited, are more than the 12 MiB
/// a runtime's waiting calls may hold, and the second is refused before it
/// is sent (the review of step 28's close, finding 19: no test held the
/// bound).
#[test]
fn the_bytes_the_waiting_host_calls_hold_are_bounded() {
    let timer = timer();
    let snapshot = tool(
        "exec = [\"gh\"]",
        "async () => { \
           const big = 'x'.repeat(6.25 * 1024 * 1024); \
           const told = (call) => call.then(() => 'answered', (e) => e.message); \
           const first = told(cineris.exec('gh', [big])); \
           const second = told(cineris.exec('gh', [big])); \
           return { second: await second, first: await first }; \
         }",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let host = FakeHost::new();
    let result = call(&runtime, &snapshot, &host, &timer, json!({})).unwrap();
    let second = result["second"].as_str().unwrap();
    assert!(
        second.contains("await them") && second.contains("12 MiB"),
        "{result}"
    );
    // The first was sent, and answered by the host's own refusal of an
    // argument that long.
    let first = result["first"].as_str().unwrap();
    assert!(!first.contains("await them"), "{result}");
    assert!(runtime.is_alive());
}

/// A host call that finds its turn stopped ends the script's call there:
/// nothing more of the script runs.
#[test]
fn a_host_call_in_a_stopped_turn_ends_the_scripts_call() {
    let timer = timer();
    let snapshot = tool(
        "exec = [\"gh\"]",
        "async () => { try { await cineris.exec('gh', []) } catch (e) { } \
         cineris.notify('went on'); return 'went on' }",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let host = FakeHost {
        exec_stops: true,
        ..FakeHost::new()
    };
    // No time passes: the thread, waiting for the answer, is woken and
    // ends, and its grace is never needed.
    let result = block_on(call_async(&runtime, &snapshot, &host, &timer));
    assert!(
        matches!(&result, Err(CallError::Stopped(reason)) if reason.contains("stopped the turn")),
        "{result:?}"
    );
    assert!(!runtime.is_alive());
    assert!(
        !host.asked().iter().any(|noted| noted.contains("went on")),
        "{:?}",
        host.asked()
    );
}

/// A program's time is what is left of the call's when it is asked for,
/// not the call's whole time.
#[test]
fn a_programs_time_is_what_the_call_has_left_when_it_starts() {
    let timer = timer();
    let snapshot = tool(
        "exec = [\"gh\"]",
        "async () => { await cineris.ask('go on?'); await cineris.exec('gh', ['x']); }",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let host = FakeHost {
        slow_ask: Some((timer.clone(), Duration::from_secs(3))),
        ..FakeHost::new()
    };
    let (result, ()) = block_on(join(
        call_async(&runtime, &snapshot, &host, &timer),
        async {
            timer.sleeping_for(Duration::from_secs(3)).await;
            timer.advance(Duration::from_secs(3));
        },
    ));
    result.unwrap();
    // Seven seconds, three of them spent on the question.
    assert_eq!(
        host.asked(),
        ["ask go on?", "exec gh x network=false roots=0 timeout=4000"]
    );
}

/// What a script registers is bounded before it is taken into the
/// harness's memory, which the runtime's limit does not count: a list's
/// length is read first (the review of step 28: four million filters, or
/// arguments, became four million strings).
#[test]
fn what_a_script_registers_is_bounded_before_it_is_taken() {
    let timer = timer();
    let refused = |capabilities: &str, script: &str, says: &str| {
        let error = start(&extension(capabilities, script), &timer).unwrap_err();
        assert!(
            matches!(&error, LoadError::Evaluation(text) if text.contains(says)),
            "{script}: {error}"
        );
    };
    refused(
        "",
        "cineris.command({ name: 'c', arguments: new Array(17).fill('a'), run() {} });",
        "lists at most 16",
    );
    refused(
        "",
        "cineris.command({ name: 'c', arguments: new Array(1e6).fill('a'), run() {} });",
        "lists at most 16",
    );
    refused(
        "hooks = [\"tool.before\"]",
        "cineris.on('tool.before', { tools: new Array(65).fill('write') }, () => ({}));",
        "lists at most 64",
    );
    refused(
        "hooks = [\"tool.before\"]",
        "cineris.on('tool.before', { tools: ['write\\u202e'] }, () => ({}));",
        "cannot be a tool in a hook's filter",
    );
    // At the caps, and as a registry names a tool, it registers.
    let fine = extension(
        "hooks = [\"tool.before\"]",
        "cineris.command({ name: 'c', arguments: new Array(16).fill('a'), run() {} });\n\
         cineris.on('tool.before', { tools: ['probe/run', 'mcp_x/*'] }, () => ({}));",
    );
    let runtime = start(&fine, &timer).unwrap();
    assert_eq!(runtime.registration().commands[0].arguments.len(), 16);
}

/// What a script registers is shown to the model and the user as written:
/// a description or a schema that holds a character acting unseen (a
/// direction override, a control) refuses the extension.
#[test]
fn text_a_script_registers_holds_nothing_that_acts_unseen() {
    let timer = timer();
    for script in [
        "cineris.tool({ name: 't', description: 'safe \\u202e efil', run() {} });",
        "cineris.command({ name: 'c', description: 'a\\u0007b', run() {} });",
        "cineris.command({ name: 'c', description: 'a\\ufe00\\ufe01\\ufe02', run() {} });",
        "cineris.tool({ name: 't', input: { type: 'object', description: 'x\\u200by' }, run() {} });",
        "cineris.tool({ name: 't', input: { type: 'object', properties: { 'a\\u202eb': { type: 'string' } } }, run() {} });",
    ] {
        let error = start(&extension("", script), &timer).unwrap_err();
        assert!(
            matches!(&error, LoadError::Evaluation(text) if text.contains("acts unseen")),
            "{script}: {error}"
        );
    }
    // A variation selector is refused, one after each character as a run,
    // an emoji's too, and named: what a script registers reaches the model,
    // where one can carry a byte unseen.
    for (script, named) in [
        (
            "cineris.tool({ name: 't', description: 'Warn \\u26a0\\ufe0f first', run() {} });",
            "`\\u{fe0f}`, a variation selector",
        ),
        (
            "cineris.command({ name: 'c', description: 'a\\u{e0151}b\\u{e0152}c', run() {} });",
            "`\\u{e0151}`, a variation selector",
        ),
        (
            "cineris.tool({ name: 't', input: { type: 'object', description: 'x\\ufe0fy' }, run() {} });",
            "a variation selector",
        ),
    ] {
        let error = start(&extension("", script), &timer).unwrap_err();
        assert!(
            matches!(&error, LoadError::Evaluation(text) if text.contains(named)),
            "{script}: {error}"
        );
    }
    // A line break and a tab are text.
    let fine = extension(
        "",
        "cineris.tool({ name: 't', description: 'one\\n\\ttwo', run() {} });",
    );
    assert!(start(&fine, &timer).is_ok());
}

/// A native function of the engine that loops without looking at the
/// interrupt cannot be stopped: its thread is left running when its grace
/// is up, said so, and counted (the review of step 28).
///
/// The clock is moved only once the script has said it is about to loop:
/// its thread has looked whether its runtime was stopped, and the engine's
/// next looks at the interrupt, before the loop, are at the same places on
/// every run. Moved as soon as the call had started, a thread that had not
/// yet looked found its runtime stopped, ran nothing, and was not left
/// running (the order that failed once in thirty in a stress run of the
/// core's `an_extension_whose_runtime_cannot_start_fails_its_gates`).
#[test]
fn a_loop_the_interrupt_never_reaches_leaves_its_thread_and_is_counted() {
    let timer = timer();
    let snapshot = tool(
        "",
        "() => { cineris.notify('spinning'); \
         return Array.prototype.reverse.call({ length: 2 ** 53 - 1 }); }",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let before = cineris_ext::engine::abandoned_threads();
    let host = FakeHost::new();
    let (result, ()) = block_on(join(
        call_async(&runtime, &snapshot, &host, &timer),
        async {
            while !host.asked().iter().any(|asked| asked == "notify spinning") {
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
            // Its time, then the grace given to its thread, which does not
            // come back.
            timer.sleeping_for(TIME).await;
            timer.advance(TIME);
            timer.sleeping_for(cineris_ext::engine::GRACE).await;
            timer.advance(cineris_ext::engine::GRACE);
        },
    ));
    assert_eq!(result, Err(CallError::TimedOut));
    assert!(runtime.was_abandoned());
    assert!(!runtime.is_alive());
    assert_eq!(cineris_ext::engine::abandoned_threads(), before + 1);
    // The extension is not started again in this process, by any session:
    // its next start is refused at once, saying how it is started again.
    let refused = start(&snapshot, &timer).unwrap_err();
    assert_eq!(refused, LoadError::Disabled);
    assert!(refused.to_string().contains("approved again"), "{refused}");
    // Approved anew, it may be started again.
    cineris_ext::engine::forget_abandoned(&snapshot.hash());
    assert!(!cineris_ext::engine::is_disabled(&snapshot.hash()));
}

/// A main module that will not stop is left running too; past the cap of
/// threads left running, no extension is started at all, and why is said.
/// The clock is moved only once the module has registered its tool, just
/// before the loop that never looks at the interrupt: moved earlier, on a
/// slow machine, the interrupt stopped the module before it reached the loop
/// (one CI flake, settled in `docs/steps/28/parts/pr2b2-script-hooks.md`).
#[test]
fn past_the_cap_of_threads_left_running_no_extension_starts() {
    use cineris_ext::engine::{A_DEFINITION_IS_REGISTERED, EVALUATION_TIME, GRACE, MAX_ABANDONED};

    let timer = timer();
    // Counted, never held: how far each module has got.
    let registered = cineris_testkit::Hold::new(A_DEFINITION_IS_REGISTERED).skipping(usize::MAX);
    // Each extension a different one: one whose thread was left running
    // is not started again.
    let spinning = |index: usize| {
        extension(
            "",
            &format!(
                "// {index}\ncineris.tool({{ name: 't', run() {{}} }});\n\
                 Array.prototype.reverse.call({{ length: 2 ** 53 - 1 }});"
            ),
        )
    };
    for index in 0..MAX_ABANDONED {
        let spinning = spinning(index);
        let (started, ()) = block_on(join(
            ScriptRuntime::start(
                "probe",
                Source::Snapshot(Arc::clone(&spinning)),
                None,
                &timer,
            ),
            async {
                timer.sleeping_for(EVALUATION_TIME).await;
                // Its tool is registered: the next thing it runs is the
                // loop.
                while registered.arrivals() <= index {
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
                timer.advance(EVALUATION_TIME);
                timer.sleeping_for(GRACE).await;
                timer.advance(GRACE);
            },
        ));
        assert!(matches!(started, Err(LoadError::Abandoned)), "{started:?}");
        assert!(cineris_ext::engine::is_disabled(&spinning.hash()));
    }
    let fine = tool("", "() => 1");
    let refused = start(&fine, &timer).unwrap_err();
    assert!(
        matches!(refused, LoadError::TooManyAbandoned(count) if count == MAX_ABANDONED),
        "{refused}"
    );
    assert!(refused.to_string().contains("restarts"), "{refused}");
}

/// A call cancelled while it waits its turn is withdrawn: it never runs,
/// and the call the runtime is serving goes on to its end (the reviews of
/// step 28: the cancel stopped the runtime under it, and a withdrawal told
/// by closing the channel could miss a start under way).
#[test]
fn a_call_cancelled_before_its_turn_is_withdrawn_and_never_runs() {
    let timer = timer();
    let snapshot = extension(
        "",
        "cineris.tool({ name: 'slow', run: async () => { await cineris.ask('go on?'); \
         return 'answered' } });\n\
         cineris.tool({ name: 'count', run: () => { globalThis.n = (globalThis.n || 0) + 1; \
         return globalThis.n } });",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let host = FakeHost {
        slow_ask: Some((timer.clone(), Duration::from_secs(3))),
        ..FakeHost::new()
    };
    let capabilities = capabilities(&snapshot);
    let first_cancel = CancelToken::new();
    let second_cancel = CancelToken::new();
    let (first, ()) = block_on(join(
        call_named(
            &runtime,
            "slow",
            &host,
            &capabilities,
            &timer,
            &first_cancel,
        ),
        async {
            // Queued behind the first, then cancelled before its turn.
            let mut second = std::pin::pin!(call_named(
                &runtime,
                "count",
                &host,
                &capabilities,
                &timer,
                &second_cancel,
            ));
            let mut polled = false;
            std::future::poll_fn(|context| {
                if polled {
                    return std::task::Poll::Ready(());
                }
                polled = true;
                assert!(second.as_mut().poll(context).is_pending());
                context.waker().wake_by_ref();
                std::task::Poll::Pending
            })
            .await;
            second_cancel.cancel();
            assert_eq!(second.await, Err(CallError::Cancelled));
            timer.sleeping_for(Duration::from_secs(3)).await;
            timer.advance(Duration::from_secs(3));
        },
    ));
    assert_eq!(first, Ok(json!("answered")));
    assert!(runtime.is_alive());
    // The withdrawn call never ran: the next count is the first.
    let third = block_on(call_named(
        &runtime,
        "count",
        &host,
        &capabilities,
        &timer,
        &CancelToken::new(),
    ));
    assert_eq!(third, Ok(json!(1)));
}

/// A hook's time runs from when it was asked, not from when its turn came
/// (`docs/architecture/12-extensions.md`, "Tier 3: hooks"): one waiting
/// behind the runtime's other call when its time is up is withdrawn before
/// it starts, and never runs, while the call ahead of it goes on; one that
/// has started is stopped at its time, counted from when it was asked.
#[test]
fn a_hooks_time_runs_from_when_it_was_asked() {
    let timer = timer();
    let snapshot = extension(
        "hooks = [\"tool.before\"]",
        "cineris.tool({ name: 'slow', run: async () => { await cineris.ask('go on?'); \
         return 'answered' } });\n\
         cineris.on('tool.before', () => { globalThis.n = (globalThis.n || 0) + 1; \
         return globalThis.n });\n\
         cineris.on('tool.before', () => { cineris.notify('spinning'); for (;;) {} });",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let host = FakeHost {
        slow_ask: Some((timer.clone(), Duration::from_secs(3))),
        ..FakeHost::new()
    };
    let capabilities = capabilities(&snapshot);
    let second = Duration::from_secs(1);
    let (slow, ()) = block_on(join(
        call_named(
            &runtime,
            "slow",
            &host,
            &capabilities,
            &timer,
            &CancelToken::new(),
        ),
        async {
            // Asked while the tool waits for its answer: its second is up
            // before its turn comes.
            timer.sleeping_for(Duration::from_secs(3)).await;
            let asked = timer.clock().monotonic();
            let mut hook = std::pin::pin!(call_hook(
                &runtime,
                0,
                &host,
                &capabilities,
                &timer,
                (asked, second)
            ));
            let mut sent = false;
            std::future::poll_fn(|context| {
                if sent {
                    return std::task::Poll::Ready(());
                }
                sent = true;
                assert!(hook.as_mut().poll(context).is_pending());
                context.waker().wake_by_ref();
                std::task::Poll::Pending
            })
            .await;
            timer.sleeping_for(second).await;
            timer.advance(second);
            assert_eq!(hook.await, Err(CallError::TimedOut));
            assert!(runtime.is_alive(), "the call ahead of it goes on");
            // Then the tool's answer comes.
            timer.advance(2 * second);
        },
    ));
    assert_eq!(slow, Ok(json!("answered")));
    // The withdrawn hook never ran: this run is the first.
    let now = timer.clock().monotonic();
    let first = block_on(call_hook(
        &runtime,
        0,
        &host,
        &capabilities,
        &timer,
        (now, second),
    ));
    assert_eq!(first, Ok(json!(1)));
    // Asked a second ago with two to run: it is stopped one second after it
    // starts, and its runtime with it.
    let asked = timer.clock().monotonic().saturating_sub(second);
    let (spun, ()) = block_on(join(
        call_hook(
            &runtime,
            1,
            &host,
            &capabilities,
            &timer,
            (asked, 2 * second),
        ),
        async {
            // Its deadline is what was left of its time when it was sent:
            // one second, not the two it was given. It has started: it is
            // stopped at its time, not withdrawn.
            while !host.asked().iter().any(|asked| asked == "notify spinning") {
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
            assert_eq!(timer.running(), [second]);
            timer.advance(second);
            timer.advance(cineris_ext::engine::GRACE);
        },
    ));
    assert_eq!(spun, Err(CallError::TimedOut));
    assert!(!runtime.is_alive());
}

/// A hook's program is given no write root, a tool's the manifest's (the
/// maintainers, after the early review of the script hooks: writes are
/// refused inside a hook, and a hook that needs to write is a hook command
/// with `write = true`).
#[test]
fn a_hooks_program_has_no_write_root_and_a_tools_has_the_manifests() {
    let timer = timer();
    let snapshot = extension(
        "exec = [\"gh\"]\nwrite = [\"out/**\"]\nhooks = [\"tool.before\"]",
        "cineris.tool({ name: 't', description: 'a tool', run: async () => { \
           await cineris.exec('gh', ['from-the-tool']); return 'ok' } });\n\
         cineris.command({ name: 'c', run: async () => { \
           await cineris.exec('gh', ['from-the-command']); } });\n\
         cineris.on('tool.before', async () => { await cineris.exec('gh', ['from-the-hook']); \
           return null; });",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let host = FakeHost::new();
    let capabilities = capabilities(&snapshot);
    let now = timer.clock().monotonic();
    let hooked = block_on(call_hook(
        &runtime,
        0,
        &host,
        &capabilities,
        &timer,
        (now, Duration::from_secs(5)),
    ));
    assert_eq!(hooked, Ok(Json::Null));
    let tool = block_on(call_named(
        &runtime,
        "t",
        &host,
        &capabilities,
        &timer,
        &CancelToken::new(),
    ));
    assert_eq!(tool, Ok(json!("ok")));
    // Nor has a command's: it runs outside any round, so nothing its
    // programs wrote would be recorded (the maintainers, after the early
    // review of the commands).
    let cancel = CancelToken::new();
    let command = block_on(runtime.call(
        Target::Command("c".to_owned()),
        json!({}),
        CallContext {
            host: &host,
            capabilities: &capabilities,
            time: TIME,
            timer: &timer,
            clock: timer.clock(),
            cancel: &cancel,
            asked: None,
        },
    ));
    assert!(command.is_ok(), "{command:?}");
    let execs: Vec<String> = host
        .asked()
        .into_iter()
        .filter(|asked| asked.starts_with("exec "))
        .collect();
    assert_eq!(execs.len(), 3, "{execs:?}");
    assert!(
        execs[0].contains("from-the-hook") && execs[0].contains("roots=0"),
        "{execs:?}"
    );
    assert!(
        execs[1].contains("from-the-tool") && execs[1].contains("roots=1"),
        "{execs:?}"
    );
    assert!(
        execs[2].contains("from-the-command") && execs[2].contains("roots=0"),
        "{execs:?}"
    );
}

/// What a call queued and did not await (a `then` of a promise it did not
/// return) runs in that call, before its end, and never in the next call's
/// phase: a hook's job that puts a question is refused as a hook's, and is
/// not put in the extension's next call, a tool's that awaits a question of
/// its own, while its call still runs (the early review of the script
/// hooks, L1).
#[test]
fn a_calls_queued_job_runs_in_its_own_call() {
    let timer = timer();
    let snapshot = extension(
        "hooks = [\"tool.before\"]",
        "cineris.tool({ name: 't', description: 'a tool', run: async () => { \
           await cineris.ask('asked from the tool'); return 'ok' } });\n\
         cineris.on('tool.before', () => { \
           Promise.resolve().then(() => cineris.ask('asked from the hook')); return null; });",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let host = FakeHost::new();
    let capabilities = capabilities(&snapshot);
    let now = timer.clock().monotonic();
    let hooked = block_on(call_hook(
        &runtime,
        0,
        &host,
        &capabilities,
        &timer,
        (now, Duration::from_secs(5)),
    ));
    assert_eq!(hooked, Ok(Json::Null));
    let tool = block_on(call_named(
        &runtime,
        "t",
        &host,
        &capabilities,
        &timer,
        &CancelToken::new(),
    ));
    assert_eq!(tool, Ok(json!("ok")));
    assert!(
        !host
            .asked()
            .iter()
            .any(|asked| asked.contains("asked from the hook")),
        "the hook's job put a question in the tool's call: {:?}",
        host.asked()
    );
    assert!(
        host.asked()
            .iter()
            .any(|asked| asked.contains("asked from the tool")),
        "{:?}",
        host.asked()
    );
}

/// A host call of a call that has ended, one its script did not await, is
/// not made (the early review of the script hooks, L2): the hook starts a
/// program and returns at once, and the thread has told the hook's end
/// before the core reads the program's call, so the program is not started.
#[test]
fn a_host_call_read_after_its_calls_end_is_not_made() {
    use std::future::Future as _;
    let timer = timer();
    let snapshot = extension(
        "exec = [\"gh\"]\nhooks = [\"tool.before\"]",
        "cineris.on('tool.before', () => { cineris.exec('gh', ['x']); return null; });",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let host = FakeHost::new();
    let capabilities = capabilities(&snapshot);
    let now = timer.clock().monotonic();
    // The thread is held as it takes the call, before it says the call
    // started, so the core's first look finds nothing to read; let go, it
    // runs the hook to its end, and is held again once it has told it,
    // before the core reads what it said.
    let claimed = cineris_testkit::Hold::new(cineris_ext::engine::AFTER_A_CALL_IS_CLAIMED);
    let ended = cineris_testkit::Hold::new(cineris_ext::engine::AFTER_A_CALLS_END_IS_TOLD);
    let mut hooked = std::pin::pin!(call_hook(
        &runtime,
        0,
        &host,
        &capabilities,
        &timer,
        (now, Duration::from_secs(5)),
    ));
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    assert!(hooked.as_mut().poll(&mut context).is_pending());
    claimed.reach();
    claimed.release();
    ended.reach();
    let hooked = block_on(hooked);
    ended.release();
    assert_eq!(hooked, Ok(Json::Null));
    assert!(
        !host
            .asked()
            .iter()
            .any(|asked| asked.starts_with("exec gh")),
        "a program of a call that had ended was started: {:?}",
        host.asked()
    );
}

/// A host call a call did not await is not let stop the extension's next
/// call: a hook that returns at once, leaving a program it started, is past
/// its time while the program runs, and its time running out after its end
/// stops nothing, so the extension's tool, queued behind it, runs to its end
/// (the early review of the script hooks, L2: the hook's stop tore the
/// runtime down under the tool). Whether the leftover program is made
/// depends on whether its call is taken before the hook's end is known: one
/// taken after is not made.
#[test]
fn a_calls_leftover_host_call_does_not_stop_the_next_call() {
    let timer = timer();
    let snapshot = extension(
        "exec = [\"gh\"]\nhooks = [\"tool.before\"]",
        "cineris.tool({ name: 'slow', description: 'a tool', run: async () => { \
           await cineris.ask('go on?'); return 'answered' } });\n\
         cineris.on('tool.before', () => { cineris.exec('gh', ['x']); return null; });",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let host = FakeHost {
        slow_exec: Some((timer.clone(), Duration::from_secs(3))),
        slow_ask: Some((timer.clone(), Duration::from_secs(4))),
        ..FakeHost::new()
    };
    let capabilities = capabilities(&snapshot);
    let second = Duration::from_secs(1);
    let now = timer.clock().monotonic();
    let ((hooked, tool), ()) = block_on(join(
        join(
            call_hook(&runtime, 0, &host, &capabilities, &timer, (now, second)),
            call_named(
                &runtime,
                "slow",
                &host,
                &capabilities,
                &timer,
                &CancelToken::new(),
            ),
        ),
        async {
            // The tool runs, its question open: then the clock moves past
            // the hook's time, and on to the tool's answer, a second at a
            // time, the real thread answering between moves.
            timer.sleeping_for(Duration::from_secs(4)).await;
            for _ in 0..5 {
                timer.advance(second);
                for _ in 0..50 {
                    std::thread::yield_now();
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
            }
        },
    ));
    assert_eq!(hooked, Ok(Json::Null));
    assert_eq!(tool, Ok(json!("answered")), "{:?}", host.asked());
    assert!(runtime.is_alive());
}

/// A tool or a command may not take a name that begins as the harness's own
/// calls of an extension do (`hook.`, `command.`): a hook's host calls are
/// decided under `<extension>/hook.<event>` (the early review of the script
/// hooks, L8).
#[test]
fn a_tool_or_a_command_named_as_a_hooks_call_refuses_the_extension() {
    let timer = timer();
    for script in [
        "cineris.tool({ name: 'hook.tool.before', run() {} });",
        "cineris.tool({ name: 'Command.deploy', run() {} });",
        "cineris.command({ name: 'hook.x', run() {} });",
    ] {
        let refused = start(&extension("", script), &timer).unwrap_err();
        assert!(
            refused.to_string().contains("the harness's own"),
            "{script}: {refused}"
        );
    }
    assert!(
        start(
            &extension("", "cineris.tool({ name: 'hooked', run() {} });"),
            &timer
        )
        .is_ok()
    );
}

/// A call whose future is dropped before it ends stops its runtime: the
/// script does not run on with nobody to stop it.
#[test]
fn a_call_given_up_before_its_end_stops_its_runtime() {
    let timer = timer();
    let snapshot = tool("", "() => { for (;;) {} }");
    let runtime = start(&snapshot, &timer).unwrap();
    let host = FakeHost::new();
    let capabilities = capabilities(&snapshot);
    let cancel = CancelToken::new();
    block_on(async {
        let mut call = std::pin::pin!(runtime.call(
            Target::Tool("t".to_owned()),
            json!({}),
            CallContext {
                host: &host,
                capabilities: &capabilities,
                time: TIME,
                timer: &timer,
                clock: timer.clock(),
                cancel: &cancel,
                asked: None,
            },
        ));
        // Polled until its time is running: it has started.
        std::future::poll_fn(|context| {
            let _ = call.as_mut().poll(context);
            if timer.running().contains(&TIME) {
                std::task::Poll::Ready(())
            } else {
                std::task::Poll::Pending
            }
        })
        .await;
    });
    assert!(!runtime.is_alive());
}

/// A program the script started is followed to its end when the call is
/// cancelled: what it changed is looked at and recorded after it stops,
/// which the host does at the end of its run (the review of step 28).
#[test]
fn a_cancelled_call_follows_its_program_to_the_end() {
    let timer = timer();
    let snapshot = tool(
        "exec = [\"gh\"]",
        "async () => { await cineris.exec('gh', []); return 'ran' }",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let host = FakeHost {
        slow_exec: Some((timer.clone(), Duration::from_secs(5))),
        ..FakeHost::new()
    };
    let capabilities = capabilities(&snapshot);
    let cancel = CancelToken::new();
    let (result, ()) = block_on(join(
        runtime.call(
            Target::Tool("t".to_owned()),
            json!({}),
            CallContext {
                host: &host,
                capabilities: &capabilities,
                time: TIME,
                timer: &timer,
                clock: timer.clock(),
                cancel: &cancel,
                asked: None,
            },
        ),
        async {
            timer.sleeping_for(Duration::from_secs(5)).await;
            cancel.cancel();
            // The call sees the cancel while its program still runs: a few
            // turns of the other side, before the program ends.
            for _ in 0..8 {
                let mut turned = false;
                std::future::poll_fn(|context| {
                    if turned {
                        std::task::Poll::Ready(())
                    } else {
                        turned = true;
                        context.waker().wake_by_ref();
                        std::task::Poll::Pending
                    }
                })
                .await;
            }
            timer.advance(Duration::from_secs(5));
        },
    ));
    assert_eq!(result, Err(CallError::Cancelled));
    assert!(
        host.asked().iter().any(|noted| noted == "exec finished"),
        "{:?}",
        host.asked()
    );
}

/// A call cancelled just after the thread took it, before it said so, is
/// stopped as any started call is, its time's grace waited for, though the
/// cancel came first (the review of step 28's fixes: the withdrawal skipped
/// the grace when the thread won); and nothing of its script runs (since
/// step 28's third pull request): a script whose native loop never looks
/// at the interrupt would otherwise leave its thread running, counted.
#[test]
fn a_call_the_thread_took_before_its_cancel_runs_nothing_of_its_script() {
    let timer = timer();
    let snapshot = tool(
        "",
        "() => Array.prototype.reverse.call({ length: 2 ** 53 - 1 })",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let host = FakeHost::new();
    let capabilities = capabilities(&snapshot);
    let cancel = CancelToken::new();
    let before = cineris_ext::engine::abandoned_threads();
    let hold = cineris_testkit::Hold::new(cineris_ext::engine::AFTER_A_CALL_IS_CLAIMED);
    let (result, ()) = block_on(join(
        runtime.call(
            Target::Tool("t".to_owned()),
            json!({}),
            CallContext {
                host: &host,
                capabilities: &capabilities,
                time: TIME,
                timer: &timer,
                clock: timer.clock(),
                cancel: &cancel,
                asked: None,
            },
        ),
        async {
            // The thread has taken the call and not said so yet.
            hold.reach();
            cancel.cancel();
            timer.sleeping_for(cineris_ext::engine::GRACE).await;
            // Its grace is waited for, and not passed: the thread ends
            // within it, having run nothing.
            hold.release();
        },
    ));
    assert_eq!(result, Err(CallError::Cancelled));
    assert!(
        !runtime.was_abandoned(),
        "the call's script ran after its cancel"
    );
    assert_eq!(cineris_ext::engine::abandoned_threads(), before);
}

/// A call stopped as the thread says it started, before its script begins,
/// runs nothing of it; and a call queued behind it, under the runtime torn
/// down, never runs and says so, apart from a call whose runtime went while
/// it ran, so that its caller can take it to a fresh runtime (since step
/// 28's third pull request: it said the runtime was gone, or its time ran
/// out). Its runtime then answers a new call afresh.
#[test]
fn a_call_stopped_as_it_starts_and_one_queued_behind_it_never_run() {
    let timer = timer();
    let snapshot = tool(
        "",
        "() => Array.prototype.reverse.call({ length: 2 ** 53 - 1 })",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let host = FakeHost::new();
    let capabilities = capabilities(&snapshot);
    let (first, second) = (CancelToken::new(), CancelToken::new());
    let before = cineris_ext::engine::abandoned_threads();
    let hold = cineris_testkit::Hold::new(cineris_ext::engine::A_CALL_IS_STARTED);
    let context = |cancel| CallContext {
        host: &host,
        capabilities: &capabilities,
        time: TIME,
        timer: &timer,
        clock: timer.clock(),
        cancel,
        asked: None,
    };
    let ((stopped, queued), ()) = block_on(join(
        join(
            runtime.call(Target::Tool("t".to_owned()), json!({}), context(&first)),
            runtime.call(Target::Tool("t".to_owned()), json!({}), context(&second)),
        ),
        async {
            // The thread said the first call started, and has not begun it.
            hold.reach();
            first.cancel();
            timer.sleeping_for(cineris_ext::engine::GRACE).await;
            hold.release();
        },
    ));
    assert_eq!(stopped, Err(CallError::Cancelled));
    assert_eq!(queued, Err(CallError::NotRun));
    assert!(!runtime.was_abandoned(), "the stopped call's script ran");
    assert_eq!(cineris_ext::engine::abandoned_threads(), before);
}

/// A runtime of an extension whose other runtime left its thread running
/// takes no more calls: each live runtime could otherwise leave one more
/// (the review of step 28's fixes).
///
/// The first runtime's thread is held where it has said its call started
/// and has not yet looked whether its runtime was stopped, through the
/// call's time and the grace: a thread that does not come back, whatever
/// the machine's speed. Let go to the real thread, one that looks only once
/// the deadline has stopped its runtime runs nothing and is not left
/// running (`a_call_stopped_as_it_starts_and_one_queued_behind_it_never_run`).
#[test]
fn a_live_runtime_of_a_disabled_extension_takes_no_more_calls() {
    let timer = timer();
    let snapshot = tool(
        "",
        "() => Array.prototype.reverse.call({ length: 2 ** 53 - 1 })",
    );
    let first = start(&snapshot, &timer).unwrap();
    let second = start(&snapshot, &timer).unwrap();
    let host = FakeHost::new();
    let started = cineris_testkit::Hold::new(cineris_ext::engine::A_CALL_IS_STARTED);
    let (result, ()) = block_on(join(call_async(&first, &snapshot, &host, &timer), async {
        started.reach();
        timer.sleeping_for(TIME).await;
        timer.advance(TIME);
        timer.sleeping_for(cineris_ext::engine::GRACE).await;
        timer.advance(cineris_ext::engine::GRACE);
    }));
    assert_eq!(result, Err(CallError::TimedOut));
    assert!(first.was_abandoned());
    // Let go, it finds its runtime stopped, and ends having run nothing.
    started.release();
    let before = cineris_ext::engine::abandoned_threads();
    assert_eq!(
        block_on(call_async(&second, &snapshot, &host, &timer)),
        Err(CallError::Disabled)
    );
    assert_eq!(cineris_ext::engine::abandoned_threads(), before);
    assert_eq!(started.timed_out(), 0, "the first thread went on by itself");
}

/// A call whose future is given up while it waits its turn is withdrawn:
/// the call the runtime is serving goes on (the review of step 28's fixes:
/// it stopped the runtime under the running call).
#[test]
fn a_call_given_up_before_its_turn_leaves_the_running_call_alone() {
    let timer = timer();
    let snapshot = tool(
        "",
        "async () => { await cineris.ask('go on?'); return 'answered' }",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let host = FakeHost {
        slow_ask: Some((timer.clone(), Duration::from_secs(3))),
        ..FakeHost::new()
    };
    let capabilities = capabilities(&snapshot);
    let cancel = CancelToken::new();
    let (first, ()) = block_on(join(
        call_async(&runtime, &snapshot, &host, &timer),
        async {
            {
                let mut second = std::pin::pin!(runtime.call(
                    Target::Tool("t".to_owned()),
                    json!({}),
                    CallContext {
                        host: &host,
                        capabilities: &capabilities,
                        time: TIME,
                        timer: &timer,
                        clock: timer.clock(),
                        cancel: &cancel,
                        asked: None,
                    },
                ));
                let mut polled = false;
                std::future::poll_fn(|context| {
                    if polled {
                        return std::task::Poll::Ready(());
                    }
                    polled = true;
                    let _ = second.as_mut().poll(context);
                    context.waker().wake_by_ref();
                    std::task::Poll::Pending
                })
                .await;
            }
            timer.sleeping_for(Duration::from_secs(3)).await;
            timer.advance(Duration::from_secs(3));
        },
    ));
    assert_eq!(first, Ok(json!("answered")));
    assert!(runtime.is_alive());
}

/// A program the script started is followed to its end when the call's
/// time is up, as on a cancel: what it changed is looked at and recorded
/// after it stops.
#[test]
fn a_call_out_of_time_follows_its_program_to_the_end() {
    let timer = timer();
    let snapshot = tool(
        "exec = [\"gh\"]",
        "async () => { await cineris.exec('gh', []); return 'ran' }",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let host = FakeHost {
        slow_exec: Some((timer.clone(), TIME + Duration::from_secs(3))),
        ..FakeHost::new()
    };
    let (result, ()) = block_on(join(
        call_async(&runtime, &snapshot, &host, &timer),
        async {
            timer.sleeping_for(TIME + Duration::from_secs(3)).await;
            // The call's time is up while the program runs on.
            timer.advance(TIME);
            for _ in 0..8 {
                let mut turned = false;
                std::future::poll_fn(|context| {
                    if turned {
                        std::task::Poll::Ready(())
                    } else {
                        turned = true;
                        context.waker().wake_by_ref();
                        std::task::Poll::Pending
                    }
                })
                .await;
            }
            timer.advance(Duration::from_secs(3));
        },
    ));
    assert_eq!(result, Err(CallError::TimedOut));
    assert!(
        host.asked().iter().any(|noted| noted == "exec finished"),
        "{:?}",
        host.asked()
    );
}

/// A call of the tool `name`, as a future.
async fn call_named(
    runtime: &ScriptRuntime,
    name: &str,
    host: &FakeHost,
    capabilities: &Capabilities,
    timer: &FakeTimer,
    cancel: &CancelToken,
) -> Result<Json, CallError> {
    runtime
        .call(
            Target::Tool(name.to_owned()),
            json!({}),
            CallContext {
                host,
                capabilities,
                time: TIME,
                timer,
                clock: timer.clock(),
                cancel,
                asked: None,
            },
        )
        .await
}

/// Runs the extension's hook `index`, whose time (`timed`: when it was
/// asked, on the timer's clock, and how long it has) began when it was
/// asked.
async fn call_hook(
    runtime: &ScriptRuntime,
    index: usize,
    host: &FakeHost,
    capabilities: &Capabilities,
    timer: &FakeTimer,
    (asked, time): (Duration, Duration),
) -> Result<Json, CallError> {
    let cancel = CancelToken::new();
    runtime
        .call(
            Target::Hook(index),
            json!({"event": "tool.before"}),
            CallContext {
                host,
                capabilities,
                time,
                timer,
                clock: timer.clock(),
                cancel: &cancel,
                asked: Some(asked),
            },
        )
        .await
}

/// [`call`], as a future to run beside the test's own steps.
async fn call_async(
    runtime: &ScriptRuntime,
    snapshot: &Snapshot,
    host: &FakeHost,
    timer: &FakeTimer,
) -> Result<Json, CallError> {
    let capabilities = capabilities(snapshot);
    let cancel = CancelToken::new();
    runtime
        .call(
            Target::Tool("t".to_owned()),
            json!({}),
            CallContext {
                host,
                capabilities: &capabilities,
                time: TIME,
                timer,
                clock: timer.clock(),
                cancel: &cancel,
                asked: None,
            },
        )
        .await
}

/// A start whose future is dropped before it ends stops its thread, as a
/// call's does: a main module in a loop is interrupted, and its thread ends,
/// rather than run for ever with nobody to stop it (the fourth look at the
/// script hooks, (a)). The start is held as the module registers its tool,
/// just before its loop, and dropped there.
#[test]
fn a_start_dropped_before_its_end_stops_its_thread() {
    use std::future::Future as _;
    let timer = timer();
    let snapshot = extension("", "cineris.tool({ name: 't', run() {} });\nfor (;;) {}");
    let registers = cineris_testkit::Hold::new(cineris_ext::engine::A_DEFINITION_IS_REGISTERED);
    let ends = cineris_testkit::Hold::new(cineris_ext::engine::A_THREAD_ENDS);
    {
        let mut starting = std::pin::pin!(ScriptRuntime::start(
            "probe",
            Source::Snapshot(Arc::clone(&snapshot)),
            None,
            &timer
        ));
        let mut context = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(starting.as_mut().poll(&mut context).is_pending());
        registers.reach();
    }
    registers.release();
    // Interrupted in its loop, the thread ends: within the hold's bound.
    ends.reach();
    ends.release();
}

/// Two hooks queued behind a third that computes: when their time and the
/// third's are up together, the third is stopped and its thread ends, and a
/// queued hook whose own time is up fails as out of its time even when the
/// thread's end reached its call first, while one with time left never ran
/// (the review of the step 28 fixes' third pull request: on a slow Windows
/// runner the second of two runs asked at once said its runtime was
/// stopped, where it had run out of its time, as the poll's order fell).
/// The queued call with time left is awaited first: it ends only when the
/// thread's end has closed every queued call's channel, so the other is
/// polled after that end, the order that went wrong.
#[test]
fn a_queued_hook_out_of_its_time_says_so_whatever_ended_the_thread() {
    let timer = timer();
    let snapshot = extension(
        "hooks = [\"tool.before\"]",
        "cineris.on('tool.before', () => { cineris.notify('spinning'); for (;;) {} });",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let host = FakeHost::new();
    let capabilities = capabilities(&snapshot);
    let second = Duration::from_secs(1);
    let asked = timer.clock().monotonic();
    let mut first = Box::pin(call_hook(
        &runtime,
        0,
        &host,
        &capabilities,
        &timer,
        (asked, second),
    ));
    let mut queued = Box::pin(call_hook(
        &runtime,
        0,
        &host,
        &capabilities,
        &timer,
        (asked, second),
    ));
    let mut later = Box::pin(call_hook(
        &runtime,
        0,
        &host,
        &capabilities,
        &timer,
        (asked, 10 * second),
    ));
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    assert!(first.as_mut().poll(&mut context).is_pending());
    assert!(queued.as_mut().poll(&mut context).is_pending());
    assert!(later.as_mut().poll(&mut context).is_pending());
    let (stopped, ()) = block_on(join(first, async {
        while !host.asked().iter().any(|asked| asked == "notify spinning") {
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
        timer.advance(second);
    }));
    assert_eq!(stopped, Err(CallError::TimedOut));
    // The thread has ended once a queued call with time left hears it.
    assert_eq!(block_on(later), Err(CallError::NotRun));
    assert_eq!(
        block_on(queued),
        Err(CallError::TimedOut),
        "a queued hook out of its time said its runtime was stopped"
    );
}

/// What a script gives back is read as JSON in the harness's own process.
/// A result that nests past what the reader counts is an error of the
/// call's, and the runtime goes on (RUSTSEC-2026-0650: it ended the process).
#[test]
fn a_result_nested_past_the_readers_limit_is_the_calls_error() {
    let timer = timer();
    let snapshot = tool("", "(args) => JSON.parse(args.made)");
    let runtime = start(&snapshot, &timer).unwrap();
    let run = |made: &str| {
        let arguments = json!({ "made": made });
        call(&runtime, &snapshot, &FakeHost::new(), &timer, arguments)
    };
    let result = run(&nested_json::overflowing(nested_json::LAYERS_8_MIB));
    assert!(
        matches!(&result, Err(CallError::Failed(Failure::Result(why))) if why.contains("nested more than 100 levels")),
        "{result:?}"
    );
    assert_eq!(run("1").unwrap(), json!(1));
}

/// The same of what a script hands a host function: the script is told, and
/// goes on.
#[test]
fn a_host_calls_arguments_nested_past_the_readers_limit_are_refused() {
    let timer = timer();
    let snapshot = tool(
        "",
        "async (args) => { try { await cineris.state.set('k', JSON.parse(args.made)); return 'kept' } \
         catch (e) { return e.message } }",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let run = |made: &str| {
        let arguments = json!({ "made": made });
        call(&runtime, &snapshot, &FakeHost::new(), &timer, arguments).unwrap()
    };
    assert_eq!(
        run(&nested_json::overflowing(nested_json::LAYERS_8_MIB)),
        json!("what the arguments of `state.set` hold is nested more than 100 levels deep")
    );
    assert_eq!(run("1"), json!("kept"));
}

/// The same of the schema of a tool a script registers: the extension is
/// refused.
#[test]
fn a_schema_nested_past_the_readers_limit_refuses_the_extension() {
    let script = format!(
        "cineris.tool({{ name: 't', description: 'a tool', input: JSON.parse({}), run: () => 1 }});",
        Json::from(nested_json::overflowing(nested_json::LAYERS_8_MIB))
    );
    let error = start(&extension("", &script), &timer()).unwrap_err();
    assert!(
        matches!(&error, LoadError::Evaluation(why) if why.contains("JSON Schema")),
        "{error}"
    );
}

/// What a script gives, stores or registers is kept, so it is held to what
/// the session's log can read back: the call fails saying what is wrong, and
/// the runtime goes on.
#[test]
fn what_a_script_gives_that_could_not_be_kept_is_an_error_that_says_why() {
    use cineris_base::json::{MAX_LEVELS, RESERVED};
    let timer = timer();
    let snapshot = tool(
        "",
        &format!(
            "async (args) => {{ const nest = (n) => {{ let v = 1; for (let i = 0; i < n; i++) v = [v]; return v }}; \
             const made = args.levels ? nest(args.levels) : {{ a: 1, '{RESERVED}': '1' }}; \
             if (!args.store) return made; \
             try {{ await cineris.state.set('k', made); return 'kept' }} catch (e) {{ return e.message }} }}"
        ),
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let run = |arguments: Json| call(&runtime, &snapshot, &FakeHost::new(), &timer, arguments);
    for (arguments, told) in [
        (
            json!({"levels": MAX_LEVELS + 1}),
            "nested more than 100 levels deep",
        ),
        (json!({}), "which is reserved"),
    ] {
        let error = run(arguments.clone()).unwrap_err();
        assert!(
            matches!(&error, CallError::Failed(Failure::Result(why)) if why.contains(told)),
            "{error}"
        );
        let mut store = arguments;
        store["store"] = json!(true);
        let said = run(store).unwrap();
        assert!(said.as_str().unwrap().contains(told), "{said}");
    }
    assert!(run(json!({"levels": MAX_LEVELS})).is_ok());
    assert_eq!(
        run(json!({"levels": MAX_LEVELS, "store": true})).unwrap(),
        json!("kept")
    );
}

/// What one `tool_call` to a script costs on a runtime already started: the
/// arguments handed to the engine's thread, the script run and its result
/// handed back. The budget is 0.1 ms (`docs/performance-budgets.md`, "Data
/// paths"). Three scripts: one that gives nothing, the call's own cost; one
/// that looks at its arguments and gives a small object; and one given and
/// giving a list of 200 records, whose cost is JSON's both ways. Run by
/// hand, in a release build: `cargo xtask perf -p cineris-ext`.
#[test]
#[ignore = "a measurement, run by hand in a release build"]
fn perf_one_call_to_a_script() {
    let timer = timer();
    let host = FakeHost::new();
    let records: Vec<Json> = (0..200)
        .map(|n| json!({"id": n, "title": format!("Issue {n}"), "open": n % 2 == 0}))
        .collect();
    for (name, body, input) in [
        ("nothing", "() => null", json!({})),
        (
            "typical",
            "(args) => ({ title: args.title.trim(), words: args.title.split(' ').length, \
             ok: args.tags.includes('bug') })",
            json!({"title": "The parser drops a trailing underscore", "tags": ["bug", "parser"]}),
        ),
        (
            "records",
            "(args) => args.records.filter((r) => r.open)",
            json!({"records": records}),
        ),
    ] {
        let snapshot = tool("", body);
        let runtime = start(&snapshot, &timer).unwrap();
        let capabilities = capabilities(&snapshot);
        let cancel = CancelToken::new();
        let mut times: Vec<f64> = (0..2_000)
            .map(|_| {
                let input = input.clone();
                let began = std::time::Instant::now();
                let result = block_on(runtime.call(
                    Target::Tool("t".to_owned()),
                    input,
                    CallContext {
                        host: &host,
                        capabilities: &capabilities,
                        time: TIME,
                        timer: &timer,
                        clock: timer.clock(),
                        cancel: &cancel,
                        asked: None,
                    },
                ));
                let took = began.elapsed().as_secs_f64() * 1e6;
                assert!(result.is_ok(), "{name}: {result:?}");
                took
            })
            .collect();
        times.sort_by(f64::total_cmp);
        let median = times[times.len() / 2];
        println!(
            "a call to a script, {name}: median {median:.1} us, 99th {:.1} us",
            times[times.len() * 99 / 100]
        );
        cineris_testkit::numbers::report(&format!("script.call.{name}"), median, "us");
    }
}

/// The jobs of a call: one that throws ends nothing, and those after it
/// run, in the same call. What it throws settles its own promise.
#[test]
fn a_job_that_throws_ends_neither_the_call_nor_the_jobs_after_it() {
    let timer = timer();
    let snapshot = tool(
        "",
        "async () => { const said = []; \
           const told = [1, 2, 3].map((n) => Promise.resolve(n).then((n) => { \
             said.push(n); if (n < 3) { throw new Error('no ' + n) } return 'yes ' + n })); \
           const ends = await Promise.allSettled(told); \
           return { said, ends: ends.map((end) => end.value || end.reason.message) } }",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let result = call(&runtime, &snapshot, &FakeHost::new(), &timer, json!({})).unwrap();
    assert_eq!(
        result,
        json!({"said": [1, 2, 3], "ends": ["no 1", "no 2", "yes 3"]})
    );
}

/// An `InternalError` is caught by no script's code, a promise's included,
/// so one thrown in a job settles nothing: the call that waits for it says
/// what the job failed with, and the jobs after it ran.
#[test]
fn an_error_no_script_can_catch_is_told_by_the_call_that_waits_for_it() {
    let timer = timer();
    let snapshot = extension(
        "",
        "let after = 0;\n\
         cineris.tool({ name: 't', run: (args) => { if (args.read) { return after } \
           const lost = Promise.resolve().then(() => { throw new InternalError('the disk of it') }) \
             .catch(() => 'caught'); \
           Promise.resolve().then(() => { after += 1 }); \
           return lost } });",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    let host = FakeHost::new();
    let error = call(&runtime, &snapshot, &host, &timer, json!({})).unwrap_err();
    assert!(
        matches!(&error, CallError::Failed(Failure::Thrown(why))
            if why.contains("never comes") && why.contains("the disk of it")),
        "{error}"
    );
    // And not by the next call.
    let read = call(&runtime, &snapshot, &host, &timer, json!({"read": true})).unwrap();
    assert_eq!(read, json!(1));

    let error = start(
        &extension(
            "",
            "await Promise.resolve().then(() => { throw new InternalError('the disk of it') });",
        ),
        &timer,
    )
    .unwrap_err();
    assert!(
        matches!(&error, LoadError::Evaluation(why) if why.contains("the disk of it")),
        "{error}"
    );
}

/// The limits hold in a job as in the call's own code: its memory and its
/// time end the runtime, and its stack ends the job.
#[test]
fn the_limits_hold_inside_a_job() {
    let timer = timer();
    let in_a_job = |body: &str| {
        snapshot(&[
            (
                "extension.toml",
                "api = 1\nname = \"probe\"\nversion = \"1\"\nmain = \"main.js\"\n[limits]\nmemory = 8\n",
            ),
            (
                "main.js",
                &format!(
                    "function deeper(n) {{ return deeper(n + 1) + 1 }}\n\
                     cineris.tool({{ name: 't', run: () => Promise.resolve().then(() => {{ {body} }}) }});"
                ),
            ),
        ])
    };

    // Memory: not caught by the script, and the runtime is gone.
    let bomb = in_a_job(
        "try { const a = []; for (;;) { a.push('x'.repeat(1 << 16) + a.length) } } catch (e) { return 'caught' }",
    );
    let runtime = start(&bomb, &timer).unwrap();
    let error = call(&runtime, &bomb, &FakeHost::new(), &timer, json!({})).unwrap_err();
    assert_eq!(error, CallError::Failed(Failure::Limit(Limit::Memory)));
    assert!(!runtime.is_alive());

    // Stack: an error of the job's, and the runtime goes on.
    let deep = in_a_job("try { return deeper(0) } catch (e) { return e.message }");
    let runtime = start(&deep, &timer).unwrap();
    for _ in 0..2 {
        let told = call(&runtime, &deep, &FakeHost::new(), &timer, json!({})).unwrap();
        assert!(told.as_str().unwrap().contains("stack"), "{told}");
    }
    assert!(runtime.is_alive());

    // Time: a loop in a job, and a chain of jobs with no end, neither of
    // which the script can catch.
    for body in [
        "try { for (;;) {} } catch (e) { return 'caught' }",
        "const again = () => Promise.resolve().then(again); return again()",
    ] {
        let endless = in_a_job(body);
        let runtime = start(&endless, &timer).unwrap();
        assert_eq!(
            call_out_of_time(&runtime, &endless, &timer),
            CallError::TimedOut,
            "{body}"
        );
        assert!(!runtime.is_alive(), "{body}");
    }
}

/// The engine keeps the last failures of jobs until others push them out:
/// they count against the runtime's memory, whose limit ends the runtime as
/// any other use of it does, and a runtime freed while it keeps some is
/// freed.
#[test]
fn the_failures_the_engine_keeps_are_within_the_runtimes_memory() {
    let timer = timer();
    let failing = |kib: usize| {
        snapshot(&[
            (
                "extension.toml",
                "api = 1\nname = \"probe\"\nversion = \"1\"\nmain = \"main.js\"\n[limits]\nmemory = 8\n",
            ),
            (
                "main.js",
                &format!(
                    "cineris.tool({{ name: 't', run: () => {{ for (let i = 0; i < 100; i++) {{ \
                       Promise.resolve().then(() => {{ const lost = new InternalError('lost ' + i); \
                         lost.held = new Uint8Array({kib} * 1024); throw lost }}) }} return 'on' }} }});"
                ),
            ),
        ])
    };
    // 32 of 16 KiB are kept, of a hundred.
    let small = failing(16);
    let runtime = start(&small, &timer).unwrap();
    for _ in 0..3 {
        let result = call(&runtime, &small, &FakeHost::new(), &timer, json!({}));
        assert_eq!(result, Ok(json!("on")));
    }
    drop(runtime);
    // 32 of 1 MiB would be four times the limit.
    let large = failing(1024);
    let runtime = start(&large, &timer).unwrap();
    let error = call(&runtime, &large, &FakeHost::new(), &timer, json!({})).unwrap_err();
    assert_eq!(error, CallError::Failed(Failure::Limit(Limit::Memory)));
}

/// Running out of memory is an error that a `try` directly round it does not
/// catch (since the engine of `rquickjs` 0.15): the runtime is torn down.
#[test]
fn a_try_does_not_catch_running_out_of_memory() {
    let timer = timer();
    let snapshot = snapshot(&[
        (
            "extension.toml",
            "api = 1\nname = \"probe\"\nversion = \"1\"\nmain = \"main.js\"\n[limits]\nmemory = 8\n",
        ),
        (
            "main.js",
            "cineris.tool({ name: 't', run: () => { try { return 'x'.repeat(1 << 26).length } \
             catch (e) { return 'caught' } } });",
        ),
    ]);
    let runtime = start(&snapshot, &timer).unwrap();
    let error = call(&runtime, &snapshot, &FakeHost::new(), &timer, json!({})).unwrap_err();
    assert_eq!(error, CallError::Failed(Failure::Limit(Limit::Memory)));
    assert!(!runtime.is_alive());
}

/// A module with a top-level `await` that fails before it waits: the engine
/// tells nobody when the failure is one no script's code catches, and leaves
/// the module's promise as it was. The harness reads what was left, for the
/// main module and for one imported in a call.
#[test]
fn what_ends_a_module_before_its_first_await_is_told() {
    let small =
        "api = 1\nname = \"probe\"\nversion = \"1\"\nmain = \"main.js\"\n[limits]\nmemory = 8\n";
    let timer = timer();
    let too_much = "'x'.repeat(1 << 26).length; await 1;";
    let internal = "throw new InternalError('the reason'); await 1;";

    let main = |script: &str| {
        let snapshot = snapshot(&[("extension.toml", small), ("main.js", script)]);
        start(&snapshot, &timer).map(|_| ()).unwrap_err()
    };
    assert_eq!(main(too_much), LoadError::Limit(Limit::Memory));
    // A job that throws and catches comes after it and takes its place.
    let and_a_job =
        format!("Promise.resolve().then(() => {{ try {{ null.x }} catch {{}} }}); {too_much}");
    assert_eq!(main(&and_a_job), LoadError::Limit(Limit::Memory));
    let told = main(internal).to_string();
    assert!(told.contains("the reason"), "{told}");

    let snapshot = snapshot(&[
        ("extension.toml", small),
        (
            "main.js",
            "cineris.tool({ name: 't', run: ({ file }) => import(file).then(() => 'read') });",
        ),
        ("memory.js", too_much),
        ("internal.js", internal),
    ]);
    let runtime = start(&snapshot, &timer).unwrap();
    let import = |file: &str| {
        let input = json!({ "file": file });
        call(&runtime, &snapshot, &FakeHost::new(), &timer, input).unwrap_err()
    };
    let told = import("./internal.js").to_string();
    assert!(told.contains("the reason"), "{told}");
    assert!(runtime.is_alive());
    assert_eq!(
        import("./memory.js"),
        CallError::Failed(Failure::Limit(Limit::Memory))
    );
    assert!(!runtime.is_alive());
}

/// An error that throws itself when it is read ends its call as any other
/// does, thrown at once, by an `async` function or in a job.
#[test]
fn an_error_that_throws_itself_when_it_is_read_ends_its_call() {
    let timer = timer();
    let snapshot = extension(
        "",
        "const make = (Kind) => { const e = Object.defineProperty(new Kind('x'), 'message', { get() { throw e } }); return e };\n\
         cineris.tool({ name: 't', run: ({ how }) => {\n\
           if (how === 'once') throw make(Error);\n\
           if (how === 'async') return (async () => { throw make(Error) })();\n\
           Promise.resolve().then(() => { throw make(InternalError) });\n\
           return 1;\n\
         } });",
    );
    let runtime = start(&snapshot, &timer).unwrap();
    for how in ["once", "async", "job"] {
        let input = json!({ "how": how });
        let told = call(&runtime, &snapshot, &FakeHost::new(), &timer, input);
        assert_eq!(told.is_ok(), how == "job", "{how}: {told:?}");
        assert!(runtime.is_alive(), "{how}");
    }
}

/// A limit hit while an error is read ends the runtime, whether the error was
/// thrown at once, by an `async` function or in a job.
#[test]
fn a_limit_hit_while_an_error_is_read_ends_the_runtime() {
    let timer = timer();
    let snapshot = snapshot(&[
        (
            "extension.toml",
            "api = 1\nname = \"probe\"\nversion = \"1\"\nmain = \"main.js\"\n[limits]\nmemory = 8\n",
        ),
        (
            "main.js",
            "const make = (Kind) => Object.defineProperty(new Kind('x'), 'message', { get: () => 'x'.repeat(1 << 26) });\n\
             cineris.tool({ name: 't', run: ({ how }) => {\n\
               if (how === 'once') throw make(Error);\n\
               if (how === 'async') return (async () => { throw make(Error) })();\n\
               Promise.resolve().then(() => { throw make(InternalError) });\n\
               return 1;\n\
             } });",
        ),
    ]);
    for how in ["once", "async", "job"] {
        let runtime = start(&snapshot, &timer).unwrap();
        let input = json!({ "how": how });
        assert_eq!(
            call(&runtime, &snapshot, &FakeHost::new(), &timer, input),
            Err(CallError::Failed(Failure::Limit(Limit::Memory))),
            "{how}"
        );
        assert!(!runtime.is_alive(), "{how}");
    }
}

/// What reading a call's result or its error runs of the script (a `toJSON`,
/// a getter) may leave jobs behind: they are that call's, and what they fail
/// with is never said of the next.
#[test]
fn jobs_that_reading_a_result_queues_are_its_own_calls() {
    let timer = timer();
    let snapshot = snapshot(&[
        (
            "extension.toml",
            "api = 1\nname = \"probe\"\nversion = \"1\"\nmain = \"main.js\"\n[limits]\nmemory = 8\n",
        ),
        (
            "main.js",
            "const later = (job) => { Promise.resolve().then(job); return 1 };\n\
             const internal = () => { throw new InternalError('of the first call') };\n\
             const tooMuch = () => 'x'.repeat(1 << 26).length;\n\
             cineris.tool({ name: 't', run: async ({ how }) => {\n\
               if (how === 'waits') return new Promise(() => {});\n\
               if (how === 'result') return { toJSON: () => later(internal) };\n\
               if (how === 'error') throw Object.defineProperty(new Error('no'), 'message', { get: () => { later(internal); return 'its own' } });\n\
               return { toJSON: () => later(tooMuch) };\n\
             } });",
        ),
    ]);
    let runtime = start(&snapshot, &timer).unwrap();
    let run = |how: &str| {
        let input = json!({ "how": how });
        call(&runtime, &snapshot, &FakeHost::new(), &timer, input)
    };
    for first in ["result", "error"] {
        let told = run(first);
        assert_eq!(told.is_ok(), first == "result", "{told:?}");
        let next = run("waits").unwrap_err().to_string();
        assert!(next.contains("never comes"), "{next}");
        assert!(!next.contains("of the first call"), "{next}");
    }
    assert_eq!(
        run("limit"),
        Err(CallError::Failed(Failure::Limit(Limit::Memory)))
    );
    assert!(!runtime.is_alive());
}
