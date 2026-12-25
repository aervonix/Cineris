# The fourteenth tooling step, pull request 3: known failures named

What `try-result` and `ci-log` say is already known of a failure. One sentence a line.

## What was built

- `try-result RUN`, after a job's failed tests and tiers over budget, and `ci-log RUN|JOB`, below the logs, name what is known of each one they showed (`xtask/src/known.rs`).
- For a test, the best evidence first: it failed on the A/B's base side of the same run; it is a known flake, with its open item's file; it already fails on `main` on the same system, with each run, commit and date.
- What was read of `main` is said after a known flake or a base-side failure too; for a test that is neither: "not a known flake, and not seen failing on `main` in N run(s) on SYSTEM", with how many of those runs ran the test when not all did, and how many more could not be read.
- A failure of the same test on `main` on another system is said as that, on a line of its own.
- For a tier over its budget: `main`'s own figure in each run read, above that run's own start, and in how many of them it was over the budget the tier was held to.
- A job that kept no report and names a failed test in the end of its log (`scratch-test`) has that test named too.
- `--no-known` on either command leaves it out.
- At most 5 of `main`'s finished `ci` runs are read for a system, newest first, after asking about at most 10; the list, each run's artifacts and each report are asked for once a command.
- The other system's reports are read only for a test that nothing else explains.
- `runs::junit_of` prints what it did; `known` reads the same reports through `runs::ci_report_of`, which prints nothing.

## What holds it

| Limit | How | Test |
|---|---|---|
| It only adds words | The failures to name are kept apart from the problems that decide how the command ends, and `known` returns text and no error | `what_is_known_of_a_failure_changes_neither_the_verdict_nor_the_count` |
| A match is exact | The binary, the name and the system are each compared whole; Linux 22.04 is a system of its own | `a_failure_is_named_only_by_its_binary_and_its_name_exactly`, `a_failure_on_another_system_is_said_as_that_and_is_no_match` |
| `main` not read is said | With no report read, the text is "whether it fails on `main` could not be read: WHY" | `main_not_read_is_said_with_why_and_never_as_not_on_main` |
| N is the reports read | A run that made no report, or whose report could not be read, is not counted, and the second kind is said | `the_runs_counted_are_those_whose_report_was_read` |
| Light on GitHub's API | Nothing is asked without a failure to name | `main_is_asked_once_a_command_a_few_runs_and_only_for_a_failure` |

- A run of `main` is no evidence about itself: `ci-log` of one of `main`'s runs leaves that run out.
- GitHub stops listing an artifact some time after it expires, so a run older than 14 days that lists no report is read as expired, and not as one that made none.
- A pull request's run from a fork's branch named `main` is listed by `gh run list --branch main` and is left out.

- `mutations/tooling-14-known.breaks` has a break for each rule above, all caught by their own tests on a runner (run 51490997378, with the step's other lists: 105 of 105); a flake matched by its name alone is `flaky-any-binary-of-the-name` in `mutations/tooling-10.breaks`.

## Shown on real runs (2026-12-23)

- `ci-log 47568097939` (a run of `main` whose Windows system tests failed), with the timestamps and logs left out (the first line now begins "Known of what … shows above"):

```text
Known of the failures of `test-windows-system`, on windows (`--no-known` leaves this out):
  cineris-cli::system tui::sys_attach_signs_a_trust_yes_a_held_tools_allow_and_an_always_allow_here
    - a known flake: docs/outstanding/an-attach-test-gets-a-late-reply-typed-into-its-input-on-windows.md (an item names no system)
    - not seen failing on `main` in 4 run(s) on windows
  tier 3, system: 144.6 s above the start, over its budget of 90 s (321 tests)
    - `main` on windows, over that budget in 4 of the 4 run(s) read: 117.0 s in run 50808467468 (2171a96, 2026-12-21), 100.8 s in run 50045474729 (2171a96, 2026-12-17), 142.7 s in run 49413999750 (2171a96, 2026-12-14), 113.9 s in run 48646292628 (2171a96, 2026-12-10)
```

- `ci-log 47583184955` (a `try` A/B): "failed on the base side only in this run: base round 1", for both of its failed tests.
- `try-result 51393927289`: "not a known flake, and not seen failing on `main` in 4 run(s) on linux, none of which ran it", and the same on windows; it still ended as failed.
- No test had failed in the runs of `main` whose reports were still kept, so "already failing on `main`" is shown by the tests alone.

## What it cannot say

- An open item names no system, so a known flake is matched by its binary and name alone, and the line says that.
- The known flakes are those of the tree the command runs in, not of the commit the run tested.
- A run of `main` older than 14 days has no report to read, and its log is not read in its place.
- `main`'s `ci` runs do not test on Linux 22.04, so a failure there is compared with none of them.
- A Windows run of which one of the two test jobs kept no report is not read, even for a test of the other job.
- `ci-log` takes the system from the log's `Image:` line; every Ubuntu image but 22.04 counts as the Linux of `main`'s runs, whichever version `ubuntu-latest` was that day.
- The figures of a tier are of every test in it, so a run of one crate's tests is set beside `main`'s whole tier.
