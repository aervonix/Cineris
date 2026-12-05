# The thirteenth tooling step, part G: counted skips

Item 6 of the step, its part (B). One sentence a line.

## What was built

- `cineris_testkit::skip(reason)` (`crates/cineris-testkit/src/skip.rs`) prints the reason on a line of its own, as the tests printed it before, and returns nothing, so that a test returns it: `return cineris_testkit::skip("why");`, or `skip(format_args!(…))` for a reason with values.
- With `CINERIS_TESTKIT_SKIPS=<folder>` it also appends one line to `<folder>/<pid>.skips`, a file of the test process's own: the binary (`NEXTEST_BINARY_ID`), the test (`NEXTEST_TEST_NAME`, else the name libtest gives the test's thread) and the reason, separated by tabs, with a tab or line break in the reason written as a space.
- Both names were checked on a real nextest run: `NEXTEST_TEST_NAME` and the thread's name were the same, `skip::tests::a_test_is_named_as_libtest_names_its_thread`, and `NEXTEST_BINARY_ID` was `cineris-testkit`, so a record names the test as a break's `caught-by` does.
- A record that cannot be written is said on standard error and fails nothing.
- `cargo xtask test`, `ci`, `ci test` and `ci test PART --from-archive DIR` set the variable to a fresh folder, `target/skips/<pid>/`, given to every cargo command of the run (each run, re-run after a stall, and known flake's run) without touching xtask's own environment (`steps::set_for_every_command`).
- After the run `test` prints the summary, and `ci` prints it in a last step of its own, `skipped tests`, and on the runners on the job's summary page too: "N tests skipped on this machine:", each reason with how many tests gave it and up to three of their names, and the rest counted; nothing when nothing skipped.
- The summary never changes the exit status; the step always passes. `ci --tiers`, which a `try` run of `test` is, counts them too, except with `--base`; `mutate` and `stress` do not set the variable.
- The skips of the workspace's tests now go through `skip`, each condition kept word for word and each CI assertion before a skip left where it was.
- A record means the whole test did not run: the later `mutate` follow-up reads a break whose tests all recorded a skip as not judged there, so a test that checked something and left a record would set aside a break it catches. A test records only as it returns.
- Where a helper says whether a test can run and every caller returns at once on a no, the helper records and its callers keep their `return`: the sandbox's tests' `enforcing()` and `own_mount_namespace()`, the core's `enforcing_here()` (silent before) and through it the adversary's `Reach::run`, the system tests' `enforcing()` and `node()`, the RPC tests' `probing()`, the core's trust tests' `project()`, the session's `has_git()`, and the tools' `skipped()` and through it `bench::shell` and each shell module's `run`.
- The helpers some of whose callers carry on print as they did and record nothing: the link helpers of the core (`file_link`, `link_file`, `make_link`, `make_file_link`, `link_folder`), the config (`make_link`, and on Windows `icacls`, `set_owner`), the ext crate (`make_link` in four files, the `linked` closure), the knowledge (`link`), the policy (`file_link`) and the session (`snapshot.rs`'s `links`), and the index's `check_peak`.
- Their callers that return at once on a no, before the test has asserted anything, record there, 34 of them: `if !make_link(…) { return cineris_testkit::skip("skipped: cannot make a link here"); }`, and `"skipped: icacls failed here"` for `administrators_only`.
- The callers that carry on, and the ones that return only after an assertion (a second link in `capability.rs` and `folder.rs`, three in `discover/tests.rs`, one in `reloading.rs`), record nothing.
- Two tools tests that returned on `bench::shell`'s `None` through `match` and `if let` now say so with a `let … else { return }`, the same behaviour in a form the rule reads.
- A new repo rule (`xtask/src/rules/test_skips.rs`) refuses a `sys_` function that prints with `println!` or `eprintln!` and then returns at once, or returns from a `let … else` whose expression calls no function of its crate that records a skip (one that calls `skip(`, or calls such a function).
- The rule also refuses, in every test of the crates it reads, a call of `skip` or of a helper that records that is not returned from at once, and holds a helper that answers with such a call to the same through its own callers. It knows a helper by its name: in its own file, where a `use` brings it in, and not where the caller binds or defines the name itself.
- An early `return` in a `sys_` function that is not a skip says so on its line or the line before, `// not a skip: WHY`: the child roles of `cineris-sandbox`'s Windows session tests, and the socket client's entry in the system tests.
- `cineris-base`'s tests are not read by the rule and still print and return: the test kit depends on that crate, so they cannot call it.
- Left to a follow-up after part F: `mutate` reading the records, so that a break whose `caught-by` tests all skipped here is not judged here rather than not caught.
- 10 breaks under `# Part G: counted skips.` in `mutations/tooling-13.breaks`: the record appended, naming the test and keeping the reason; the summary counting each reason and showing three names; the step never failing the run; the rule's two forms; and a skip carried on after, in a test and through a helper.

## Measured

- **The whole workspace on the reference machine** (`cargo xtask test`, 6,768 tests): one test skipped, and the run ended with

  ```text
  1 test skipped on this machine:
    1 × not run: there is no `node` on PATH (No such file or directory (os error 2))
        cineris-cli::system ts_client::sys_a_typescript_client_runs_a_turn
  ```

- **`cargo xtask test -p cineris-sandbox`** there: 208 tests, none skipped, since the sandbox enforces on that machine, and nothing was printed.
- **The cost:** one environment variable per test process, and a file write only when a test skips.
- **On a runner** (2026-12-05, `try` with `-f os=linux-22.04 -f command="test -p cineris-sandbox"`, run 47530647266): the run ended "1 test skipped on this machine: 1 × Landlock 4 does not scope signals: the gap the status names", naming `cineris-sandbox::it confined::sys_a_signal_to_a_process_outside_the_sandbox_is_refused`. Before this part that test passed there with nothing said.

## The review

An independent reviewer read the whole diff. Every finding is fixed with a test and a break under `# Part G` in `mutations/tooling-13.breaks`, and every break is caught.

**Round 1:**
1. A skip was recorded after the test had already checked something, at six sites: the sandbox's `unfollowed.rs` (eight assertions before it), the RPC tests' `pipe.rs` (a label and an `.expect` before it), the index's `memory.rs` (three rounds of assertions, in a closure), the session's `store.rs`, the sandbox's `protect/tests.rs`, and the extension tests' `capability.rs` (after a `.unwrap()` that reads through a link). A break those assertions catch would have been set aside on that machine. The six sites, and a seventh the new rule found (the policy's `differential.rs`, after a loop of `assert_eq!`), print and return again, with no record. The rule now refuses, in any test, a call of `skip` or of a recording helper after an `assert…!`, `debug_assert…!` or `panic!` made as a statement of the test, a closure's the test called before included. A check in a block that returns (an earlier skip's `assert!(!in_ci())`), in a match arm or inside an expression (`.unwrap_or_else(|| panic!(…))`) says what to do when something is missing and does not count. `.unwrap()` and `.expect(…)` are not counted: a test's set-up is full of them, and counting them refused nearly every skip on the tree. Put back on the old text, the rule finds five of the six sites and `differential.rs`; `capability.rs`'s, after a `.unwrap()` only, is left to the eye, and the gap is written in the rule's doc and in `testing-and-ci.md`. After a check, a `sys_` test's print and plain return is no longer refused.
2. A child that runs the test binary again inherits the test's environment, the folder and nextest's name of the test included, so a skip in it was filed under the test that started it. `Rerun` now takes the variable out of its child's environment (its child runs the same test under the same name), and `skip` records only on the thread whose name is the one `NEXTEST_TEST_NAME` gives. A child that runs another test as its entry (`children`, `role`, and the tests that start `current_exe()` themselves) therefore prints its reason and records nothing, wherever it was started. A test starts such a child with the parent's name and the folder and finds no record; named as itself, the same child records one.
3. The rule missed four forms. A helper's call beside `&&` or `||` (`if !has_git() && other() { return; }`) is now not taken as returned on its answer. A helper brought in under another name (`use … as go`) or by a glob (`use …::*`) is now known. A `sys_` test's print followed by a bare `return` with statements between (`eprintln!(…); stop(); return;`), and a match arm that is a bare `return` (`None => return,`), are refused. The tree had none of these forms.
4. Nothing tested that the skips' folder reaches cargo. The command `cargo_code` and `cargo_with` run is now built in one place, and a test checks that the variables set for every command are on it.

**Round 2:** the reviewer found no false record on the tree, and two gaps in the rule.
1. A check earlier in the block the skip is in was not read: the rule read only up to that block's `{`, so `for c in cs { assert!(c); if !has_git() { return; } }` and the same in a `#[cfg(unix)] { … }` block passed. It now reads every check before the call, in any block, and sets aside only those in an `if` or `else` block that returns (an earlier skip's own condition, or the call's), in a match arm, or inside an expression.
2. Three more forms passed. A skip in a loop with a check after it in the body (`for c in cs { if !made(c) { return cineris_testkit::skip("no"); } assert!(c); }`): the second round records after the first round's check, so a check anywhere in the loop's body now counts. A check with an attribute before it (`#[cfg(unix)] assert!(x);`) is now read as a statement. A check in a closure handed to a call that ends before the skip (`std::thread::scope(|s| { assert!(x); });`) now counts, as a `let`-bound one called before it did.

The rule finds none of these forms on the tree. Known and accepted, under the gaps the rule's doc names (a check by `.unwrap()`, or a `panic!` inside an expression): the `.unwrap()`s of the code under test before the link skips in `state.rs:861`, `pins.rs:903`, `approvals.rs:1247` and `trust.rs:2430`, and `harden.rs:432`'s skip after an `.unwrap_or_else(|| panic!(…))`.

**After the review:** a `try` run of `test` on `ubuntu-22.04` printed no summary, though a test skips there: such a run is `ci --tiers`, which counted nothing. It counts now, as `ci` does, except with `--base`, whose tree's skips would be counted with its own; the run above is after that change.

The helper's doc said it prints the reason "as the test printed it before", but it prints on standard output, where some tests printed on standard error. It now says so.
