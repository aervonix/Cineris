# The thirteenth tooling step, part E: a scratch test on the runners

Item 5 of the step. One sentence a line.

## What was built

- `cargo xtask try --scratch CRATE FILE` is the command `scratch-test CRATE FILE`, and `--command "scratch-test CRATE FILE [--ignored|--include-ignored] [--no-capture]"` says the same; `--ignored` as a flag of `try` goes only with `--scratch`.
- A dry run and a dispatch read FILE locally, and refuse one that is empty or over 32,000 characters, naming its size and the limit: GitHub takes 65,535 characters of a dispatch's inputs in all, and Windows a variable of 32,767.
- The file is sent as `NAME.rs`, NAME made of its file's name as `scratch-test` makes a module's, and refused unless it is of `a-z`, `0-9` and `_` and starts with a letter.
- Its text goes, unencoded, in a new input of the `try` workflow, `scratch`, which reaches both run steps as the variable `TRY_SCRATCH`, through `env:` and never a script; the dry run says `NAME.rs, N characters, goes in the scratch input`, and the dispatch prints the input's size, not its text.
- In the job, `try` checks NAME again from the command, reads `TRY_SCRATCH`, refuses it empty (saying how a dispatch by hand gives it, and that an older commit's `try` does not know it), and writes it to `$RUNNER_TEMP/scratch/NAME.rs` and nowhere else.
- Without `against`, the job runs `scratch-test CRATE <that file> …`, with the `profile` input `release` or `dist` as `--cargo-profile`.
- With `against`, the file must be run with `--ignored`, and the job runs `perf-ab --base ../ab-base --label REF --cargo-profile P [--count N] -p CRATE --scratch <that file>`; `try-result` reads its record as it reads any performance A/B.
- `perf-ab --scratch FILE -p CRATE` (one crate, no names) syncs a copy of each tree under that tree's `target/perf-ab-scratch/tree`, with its build beside it, puts the file in each with `scratch-test`'s own code, builds both and runs the file's ignored tests in turn, and makes each copy like its tree again afterwards, pass or fail.
- A run of a scratch file's ignored tests fetches the corpus of real code first, and the workflow's corpus step runs for `scratch-test` as it does for `perf`.
- A dry run and a dispatch refuse a scratch test's crate that is not the workspace's.
- `cargo xtask rules` holds any workflow that declares a `scratch` input, or may read it in any form, to an allow-list: `workflow_dispatch` its only trigger; no expression naming a secret, no `secrets:` key, no called workflow; the token only in `try.yml`'s one expression for a `size` command, word for word; `persist-credentials: false` on every checkout; each expression on one line; no escape in a double-quoted value outside a script; and no permission that writes, in any job.

## Measured

- **A dry run** (`try --dry-run --os linux --scratch cineris-base FILE`, a file of 158 characters): 0.07 s on the reference machine, building nothing; with `--ignored --against main`, the same, and the command is `perf-ab … --scratch $RUNNER_TEMP/scratch/NAME.rs`.
- **What it spares:** a commit, a push and its removal for each throwaway test run on a runner; the run itself costs what `scratch-test` costs there, after the job's set-up.
- **On the runners** (2026-12-05, at 84fe7d6f; a file of 671 characters with a test that checks `ü😀` came through whole, and an ignored `perf_` test):
  - `try --scratch cineris-index FILE`, run 47513224058: both jobs passed, Linux and Windows, in 2 min 6 s in all, the job's set-up and a build of the crate's tests included. The test ran beside the crate's tests (`cineris-index::it scratch_runner_probe::…`), and the text came through Windows' variable whole.
  - `try --scratch cineris-index FILE --ignored --profile release --against main --count 3 --os linux`, run 47513237243: 1 min 44 s; `try-result` printed the A/B's table for `scratch.sum` (main 0.247 ms, this tree 0.246 ms, within noise), as it does for `perf -p`.
  - Neither needed a commit, a push or a branch for the file.

## The review

An independent reviewer read the whole diff, in two rounds. Every finding is fixed with a test and a break under `# Part E` in `mutations/tooling-13.breaks`, and every break is caught.

**Round 1:**
1. The rule read the token's expression by a substring: `!startsWith(inputs.command, 'size') && github.token`, `startsWith(…, 'size') || github.token`, `github['token']`, `GITHUB.TOKEN` and `toJSON(github)` all passed it. Now the token's one expression is fixed word for word, and indexing `github`, or handing over `github`, `env` or `steps` whole, is held to it.
2. A secret in another form passed: `toJSON(secrets)`, `secrets['K']`, upper case, and one in a quoted value after a ` #`, which the rule took for a comment. Now any expression naming `secrets`, in any case, is refused, and nothing is cut as a comment.
3. A workflow that read the input in another form (`inputs.SCRATCH`, `inputs[ 'scratch' ]`, `toJSON(inputs)`) was not held to the rule at all. Now one that declares the input, names it in an expression in any case, indexes `inputs` or hands over the inputs or the event whole is held to it.
4. The rule refused pull-request triggers, but not `workflow_call`, through which a pull request's workflow could pass a scratch text. Now `workflow_dispatch` must be the only trigger.
5. The limit counted Unicode scalar values; Windows counts a variable in UTF-16 units. It counts those now.
6. `--include-ignored` runs the file's ignored tests but didn't fetch the corpus. It does now.
7. A name Windows keeps for a device (`nul`, `con`, `com1`) was taken. It is refused now.
8. Any `name: write` line, an input's description included, was read as a permission. Writes are now read with the permissions' own block rule.

**Round 2:**
1. YAML reads a double-quoted value's escapes before GitHub reads its expression, so `"${{ secr\x65ts.K }}"`, `"${{ github.tok\x65n }}"` and `"${{ inputs.scr\x61tch }}"` (which switched the rule off) passed. Now such a value outside a script is refused, and holds the workflow to the rule.
2. `secrets: inherit` on a job that calls another workflow passed, and the called workflow, started by `workflow_call`, is not held to the rule. Now a `secrets:` key and a call of a `.github/workflows/` file are refused.
3. A filter (`join(github.*, ',')`, `join(inputs.*, '')`) handed over the token or the input unnamed, and a declared `scratch:` key with a comment or quotes was not seen. Now any `.*`, any context handed over whole (`github`, `inputs`, `env`, `steps`, the event and its inputs) and any `toJSON` is held, and the key is read with its quotes and comment taken off.
4. A checkout without `persist-credentials: false` keeps the token where the code it runs reads it. Now each `actions/checkout` must say it.
5. A whole-line comment was read as code, so a comment naming secrets or the token in `try.yml` was refused. Now a comment outside a script is left out; a script's lines are still read whole, since GitHub puts an expression's value in a script's comment too.
6. One check had no break; now every check has its own break, caught by a case that only it refuses.

**Found by CI on Windows:** the local check of the command's words refused a scratch file's own path, whose backslashes a Windows path always has, though the path is read and never passed on. Now the path is exempt where it is read (a dry run or a dispatch) and still refused in the job. The test uses a folder with a space and a non-ASCII letter, so Linux catches the break too.
