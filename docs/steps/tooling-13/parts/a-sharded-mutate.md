# The thirteenth tooling step, part A: a `mutate` run shared out among runners

Item 1 of the step. One sentence a line.

## What was built

- `cargo xtask mutate … --shard K/N` runs the K-th of N shares of the breaks a run chooses, with its own run of the tests with nothing broken, and writes a record of what it chose and how it ended (`target/mutate/shard.json`), in `xtask/src/mutate/shard.rs`.
- `cargo xtask mutate --gather DIR --shards N` reads the N records and prints what one run of all the breaks prints (a line for each break in the lists' order, the report, the note of the breaks left to the other system) and ends with that run's exit status.
- A share's part: the breaks this system runs, grouped by the set of crates whose tests they run, dealt to the N shares in turn, so that each share has its even part of every set's breaks and its time is near the others' (below, "Measured", for why it is dealt and not cut).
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

- **Two breaks named a test that could not fail** (`baseline-report-never-kept`, `share-told-another-choice`): their lists now name the tests that do.
- **A known flake's second run forgot the first run's held report,** so a set that failed for good after that second run ended with no verdict kept no report. Only the whole run with nothing broken now holds one (`holds_report`); tested with the real runner's holding and keeping of a report, which the pretend runner's count alone did not cover.
- **The time kept for a break that did not compile or could not be judged** had no test, since the equivalence test compares lines without their times: it has one.
- **The workflow's paths for the shares' reports and `overwrite: true`** had no test: the workflow test holds them.
- **A share run again that failed before it chose** uploaded nothing, and the gathering read the first attempt's record. Each share's record is now marked begun right after the checkout, before anything can fail, so such a share uploads a record that did not end, which the gathering names; tested with the record as the workflow writes it.

## Measured

On hosted Linux runners, `mutate step-12-fixes step-13a`: 187 breaks of `cineris-policy`, `cineris-core` and four smaller sets.

| Run | Wall time | Breaks judged | Exit |
|---|---:|---:|---|
| Unshared, run 47393426959 | 81 min, stopped by the run step's limit of 80 | 183 of 187 | none (stopped) |
| `shards=5`, cut by count, run 47393433093 | 29 min (shares 7, 6, 19, 28 and 24 min; the gathering 1 min) | 187 of 187 | 1 |
| `shards=5`, dealt in turn, run 47491716743 | 25 min (shares 24, 24, 22, 16 and 16 min; the gathering 1 min) | 187 of 187 | 1 |
| `shards=8`, dealt in turn, run 47497531396 | 17 min (shares 12 to 16 min; one stopped at 4 min, below; the gathering 1 min) | 164 of 187 | 1 |

- **The verdicts are the same:** each of the 183 breaks the unshared run judged has the same verdict, word for word, in both shared runs, and the two shared runs agree on all 187.
- **The exit of 1 is the code's, not the tool's:** two breaks of `step-13a` are flagged (`built-in-key-variable-forgotten` NOT CAUGHT BY ITS OWN TESTS, `only-anthropics-variable-removed` NOT CAUGHT), the first with the same verdict in the unshared run, the second among the four it never reached. They are `step-13a`'s, for its own step to look at.
- **The shares were uneven:** a break of `cineris-core` took about 66 s and one of `cineris-policy` about 11 s, and a cut by count put most of `cineris-core`'s breaks in shares 4 and 5. Dealt in turn, each share taking its part of every set, the shares ran 16 to 24 minutes and the run 25, against 29: what is left between them is how a break's time varies inside a set, and the four or five sets each dealt share runs with nothing broken in place of one or two. Five shares end a list the unshared run cannot finish in its 80 minutes in 25, a third of the time or less. Eight end it in 17: each share runs fewer breaks, and its own run of the tests with nothing broken stays.
- **Eight shares run the tests with nothing broken eight times,** and a test that fails now and then has eight chances: in the run of eight, share 6's run of them failed on `cineris-tools`' `process_apart::sys_a_process_that_left_the_tree_holding_standard_error_has_its_reader_stopped` (its standard error read empty), so its 23 breaks were left "not run yet" and the gathering named it and ended with 1, as it should. `try-result` printed the test and its message from the share's kept report. The other 164 verdicts are the same, word for word, as the five shares'.

## Breaks

`mutations/tooling-13.breaks`, run with `cargo xtask mutate tooling-13`.

Run on Linux, 2026-12-05: 28 breaks, each caught by the tests its list names. A 29th, a held report the runner kept and did not let go of, survived and was deleted: the second keeping moves a file that is no longer there and fails without a word, and the next run with nothing broken lets go of it, so nothing a run says or keeps can change.
