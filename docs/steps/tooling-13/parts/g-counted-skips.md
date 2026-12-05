# The thirteenth tooling step, part G: counted skips

Item 6 of the step, its part (B). One sentence a line.

## What was built

- `cineris_testkit::skip(reason)` (`crates/cineris-testkit/src/skip.rs`) prints the reason on a line of its own, as the tests printed it before, and returns nothing, so that a test returns it: `return cineris_testkit::skip("why");`, or `skip(format_args!(…))` for a reason with values.
- With `CINERIS_TESTKIT_SKIPS=<folder>` it also appends one line to `<folder>/<pid>.skips`, a file of the test process's own: the binary (`NEXTEST_BINARY_ID`), the test (`NEXTEST_TEST_NAME`, else the name libtest gives the test's thread) and the reason, separated by tabs, with a tab or line break in the reason written as a space.
- Both names were checked on a real nextest run: `NEXTEST_TEST_NAME` and the thread's name were the same, `skip::tests::a_test_is_named_as_libtest_names_its_thread`, and `NEXTEST_BINARY_ID` was `cineris-testkit`, so a record names the test as a break's `caught-by` does.
- A record that cannot be written is said on standard error and fails nothing.
- `cargo xtask test`, `ci`, `ci test` and `ci test PART --from-archive DIR` set the variable to a fresh folder, `target/skips/<pid>/`, given to every cargo command of the run (each run, re-run after a stall, and known flake's run) without touching xtask's own environment (`steps::set_for_every_command`).
- After the run `test` prints the summary, and `ci` prints it in a last step of its own, `skipped tests`, and on the runners on the job's summary page too: "N tests skipped on this machine:", each reason with how many tests gave it and up to three of their names, and the rest counted; nothing when nothing skipped.
- The summary never changes the exit status; the step always passes. `mutate`, `stress` and `ci --tiers` do not set the variable.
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

## The review

To be filled by the session.
