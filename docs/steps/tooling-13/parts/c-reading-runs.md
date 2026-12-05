# The thirteenth tooling step, part C: reading runs without a local machine

Item 3 of the step. One sentence a line.

## What was built

- `ci-times --ab RUN` reads the A/B of a `try --final` run: it looks for A/B reports in `try-windows`, `try-linux` and `try-linux-22.04`, in that order, passes over a job that holds none (a final run's tests and size jobs) with a line that says so, and is refused only when no job of the run holds one; a plain A/B run reads as it did.
- Below each system's tier table, `ci-times --ab` prints the rounds as pairs, and `--write` writes them into that system's section: one table of the tiers and one of each tier's crates, each round's base and head side by side, above the one start both sides are held to, then the median of the rounds' differences (head − base) and each side's median of its rounds.
- The median of the paired differences is the figure to read: a round is one runner measuring both sides, so a slow round of one side (a base round 1 of 127.7 s against 113 s, in run 47496136232) moves a median of each side's tests and not the paired one (+0.0 s in place of +0.6 s for that tier).
- The crates the diff touches come first, under their own heading, then the rest; rows of the rest under 0.05 s in every round on both sides are left out and counted.
- The touched crates are found with no `.git`: the base is the commit the A/B job checked out into `ab-base`, read from the job's log; the head is the run's commit, or the commit the run was given; the changed files are GitHub's comparison of the two (`compare/BASE...HEAD`, a rename counted under both paths); a file belongs to the deepest workspace package whose folder holds it.
- When any of that cannot be read, all the crates are in one table and the reason is said; a head not built on the base, files outside every crate, and a comparison GitHub cut at 300 files are each said under the table.
- `ci-times --sizes PR… [--write FILE]` takes each pull request's head commit, its newest `ci` run, and that run's `pr-size-linux` and `pr-size-windows` jobs, reads their logs, and prints one table: the pull request and run, the system, the binary's size, its change against main (with main's run) and the budget, a size over the budget marked.
- Where there is no size it says why: "not built: the binary did not change" (the job skipped its build), "not run yet" (the job queued or running, or no such job yet, or no run for the head), "skipped: a job it needs did not pass"; what `size` said about main's record (main not read, a record not of the pull request's base) is listed under the table.
- `ci-log RUN` with no job named, on a run none of whose jobs failed, reads every job that ran (not one skipped or still running), after a line that says no job failed, so `--grep` works on a successful run as on a failed one; before, it was refused and asked for `--job` or `--all`.
- `try-result RUN --output TEST` prints, for each job, what each test whose name contains `TEST` printed, its standard output and standard error, whole, from every report the job kept (a report keeps a test's output when it, or a try of it, failed) (the tests', a stress run's, the performance tests', each A/B round's, a `mutate` run's kept baselines), at most ten a job, and says when a report kept none or no report holds the name.

## Measured

- **A final run's A/B, read** (run 47496136232): the two jobs passed over are named, then the tier table, the pair tables and "Crates the diff touches (`8bac0cd...4604788`, 101 file(s) changed)", with `cineris-core`'s integration tests at +2.9 s; before, `ci-times` refused the run, and a final run's A/B was read by downloading the artifact and reading each round's report by hand.
- **A plain A/B** (run 47308368531) reads as before, with nothing passed over, and `--write` made a page and wrote its section.
- **Sizes of fourteen pull requests** (`--sizes 150` to `163`) in one command: six measured (#159's Windows binary +10,240 bytes), one not built (#161), one still running (#162), one whose size jobs were skipped after a blocking job failed (#156); before, two job logs a pull request were opened and searched for the size lines, 28 logs for these.
- **A successful `try` run's log** (47494541090): `ci-log RUN --grep Summary` prints the matching lines of its one job, after "No job of the run failed"; `try-result RUN --output NAME` prints the test it names, and that its report kept no output for it.

## The review

An independent reviewer read the whole diff before the first push, and showed each finding with a test that failed. What it found, and what was done:

- **A size job that failed before its build read as "not built: the binary did not change":** a failed toolchain install skips the build step as a pull request that changes nothing does. Only a job that passed with its build skipped is "not built" now; one that failed or was cancelled says how it ended, tested with both.
- **A size job that printed its size and then failed read as a plain row:** `size --check` prints the size and then fails on what it finds in the binary (a home folder's path, a test hook). The row now says how the job ended, tested.
- **The docs said `--output` shows a passing test's output from a `test` run's report:** no profile of this repository sets nextest's `store-success-output`, so a report keeps the output of a test that failed and no other. The usage, the docs and the hint printed for a test with none kept now say so, and point to `-f capture=no` and `ci-log RUN --grep` for a passing test's output.
- **A test that passed on its retry showed its failed try's output as its own:** a retried case keeps each try's output inside that try's element. Each failed try's output is now shown apart and named as that try's, and the case's own as its own; the second review found that the first fix, which dropped the tries, left a pass on the retry with nothing to show, since nextest keeps no output of the passing try here. Tested with a flaky pass as nextest writes it and a rerun failure.
- **`ci-log` on a run still going said "no job of the run failed"** where a job may yet fail: it now says none has failed so far and how many still run. The refusal of a run with no job ended no longer says "none has ended" of jobs that were skipped.
- **Seen and left as it is:** the pair tables hold every round to the one start both sides share, where the table of rounds holds each round to its own, so a round of about 4,000 unit tests can read some seconds apart in the two (26.4 s and 22.5 s); the pair table's heading says which start it uses.
