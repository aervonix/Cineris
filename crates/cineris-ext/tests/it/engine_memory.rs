//! Memory errors of the script engine that a script could reach, each run
//! through our own engine as an extension's script would be
//! (RUSTSEC-2026-0709, and two fixes of modules beside it;
//! `docs/steps/dependency-advisories/parts/engine.md`, "The tests").
//!
//! On the engine of `rquickjs` 0.14 each of them reads or frees memory that
//! is no longer its own. A test's process then ends, or the script is given
//! a wrong value, or, for the last one, nothing shows without
//! AddressSanitizer: the record says which evidence each test has. A fix
//! of the engine's cannot be taken out by a break, so that record is what
//! shows that these tests bite.

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Duration;

use cineris_base::path::{AbsPath, PathStyle};
use cineris_base::{CancelToken, FakeClock};
use cineris_ext::capability::Capabilities;
use cineris_ext::engine::{CallContext, CallError, LoadError, ScriptRuntime, Source, Target};
use cineris_ext::folder::Snapshot;
use cineris_ext::manifest::Manifest;
use cineris_testkit::{FakeTimer, block_on};
use serde_json::{Value as Json, json};

use crate::{FakeHost, extension, manifest, snapshot};

fn timer() -> FakeTimer {
    FakeTimer::manual(&FakeClock::new(cineris_base::UtcTime::UNIX_EPOCH))
}

fn start(snapshot: &Arc<Snapshot>, timer: &FakeTimer) -> Result<ScriptRuntime, LoadError> {
    block_on(ScriptRuntime::start(
        "probe",
        Source::Snapshot(Arc::clone(snapshot)),
        None,
        timer,
    ))
}

/// What the tool `t` of `snapshot` gives, its runtime ended after it.
fn given(snapshot: &Arc<Snapshot>) -> Result<Json, CallError> {
    let timer = timer();
    let runtime = start(snapshot, &timer).unwrap();
    let workspace = AbsPath::parse("/work/app", PathStyle::Posix).unwrap();
    let capabilities =
        Capabilities::compile(&Manifest::of(snapshot).unwrap().capabilities, &workspace).unwrap();
    block_on(runtime.call(
        Target::Tool("t".to_owned()),
        json!({}),
        CallContext {
            host: &FakeHost::new(),
            capabilities: &capabilities,
            time: Duration::from_secs(7),
            timer: &timer,
            clock: timer.clock(),
            cancel: &CancelToken::new(),
            asked: None,
        },
    ))
}

/// What a tool whose `run` holds `body` gives.
fn run(body: &str) -> Json {
    given(&extension(
        "",
        &format!(
            "cineris.tool({{ name: 't', description: 'a tool', run: async () => {{ {body} }} }});"
        ),
    ))
    .unwrap()
}

/// A collection is cleared whose first record holds the only reference to a
/// walker, which holds the only reference to a record already deleted.
#[test]
fn clearing_a_map_or_a_set_frees_each_record_once() {
    let given = run("
        const seats = new Map([['front', null], ['back', null]]);
        let walker = seats.entries();
        for (const _ of ['front', 'back']) walker.next();
        seats.delete('back');
        seats.set('front', { walker });
        walker = null;
        seats.clear();

        const names = new Set();
        const guest = {};
        names.add(guest).add('late');
        guest.walker = names.values();
        guest.walker.next();
        guest.walker.next();
        names.delete('late');
        names.clear();
        return [seats.size, names.size];
    ");
    assert_eq!(given, json!([0, 0]));
}

/// A registry forgets a chain of entries, where what each entry holds is
/// what the next one watches and nothing else keeps.
#[test]
fn unregistering_a_chain_of_entries_frees_each_once() {
    let given = run("
        const registry = new FinalizationRegistry(() => {});
        const ticket = {}, anchor = {};
        let link = anchor;
        for (let i = 0; i < 4; i++) {
            const next = { i };
            registry.register(link, next, ticket);
            link = next;
        }
        link = null;
        return [registry.unregister(ticket), registry.unregister(ticket)];
    ");
    assert_eq!(given, json!([true, false]));
}

/// A generator that only its own frame keeps, and a function made among its
/// parameters that looks into that frame after a collection.
#[test]
fn a_generator_seen_from_its_parameters_outlives_a_collection() {
    let given = run("
        let peek;
        (() => {
            const owner = { label: 'kept' };
            owner.steps = (function* (look = (peek = () => this)) { yield look; }).call(owner);
        })();
        // Cycles enough for the engine to collect them.
        for (let i = 0; i < 60000; i++) { const cycle = {}; cycle.self = cycle; }
        const owner = peek();
        return [owner.label, typeof owner.steps.next];
    ");
    assert_eq!(given, json!(["kept", "function"]));
}

/// A direct `eval` in the innermost of eight functions of 9,000 names each:
/// more variables in its sight than the engine counts in 16 bits, with each
/// function's own within the stack a script has. It is refused.
///
/// The engine compares each of those 63,000 names with the others, which
/// takes over a second: run by the nightly, or by hand with
/// `CINERIS_PROPERTY_SCALE=50`.
#[test]
fn a_direct_eval_that_sees_too_many_variables_is_refused() {
    if !cineris_testkit::cases::exhaustive() {
        return;
    }
    let given = run("
        const names = (depth) => Array.from({ length: 9000 }, (_, i) => `v${depth}_${i}`).join();
        let source = `return eval('v0_1');`;
        for (let depth = 7; depth > 0; depth--) {
            source = `return function (${names(depth)}) { ${source} };`;
        }
        let made = new Function(names(0), source);
        try {
            for (let depth = 0; depth < 7; depth++) made = made();
            return typeof made();
        } catch (error) { return error.name; }
    ");
    assert_eq!(given, json!("SyntaxError"));
}

/// A direct `eval` among parameters that name nothing.
#[test]
fn a_direct_eval_among_parameters_with_no_name_runs() {
    let given = run("
        const pick = ({} = eval('[1, 2, 3]')) => 'picked';
        return [pick(), pick({})];
    ");
    assert_eq!(given, json!(["picked", "picked"]));
}

/// A long piece of a longer text, used as a key and then to name a symbol:
/// what is read of it ends where it ends. A page an extension fetched and
/// cut up can come to this.
#[test]
fn a_long_piece_of_a_text_used_as_a_key_ends_where_it_ends() {
    let given = run("
        const page = '0'.repeat(1500) + '4' + '2'.repeat(3000);
        const piece = page.slice(0, 1501);
        const seen = { [piece]: true };
        const mark = Symbol(piece);
        return [Number(mark.description), parseInt(mark.description, 10), Number(Object.keys(seen)[0])];
    ");
    assert_eq!(given, json!([4, 4, 4]));
}

/// Two modules that import each other, one of which also imports a file
/// that is not there: each import of either fails, however often it is
/// tried.
#[test]
fn a_module_that_failed_to_resolve_fails_each_time_it_is_imported() {
    let given = given(&snapshot(&[
        ("extension.toml", &manifest("")),
        (
            "main.js",
            "cineris.tool({ name: 't', description: 'a tool', run: async () => { \
               const ends = []; \
               for (const name of ['./a.js', './b.js', './b.js', './a.js']) { \
                 try { await import(name); ends.push('loaded') } \
                 catch (error) { ends.push(String(error.message)) } } \
               return ends } });",
        ),
        (
            "a.js",
            "import './b.js'; import './missing.js'; export const a = 1;",
        ),
        ("b.js", "import './a.js'; export const b = 2;"),
    ]))
    .unwrap();
    let ends = given.as_array().unwrap();
    assert_eq!(ends.len(), 4);
    for end in ends {
        let end = end.as_str().unwrap();
        assert!(end.contains("no such file"), "{given}");
    }
}

/// A main module that waits for a promise it left on the global object: its
/// runtime is freed while the module still waits.
#[test]
fn a_runtime_is_freed_while_its_main_module_waits() {
    let mut script = String::new();
    for name in ["first", "second"] {
        writeln!(script, "globalThis.{name} = new Promise(() => {{}});").unwrap();
    }
    script.push_str("await globalThis.first;");
    let error = start(&extension("", &script), &timer()).unwrap_err();
    assert!(
        matches!(&error, LoadError::Evaluation(why) if why.contains("never comes")),
        "{error}"
    );
}
