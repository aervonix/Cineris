# The dependency advisories: the script engine

`rquickjs` 0.14.0 vendors a snapshot of `quickjs-ng` (`3a50dc5`, 2026-09-13) with six memory errors that a script can reach (RUSTSEC-2026-0709). This part moves to 0.15.0, whose snapshot is `d06a85c` (2026-11-23). The features are the same (`std` and `loader`), no package comes in, and `disable-assertions` stays off.

## What was exposed

All six of the advisory's could be reached by a script, with the built-in objects ours have and within the limits ours run under. Two more, which the advisory does not list, are in the same range of commits and in paths we run.

| What | Upstream's fix | How a script reaches it |
|---|---|---|
| A record freed twice in `Map.clear` and `Set.clear` | `b15a5f1` | Under 300 bytes of ordinary code |
| An entry freed twice in `FinalizationRegistry.unregister` | `b3f3934` | The same |
| A generator freed while a function made among its parameters still looks into it | `9520aeb` | The same, and a collection |
| A direct `eval` that sees more than 65,535 variables | `691775b` | Eight nested functions of 9,000 names each |
| A direct `eval` among parameters that name nothing | `4589fdb` | One line |
| A long piece of a text, used as a key and then to name a symbol | `16ae782` | One line, and see below |
| A module of a cycle that failed to resolve, imported again | `a71d444` | Two files of the extension's |
| A main module that still waits as its runtime is freed | `c40c431` | A top-level `await`, in a program that uses the engine directly. **Not shown through ours:** see the tests |

**Who could use them:**

- **An approved extension's script runs in the harness's own process.** An escape there is the harness: the user's files, the network, the keys in memory. The person approved that script, having been shown it.
- **A script nobody approved runs in the checks' child:** one the model proposes, or a folder given to `cineris ext add`. On Linux an escape there reaches the report and nothing else. **On Windows it could read the user's files and use the network,** which is the open item on that child. So a model, or whoever wrote what it read, could try these on Windows with no approval.
- **Data alone:** the sixth needs only that an honest script uses a piece of a longer text, over 1,024 characters, as a key and then as a symbol's description: a page it fetched, say. It then reads past the end of its memory and gets a wrong value. As a key alone it kept the whole longer text in memory. The others need code written for them.

No use of any of them against Cineris is known.

## The tests

In `cineris-ext`'s `engine_memory`, each an extension's script run through our own engine, written for this and not taken from upstream's. The first two run through `cineris __ext-check` as well (`ext_check::sys_ext_check_frees_what_a_script_drops_once`).

| Test | On the engine of 0.14 |
|---|---|
| `clearing_a_map_or_a_set_frees_each_record_once` | The process ends (Linux and Windows) |
| `unregistering_a_chain_of_entries_frees_each_once` | The process ends |
| `a_generator_seen_from_its_parameters_outlives_a_collection` | The engine's assert ends the process |
| `a_direct_eval_that_sees_too_many_variables_is_refused` | The process ends |
| `a_direct_eval_among_parameters_with_no_name_runs` | The process ends |
| `a_long_piece_of_a_text_used_as_a_key_ends_where_it_ends` | A wrong value: not a number, or the digits that follow in memory |
| `a_module_that_failed_to_resolve_fails_each_time_it_is_imported` | The process ends |
| `a_runtime_is_freed_while_its_main_module_waits` | Passes |

All were also run on both engines with AddressSanitizer on the reference machine, C code included: it names each of the first seven on the old engine, and nothing on the new one. **The eighth shows no error on the old engine either:** it and seven more scripts of the same shape (a promise kept or not, a module it imports that waits, one imported in a call) were clean under our binding, where the same script in a small C program that uses the engine directly is not. Why was not traced. It stays as a guard of a path we run. The fourth takes over a second, since the engine compares each of 63,000 names with the others, so the nightly runs it and the blocking tests do not.

## What changed between the two engines

Read: `rquickjs`'s changelog and its Rust diff where we call it, and the 89 commits between the two snapshots.

| Change | What it touches | What was done |
|---|---|---|
| `Runtime::execute_pending_job` is gone; `Ctx::drain_jobs` runs the queue and stops at the first job that fails | `run_jobs` | It drains again until nothing fails, so that a job that throws ends neither the call nor the jobs after it. A limit in one still ends the runtime. A failure is now said of the call it is in, so what reading a result queues (a `toJSON` of the script's) is run before the call ends and not in the next one's |
| An `InternalError`, running out of memory among them, is not caught by a `try` directly round it, and not turned into a rejection by a promise's handler or an `async` function (`90aa2c4`, `db0fe52`) | Some of the engine's own functions still hand it on as an error a script can catch, as before: [the open item](../../../outstanding/an-extensions-out-of-memory-is-told-by-its-text.md). One thrown in a job settles no promise, so the call that waited for it said only that it waits for something that never comes. One thrown in a module that has a top-level `await`, before it waits, is told to nobody | The call says what the job failed with, and what the engine left untold is read, so a limit hit there ends the runtime. **Not always:** the engine keeps one such error at a time, and code that throws and catches after it (another module that probes for a feature with `try`, say) takes its place. The call or the start then fails as one that never comes, with no reason |
| The runtime keeps up to 32 failed jobs' exceptions | They count against the runtime's memory | A test holds that the limit still ends the runtime, and that one freed with some kept is freed |
| A Rust panic in a job is resumed in Rust when the job fails or its promise is read, where it was turned into a value of the script's | A panic in a job whose promise nobody reads is kept by the binding, and the next thing to fail resumes it, in whatever call that is | Our native functions mark a panic (`MarksPanic`), and `run_jobs` ends the call the job is of with a failure, and the runtime with it. A panic in a call's own code unwinds the thread, what it keeps freed first (`ClearOnDrop`), and the call hears that it is gone. None of our functions is known to panic |
| The engine asks the system for random bytes as a runtime is made, and fails without them (`88623c6`) | The bare child. On Linux it is `getrandom`, which the child's filter allows; the fallback to `/dev/urandom` is not reached. On Windows it is `RtlGenRandom` from `advapi32.dll`, named without a folder: one of the DLLs Windows takes from its own folder whatever the search order | The child's own tests, on both systems |
| `import()` is asynchronous (`d4cd8f4`) | Imports in a call | The tests of imports, unchanged |
| The interrupt's handler is given the context (`876442b`) | Inside the binding | None |
| A property's name, a string and a map's key are hashed with a key of each runtime's own | No order a script sees | None |
| An object holds at most 2^26 − 1 properties | Past every runtime's memory | None |

**Upstream's own tests** (99 files that need none of its `qjs:` modules), run in a context with the built-in objects ours have, with AddressSanitizer: 82 pass as they are. Of the other 17, seven need a `gc` function or a `Proxy` and three need to be run as a script, and then pass; four are meant to end by throwing; and three need `DOMException`, base64 functions or import attributes, which our contexts do not have.

**From the commits after 0.15.0's snapshot,** which is not the whole list: `c4336a8` (below) and `07e30aa`, the same leak by `Error.prepareStackTrace`, are closed here without them, the second since step 28, whose prelude keeps it from being set. Two of async generators, `af108c8` and `97251ae`, whose promises settle early or never, are not in 0.15.0; tried with AddressSanitizer, they showed no memory error.

## `Error.stackTraceLimit`

The engine never freed what the property held when it was set again. `Error.stackTraceLimit = {}; Error.stackTraceLimit = 10;` left an object behind, and the engine's assert as the runtime is freed ended the process, on both engines: any approved extension could end the session with one line, or a library's mistake could. The prelude now puts a setter of its own in front of the engine's, which passes a number on, as libraries set one, and ignores anything else. What it uses is taken before any script runs, and the property cannot be defined again. The test sets it every way there is, with the built-in functions the setter could lean on replaced by the script's.

## Measured

Against `main` just before (`53a22868`), on GitHub's hosted runners, both sides on one runner in turn for the times:

| | Before | With this part | Change |
|---|---|---|---|
| The shipped binary, Linux (musl, `dist`) | 20,446,712 bytes | 20,442,616 | −4,096 |
| The shipped binary, Windows (`dist`) | 25,160,704 bytes | 25,170,432 | +9,728 |
| Making a runtime and loading a one-line extension, Linux, `release`, the median of 5 rounds of 300 | 355 µs (349 to 361) | 403 µs (389 to 405) | +48 µs (+13.5%) |
| The same on Windows | 869 µs (848 to 879) | 934 µs (883 to 941) | +65 µs (+7.4%) |
| A short call of it, Linux, the median of 5 rounds of 5,000 | 16.6 µs (16.1 to 17.2) | 17.0 µs (16.7 to 17.5) | within noise |
| The same on Windows | 5.6 µs (5.1 to 5.8) | 5.6 µs (5.4 to 5.7) | within noise |
| Start-up, Linux, `dist`, every row of `cargo xtask startup` | | | within noise |

A runtime is made the first time something of an extension's is used, so the 48 or 65 µs are spent once an extension, and no budget is on them. What they go to was not looked for. Start-up was not measured on Windows. All of this is with the binary built at "s"; `main` has since moved to "z", this crate with it and the engine's C code still at "s" ([decision 0036](../../../decisions/0036-the-shipped-binary-is-optimised-for-size.md)), and the pull request's size jobs give the difference there. A script's call was measured again at "z" (`cargo xtask perf-ab -p cineris-ext perf_one_call_to_a_script`, Linux, 5 rounds, against `main` at `441689d4`): 37.6 µs on both sides for the typical one, within noise, and 431 µs against 436 for the one with 200 records.

`cineris-ext`'s tests were run 300 times over with nothing failing, and the advisories check passes for all three lockfiles.
