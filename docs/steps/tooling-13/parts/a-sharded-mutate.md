# The thirteenth tooling step, part A: a `mutate` run shared out among runners

Item 1 of the step. One sentence a line.

## What was built

- `cargo xtask mutate … --shard K/N` runs the K-th of N shares of the breaks a run chooses, with its own run of the tests with nothing broken, and writes a record of what it chose and how it ended (`target/mutate/shard.json`), in `xtask/src/mutate/shard.rs`.
- `cargo xtask mutate --gather DIR --shards N` reads the N records and prints what one run of all the breaks prints (a line for each break in the lists' order, the report, the note of the breaks left to the other system) and ends with that run's exit status.
- A share's part: the breaks this system runs, grouped by the set of crates whose tests they run, cut into N runs whose lengths differ by one at most, so that a share runs the tests with nothing broken of one or two sets and not of every set.
- `try -f shards=N` (2 to 10) makes a `mutate` command N jobs a system, `shard-<os>-<k>`, and a job `try-<os>` that gathers their records on Linux, so `try-result RUN` reads a run shared out as it reads one that is not.
- A `mutate` command's checkout now has the whole history, so `--changed REF` runs on a runner; `try --dispatch` sends REF as the commit it names at the dispatch, so that every share reads one diff.
- A run with nothing broken that fails for good (after its known flakes ran again, and not when it stalled) keeps its JUnit report in the run's logs; `try-result` prints those tests and their messages, from a run's own artifact or, for a run shared out, from the gathering's.
- `try-result` no longer reads a job the run skipped (an unshared run's gathering, whose name is left unexpanded).
- Every artifact of a `try` job is uploaded with `overwrite: true`, so a job run again replaces its first attempt's.

## How a missing or stopped share is told

- A share with no record (its job ended before it chose, or its record was not kept), one with no end (stopped by its time limit or a cancel), one that ended with an error, one that ran other code or chose other breaks than the rest, a record of another number of shares or of another system, two records of one share, a break run by two shares or by none, and a break run that was not chosen each fail the gathering, named.
- None is ever read as a pass: the gathering's exit status is 1 for each, and the breaks of a share that did not finish are "not run yet" in the report.

## The review

An independent reviewer read the whole diff against the item before the first push. What it found, and what was done:

- **A known flake's report read as a failure.** The report of a run with nothing broken was kept before its known flakes ran again and before its stall was judged, so a run that passed in the end left a failing report that `try-result` printed as a failure. The report is now held, and kept only when the run failed for good; tested with a flake that passes on its second run, one that fails again, a stall, and a test that fails.
- **A run shared out showed no failed tests.** `try-result` reads the `try-<os>` job, which held only the gathering's log. Each share's record artifact now carries its kept reports and the gathering keeps them; tested by where `try-result` finds them.
- **Words that differed from an unshared run's.** The gathering said "no break was chosen" where the run said why; a break that did not compile or could not be judged showed 0.0 s; the note of the breaks left to the other system was said after an error; a run whose every break is the other system's refused once a share. Each now reads as the run does, and the equivalence test covers a break of the other system's code, a run whose every break is that, and one that chose none.
- **Untested wiring.** `mutate`'s own refusals of `--shard` and `--gather`, and the share step of its run (now `take_share`), had no test; they have.
- **Gathering checks with no test.** Two records of one share, records of two systems, a break run twice, one run and not chosen, and shares of which some read the diff and some could not: each has a test and a break.
- **The workflow test held substrings.** It now holds each system's list of gatherings to the condition that gives it, the gathering's condition and the whole-history checkout exactly, and that the gathering's download names no other run, token or repository.
- **A break that broke nothing its rule named,** the order of the gathered lines: it now reverses the order.
- **A run of a failed job again** could not upload its artifacts under the first attempt's names: `overwrite: true`.
- **`origin/main` at dispatch** is no ref GitHub knows: `try`'s usage says to name the branch as GitHub knows it.
- **A stale `shard.json.partial`** is removed with the record when a share starts.

## The second review, of the fixes

Found when the step paused; the two break lists that named a test that could not fail were corrected at once, and the rest are the first work when it resumes:

- **To fix:** a known flake's second run is a run with nothing broken too, and forgets the first run's held report, so when that second run ends with no verdict the run fails with no report kept. The second run should leave the held report alone.
- **To test:** the time kept for a break that does not compile or could not be judged (the equivalence test compares lines without their times); the workflow's paths for the shares' reports and `overwrite: true`; the real runner's holding and keeping of a report, which only the pretend runner's count covers.
- **To weigh:** after "Re-run all jobs", a share that fails before it chooses uploads nothing, and the gathering reads the first attempt's record. Uploading an empty record first, or the attempt's number in the record, would tell them apart.

## Measured

Dispatched as the step paused, on Linux: `mutate step-12-fixes step-13a` unshared (run 47393426959) and with `shards=5` (run 47393433093). The verdicts break by break, the exit statuses, what `try-result` reads of each, and the wall times are compared here when the step resumes.

## Breaks

`mutations/tooling-13.breaks`, run with `cargo xtask mutate tooling-13`.
