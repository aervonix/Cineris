//! Developer commands for the Cineris repository.
//!
//! `cargo xtask <command>`, or `./x <command>` from a shell. The commands are
//! listed in [`USAGE`]. CI runs these same commands, so what passes here
//! passes there.

#![allow(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a command-line tool for developers; its output is its interface"
)]
#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "a synchronous tool: it reads files and runs commands, and has no async runtime"
)]

use std::process::ExitCode;

mod ab;
mod alias;
mod api_diff;
mod apply;
mod branch;
mod cache;
#[cfg(test)]
mod checkout_dates;
mod checks;
mod ci_log;
mod ci_verdict;
mod clippy;
mod combine;
mod compare;
mod corpus;
mod decide;
mod decision;
mod dependents;
mod final_rule;
mod final_run;
mod flaky;
mod git_read;
mod job_ab;
mod junit;
mod known;
mod last_good;
mod like_runner;
mod load;
mod measured;
mod mutate;
mod nonblocking;
mod outside;
mod outstanding;
mod owner_guard;
mod pattern;
mod perf;
mod perf_ab;
mod rebase;
mod records;
mod regen;
mod rename;
mod replace;
mod rules;
mod runs;
mod schema;
mod scratch_test;
mod screens;
mod shipped;
mod size_stack;
mod size_symbols;
mod skips;
mod stall;
mod starts;
mod startup;
mod steps;
mod stress;
mod tiers;
mod try_result;
mod try_run;
mod workspace;

/// The test kit, under a name that does not change with the project's: the
/// rename's tests keep their text through the rename (`rename.rs`, `KEPT`),
/// so they cannot name the crate.
#[cfg(test)]
use cineris_testkit as testkit;

/// Failures are messages for the person at the terminal.
type Result<T> = std::result::Result<T, String>;

const USAGE: &str = "\
Developer commands for the Cineris repository.

Usage: cargo xtask [--root DIR] <command> [arguments]   (or: ./x <command> [arguments])

Every command works on the checkout the current directory is in (the
nearest folder above it with the workspace's Cargo.toml and xtask/), or on
the one --root DIR names; never on the checkout xtask happened to be built
in, which differs when checkouts share a target folder.

Checks and tests
  check [STEP...]   Static checks (tier 0): fmt, rules, breaks, generated, clippy,
                    no-scripts (the binary without the script engine), no-mcp
                    (the binary without the MCP client), deny.
                    With step names, only those steps.
  clippy -p CRATE... [-- CLIPPY ARGS]
                    The crates' lints as `check` lints the workspace: with
                    the features the workspace's build turns on for what
                    they reach (a plain `cargo clippy -p` builds fewer, and
                    code used only under another member's feature is dead).
  test [ARGS...]    All tests, with nextest. Arguments go to `cargo nextest run`,
                    for example: test --profile fast     (tiers 1 and 2 only)
                                 test -p cineris-agent    (one crate, and only it)
                    --dependents -p CRATE: the crate's tests and those of
                    every workspace crate that depends on it, directly or
                    not. Run it after a change of behaviour.
  ci [lint|test]    Exactly what the blocking CI jobs run. No argument: both.
  ci --tiers [-p CRATE]... [--top N]
                    Build and run the tests as CI does (third-party crates not
                    optimised) and report each tier's time against its budget
                    and its slowest tests. With --from JUNIT.XML [--os
                    linux|windows], report on a run that was already made:
                    the report a CI job uploads, for example.
  ci --tiers --compare NEW [--against OLD] [--os linux|windows|both] [--top N]
                    Two runs' tiers side by side, each above its own start
                    cost: by tier, by crate, and the tests that moved most.
                    NEW and OLD are JUnit reports, run ids of the `ci`
                    workflow or of a `try` run of `test` (read through gh), or
                    `main`, the main branch's latest successful run (OLD when
                    it is not given). --os both: each OS's comparison in turn.
  ci-times RUN [--against RUN|main] [--pr N] [--write FILE]
           [--section NAME] [--heading TEXT]
                    A run's job times and tier times, as tables for a step's
                    ci.md, read through gh; --write puts them in its section
                    `On the pull request`, or in the one --section names (its
                    own marks) or --heading adds (for an older page). A page
                    not there yet is made, with its heading.
  ci-times --ab TRY-RUN [--against REF] [--write FILE] [--section NAME]
           [--heading TEXT] [--top N]
                    A try A/B run's tiers on both sides, for each OS's section
                    `<OS>, both trees on one runner`, and the PR's CI section,
                    then each tier's crates and tests that moved, by OS.
  try-result RUN [--os linux|windows|linux-22.04] [--top N] [--tail N]
             [--queued-warn MIN] [--no-known]
                    What a try run found, in one step: for each OS, the A/B's
                    tables (each side's wall time by round among them) or the
                    tiers or the stress summary, every failed test with its
                    message, and for a job that failed with no report the end
                    of its log. Fails when the run did. A run not finished
                    that has sat queued with no jobs past MIN minutes (10;
                    --queued-limit is the same) is named as one.
  ci-log RUN|JOB [--job NAME] [--all] [--grep RE] [--context N] [--tail N]
         [--no-known]
                    A CI job's log through gh, escape codes taken out, for any
                    workflow (the nightly's too): a run's failed jobs, the jobs
                    named, or all; or one job by its id. --grep prints the
                    matching lines with their neighbours.
  cache prune [--delete] [--ref REF]
                    The main branch's GitHub Actions caches no run will read
                    again, through gh: listed, and deleted with --delete.
  rules             The repo-rule checks alone: no home-directory paths, the
                    crate dependency rules, docs/dependencies.md, workflows,
                    links and the layout of the step records.
  links             The part of `rules` that is about the docs: every link
                    inside the repository leads to a file and a heading that
                    are there, and docs/steps/ and docs/outstanding/ hold
                    what they should. It asks cargo nothing.
  owner-guard --base REV --head REV
                    Fail when the change adds one of the owner's personal
                    details: the terms of OWNER_TERMS, which CI fills from a
                    secret. Without terms it passes with a warning.
  owner-guard --pre-push REMOTE [URL] | --unpushed [REMOTE]
                    The same check before a push, of each commit it sends,
                    with the terms from ~/.config/cineris-dev/owner-terms
                    or CINERIS_OWNER_TERMS_FILE: the git hook in
                    xtask/hooks/pre-push runs the first.

Showing that the tests bite
  stress -p CRATE... [--count N] [--first-seed S] [--load N] [--cores K] [ARGS...]
                    Run the crates' tests N times over (100 when not given),
                    each time under the next seed, and report the tests that
                    fail on some, with the seed that brings each failure back.
                    --cores K pins the run to K cores, beside --load N busy
                    loops, to make a race show.
  mutate [BREAK...] Break the code on purpose, one break of mutations/*.breaks
                    at a time, on a copy of the tree, and report which tests
                    fail. --check only checks that every break still applies
                    (`check` runs that), and that each `caught-by` names a
                    test that exists where a fresh list of tests is kept;
                    --check --tests builds that list, --check --fix-in
                    [--write] offers the new `in:` of code that moved.
                    `mutate --help` has the rest.

On the runners, without a pull request (the `try` workflow runs this)
  try --command 'COMMAND [ARGS]' [--profile ci|release|dist] [--count N]
      [--load N] [--cores K] [--filter 'EXPR; EXPR'] [--against REF] [--label NAME]
      [--commit SHA] [--dry-run]
                    One of test, stress, startup, perf, ci or mutate, as the
                    workflow's inputs ask: `try --help` has the rules. `perf
                    -p CRATE` is the crate's ignored perf_ tests in a release
                    build; `--dependents` is resolved to the crates it adds.
                    --dry-run prints the command the job would run and fails
                    as the job would, building nothing. --dispatch BRANCH
                    starts the run, --against REF resolved to its commit
                    first, and names a run on BRANCH that has sat queued with
                    no jobs past --queued-warn MIN (10).
  try --scratch CRATE FILE [--ignored] [--profile release|dist] [--against REF]
      [--count N] [--os OS] (--dry-run|--dispatch BRANCH)
                    A throwaway test file run on a runner, its text sent in the
                    workflow's `scratch` input (32,000 characters at most);
                    with --against, its ignored tests of both trees compared.
  try --final [--against REF] [--count N] [--commit SHA]
      [--dry-run|--dispatch BRANCH [--full|--reuse RUN]]
                    The checks before a pull request, as one run of four
                    jobs: the Windows A/B against REF (main) in two halves,
                    the tests on Linux 22.04, and the binary's size against
                    main's. It leaves out what the diff cannot affect.
                    `try-result RUN` reads them together.
  ab --base DIR [--label NAME] [--count N] [--keep-going] [-p CRATE]...
     [-- NEXTEST ARGS]
                    This tree's tests and those of the tree at DIR, each built
                    once, run in turn N rounds on this machine, and compared
                    by each test's median: a change's cost apart from the
                    runner's speed, and each side's wall time by round (kept
                    in target/ab/wall-times.json). --keep-going records a
                    round with a failing test and carries on.
  ab --job --base DIR [--count N] [--minutes M] [--setup-base FILE]
     [--setup-head FILE] [--keep-build] [-p CRATE]... [-- NEXTEST ARGS]
                    The whole job two ways, N rounds (3) in turn: each side's
                    build removed, its setup script run, its tests built and
                    run, each phase timed, and each phase's median on both
                    sides. A failed round is recorded and the run goes on;
                    kept in target/ab/job-ab.json. `try` runs it for
                    `test --job` with --against.

  perf-ab --base DIR [--label NAME] [--count N] [--cargo-profile release|dist]
          -p CRATE... [NAME]... | -p CRATE --scratch FILE
                    The crates' ignored perf_ tests of this tree and of the tree
                    at DIR, each built once, run in turn N rounds on this
                    machine, and the measurements they print (`perf: NAME VALUE
                    UNIT`) compared: each side's median and range, and the
                    difference. `try` runs it for `perf -p CRATE` with
                    --against. --scratch FILE compares FILE's ignored tests,
                    in a copy of each tree.

Reviews
  scratch-test CRATE FILE [--cargo-profile P] [--ignored|--include-ignored]
               [--no-capture] [-- NEXTEST ARGS]
                    Run the tests of one throwaway file as a module of CRATE's
                    integration tests, in a copy of the tree under
                    target/scratch-test/: nothing to register, nothing left
                    in the worktree. --cargo-profile release builds it
                    optimised; --ignored runs its ignored tests (a
                    measurement) alone, one at a time, with their output.
  api-diff [--against REF] [-p CRATE]... [--format text|markdown]
                    The public items added, removed and changed between REF
                    (main when not given) and the working tree, by crate, each
                    with its signature before and after: read from rustdoc's
                    JSON, in build directories of their own under
                    target/api-diff/. For a fix session's list of changed
                    signatures.

Before a push
  combine PR...     Put this branch on top of the open pull requests named, in
                    order, in a scratch worktree under the build directory,
                    and run `cargo xtask ci` there. This worktree and branch
                    are not touched. `combine --help` has the rest.
  branch commit-records --branch BRANCH --message MESSAGE [--replace] FILE...
                    Commit records (docs/steps/**/*.md, docs/outstanding/*.md,
                    mutations/*.breaks), as the working tree has them, to a
                    branch no worktree is using, each built on the branch's
                    copy (--replace to put it in place all the same), in an
                    index of its own: the working tree and the branch checked
                    out are not touched. Pushes nothing.
  branch fold COMMIT [--last] [--base REF]
  branch to-end COMMIT [--base REF]
                    Fold the staged changes (or the last commit) into an
                    earlier commit of the current branch, or move a commit to
                    its tip: the current branch alone, from COMMIT on, made
                    without touching the working tree, its old tip kept as
                    refs/xtask-backup/BRANCH/TIME. `branch --help` has the rest.
  rebase [--onto REF] [--no-fetch] [--no-regen] | --continue | --abort
                    Fetch, then rebase the current branch onto REF
                    (origin/main), settling each conflict that has a
                    mechanical answer: a generated file takes the side
                    rebased onto and is written again at the end (regen);
                    the open items' index too (outstanding); both sides'
                    additions at one place in a .rs or .md file are both
                    kept, when every line of both survives and the result
                    checks (rustfmt and balanced brackets; a table's row
                    shape). Anything else stops the rebase, named, for a
                    person; --continue goes on after. `rebase --help` has the
                    rest.
  git changed [--against REF]
  git commits PATH... [--since REF] [--max N]
  git added --grep RE [--against REF] [PATH...]
                    Questions for git in one command, each read alike on
                    every system: the files that differ from where HEAD left
                    REF (origin/main), committed or not, new ones included;
                    the commits that touched a path; the lines added since
                    REF that match RE, as PATH:LINE: TEXT.

Not blocking (the `main` and `nightly` workflows run these)
  size [--check] [--target TRIPLE] [--against-main] [--profile release|dist]
       [--breakdown [--top N]] [--at COMMIT]
                    Build the `dist` profile, with the build machine's folders
                    taken out of its paths, and report the binary's size and
                    the number of crates in it. It fails when the binary holds
                    a path under a home folder; --check fails over the budget
                    too. --against-main also reports the difference from the
                    size the `main` workflow last recorded (through gh).
                    --profile release builds the thin-LTO profile (no budget,
                    no main to compare with). --breakdown adds the bytes by
                    crate, from the symbols of a second, unstripped build
                    (Linux targets, needs nm). --at COMMIT builds that
                    commit's tree, read from the repository's history. The
                    budgets are of the musl build on Linux: pass --target
                    x86_64-unknown-linux-musl.
  home-paths FILE...
                    Fail when a built file holds a path under a home folder
                    (/home/…, /Users/…, C:\\Users\\…) or under cargo's home.
  startup BINARY|--profile PROFILE [--runs N] [--budget desktop|linux|windows]
          [--check]
                    Time `--version` under both names, and a headless run to
                    its request, against the start-up budgets. With
                    --profile, build `cineris` in that profile first.
  startup --profile PROFILE --base DIR [--label NAME] [--rounds N] [--runs N]
                    The same rows of two trees on one machine: both built in
                    the profile, measured in turn for N rounds (5; 2 to 20),
                    each row's median per side and the change.
  perf [--runs N] [--seconds N] [--json PATH]
                    Measure the terminal layer's demo, optimised, in a
                    pseudo-terminal: start to first frame, key to frame idle
                    and while streaming, frame cost, frame intervals and bytes
                    per frame, against the TUI's budgets.
  tui-screens [--write]
                    Draw the reference screens of the TUI's look again with
                    the real views and compare every cell (a tier-2 test);
                    print each screen's rows compared and not built yet.
                    --write rewrites the rows that differ, from the views,
                    and lists every cell changed.
  unused            Look for dependencies that no code uses (cargo-machete).
  partial-landlock  The sandbox's tests on a kernel whose Landlock is older
                    than 6, failing unless the run showed that partial case.
                    `try` runs it, and advisories and unused, as named jobs.
  advisories        Check the lockfiles of the code the repository builds
                    (the workspace's, `fuzz/`'s, `interop/`'s) against the
                    advisory database.
  git-tests-on-windows
                    The git-heavy tests of tools run locally or on Linux CI,
                    which the blocking job runs on Linux alone, by name:
                    failing unless each ran and passed (the nightly, on
                    Windows).
  prompt-tests-on-windows
                    The system tests of the approvals' password prompts that
                    the blocking job runs on Linux alone, by name, in nextest
                    as that job runs them: failing unless the report says
                    each ran and passed (the nightly, on Windows).
  fuzz [--seconds N] [TARGET...]
                    Fuzz the decoders, each target for N seconds
                    (60 when not given). Needs a nightly toolchain and
                    cargo-fuzz.
  interop [-- TEST ARGS]
                    The MCP client against rmcp's server, both eras: the
                    tests of interop/, a package outside the workspace,
                    built from its own lockfile. What follows -- goes to
                    the tests (-- --ignored runs the known findings).

By hand only, against a real provider (never in CI)
  live [PROVIDER]   The live smoke test, against anthropic (when no provider
                    is named), openrouter, deepseek or venice. For anthropic
                    and deepseek, then one headless run of the real binary.
  live --headless [PROVIDER] [--test NAME]... [--dry-run]
                    Every headless run of the real binary against the provider
                    (anthropic when none is named, or deepseek): cineris-cli's
                    tests/system/live.rs, under cargo test, with no time limit.
                    --test runs the one named (its name, or the end of it:
                    compaction); --dry-run prints what would run and sends,
                    builds and reads nothing.
  live --spent [--since YYYY-MM-DD]
                    Total the spend ledger: every live call's provider, model,
                    tokens and cost, kept outside the repository.
  record [--provider PROVIDER] [--dry-run] [SCENARIO...]
                    Record provider fixtures, scrubbed. No name: all of them.
                    --dry-run prints the first request and sends nothing.
  record --toolbox [--provider PROVIDER]
                    Keep the tools the binary sends each provider, and record
                    each one's toolbox fixture: the provider named, or every
                    provider whose key file is named.
                    Both need CINERIS_LIVE_<PROVIDER>_KEY_FILE set to the path
                    of a file that holds that provider's API key. The key is
                    never given on a command line.

Working on the code
  fmt               Format the workspace.
  decide [--level L] [--rule RULE]... [--untrusted] [--] COMMAND...
                    What the permission engine decides of a shell command,
                    with its reasons. `decide --help` has the rest.
  replace FILE --from CODE --to CODE [--in ITEM] [--occurrence N] [--dry-run]
                    Replace Rust code found by its tokens, so the match holds
                    however rustfmt laid it out. It must be there once.
                    --from-file and --to-file read the code from files.
                    --text: exact text, for Markdown and other files.
                    --script FILE: many edits across many files, all or none.
                    When xtask does not build, `./x replace …` runs the last
                    binary that worked, from target/xtask-last-good/ (it says
                    how old it is, and offers only `replace` and `links`).
  apply SCRIPT [--dry-run] [--keep]
                    A script's changes (replace's edits, whole files written
                    or deleted) and the checks to run on them, in one
                    command: all or none, and every file put back when
                    a check fails. `apply --help` has the format.
  rename apply [--regen] | --check | --kept | branch BASE..TIP [--to NAME]
                    The names before decision 0038 turned into Cineris's: the
                    working tree (contents, then paths; a second run changes
                    nothing), a check for any left outside the kept lines
                    (`rules` runs it), or each commit of a branch made before
                    the rename made again in the new names, to rebase onto the
                    renamed main. `rename --help` has the rest.
  decision new \"TITLE\" [--status TEXT] [--dry-run]
                    The next numbered decision record, from the template, and
                    its row in docs/decisions/README.md.
  schema [--check]  Regenerate the protocol's JSON Schema and TypeScript
                    declarations in docs/protocol/. --check only compares.
  gen               Regenerate every checked-in generated file: what `schema`
                    writes, and the configuration schema and reference in
                    docs/configuration/.
  regen [--list] [GENERATOR...]
                    Rebuild everything that can be rebuilt from the tree, with
                    no network and no key: what `gen` writes, every snapshot
                    (CINERIS_UPDATE_SNAPSHOTS) and the reference screens
                    (tui-screens --write). For after a rebase that met changes
                    to a generated file: settle the sources, take either side
                    of the file, run this. Ends by listing what differs from
                    HEAD and checking `links`. --list names what it writes and
                    what it leaves to other commands, and why.
  outstanding [--check]
                    Write the index of docs/outstanding/README.md from the
                    items' files (each item's first line, `- Area:` and
                    `- Owner:`). Run it after adding, settling or changing an
                    item, and after a rebase. --check only compares.
  alias [--release] Build `cineris` and put its alias `cin` beside it.
  corpus fetch|check|path|pin [--update]
                    The pinned corpus of about 20,000 `.rs` files of real
                    code that perf_ tests measure, kept outside the repository
                    (~/.cache/cineris-dev/corpus): fetch makes it when it
                    is not there whole, check and path verify it against
                    corpus/PIN, pin makes a new one. `corpus` alone has the
                    rest.

Not built yet
  dist              Package release binaries (step 34).
";

fn main() -> ExitCode {
    main_of(std::env::args().skip(1).collect())
}

/// What `main` does with its arguments: a test runs it as the binary would
/// (`workspace::tests::as_xtask`).
fn main_of(mut arguments: Vec<String>) -> ExitCode {
    // The repository to work on, before anything asks for it.
    if let Err(message) = choose_root(&mut arguments) {
        eprintln!("xtask: {message}");
        return ExitCode::FAILURE;
    }
    let mut arguments = arguments.into_iter();
    let command = arguments.next();
    let rest: Vec<String> = arguments.collect();

    // The copy of xtask kept for when it does not build (`last_good`) says
    // that it is one, and offers only some commands.
    let copy = std::env::current_exe()
        .ok()
        .filter(|exe| last_good::is_the_copy(exe));
    if let Some(exe) = &copy
        && let Err(message) = last_good::announce(&workspace::root(), exe, command.as_deref())
    {
        eprintln!("xtask: {message}");
        return ExitCode::FAILURE;
    }

    let outcome = match command.as_deref() {
        None | Some("help" | "--help" | "-h") => {
            print!("{USAGE}");
            Ok(())
        }
        // Its exit code says more than pass or fail.
        Some("mutate") => return mutate::main(&rest),
        // It runs `mutate` too, and passes that one's exit code on.
        Some("try") => return try_run::main(&rest),
        Some(command) => run(command, &rest),
    };

    // A binary that has just run a command to its end is a good one.
    if outcome.is_ok() && copy.is_none() {
        last_good::keep_after_success();
    }

    match outcome {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("xtask: {message}");
            ExitCode::FAILURE
        }
    }
}

/// Takes `--root DIR` off the front of the arguments and chooses the
/// repository from it or from the current directory (`workspace::root`).
fn choose_root(arguments: &mut Vec<String>) -> Result<()> {
    let given = workspace::take_root_option(arguments)?;
    let here = std::env::current_dir()
        .map_err(|error| format!("could not read the current directory: {error}"))?;
    if let Some(note) = workspace::choose_root(given.as_deref(), &here, &workspace::built_in())? {
        eprintln!("{note}");
    }
    Ok(())
}

/// Runs one command. `try` comes back here with the command it chose.
fn run(command: &str, rest: &[String]) -> Result<()> {
    match command {
        "check" => checks::check(rest),
        "clippy" => clippy::run(rest),
        "test" => checks::test(rest),
        "ci" => checks::ci(rest),
        "ci-times" => runs::ci_times(rest),
        "ci-log" => ci_log::run(rest),
        "cache" => cache::run(rest),
        "replace" => replace::run(rest),
        "rename" => rename::run(rest),
        "apply" => apply::run(rest),
        "rules" => checks::rules(),
        "links" => checks::links(),
        "fmt" => checks::fmt(),
        "decide" => decide::run(rest),
        "decision" => decision::run(rest),
        "gen" => generate(),
        "regen" => regen::run(rest),
        "outstanding" => outstanding::run(rest),
        "schema" => schema::run(rest),
        "size" => nonblocking::size(rest),
        "home-paths" => shipped::home_paths_command(rest),
        "startup" => startup::run(rest),
        "unused" => nonblocking::unused(),
        "partial-landlock" => nonblocking::partial_landlock(),
        "advisories" => nonblocking::advisories(),
        "git-tests-on-windows" => nonblocking::git_tests_on_windows(),
        "prompt-tests-on-windows" => nonblocking::prompt_tests_on_windows(),
        "alias" => alias::run(rest),
        "corpus" => corpus::run(rest),
        "stress" => stress::run(rest),
        "try-result" => try_result::run(rest),
        "ab" => ab::run(rest),
        "api-diff" => api_diff::run(rest),
        "combine" => combine::run(rest),
        "branch" => branch::run(rest),
        "rebase" => rebase::run(rest),
        "git" => git_read::run(rest),
        "scratch-test" => scratch_test::run(rest),
        "owner-guard" => owner_guard::run(rest),
        "fuzz" => outside::fuzz(rest),
        "interop" => outside::interop(rest),
        "live" => outside::live(rest),
        "record" => outside::record(rest),
        "perf" => perf::run(rest),
        "perf-ab" => perf_ab::run(rest),
        "tui-screens" => screens::run(rest),
        "dist" => not_built("dist", 34),
        other => Err(format!("unknown command `{other}`\n\n{USAGE}")),
    }
}

/// `cargo xtask gen`: every checked-in generated file.
///
/// The protocol's files are generated here, from the protocol crate. The
/// configuration's are generated by the test in `cineris-config` that checks
/// them, run in its writing mode, so that this crate does not have to build
/// the configuration crate and its TOML parser before every CI job.
fn generate() -> Result<()> {
    schema::write()?;
    generate_configuration()
}

/// The configuration's schema and reference, written by the test of
/// `cineris-config` that checks them.
fn generate_configuration() -> Result<()> {
    steps::cargo_with(
        &[
            "test",
            "--locked",
            "-p",
            "cineris-config",
            "--test",
            "it",
            "--",
            "generated::",
            "--nocapture",
        ],
        &[("CINERIS_UPDATE_GENERATED", "1")],
    )
}

fn not_built(command: &str, step: u32) -> Result<()> {
    Err(format!(
        "`{command}` is not built yet. It arrives with step {step} of docs/build-plan.md."
    ))
}
