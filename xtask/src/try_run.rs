//! `cargo xtask try`: what the `try` workflow runs on a hosted runner, for
//! a branch with no pull request (`docs/testing-and-ci.md`, "A run on the
//! runners without a pull request").
//!
//! The workflow hands over its inputs as they were typed, each as one
//! argument, and this turns them into one of a few commands. Doing it here
//! and not in the workflow's script keeps the rules in one place, on both
//! OSes, under unit tests; and a typed input is only ever split into words
//! and checked, never handed to a shell.

use std::path::Path;
use std::process::ExitCode;

use crate::Result;
use crate::final_run::{self, Ab, Commits, Decision, Did, Earlier, Half, Record, Tree};
use crate::workspace::Package;

const USAGE: &str = "\
usage: cargo xtask try --command 'COMMAND [ARGUMENTS]' [--profile ci|release|dist]
                       [--count N] [--load N] [--cores K] [--filter 'EXPR; EXPR']
                       [--against REF] [--label NAME] [--commit SHA] [--dry-run]
                       [--os OS] [--testkit none|profile|starts] [--capture yes|no]
                       [--shards N [--shard K | --gather DIR]]
       cargo xtask try --final [--against REF] [--count N] [--commit SHA]
                       [--dry-run | --dispatch BRANCH [--full | --reuse RUN]]
                       the checks before a pull request, in one run: the
                       Windows A/B against REF (main when not given), the
                       tests on Linux 22.04, and the binary's size against
                       main's, leaving out what the diff cannot affect;
                       `try-result RUN` reads the four jobs
       cargo xtask try --scratch CRATE FILE [--ignored] [--profile release|dist]
                       [--against REF] [--count N] [--os OS]
                       (--dry-run | --dispatch BRANCH)
                       the same as --command 'scratch-test CRATE FILE
                       [--ignored]': FILE, read here, run on a runner
       cargo xtask try --dispatch BRANCH --command '...' [the same inputs]
                       [--queued-warn MIN]
                       checks the inputs as a dry run does, resolves --against
                       REF to its commit as GitHub has it, dispatches the
                       workflow on BRANCH with them (`gh workflow run try`),
                       prints the run's id, and names any run of the workflow
                       on BRANCH that has sat queued with no jobs for longer
                       than MIN minutes (10; --queued-limit is the same)

COMMAND is one of:
  test [-p CRATE]... [FILTER]...   the tests, as the blocking job builds and runs
                                   them, with the tier report; with --count,
                                   `stress` with that many repeats
  test --job [--setup-base FILE] [--setup-head FILE] [--keep-build] [-p CRATE]...
             [--from-archive base|head]
                                   with --against: `ab --job`, the whole job
                                   (build, then the tests) of both trees,
                                   --count rounds (2 when not given; an even
                                   number, each side first as often), each
                                   side with its own setup script, and the
                                   median of each phase; --from-archive runs
                                   one side from an archive of its tests, as
                                   the Windows test jobs do
  final                            what --final runs (each job is told its
                                   part, --part ab-tiers|ab-system|tests|size,
                                   and with --narrow whether it may leave
                                   anything out)
  stress -p CRATE... [ARGS]...     the tests many times over (--count repeats)
  startup                          start-up of `cineris` built in the profile
                                   (release or dist), --count runs; with
                                   --against, an A/B of the two trees
  perf [ARGS]...                   the performance budgets (step 20)
  perf -p CRATE... [NAME]...       the crates' ignored `perf_` tests, in a release
                                   build (dist with --profile dist), one at a
                                   time, output shown, and nothing else; a NAME
                                   narrows them
  size [OPTION]...                 `cargo xtask size`: the binary's size and its
                                   crates (--target, --check, --against-main,
                                   --breakdown, --top N pass; the `profile` input
                                   chooses the build, release or dist, and ci
                                   is the command's own, dist; Linux builds
                                   the musl target unless --target says
                                   another; --at is refused: use `commit`)
  ci [ARGS]...                     any form of `cargo xtask ci`
  mutate BREAK... [OPTION]...      `cargo xtask mutate` of the breaks (a break,
                                   a list or the end of a name) on the runner,
                                   run to its end in one job (--minutes 0);
                                   the results and logs are kept; --jobs N,
                                   --budget TIME (the nearest breaks first),
                                   --changed REF (the breaks its diff can
                                   affect; a name is not needed with it),
                                   --again, --no-compile-check and --file PATH
                                   pass; --count, --load, --cores, --filter
                                   and --against are refused with it; with
                                   --shards N, shared out among N runners
  scratch-test CRATE FILE [--ignored|--include-ignored] [--no-capture]
                                   a throwaway test file run as a module of
                                   CRATE's integration tests (`cargo xtask
                                   scratch-test`); the profile release or dist
                                   becomes --cargo-profile. With --against,
                                   FILE's ignored tests (--ignored, which it
                                   needs) of both trees compared as `perf -p`'s
                                   are (`perf-ab --scratch`), --count rounds
  partial-landlock                 the nightly's job: cineris-sandbox's tests on
                                   a kernel with the partial Landlock (on
                                   os=linux-22.04, the one runner that has it)
  advisories                       the nightly's advisory check
  unused                           the nightly's unused-dependency check
  prompt-tests-on-windows          the nightly's job: the password prompts'
                                   system tests the blocking job runs on
                                   Linux alone (os=windows to run them there)

The nightly's jobs take no words, no --filter, --count, --load, --cores or
--against, and run in the ci profile.

A word of `test` or `stress` that is not `-p CRATE` goes to nextest: a test's
name, or an option such as `--run-ignored only`. --filter takes nextest filter
expressions, separated by `;`, each passed as one `-E` argument, spaces and
all: `test(/shell::/) & !test(=slow); package(cineris-agent)`. nextest runs a
test that any of them matches.

--against REF makes `test` an A/B run: the workflow checks REF out beside the
branch, and `cargo xtask ab` builds both once and runs them in turn, --count
rounds (5 when not given), on one runner, then compares them by tier, crate
and test. --dispatch resolves REF to its full commit hash first, as GitHub has
it at the dispatch, and passes the hash, with REF as typed as the `label`
input: a run that waits for a runner still compares with the commit REF named
when it was dispatched, and its report still calls the base REF. A full hash
is passed as it is; a REF GitHub does not know is refused, and nothing is
dispatched. --label NAME (the `label` input) is what the report calls the
base, --against's value when not given. It runs with --keep-going: a round in which a test fails is recorded
and left out, the run goes on, and it ends as a failure after the comparison of
the rounds that finished.

`test --job` with --against REF is `ab --job`: each round builds each tree's
tests from its own clean build directory and runs them, and each phase (the
setup, the build, each run of the tests, and each tier's summed test time) is
timed; the medians are compared. A round that fails is recorded and the run
goes on. `try` gives it --minutes, so that it starts no round it would not
finish within the job's limit.

--final (or --command final) is one dispatch of four jobs, each told its part
by the workflow: `ab-tiers` and `ab-system` on two Windows runners (`test`
against REF, main when not given, --count rounds: tiers 1 and 2 on one, tier 3
on the other, each both trees on one runner), `tests` on Linux 22.04 (`test`, on
the partial Landlock's kernel) and `size` on Linux (`size --check
--against-main`). It takes --against, --label, --count, --commit, --full and
--reuse, and refuses the other inputs.

A dispatched final run leaves out what the branch's diff cannot affect: the A/B
runs the tests of the crates that can see it, the size is taken when a changed
file can change the binary, and a change to documentation alone runs neither.
Anything the rule does not know is a full run. The dispatch prints what it finds
and why; each job works it out again and runs what it finds. --full runs
everything. --reuse RUN lets the A/B of the final run RUN stand for this one,
after a rebase, when the branch's change is the same and what main gained since
touches no crate it changes; otherwise the A/B is run, saying which condition
did not hold.

--shards N (the `shards` input, 2 to 10) shares a `mutate` run out among N
runners on each system `os` names: each runs `mutate ... --shard K/N`, its
part of the breaks the command chooses, with its own tests with nothing broken,
and keeps its record, logs and kept folders as artifacts; then a job named
`try-<os>`, as an unshared run's is, gathers the records (`mutate --gather DIR
--shards N`) and prints the one report, ending as one run of all the breaks
would. A share that left no record or did not finish fails it. Not with
--budget. --dispatch resolves `--changed REF` to its commit, as it does
--against, so that every share reads one diff: name REF as GitHub knows it
(`main`, not `origin/main`).

--against REF with `perf -p CRATE...` makes it a performance A/B run: `cargo xtask
perf-ab` builds the crates' ignored `perf_` tests of both trees once, runs them
in turn, --count rounds (3 when not given), on one runner, and compares the
measurements they print (`perf: NAME VALUE UNIT`). A NAME narrows the tests;
other options are refused.

--against REF with `startup` makes it a start-up A/B run: `cargo xtask startup
--base` builds both trees' `cineris` in the profile (release or dist), measures
every row on each in turn, five rounds (`startup --rounds N` for another number,
2 to 20), --count runs a row in a round (30 when not given), on one runner, and
gives each row's median per side and the change. --check, --budget and
--workspace are refused with it.

--dependents beside -p, in `test`, `stress` or `perf -p`, is resolved here, as
`cargo xtask test --dependents -p CRATE` resolves it: the crates it added are
named, and the job runs every one of them.

--commit SHA (40 hex digits, lower case) makes the branch's side of the run the
tree of that commit, whose own `xtask` then runs the command: it must contain
this `try`. --ref stays the workflow file, and --against the other side.

A word that `try` cannot pass on to what it runs is refused before anything is
built, with the word and the reason. --dry-run does only that: it prints the
command the job would run, and fails as the job would; --os and --testkit are
the workflow's other inputs, which it checks too.

A scratch test is sent in the workflow's `scratch` input: --dry-run and
--dispatch read FILE here, refuse one over 32,000 characters (GitHub takes
65,535 characters of inputs in all, and Windows a variable of 32,767), and
send it as NAME.rs, NAME made of its file's name as `scratch-test` makes a
module's, of a-z, 0-9 and _ and starting with a letter. The job checks NAME
again, and writes the input to $RUNNER_TEMP/scratch/NAME.rs alone.

An empty value is the same as leaving the flag out.";

/// The commands a `try` run may run.
const COMMANDS: [&str; 13] = [
    "test",
    "scratch-test",
    "final",
    "stress",
    "startup",
    "size",
    "perf",
    "ci",
    "mutate",
    "partial-landlock",
    "advisories",
    "unused",
    "prompt-tests-on-windows",
];

/// The nightly workflow's jobs a `try` run may run, as they are: the job's
/// own `cargo xtask` command, with nothing added.
const NIGHTLY_JOBS: [&str; 4] = [
    "partial-landlock",
    "advisories",
    "unused",
    "prompt-tests-on-windows",
];

/// The filter of the ignored performance tests: a test whose name, below its
/// binary, is `perf_…` or ends a module path with one.
pub(crate) const PERF_TESTS: &str = "test(/(^|::)perf_/)";

/// The workflow's inputs.
#[derive(Clone, Debug, Default, PartialEq)]
struct Inputs {
    words: Vec<String>,
    profile: String,
    count: Option<u32>,
    load: Option<usize>,
    cores: Option<usize>,
    /// nextest filter expressions, each one `-E` argument.
    filters: Vec<String>,
    /// The ref an A/B run compares the branch with.
    against: Option<String>,
    /// The commit the branch's side of the run is, in place of the branch's
    /// head.
    commit: Option<String>,
    /// Print the command the job would run, and run nothing.
    dry_run: bool,
    /// Dispatch the workflow on this branch with the inputs, and print the
    /// run's id: at a desk, in place of `gh workflow run try`.
    dispatch: Option<String>,
    /// The workflow's own inputs, which a dry run checks and a run is not
    /// given.
    os: Option<String>,
    testkit: Option<String>,
    /// `capture no`: a passing test's output is shown (nextest's
    /// `--no-capture`, which runs the tests one at a time).
    show_output: bool,
    /// With `--dispatch`: the minutes a run of the workflow on the branch
    /// may sit queued with no jobs before it is named.
    queued_warn: Option<u64>,
    /// What an A/B's report calls the base: the ref as typed, when
    /// `against` is the hash a dispatch resolved it to.
    label: Option<String>,
    /// Which part of a final run this job is ([`FINAL_PARTS`]): the
    /// workflow gives it from the job's matrix entry.
    part: Option<String>,
    /// `mutate` shared out among this many runners (the `shards` input),
    /// when more than one.
    shards: Option<usize>,
    /// Which share this job runs, counted from 1: the workflow gives it
    /// from the job's matrix entry.
    shard: Option<usize>,
    /// The folder the shares' records were downloaded to: the job that
    /// gathers them, which the workflow tells so.
    gather: Option<String>,
    /// A scratch test's text, read locally from the file the command
    /// names, for the workflow's `scratch` input.
    scratch: Option<String>,
    /// `--full`: a final run dispatched whole, whatever the diff is.
    full: bool,
    /// `--reuse RUN`: the final run whose A/B a dispatched one may stand on.
    reuse: Option<u64>,
    /// The `narrow` input: a final run's jobs may leave out what the diff
    /// cannot affect. Without it, which is what a dispatch by hand sends, a
    /// final run is whole.
    narrow: Option<Narrow>,
    /// Report the tiers' times and fail on none ([`Inputs::for_part`] sets
    /// it for the tests on Linux 22.04, and nothing else does).
    time_not_judged: bool,
}

/// What a final run's jobs were allowed (the `narrow` input).
#[derive(Debug, Clone, PartialEq)]
enum Narrow {
    /// To leave out what the diff cannot affect.
    Diff,
    /// That, and to stand on an earlier run's A/B if it stands.
    Reuse(Earlier),
    /// A value this does not read, and why: the whole run, which says so.
    Unread(String),
}

impl Narrow {
    /// The input's text.
    fn word(&self) -> String {
        match self {
            Narrow::Diff => "yes".to_owned(),
            Narrow::Reuse(earlier) => earlier.word(),
            Narrow::Unread(_) => String::new(),
        }
    }

    fn read(word: &str) -> Self {
        if word == "yes" {
            return Narrow::Diff;
        }
        match Earlier::parse(word) {
            Ok(earlier) => Narrow::Reuse(earlier),
            Err(error) => Narrow::Unread(error),
        }
    }
}

/// One job of a final run (`try --final`): its part, which the workflow
/// passes as `--part`, the name of its matrix entry in `try.yml` (the job is
/// `try-<job>`, as any `try` job is, so that `try-result` reads it as it
/// reads the others), the runner it runs on, and what it is.
#[derive(Debug, Clone, Copy, PartialEq)]
struct FinalPart {
    part: &'static str,
    job: &'static str,
    runs_on: &'static str,
    what: &'static str,
}

/// The jobs of a final run. `try.yml`'s matrix for `command=final` must be
/// these, in this order: a test reads the workflow and holds it to them.
const FINAL_PARTS: [FinalPart; 4] = [
    FinalPart {
        part: "ab-tiers",
        job: "windows",
        runs_on: "windows-latest",
        what: "the Windows A/B of tiers 1 and 2, both trees' on one runner",
    },
    FinalPart {
        part: "ab-system",
        job: "windows-system",
        runs_on: "windows-latest",
        what: "the Windows A/B of tier 3, both trees' on another runner",
    },
    FinalPart {
        part: "tests",
        job: "linux-22.04",
        runs_on: "ubuntu-22.04",
        what: "the tests on Linux 22.04, the kernel with Landlock ABI 4",
    },
    FinalPart {
        part: "size",
        job: "linux",
        runs_on: "ubuntu-latest",
        what: "the binary's size, against its budget and main's",
    },
];

/// The names of a final run's jobs, as a run has them.
#[cfg(test)]
pub(crate) fn final_jobs() -> impl Iterator<Item = String> {
    FINAL_PARTS.iter().map(|part| format!("try-{}", part.job))
}

/// The ref a final run's A/B compares with when `--against` does not say.
const FINAL_AGAINST: &str = "main";

/// What a final run with no part to run is told.
const NO_PART: &str = "a final run is four jobs, each given its part by the workflow (`--part \
                       ab-tiers|ab-system|tests|size`): `--dry-run` shows what each runs, and `--dispatch` \
                       starts them";

/// What a run shared out with no part to run is told.
const NO_SHARE: &str = "a run shared out is a job for each share and one that gathers them, each \
                        given its part by the workflow (`--shard K`, `--gather DIR`): `--dry-run` \
                        shows what each runs, and `--dispatch` starts them";

/// The `os` inputs of the workflow.
const OSES: [&str; 4] = ["both", "linux", "windows", "linux-22.04"];

/// The runners of a run shared out (`shards` above 1) for each `os` input,
/// by the names of their jobs (`shard-<name>-<k>`, and `try-<name>` for the
/// gathering): `try.yml`'s matrix for the shares, which a test holds to it.
const SHARD_OSES: [(&str, &[&str]); 4] = [
    ("both", &["linux", "windows"]),
    ("linux", &["linux"]),
    ("windows", &["windows"]),
    ("linux-22.04", &["linux-22.04"]),
];

/// Where the job that gathers a run's shares finds their records, as a dry
/// run shows it: the workflow downloads them there.
const GATHERED: &str = "$RUNNER_TEMP/shards";

/// The `testkit` inputs of the workflow.
const TESTKITS: [&str; 3] = ["none", "profile", "starts"];

/// Refuses a ref for `mutate --changed` that a runner's checkout cannot
/// resolve: it checks out the branch alone, and keeps every other branch
/// as `origin/<branch>`, so a bare branch name (`main`) is no ref there,
/// and `mutate` would stop on it after the job had set itself up. A
/// commit, `HEAD`, `origin/…` or `refs/…`, each with a `~N` or `^` after
/// it, is taken. A dispatch does not ask this: it sends the commit GitHub
/// resolves the ref to ([`for_dispatch`]).
fn check_runner_ref(reference: &str) -> Result<()> {
    let base = reference.split(['~', '^']).next().unwrap_or(reference);
    let short_hash =
        (7..=40).contains(&base.len()) && base.bytes().all(|byte| byte.is_ascii_hexdigit());
    if short_hash || base == "HEAD" || base.starts_with("origin/") || base.starts_with("refs/") {
        return Ok(());
    }
    Err(format!(
        "`--changed {reference}`: a runner's checkout has no branch `{base}` of its own (it \
         checks out the branch it runs, and keeps the others as `origin/<branch>`): name \
         `origin/{base}`, a tag as `refs/tags/{base}`, or a commit. With `--dispatch`, \
         `{reference}` is right as it is: a dispatch sends the commit GitHub resolves it to"
    ))
}

/// Whether `text` is a full commit hash: 40 hexadecimal digits, in lower
/// case. A short one, or a name, is not: the workflow checks the commit out
/// by what it says, and a name is the ref's.
/// Refuses a ref for `mutate --changed` that GitHub would resolve to
/// another commit than the one meant, at a dispatch on `branch`: GitHub
/// has no `origin/`, and its `HEAD` is the default branch's, not the
/// branch's.
fn dispatch_changed_ref(reference: &str, branch: &str) -> Result<()> {
    if let Some(name) = reference.strip_prefix("origin/") {
        return Err(format!(
            "`--changed {reference}`: a dispatch sends the commit GitHub resolves the ref to, and \
             GitHub has no `origin/`: name `{name}`"
        ));
    }
    if let Some(suffix) = reference.strip_prefix("HEAD")
        && (suffix.is_empty() || suffix.starts_with(['~', '^']))
    {
        return Err(format!(
            "`--changed {reference}`: a dispatch sends the commit GitHub resolves the ref to, and \
             GitHub's `HEAD` is the default branch's, not `{branch}`'s: name `{branch}{suffix}`"
        ));
    }
    Ok(())
}

fn commit_hash(text: &str) -> bool {
    text.len() == 40
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Where the workflow puts the ref of an A/B run: beside the branch's
/// checkout, not in it, so that the branch's `.cargo/config.toml` does not
/// apply to its build.
pub(crate) const AB_BASE: &str = "../ab-base";

/// Whether `expression` may be passed to nextest as a filter: what
/// [`plain`] allows, and the spaces, brackets and marks of a filter or a
/// regular expression. No quote, `$`, `;`, back-tick or control character.
fn filter_text(expression: &str) -> bool {
    !expression.trim().is_empty()
        && expression.bytes().all(|byte| {
            byte.is_ascii_alphanumeric() || b" _-:./=,()|&!~*+@#^[]{}?\\".contains(&byte)
        })
}

/// Whether `word` may reach a command line: letters, digits and the marks
/// a crate's name, a test's name, a path or a nextest filter needs. No
/// quote, no `$`, no `;`, no space: a word is passed as one argument and
/// never to a shell, and this keeps it that way should either change.
fn plain(word: &str) -> bool {
    !word.is_empty()
        && word
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"_-:./=,()|&!~*+@#".contains(&byte))
}

fn number<T>(flag: &str, text: &str, most: T) -> Result<Option<T>>
where
    T: std::str::FromStr + PartialOrd + std::fmt::Display + Default,
{
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    match text.parse::<T>() {
        Ok(value) if value > T::default() && value <= most => Ok(Some(value)),
        _ => Err(format!("`{flag} {text}`: a number from 1 to {most}")),
    }
}

impl Inputs {
    fn parse(arguments: &[String]) -> Result<Self> {
        let mut inputs = Inputs {
            profile: "ci".to_owned(),
            ..Inputs::default()
        };
        let mut rest = arguments.iter();
        let mut command_given = false;
        let mut scratch_given = false;
        let mut ignored = false;
        while let Some(flag) = rest.next() {
            if flag == "--help" || flag == "-h" {
                return Err(USAGE.to_owned());
            }
            if flag == "--ignored" {
                ignored = true;
                continue;
            }
            if flag == "--scratch" {
                let (Some(package), Some(file)) = (rest.next(), rest.next()) else {
                    return Err(format!("`--scratch` needs a crate and a file\n\n{USAGE}"));
                };
                scratch_given = true;
                inputs.words = vec!["scratch-test".to_owned(), package.clone(), file.clone()];
                continue;
            }
            if flag == "--dry-run" {
                inputs.dry_run = true;
                continue;
            }
            if flag == "--final" {
                inputs.words = vec!["final".to_owned()];
                continue;
            }
            if flag == "--full" {
                inputs.full = true;
                continue;
            }
            let value = rest
                .next()
                .ok_or_else(|| format!("`{flag}` needs a value\n\n{USAGE}"))?;
            match flag.as_str() {
                "--command" => {
                    command_given = true;
                    inputs.words = value.split_whitespace().map(str::to_owned).collect();
                }
                "--profile" => {
                    let profile = value.trim();
                    if !profile.is_empty() {
                        inputs.profile = profile.to_owned();
                    }
                }
                "--count" => inputs.count = number("--count", value, 10_000)?,
                "--load" => inputs.load = number("--load", value, 64)?,
                "--cores" => inputs.cores = number("--cores", value, 64)?,
                "--filter" => {
                    for expression in value.split(';').map(str::trim) {
                        if expression.is_empty() {
                            continue;
                        }
                        if !filter_text(expression) {
                            return Err(format!(
                                "`{expression}` has a character a filter does not pass on: \
                                 letters, digits, spaces and _-:./=,()|&!~*+@#^[]{{}}?\\ only"
                            ));
                        }
                        inputs.filters.push(expression.to_owned());
                    }
                }
                "--against" => {
                    let against = value.trim();
                    if !against.is_empty() {
                        if !plain(against) {
                            return Err(format!("`--against {against}` is not a ref"));
                        }
                        inputs.against = Some(against.to_owned());
                    }
                }
                "--commit" => {
                    let commit = value.trim();
                    if !commit.is_empty() {
                        if !commit_hash(commit) {
                            return Err(format!(
                                "`--commit {commit}` is not a commit: the full 40 hexadecimal \
                                 digits of its hash, in lower case (a branch or a short hash is \
                                 not one: `git rev-parse <name>` gives it)"
                            ));
                        }
                        inputs.commit = Some(commit.to_owned());
                    }
                }
                "--os" => {
                    let os = value.trim();
                    if !os.is_empty() {
                        if !OSES.contains(&os) {
                            return Err(format!("`--os {os}`: {}", OSES.join(", ")));
                        }
                        inputs.os = Some(os.to_owned());
                    }
                }
                "--testkit" => {
                    let testkit = value.trim();
                    if !testkit.is_empty() {
                        if !TESTKITS.contains(&testkit) {
                            return Err(format!("`--testkit {testkit}`: none, profile or starts"));
                        }
                        inputs.testkit = Some(testkit.to_owned());
                    }
                }
                "--dispatch" => {
                    let branch = value.trim();
                    if !plain(branch) {
                        return Err(format!("`--dispatch {branch}` is not a branch's name"));
                    }
                    inputs.dispatch = Some(branch.to_owned());
                    // What is dispatched is checked as a dry run checks it.
                    inputs.dry_run = true;
                }
                "--queued-warn" | "--queued-limit" => {
                    inputs.queued_warn = Some(crate::runs::queued_warn_minutes(flag, value)?);
                }
                "--label" => {
                    let label = value.trim();
                    if !label.is_empty() {
                        if !plain(label) {
                            return Err(format!("`--label {label}` is not a ref's name"));
                        }
                        inputs.label = Some(label.to_owned());
                    }
                }
                "--shards" => {
                    let text = value.trim();
                    if !text.is_empty() {
                        let shards = number("--shards", text, crate::mutate::shard::MOST)?;
                        // One share is the run itself.
                        inputs.shards = shards.filter(|shards| *shards > 1);
                    }
                }
                "--shard" => inputs.shard = number("--shard", value, crate::mutate::shard::MOST)?,
                "--gather" => {
                    let directory = value.trim();
                    if !directory.is_empty() {
                        inputs.gather = Some(directory.to_owned());
                    }
                }
                "--reuse" => {
                    inputs.reuse = Some(
                        value
                            .trim()
                            .parse()
                            .map_err(|_| format!("`--reuse {value}` is not a run's id"))?,
                    );
                }
                "--narrow" => {
                    let word = value.trim();
                    if !word.is_empty() {
                        inputs.narrow = Some(Narrow::read(word));
                    }
                }
                "--part" => {
                    let part = value.trim();
                    if !FINAL_PARTS.iter().any(|each| each.part == part) {
                        return Err(format!(
                            "`--part {part}`: {}, the part of a final run a job is",
                            FINAL_PARTS.map(|each| each.part).join(", ")
                        ));
                    }
                    inputs.part = Some(part.to_owned());
                }
                "--capture" => match value.trim() {
                    "" | "yes" => inputs.show_output = false,
                    "no" => inputs.show_output = true,
                    other => {
                        return Err(format!(
                            "`--capture {other}`: yes (nextest captures a passing test's output and shows none of it) \
                             or no (it is shown, the tests one at a time)"
                        ));
                    }
                },
                other => return Err(format!("unknown flag `{other}`\n\n{USAGE}")),
            }
        }
        if scratch_given
            && (command_given
                || inputs
                    .words
                    .first()
                    .is_some_and(|verb| verb != "scratch-test"))
        {
            return Err(
                "`--scratch CRATE FILE` is the command `scratch-test CRATE FILE`: give it or \
                 `--command`, not both"
                    .to_owned(),
            );
        }
        if ignored {
            if !scratch_given {
                return Err(
                    "`--ignored` goes with `--scratch`: it runs the file's ignored tests (in \
                     `--command`, it is a word of `scratch-test`)"
                        .to_owned(),
                );
            }
            inputs.words.push("--ignored".to_owned());
        }
        if inputs.is_final() {
            inputs.check_final()?;
            // A dispatch or a dry run compares with main when not told. A
            // job, told its part, is given `against` by the workflow, which
            // checks out only what it names: a job that defaulted it would
            // look for a base that is not there.
            if inputs.part.is_none() {
                inputs
                    .against
                    .get_or_insert_with(|| FINAL_AGAINST.to_owned());
            }
        } else if inputs.part.is_some() {
            return Err(
                "`--part` is the part of a final run a job is: it goes with `--final`".to_owned(),
            );
        }
        inputs.check_narrowing()?;
        inputs.check_shares()?;
        if inputs.label.is_some() && inputs.against.is_none() {
            return Err(
                "`--label` goes with `--against`: it is what an A/B's report calls the base"
                    .to_owned(),
            );
        }
        if inputs.queued_warn.is_some() && inputs.dispatch.is_none() {
            return Err(
                "`--queued-warn` goes with `--dispatch`: it is how long a run it finds may sit \
                 queued"
                    .to_owned(),
            );
        }
        if !["ci", "release", "dist"].contains(&inputs.profile.as_str()) {
            return Err(format!(
                "`--profile {}`: ci, release or dist",
                inputs.profile
            ));
        }
        // A scratch file's path, read here (a dry run, or a dispatch), is not
        // passed on: it is read, and the word becomes `NAME.rs`. A path on
        // Windows, or with a space or another letter, is a path.
        let local_scratch = inputs.dry_run
            && inputs
                .words
                .first()
                .is_some_and(|verb| verb == "scratch-test");
        if let Some(word) = inputs
            .words
            .iter()
            .enumerate()
            .find(|(at, word)| !(local_scratch && *at == 2) && !plain(word))
            .map(|(_, word)| word)
        {
            return Err(format!(
                "`{word}` has a character a try run does not pass on: letters, digits and \
                 _-:./=,()|&!~*+@# only, with words separated by spaces"
            ));
        }
        Ok(inputs)
    }

    /// The `cargo xtask` arguments the inputs come to, checked: a word that
    /// the command cannot take is refused here, before anything is built.
    fn command(&self) -> Result<Vec<String>> {
        let command = self.build()?;
        self.refuse_words()?;
        validate(&command)?;
        Ok(command)
    }

    /// The `cargo xtask` arguments the inputs come to.
    fn build(&self) -> Result<Vec<String>> {
        let Some((verb, rest)) = self.words.split_first() else {
            return Err(format!("say what to run\n\n{USAGE}"));
        };
        if !COMMANDS.contains(&verb.as_str()) {
            return Err(format!(
                "`{verb}` is not a command a try run runs\n\n{USAGE}"
            ));
        }
        if verb == "final" {
            let Some(part) = &self.part else {
                return Err(NO_PART.to_owned());
            };
            return self.for_part(part, None)?.command();
        }
        if !self.filters.is_empty() && !matches!(verb.as_str(), "test" | "stress") {
            return Err("`--filter` chooses tests: it goes with `test` or `stress`".to_owned());
        }
        if self.show_output {
            if !matches!(verb.as_str(), "test" | "stress") {
                return Err(
                    "`--capture no` shows a passing test's output: it goes with `test` or \
                     `stress` (`perf -p` shows it already)"
                        .to_owned(),
                );
            }
            if self.against.is_some() {
                return Err(
                    "`--capture no` runs the tests one at a time, which an A/B's comparison of \
                     the two trees' runs is not made of: leave it out of an `against` run"
                        .to_owned(),
                );
            }
        }
        if verb == "mutate" {
            return self.mutate(rest);
        }
        if verb == "scratch-test" {
            return self.scratch_test(rest);
        }
        if NIGHTLY_JOBS.contains(&verb.as_str()) {
            return self.nightly_job(verb, rest);
        }
        if verb == "size" {
            return self.size(rest);
        }
        if let Some(against) = &self.against {
            if verb == "perf" {
                return self.perf_ab(rest, against);
            }
            if verb == "startup" {
                return self.startup_ab(rest, against);
            }
            return self.ab(verb, rest, against);
        }
        let squeezed = self.load.is_some() || self.cores.is_some();
        if squeezed && !(verb == "stress" || verb == "test" && self.count.is_some()) {
            return Err(
                "`--load` and `--cores` go with a stress run: `stress`, or `test` \
                        with a count"
                    .to_owned(),
            );
        }
        let owned = |words: &[&str]| {
            words
                .iter()
                .map(|word| (*word).to_owned())
                .collect::<Vec<_>>()
        };
        if verb == "ci" && rest.iter().any(|word| word == "--time-not-judged") {
            return Err(
                "`--time-not-judged` is for a final run's tests on Linux 22.04, and no \
                 other run's: its job is given it by its part"
                    .to_owned(),
            );
        }
        if verb == "perf" {
            let (packages, others) = packages_and_others(rest)?;
            if !packages.is_empty() {
                return self.perf_tests(packages, others);
            }
        }
        let mut command = Vec::new();
        match verb.as_str() {
            "test" | "stress" if verb == "stress" || self.count.is_some() => {
                command.push("stress".to_owned());
                if !rest.iter().any(|word| word == "--count") {
                    command.extend(owned(&["--count", &self.count.unwrap_or(100).to_string()]));
                }
                command.extend(owned(&["--cargo-profile", &self.profile]));
                command.extend(self.with_filters(rest.to_vec()));
            }
            "test" if self.profile == "ci" => {
                // The blocking job's build and run, and the tier report:
                // packages before `--`, the rest for nextest after it.
                command.extend(owned(&["ci", "--tiers", "--top", "20"]));
                if self.time_not_judged {
                    command.push("--time-not-judged".to_owned());
                }
                let (packages, others) = packages_and_others(rest)?;
                for package in packages {
                    command.extend(["-p".to_owned(), package]);
                }
                let others = self.with_filters(others);
                if !others.is_empty() {
                    command.push("--".to_owned());
                    command.extend(others);
                }
            }
            "test" => {
                command.extend(owned(&[
                    "test",
                    "--cargo-profile",
                    &self.profile,
                    "--profile",
                    "ci",
                ]));
                command.extend(self.with_filters(rest.to_vec()));
            }
            "startup" => {
                if self.profile == "ci" {
                    return Err(
                        "start-up is measured on a release build: choose the release or \
                                the dist profile"
                            .to_owned(),
                    );
                }
                refuse_ab_inputs(rest)?;
                if rest.iter().any(|word| word == "--rounds") {
                    return Err(
                        "`--rounds` is the rounds of a start-up A/B: it goes with the \
                         `against` input"
                            .to_owned(),
                    );
                }
                command.extend(owned(&["startup", "--profile", &self.profile]));
                if let Some(count) = self.count {
                    command.extend(owned(&["--runs", &count.to_string()]));
                }
                command.extend(rest.iter().cloned());
            }
            _ => {
                // `perf` and `ci` take their words as they are.
                command.push(verb.clone());
                command.extend(rest.iter().cloned());
            }
        }
        if let Some(load) = self.load {
            command.extend(owned(&["--load", &load.to_string()]));
        }
        if let Some(cores) = self.cores {
            command.extend(owned(&["--cores", &cores.to_string()]));
        }
        Ok(command)
    }
}

/// What nextest does not take, as a word of a `test`, `stress` or `perf -p`
/// command, and why: they are options of another command, or something a
/// `try` input says. Passed on, each would reach nextest after the build and
/// fail the job with no test run.
const NOT_FOR_NEXTEST: [(&str, &str); 28] = [
    (
        "--job",
        "it makes an A/B a job A/B (`ab --job`): it goes with the `against` input",
    ),
    (
        "--setup-base",
        "it is an option of a job A/B (`ab --job`): it goes with `--job` and the `against` input",
    ),
    (
        "--setup-head",
        "it is an option of a job A/B (`ab --job`): it goes with `--job` and the `against` input",
    ),
    (
        "--keep-build",
        "it is an option of a job A/B (`ab --job`): it goes with `--job` and the `against` input",
    ),
    (
        "--from-archive",
        "it is an option of a job A/B (`ab --job`): it goes with `--job` and the `against` input",
    ),
    (
        "--tiers",
        "it is an option of `cargo xtask ci`, and a `test` run already ends with the tier \
         report (use the `ci` command)",
    ),
    (
        "--top",
        "it is an option of `cargo xtask ci --tiers`: a `test` run lists 20 tests a tier",
    ),
    (
        "--like-runner",
        "it is an option of `cargo xtask ci --tiers` (use the `ci` command)",
    ),
    (
        "--from",
        "it is an option of `cargo xtask ci --tiers` (use the `ci` command)",
    ),
    (
        "--compare",
        "it is an option of `cargo xtask ci --tiers` (use the `ci` command)",
    ),
    (
        "--factors-from",
        "it is an option of `cargo xtask ci --tiers` (use the `ci` command)",
    ),
    (
        "--cargo-profile",
        "the `profile` input chooses cargo's profile",
    ),
    (
        "--profile",
        "`try` chooses nextest's profile, and the `profile` input cargo's",
    ),
    (
        "-P",
        "`try` chooses nextest's profile, and the `profile` input cargo's",
    ),
    (
        "--count",
        "it is the `count` input, and makes the run a stress run",
    ),
    (
        "--first-seed",
        "it is an option of `cargo xtask stress`: use the `stress` command",
    ),
    ("--load", "it is the `load` input, for a stress run"),
    ("--cores", "it is the `cores` input, for a stress run"),
    (
        "--keep-going",
        "it is an option of `cargo xtask ab`, which `try` gives an `against` run itself",
    ),
    (
        "--base",
        "it is an option of `cargo xtask ab`, which `try` runs for the `against` input",
    ),
    (
        "--label",
        "it is an option of `cargo xtask ab`, which `try` runs for the `against` input",
    ),
    ("--against", "it is the `against` input"),
    (
        "--filter",
        "it is the `filter` input (nextest's own is `-E`)",
    ),
    ("--commit", "it is the `commit` input"),
    (
        "--workspace",
        "the run is of the whole workspace when no crate is named, and nextest refuses it \
         given twice",
    ),
    (
        "--locked",
        "every run `try` makes is `--locked` already, and nextest refuses it given twice",
    ),
    (
        "--no-tests",
        "`try`'s runs set what a run that finds no test does, and nextest refuses it given \
         twice",
    ),
    (
        "--dry-run",
        "it is an option of `cargo xtask try`, not of the command",
    ),
];

/// The options of a stress run that are the command's own when it is one.
const STRESS_OWN: [&str; 4] = ["--count", "--first-seed", "--load", "--cores"];

/// Refuses a word of `words` that nextest would not take, before the part
/// of them that follows a `--` of their own (which is the test binaries').
/// `into_stress`: the command is a stress run, which takes the options of
/// [`STRESS_OWN`] itself.
fn refuse_foreign_words(words: &[String], into_stress: bool) -> Result<()> {
    let words = words.iter().take_while(|word| *word != "--");
    for word in words {
        let flag = word.split_once('=').map_or(word.as_str(), |(flag, _)| flag);
        // A short option with its value joined to it: `-Pfast`.
        let flag = if flag.starts_with("-P") && !flag.starts_with("--") {
            "-P"
        } else {
            flag
        };
        let Some((_, why)) = NOT_FOR_NEXTEST.iter().find(|(name, _)| *name == flag) else {
            continue;
        };
        if into_stress && STRESS_OWN.contains(&flag) {
            continue;
        }
        return Err(format!(
            "`{word}` cannot be passed on to the tests: {why}. Nothing was built."
        ));
    }
    Ok(())
}

/// Refuses what the command `command` (after `try` has made it) would
/// refuse itself, by reading its arguments as it does, and running nothing.
fn validate(command: &[String]) -> Result<()> {
    let Some((verb, arguments)) = command.split_first() else {
        return Ok(());
    };
    let refused = |error: String| {
        let first = error.lines().next().unwrap_or_default();
        format!("`cargo xtask {verb}` would refuse this: {first}. Nothing was built.")
    };
    match verb.as_str() {
        "ci" => crate::checks::check_ci_arguments(arguments).map_err(refused),
        "stress" => crate::stress::check_arguments(arguments).map_err(refused),
        "ab" => crate::ab::check_arguments(arguments).map_err(refused),
        "perf" => crate::perf::check_arguments(arguments).map_err(refused),
        "perf-ab" => crate::perf_ab::check_arguments(arguments).map_err(refused),
        "size" => crate::nonblocking::check_arguments(arguments, cfg!(target_os = "linux"))
            .map_err(refused),
        "mutate" => crate::mutate::check_arguments(arguments).map_err(refused),
        "startup" => check_startup(arguments).map_err(refused),
        "scratch-test" => crate::scratch_test::check_arguments(arguments).map_err(refused),
        _ => Ok(()),
    }
}

/// Refuses `--base` and `--label` in a `startup` command's words: the base
/// of a start-up A/B is the `against` input's checkout, and its name the
/// `label` input, which `try` passes itself.
fn refuse_ab_inputs(words: &[String]) -> Result<()> {
    for (flag, input) in [("--base", "against"), ("--label", "label")] {
        if words.iter().any(|word| word == flag) {
            return Err(format!(
                "`{flag}` is the `{input}` input: a start-up A/B's base is the `against` ref, \
                 checked out by the workflow"
            ));
        }
    }
    Ok(())
}

/// Whether `cargo xtask startup` takes `arguments`: the profile's build
/// (the runner has no binary to name), the runs, the budget column and the
/// check. The profile is set by the `profile` input.
fn check_startup(arguments: &[String]) -> Result<()> {
    let mut seen_profile = false;
    let mut words = arguments.iter();
    while let Some(word) = words.next() {
        let mut value = |what: &str| words.next().ok_or_else(|| format!("`{word}` needs {what}"));
        match word.as_str() {
            "--runs" => {
                let text = value("a number")?;
                if !text.parse::<u32>().is_ok_and(|runs| runs > 0) {
                    return Err(format!("`--runs {text}` is not a number above zero"));
                }
            }
            "--budget" => {
                let text = value("a column")?;
                if !["desktop", "linux", "windows"].contains(&text.as_str()) {
                    return Err(format!("`--budget {text}`: desktop, linux or windows"));
                }
            }
            "--check" => {}
            "--workspace" => {
                value("a directory")?;
            }
            "--rounds" => {
                let text = value("a number")?;
                if !text
                    .parse::<usize>()
                    .is_ok_and(|rounds| (2..=20).contains(&rounds))
                {
                    return Err(format!("`--rounds {text}` is not a number from 2 to 20"));
                }
            }
            // What `try` gives a start-up A/B itself, from its inputs: a
            // command's own `--base` or `--label` is refused before this.
            "--base" => {
                value("a checkout of the workspace")?;
            }
            "--label" => {
                value("what to call the base")?;
            }
            "--profile" if !seen_profile => {
                value("a cargo profile")?;
                seen_profile = true;
            }
            "--profile" => {
                return Err(
                    "a second `--profile`: the `profile` input chooses the build".to_owned(),
                );
            }
            flag if flag.starts_with('-') => return Err(format!("unknown flag `{flag}`")),
            path => {
                return Err(format!(
                    "`{path}`: a try run measures a build of its own, and names no binary"
                ));
            }
        }
    }
    Ok(())
}

impl Inputs {
    /// Refuses `--shards`, `--shard` and `--gather` where they do not go: a
    /// run of the breaks is what is shared out, and a job is one share, or
    /// the gathering, of a run of so many.
    fn check_shares(&self) -> Result<()> {
        let mutate = self.words.first().is_some_and(|verb| verb == "mutate");
        match self.shards {
            Some(_) if !mutate => {
                return Err(
                    "`--shards` (the `shards` input) shares out a run of the breaks: it goes with \
                     `mutate`"
                        .to_owned(),
                );
            }
            Some(shards) => {
                if let Some(shard) = self.shard
                    && shard > shards
                {
                    return Err(format!(
                        "`--shard {shard}`: a share from 1 to {shards}, the `shards` input"
                    ));
                }
            }
            None => {
                if self.shard.is_some() || self.gather.is_some() {
                    return Err(
                        "`--shard` and `--gather` are a job's part of a run shared out among \
                         runners: they go with `--shards` above 1"
                            .to_owned(),
                    );
                }
            }
        }
        if self.shard.is_some() && self.gather.is_some() {
            return Err("a job is one share or the gathering of them, not both".to_owned());
        }
        Ok(())
    }

    /// Whether this is a run shared out among runners whose jobs are not
    /// told their part: a dry run's or a dispatch's.
    fn shared_out(&self) -> bool {
        self.shards.is_some() && self.shard.is_none() && self.gather.is_none()
    }

    /// What each job of a run shared out runs, a line each: the shares on
    /// each system the `os` input names, then their gathering.
    fn share_lines(&self) -> Result<Vec<String>> {
        let Some(shards) = self.shards else {
            return Ok(Vec::new());
        };
        let mut lines = Vec::new();
        for os in SHARD_OSES
            .iter()
            .filter(|(input, _)| *input == self.os.as_deref().unwrap_or("both"))
            .flat_map(|(_, names)| names.iter())
        {
            for shard in 1..=shards {
                let job = Inputs {
                    shard: Some(shard),
                    ..self.clone()
                };
                lines.push(format!(
                    "shard-{os}-{shard} (share {shard} of {shards}): $ cargo xtask {}",
                    job.command()?.join(" ")
                ));
            }
            let gather = Inputs {
                gather: Some(GATHERED.to_owned()),
                ..self.clone()
            };
            lines.push(format!(
                "try-{os} (the {shards} shares' records gathered, on Linux): $ cargo xtask {}",
                gather.command()?.join(" ")
            ));
        }
        Ok(lines)
    }

    /// Whether this is a final run (`--final`, or `--command final`).
    fn is_final(&self) -> bool {
        self.words.first().is_some_and(|verb| verb == "final")
    }

    /// Refuses `--full`, `--reuse` and `--narrow` where they do not go: the
    /// first two say what a dispatched final run may leave out, and the last
    /// is how the workflow says it to a job.
    fn check_narrowing(&self) -> Result<()> {
        for (given, flag) in [
            (self.full, "--full"),
            (self.reuse.is_some(), "--reuse"),
            (self.narrow.is_some(), "--narrow"),
        ] {
            if given && !self.is_final() {
                return Err(format!("`{flag}` goes with `--final`"));
            }
        }
        if self.full && (self.reuse.is_some() || self.narrow.is_some()) {
            return Err(
                "`--full` runs every part whole: it does not go with `--reuse` or `--narrow`"
                    .to_owned(),
            );
        }
        if self.reuse.is_some() {
            if self.dispatch.is_none() {
                return Err(
                    "`--reuse RUN` goes with `--dispatch`: the run is read from GitHub then"
                        .to_owned(),
                );
            }
            if self.against.as_deref() != Some(FINAL_AGAINST) {
                return Err(format!(
                    "`--reuse RUN` stands on an A/B against `{FINAL_AGAINST}`: leave \
                     `--against` out"
                ));
            }
        }
        if self.narrow.is_some() && self.part.is_none() {
            return Err(
                "`--narrow` is what the workflow tells a final run's job: a dispatch narrows by \
                 itself (`--full` for the whole run)"
                    .to_owned(),
            );
        }
        Ok(())
    }

    /// Refuses what a final run does not take: its parts are fixed, so the
    /// inputs that would change one are an error and not something it
    /// quietly drops.
    fn check_final(&self) -> Result<()> {
        if self.words.len() > 1 {
            return Err(format!(
                "`{}`: a final run takes no words; its four parts are fixed",
                self.words.join(" ")
            ));
        }
        for (given, input) in [
            (!self.filters.is_empty(), "--filter"),
            (self.load.is_some(), "--load"),
            (self.cores.is_some(), "--cores"),
            (self.show_output, "--capture no"),
            (
                self.testkit.as_deref().is_some_and(|kit| kit != "none"),
                "--testkit",
            ),
            (
                self.os.is_some(),
                "--os (each part has its own runner: Windows, Linux 22.04 and Linux)",
            ),
            (
                self.profile != "ci",
                "--profile (the tests run in the ci profile, and the size is of the dist build)",
            ),
        ] {
            if given {
                return Err(format!(
                    "`{input}` does not go with a final run: it takes --against, --label, \
                     --count, --commit, --full and --reuse"
                ));
            }
        }
        Ok(())
    }

    /// The inputs of the part `part` of a final run: the A/B against
    /// `against` with the count, the tests, or the size, each with the
    /// commit, and nothing else. The A/B is of `crates`, or of every crate.
    fn for_part(&self, part: &str, crates: Option<&[String]>) -> Result<Inputs> {
        let mut inputs = Inputs {
            profile: "ci".to_owned(),
            commit: self.commit.clone(),
            part: None,
            ..Inputs::default()
        };
        if let Some(half) = Half::of_part(part) {
            let (packages, filter) = half.selection(crates);
            inputs.words = vec!["test".to_owned()];
            for package in packages {
                inputs.words.extend(["-p".to_owned(), package]);
            }
            inputs.filters = vec![filter];
            inputs.against = Some(self.against.clone().ok_or(
                "a final run's A/B job was given no `against`: `cargo xtask try \
                             --final --dispatch BRANCH` sends main, resolved to its commit; a \
                             dispatch by hand needs `-f against=main`. Nothing was built",
            )?);
            inputs.label = self.label.clone();
            inputs.count = self.count;
            return Ok(inputs);
        }
        match part {
            // On 22.04 a final run asks whether the tests pass on that
            // kernel; the required jobs judge a tier's time.
            "tests" => {
                inputs.words = vec!["test".to_owned()];
                inputs.time_not_judged = true;
            }
            "size" => {
                inputs.words = ["size", "--check", "--against-main"]
                    .map(str::to_owned)
                    .to_vec();
            }
            other => return Err(format!("`{other}` is not a part of a final run")),
        }
        Ok(inputs)
    }

    /// What each job of a final run runs, a line each: the job, what it
    /// is, and its command.
    fn final_lines(&self) -> Result<Vec<String>> {
        FINAL_PARTS
            .iter()
            .map(|part| {
                let command = self.for_part(part.part, None)?.command()?;
                Ok(format!(
                    "try-{} ({}, part {}): $ cargo xtask {}",
                    part.job,
                    part.what,
                    part.part,
                    command.join(" ")
                ))
            })
            .collect()
    }

    /// Refuses a word the command's words hold that nextest would not take
    /// ([`refuse_foreign_words`]).
    fn refuse_words(&self) -> Result<()> {
        let Some((verb, rest)) = self.words.split_first() else {
            return Ok(());
        };
        let tests = match verb.as_str() {
            "test" | "stress" => true,
            "perf" => !packages_and_others(rest)?.0.is_empty(),
            _ => false,
        };
        if !tests {
            return Ok(());
        }
        let into_stress =
            verb == "stress" || verb == "test" && self.count.is_some() && self.against.is_none();
        // A job A/B's own options are `ab --job`'s, not nextest's.
        let rest = if verb == "test" && self.against.is_some() {
            job_words(rest)?.1
        } else {
            rest.to_vec()
        };
        refuse_foreign_words(&rest, into_stress)
    }

    /// `--dependents` in the command's words resolved into `-p` for each
    /// crate that is named or can see a change to one, as `cargo xtask test
    /// --dependents -p CRATE` resolves it. `packages` reads the workspace's,
    /// and is asked only when the flag is there.
    fn resolve_dependents(
        &mut self,
        packages: impl FnOnce() -> Result<Vec<Package>>,
    ) -> Result<Option<crate::dependents::Expanded>> {
        let Some((verb, rest)) = self.words.split_first() else {
            return Ok(None);
        };
        let mut before = rest.iter().take_while(|word| *word != "--");
        if !before.any(|word| word == "--dependents") {
            return Ok(None);
        }
        if !matches!(verb.as_str(), "test" | "stress" | "perf") {
            return Err(format!(
                "`--dependents` adds the crates whose tests can see a change to the ones named with `-p`: it goes with `test`, `stress` or `perf -p`, not `{verb}`"
            ));
        }
        let expanded = crate::dependents::expand_in(rest, &packages()?)?;
        let Some(expanded) = expanded else {
            return Ok(None);
        };
        let verb = verb.clone();
        self.words = std::iter::once(verb)
            .chain(expanded.arguments.iter().cloned())
            .collect();
        Ok(Some(expanded))
    }

    /// `mutate`: `cargo xtask mutate` of the breaks named, run to its end in
    /// one job (`--minutes 0`: its time budget is for a desk's shared test
    /// lock, which a runner has no one to share). The results and the logs
    /// are in `target/mutate`, which the workflow keeps.
    fn mutate(&self, rest: &[String]) -> Result<Vec<String>> {
        for (given, flag) in [
            (self.against.is_some(), "--against"),
            (self.count.is_some(), "--count"),
            (self.load.is_some(), "--load"),
            (self.cores.is_some(), "--cores"),
        ] {
            if given {
                return Err(format!(
                    "`{flag}` does not go with `mutate`, which runs the breaks of the lists named once, to the end"
                ));
            }
        }
        if self.profile != "ci" {
            return Err(
                "`mutate` builds its own copy of the tree, as it does locally: the ci profile"
                    .to_owned(),
            );
        }
        let mut command: Vec<String> = ["mutate", "--minutes", "0"].map(str::to_owned).to_vec();
        let mut named = false;
        let mut words = rest.iter();
        while let Some(word) = words.next() {
            match word.as_str() {
                "--shard" | "--gather" | "--shards" => {
                    return Err(format!(
                        "`{word}`: the `shards` input shares a run out among runners, and `try` \
                         gives each job its part"
                    ));
                }
                "--changed" => {
                    let reference = words
                        .next()
                        .ok_or_else(|| format!("`{word}` needs a ref"))?;
                    if !plain(reference) || reference.starts_with('-') {
                        return Err(format!("`--changed {reference}` is not a ref"));
                    }
                    if let Some(dispatched) = &self.dispatch {
                        dispatch_changed_ref(reference, dispatched)?;
                    } else {
                        check_runner_ref(reference)?;
                    }
                    command.extend([word.clone(), reference.clone()]);
                    named = true;
                }
                "--budget" if self.shards.is_some() => {
                    return Err(
                        "`--budget` does not go with `shards`: each share runs its part to the \
                         end, which is what makes the run quick"
                            .to_owned(),
                    );
                }
                "--check" | "--list" | "--report" | "--tests" | "--fix-in" | "--write" => {
                    return Err(format!(
                        "`{word}` runs no break: it is for a local run, which reads the lists and the tree. A try run runs the breaks"
                    ));
                }
                "--minutes" => {
                    return Err(
                        "`--minutes`: a try run gives `--minutes 0` itself, so that the run goes to its end in one job"
                            .to_owned(),
                    );
                }
                "--budget" => {
                    let text = words
                        .next()
                        .ok_or_else(|| format!("`{word}` needs a value"))?;
                    check_mutate_budget(text)?;
                    command.extend([word.clone(), text.clone()]);
                }
                "--jobs" | "-j" | "--file" => {
                    command.push(word.clone());
                    command.push(
                        words
                            .next()
                            .ok_or_else(|| format!("`{word}` needs a value"))?
                            .clone(),
                    );
                    named |= word == "--file";
                }
                "--again" | "--no-compile-check" => command.push(word.clone()),
                option if option.starts_with('-') => {
                    return Err(format!(
                        "`{option}` is not an option a try run gives `mutate`: --jobs, --budget, \
                         --again, --no-compile-check and --file"
                    ));
                }
                name => {
                    command.push(name.to_owned());
                    named = true;
                }
            }
        }
        if !named {
            return Err(
                "name the breaks to run (`mutate step-12`, or a break's name, or the end of one, or `--changed REF`): the whole of every list is more than one job's time"
                    .to_owned(),
            );
        }
        if let (Some(shards), Some(directory)) = (self.shards, &self.gather) {
            // The shares' records say what they chose and ran: the
            // gathering is given nothing else.
            return Ok(vec![
                "mutate".to_owned(),
                "--gather".to_owned(),
                directory.clone(),
                "--shards".to_owned(),
                shards.to_string(),
            ]);
        }
        if let (Some(shards), Some(shard)) = (self.shards, self.shard) {
            command.extend(["--shard".to_owned(), format!("{shard}/{shards}")]);
        }
        Ok(command)
    }

    /// One of the nightly's jobs, as the nightly runs it.
    fn nightly_job(&self, verb: &str, rest: &[String]) -> Result<Vec<String>> {
        let added = !rest.is_empty()
            || self.count.is_some()
            || self.load.is_some()
            || self.cores.is_some()
            || self.against.is_some()
            || self.profile != "ci";
        if added {
            return Err(format!(
                "`{verb}` is a job of the nightly workflow and runs as it does there: no words \
                 after it, no --count, --load, --cores or --against, and the ci profile"
            ));
        }
        Ok(vec![verb.to_owned()])
    }

    /// `-E EXPR` for each filter.
    fn filter_arguments(&self) -> Vec<String> {
        self.filters
            .iter()
            .flat_map(|filter| ["-E".to_owned(), filter.clone()])
            .collect()
    }

    /// `words` for nextest, with `-E EXPR` for each filter where nextest
    /// reads it: before a `--` of the words' own, after which the words go
    /// to the test binary.
    fn with_filters(&self, mut words: Vec<String>) -> Vec<String> {
        let at = words
            .iter()
            .position(|word| word == "--")
            .unwrap_or(words.len());
        let mut nextest = self.filter_arguments();
        if self.show_output {
            // nextest runs the tests one at a time with it, so that their
            // output does not mix.
            nextest.push("--no-capture".to_owned());
        }
        words.splice(at..at, nextest);
        words
    }

    /// `perf -p CRATE…`: the crates' ignored `perf_` tests, in a release
    /// build, one at a time and with their output shown, and nothing else.
    /// A word after the crates narrows them further (nextest ANDs a test
    /// name with the filter).
    fn perf_tests(&self, packages: Vec<String>, others: Vec<String>) -> Result<Vec<String>> {
        if self.count.is_some() {
            return Err(
                "`--count` repeats a stress run: `perf -p CRATE` runs each perf test once"
                    .to_owned(),
            );
        }
        let profile = if self.profile == "dist" {
            "dist"
        } else {
            "release"
        };
        // nextest's `perf` profile: a measurement's limit is half an hour,
        // where tier 2's `ci` limit stops a test at 10 s.
        let mut command: Vec<String> = ["test", "--cargo-profile", profile, "--profile", "perf"]
            .map(str::to_owned)
            .to_vec();
        for package in packages {
            command.extend(["-p".to_owned(), package]);
        }
        command.extend(
            [
                "--run-ignored",
                "only",
                "-E",
                PERF_TESTS,
                "--no-capture",
                "--test-threads",
                "1",
            ]
            .map(str::to_owned),
        );
        command.extend(others);
        Ok(command)
    }

    /// `size`: `cargo xtask size`, which builds the binary and reports its
    /// size. The `profile` input chooses the build (`ci`, the input's default,
    /// is the command's own: the shipped `dist` build); a Linux runner builds
    /// the static target the budgets are of, unless `--target` says another.
    fn size(&self, rest: &[String]) -> Result<Vec<String>> {
        for (given, flag) in [
            (
                self.against.is_some(),
                "--against (it is `size`'s own `--against-main`)",
            ),
            (self.count.is_some(), "--count"),
            (self.load.is_some(), "--load"),
            (self.cores.is_some(), "--cores"),
        ] {
            if given {
                return Err(format!(
                    "`{flag}` does not go with `size`, which builds once"
                ));
            }
        }
        if let Some(word) = rest.iter().find(|word| word.as_str() == "--profile") {
            return Err(format!(
                "`{word}`: the `profile` input chooses the build, release or dist"
            ));
        }
        let mut command = vec!["size".to_owned()];
        command.extend(rest.iter().cloned());
        if self.profile != "ci" {
            command.extend(["--profile".to_owned(), self.profile.clone()]);
        }
        if cfg!(target_os = "linux") && !rest.iter().any(|word| word == "--target") {
            command.extend([
                "--target".to_owned(),
                crate::nonblocking::LINUX_TARGET.to_owned(),
            ]);
        }
        Ok(command)
    }

    /// `perf -p CRATE… --against REF`: the crates' ignored `perf_` tests of
    /// both trees, built once each and run in turn on this runner, and the
    /// measurements they print compared (`cargo xtask perf-ab`).
    /// `startup` with `against`: `startup --base`, both trees' `cineris`
    /// built in the profile and measured in turn, round by round, on one
    /// runner. The `count` input is each row's runs in a round, as it is
    /// for `startup` alone; `--rounds N` in the command, the rounds.
    fn startup_ab(&self, rest: &[String], against: &str) -> Result<Vec<String>> {
        if self.profile == "ci" {
            return Err(
                "start-up is measured on a release build: choose the release or the dist profile"
                    .to_owned(),
            );
        }
        if self.load.is_some() || self.cores.is_some() {
            return Err(
                "`--load` and `--cores` go with a stress run, not a start-up A/B".to_owned(),
            );
        }
        refuse_ab_inputs(rest)?;
        for (flag, why) in [
            (
                "--check",
                "it holds one tree to the budgets, and an A/B compares two",
            ),
            (
                "--budget",
                "it chooses the budgets, which an A/B holds neither tree to",
            ),
            (
                "--workspace",
                "an A/B measures both trees' rows in an empty directory",
            ),
        ] {
            if rest.iter().any(|word| word == flag) {
                return Err(format!("`{flag}` does not go with a start-up A/B: {why}"));
            }
        }
        let mut command: Vec<String> = [
            "startup",
            "--profile",
            &self.profile,
            "--base",
            AB_BASE,
            "--label",
            &self.label_of(against),
        ]
        .map(str::to_owned)
        .to_vec();
        if let Some(count) = self.count {
            command.extend(["--runs".to_owned(), count.to_string()]);
        }
        command.extend(rest.iter().cloned());
        Ok(command)
    }

    fn perf_ab(&self, rest: &[String], against: &str) -> Result<Vec<String>> {
        let (packages, names) = packages_and_others(rest)?;
        if packages.is_empty() {
            return Err(
                "`--against` with `perf` compares the crates' `perf_` tests: name them with -p \
                 (`perf` alone is the terminal's measurement, which has no other tree)"
                    .to_owned(),
            );
        }
        if self.load.is_some() || self.cores.is_some() {
            return Err(
                "`--load` and `--cores` go with a stress run, not a performance A/B".to_owned(),
            );
        }
        if let Some(word) = names.iter().find(|word| word.starts_with('-')) {
            return Err(format!(
                "`{word}`: a performance A/B takes the crates and the names of tests, and no \
                 other option"
            ));
        }
        let profile = if self.profile == "dist" {
            "dist"
        } else {
            "release"
        };
        let mut command: Vec<String> = [
            "perf-ab",
            "--base",
            AB_BASE,
            "--label",
            &self.label_of(against),
            "--cargo-profile",
            profile,
        ]
        .map(str::to_owned)
        .to_vec();
        if let Some(count) = self.count {
            command.extend(["--count".to_owned(), count.max(3).to_string()]);
        }
        for package in packages {
            command.extend(["-p".to_owned(), package]);
        }
        command.extend(names);
        Ok(command)
    }

    /// `scratch-test CRATE NAME.rs …`: the scratch file the job writes from
    /// the `scratch` input, run as `cargo xtask scratch-test` runs one, in
    /// the profile asked (`ci`, the input's default, adds none). With
    /// `against`, a measurement of both trees (`perf-ab --scratch`), which
    /// needs the file's ignored tests.
    fn scratch_test(&self, rest: &[String]) -> Result<Vec<String>> {
        let words = scratch_words(rest)?;
        let name = sent_scratch_name(&words.file)?;
        if self.load.is_some() || self.cores.is_some() {
            return Err(
                "`--load` and `--cores` go with a stress run, not a scratch test".to_owned(),
            );
        }
        let path = format!("{SCRATCH_FOLDER}/{name}.rs");
        let Some(against) = &self.against else {
            if self.count.is_some() {
                return Err(
                    "`--count` is the rounds of a scratch file's comparison: it goes with \
                     `--against`"
                        .to_owned(),
                );
            }
            let mut command = vec!["scratch-test".to_owned(), words.package.clone(), path];
            if self.profile != "ci" {
                command.extend(["--cargo-profile".to_owned(), self.profile.clone()]);
            }
            command.extend(words.flags());
            return Ok(command);
        };
        if !words.ignored {
            return Err(
                "a scratch file run `--against` a ref is a measurement of both trees: give \
                 `--ignored`, and the file's ignored tests are compared as `perf -p`'s are"
                    .to_owned(),
            );
        }
        if words.include_ignored {
            return Err(
                "`--include-ignored`: a scratch file's comparison runs its ignored tests alone \
                 (`--ignored`)"
                    .to_owned(),
            );
        }
        let profile = if self.profile == "dist" {
            "dist"
        } else {
            "release"
        };
        let mut command: Vec<String> = [
            "perf-ab",
            "--base",
            AB_BASE,
            "--label",
            &self.label_of(against),
            "--cargo-profile",
            profile,
        ]
        .map(str::to_owned)
        .to_vec();
        if let Some(count) = self.count {
            command.extend(["--count".to_owned(), count.max(3).to_string()]);
        }
        command.extend(["-p".to_owned(), words.package, "--scratch".to_owned(), path]);
        Ok(command)
    }

    /// Locally: reads the file a `scratch-test` command names with
    /// `read`, refuses one that is empty or too long, and puts its text in
    /// the `scratch` input and `NAME.rs` in its place in the command
    /// ([`scratch_name_of`]).
    fn read_scratch(&mut self, read: impl FnOnce(&Path) -> Result<String>) -> Result<()> {
        let Some((_, rest)) = self.words.split_first() else {
            return Ok(());
        };
        let words = scratch_words(rest)?;
        let file = Path::new(&words.file);
        let name = scratch_name_of(file)?;
        let text = read(file)?;
        check_scratch_text(&text, &words.file)?;
        let mut command = vec![
            "scratch-test".to_owned(),
            words.package.clone(),
            format!("{name}.rs"),
        ];
        command.extend(words.flags());
        self.words = command;
        self.scratch = Some(text);
        Ok(())
    }

    /// What an A/B's report calls the base: the label given (the ref as the
    /// dispatch was given it), else `against` ([`label_of`]).
    fn label_of(&self, against: &str) -> String {
        self.label.clone().unwrap_or_else(|| label_of(against))
    }

    /// The A/B run: `ab` against the tree the workflow checked out.
    fn ab(&self, verb: &str, rest: &[String], against: &str) -> Result<Vec<String>> {
        if verb != "test" || self.profile != "ci" {
            return Err(
                "`--against` compares the blocking jobs' tests of two refs: it goes with \
                 `test`, in the ci profile"
                    .to_owned(),
            );
        }
        if self.load.is_some() || self.cores.is_some() {
            return Err("`--load` and `--cores` go with a stress run, not an A/B run".to_owned());
        }
        let (job, rest) = job_words(rest)?;
        if let Some(job) = job {
            return self.job_ab(job, &rest, against);
        }
        let mut command: Vec<String> = [
            "ab",
            "--base",
            AB_BASE,
            "--label",
            &self.label_of(against),
            "--top",
            "20",
            "--keep-going",
        ]
        .map(str::to_owned)
        .to_vec();
        if let Some(count) = self.count {
            command.extend(["--count".to_owned(), count.max(2).to_string()]);
        }
        let (packages, others) = packages_and_others(&rest)?;
        for package in packages {
            command.extend(["-p".to_owned(), package]);
        }
        let others = self.with_filters(others);
        if !others.is_empty() {
            command.push("--".to_owned());
            command.extend(others);
        }
        Ok(command)
    }

    /// `test --job` with `against`: `ab --job`, the whole job of both trees
    /// round by round, with the setups `job` names, and `--minutes` so that
    /// it starts no round it would not finish within the job's limit.
    fn job_ab(&self, job: JobWords, rest: &[String], against: &str) -> Result<Vec<String>> {
        if self.show_output {
            return Err("`--capture no` does not go with a job A/B".to_owned());
        }
        let mut command: Vec<String> = [
            "ab",
            "--job",
            "--base",
            AB_BASE,
            "--label",
            &self.label_of(against),
            "--minutes",
            &JOB_AB_MINUTES.to_string(),
        ]
        .map(str::to_owned)
        .to_vec();
        if let Some(count) = self.count {
            command.extend(["--count".to_owned(), count.to_string()]);
        }
        for (flag, file) in [
            ("--setup-base", job.setup_base),
            ("--setup-head", job.setup_head),
        ] {
            if let Some(file) = file {
                command.extend([flag.to_owned(), file]);
            }
        }
        if job.keep_build {
            command.push("--keep-build".to_owned());
        }
        if let Some(side) = job.from_archive {
            command.extend(["--from-archive".to_owned(), side]);
        }
        let (packages, others) = packages_and_others(rest)?;
        for package in packages {
            command.extend(["-p".to_owned(), package]);
        }
        let others = self.with_filters(others);
        if !others.is_empty() {
            command.push("--".to_owned());
            command.extend(others);
        }
        Ok(command)
    }
}

/// The minutes a `mutate` run's step may take on a runner: its job's limit
/// in `try.yml` (90) less the room the steps before it take. The step has
/// this as its own limit, so that a run that overruns it fails and the
/// steps after it still upload what it found, which a job cancelled at its
/// limit does not.
const MUTATE_STEP_MINUTES: u64 = 80;

/// The room a `mutate --budget` leaves within its step: the baselines of
/// the class it is in, and the breaks under way when the budget is spent.
const MUTATE_BUDGET_ROOM: u64 = 30;

/// Refuses a `mutate --budget` longer than its step's limit allows: such a
/// run would be stopped by the runner, and everything it found lost.
fn check_mutate_budget(text: &str) -> Result<()> {
    let budget = crate::mutate::budget::parse_time(text)?;
    let most = MUTATE_STEP_MINUTES - MUTATE_BUDGET_ROOM;
    if budget > std::time::Duration::from_secs(most * 60) {
        return Err(format!(
            "`--budget {text}` is longer than a try run's `mutate` may take: {most} minutes at \
             most, within the step's {MUTATE_STEP_MINUTES}, so that the breaks under way finish \
             and the results are uploaded"
        ));
    }
    Ok(())
}

/// The minutes a job A/B on a runner may start rounds within: the job's
/// limit for it in `try.yml` (240) less a round's worth of room for the
/// last round, the summary and the upload.
const JOB_AB_MINUTES: u32 = 200;

// The rounds start within the run step's own limit for a job A/B (230).
const _: () = assert!(JOB_AB_MINUTES < 230);

/// The words of `test` that make an A/B a job A/B (`ab --job`), taken out
/// of the words that go to nextest.
#[derive(Debug, Default, PartialEq)]
struct JobWords {
    setup_base: Option<String>,
    setup_head: Option<String>,
    keep_build: bool,
    /// The side run from an archive of its tests, as `ab --job` takes it.
    from_archive: Option<String>,
}

/// `--job` and the options that go with it, out of `words` (before a `--` of
/// their own): `Some` when `--job` is there. An option of a job A/B without
/// `--job` is refused, and so is one given twice.
fn job_words(words: &[String]) -> Result<(Option<JobWords>, Vec<String>)> {
    let mut job = JobWords::default();
    let mut asked = false;
    let mut options = Vec::new();
    let mut rest = Vec::new();
    let mut iter = words.iter();
    while let Some(word) = iter.next() {
        match word.as_str() {
            "--" => {
                rest.push(word.clone());
                rest.extend(iter.by_ref().cloned());
            }
            "--job" => asked = true,
            "--keep-build" => {
                options.push(word.clone());
                job.keep_build = true;
            }
            "--from-archive" => {
                let side = iter
                    .next()
                    .ok_or_else(|| format!("`{word}` needs a side, base or head"))?;
                options.push(word.clone());
                if job.from_archive.replace(side.clone()).is_some() {
                    return Err(format!("`{word}` is given twice"));
                }
            }
            "--setup-base" | "--setup-head" => {
                let file = iter
                    .next()
                    .ok_or_else(|| format!("`{word}` needs a script's path in the tree"))?;
                options.push(word.clone());
                let slot = if word == "--setup-base" {
                    &mut job.setup_base
                } else {
                    &mut job.setup_head
                };
                if slot.replace(file.clone()).is_some() {
                    return Err(format!("`{word}` is given twice"));
                }
            }
            _ => rest.push(word.clone()),
        }
    }
    if !asked {
        if let Some(option) = options.first() {
            return Err(format!(
                "`{option}` is an option of a job A/B: it goes with `--job` (and `--against`)"
            ));
        }
        return Ok((None, rest));
    }
    Ok((Some(job), rest))
}

/// What an A/B run calls the other side in its report when no label says:
/// `against` as it was given, or a full commit hash's first twelve digits.
fn label_of(against: &str) -> String {
    if commit_hash(against) {
        against[..12].to_owned()
    } else {
        against.to_owned()
    }
}

/// `against` as a dispatch passes it: the full commit hash `resolve` gives
/// for the ref, as GitHub has it now, with the line that says so; a full
/// hash as it is, with nothing to say. A ref that does not resolve, or that
/// resolves to anything but a full hash, is an error naming the ref.
fn resolve_against(
    against: &str,
    resolve: impl FnOnce(&str) -> Result<String>,
) -> Result<(String, Option<String>)> {
    if commit_hash(against) {
        return Ok((against.to_owned(), None));
    }
    let resolved = resolve(against).map_err(|error| {
        format!(
            "`--against {against}` names no commit GitHub has: nothing was dispatched ({error})"
        )
    })?;
    let resolved = resolved.trim();
    if !commit_hash(resolved) {
        return Err(format!(
            "`--against {against}` resolved to `{resolved}`, which is not a full commit hash: \
             nothing was dispatched"
        ));
    }
    Ok((
        resolved.to_owned(),
        Some(format!(
            "against {against} is {} (resolved at dispatch)",
            &resolved[..12]
        )),
    ))
}

/// The inputs a dispatch sends: `against` resolved to its commit by
/// `resolve` ([`resolve_against`]), the ref as typed kept as the label the
/// report calls the base by (unless a label was given), and the line that
/// says so.
fn for_dispatch(
    mut inputs: Inputs,
    resolve: impl Fn(&str) -> Result<String>,
) -> Result<(Inputs, Option<String>)> {
    let mut said = Vec::new();
    if let Some(against) = inputs.against.take() {
        let (resolved, note) = resolve_against(&against, &resolve)?;
        if let Some(note) = note {
            let label = inputs.label.get_or_insert_with(|| against.clone());
            said.push(format!("{note}; the report calls it {label}"));
        }
        inputs.against = Some(resolved);
    }
    // `mutate --changed REF`: the diff is from the commit REF names at the
    // dispatch, as GitHub has it. The runner's checkout may hold no branch
    // of that name, and every share must choose from one diff.
    let mutate = inputs.words.first().is_some_and(|verb| verb == "mutate");
    if mutate
        && let Some(at) = inputs.words.iter().position(|word| word == "--changed")
        && let Some(reference) = inputs.words.get(at + 1).cloned()
    {
        let (resolved, note) = resolve_against(&reference, &resolve)
            .map_err(|error| error.replacen("--against", "--changed", 1))?;
        if let Some(note) = note {
            said.push(format!("--changed: {}", note.replacen("against ", "", 1)));
        }
        inputs.words[at + 1] = resolved;
    }
    Ok((inputs, (!said.is_empty()).then(|| said.join("\n"))))
}

/// `reference` as one segment of a URL's path: the characters of a ref's
/// name that need nothing kept as they are, `/` included (GitHub reads a
/// branch's slashes in a commit's path), and every other byte escaped.
fn url_path(reference: &str) -> String {
    let mut path = String::new();
    for byte in reference.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~/".contains(&byte) {
            path.push(char::from(byte));
        } else {
            path.push_str(&format!("%{byte:02X}"));
        }
    }
    path
}

/// The commit GitHub resolves `reference` to now: what the workflow's
/// checkout of the ref would take. Asked of GitHub and not of the local
/// repository: a desk's `main` may be behind GitHub's, and a copy of the
/// tree with no `.git` (the one `rx` builds in) has none.
/// GitHub answers with the hash alone when asked for it by its media type.
fn github_commit(reference: &str) -> Result<String> {
    crate::runs::gh(&[
        "api",
        "-H",
        "Accept: application/vnd.github.sha",
        &format!("repos/{{owner}}/{{repo}}/commits/{}", url_path(reference)),
    ])
}

/// The crates `words` name, in any of cargo's spellings (`-p x`,
/// `--package x`, `-px`, `--package=x`), and the rest of the words, which
/// go to nextest.
fn packages_and_others(words: &[String]) -> Result<(Vec<String>, Vec<String>)> {
    let mut packages = Vec::new();
    let mut others = Vec::new();
    let mut words = words.iter();
    while let Some(word) = words.next() {
        if word == "-p" || word == "--package" {
            packages.push(words.next().ok_or("`-p` needs a crate")?.clone());
        } else if let Some(package) = word.strip_prefix("--package=") {
            packages.push(package.to_owned());
        } else if let Some(package) = word.strip_prefix("-p").filter(|_| !word.starts_with("--")) {
            packages.push(package.to_owned());
        } else {
            others.push(word.clone());
        }
    }
    Ok((packages, others))
}

/// Refuses, from the tree, what a runner would find only after its build:
/// a crate named with `-p` that is not one of the workspace's `packages`
/// (cargo stops on it), and a name given to `perf -p CRATE` that no perf
/// test of the crates named holds (nextest finds no test and fails).
/// `perf_tests` lists a package's perf tests, each as the file that holds
/// it, its modules and its name ([`perf_tests_of`]). Only `test`, `stress`
/// and `perf` name crates this way.
fn check_with_tree(
    words: &[String],
    packages: &[Package],
    perf_tests: &dyn Fn(&Package) -> Result<Vec<PerfTest>>,
) -> Result<()> {
    let Some((verb, rest)) = words.split_first() else {
        return Ok(());
    };
    if verb == "scratch-test" {
        let words = scratch_words(rest)?;
        if !packages.iter().any(|package| package.name == words.package) {
            let mut names: Vec<&str> = packages
                .iter()
                .map(|package| package.name.as_str())
                .collect();
            names.sort_unstable();
            return Err(format!(
                "`{}` is no crate of this workspace, and the job would stop on it after the \
                 runner's set-up: its crates are {}. Nothing was dispatched.",
                words.package,
                names.join(", ")
            ));
        }
        return Ok(());
    }
    if !matches!(verb.as_str(), "test" | "stress" | "perf") {
        return Ok(());
    }
    let before: Vec<String> = rest
        .iter()
        .take_while(|word| *word != "--")
        .cloned()
        .collect();
    let after = rest.get(before.len() + 1..).unwrap_or_default();
    let (named, others) = packages_and_others(&before)?;
    let mut chosen = Vec::new();
    for name in &named {
        let Some(package) = packages.iter().find(|package| &package.name == name) else {
            let mut names: Vec<&str> = packages
                .iter()
                .map(|package| package.name.as_str())
                .collect();
            names.sort_unstable();
            return Err(format!(
                "`-p {name}` is no crate of this workspace, and cargo would stop on it after the \
                 runner's set-up: its crates are {}. Nothing was dispatched.",
                names.join(", ")
            ));
        };
        chosen.push(package);
    }
    if verb != "perf" || chosen.is_empty() {
        return Ok(());
    }
    let mut tests = Vec::new();
    for package in &chosen {
        tests.extend(perf_tests(package)?);
    }
    // The words of a `perf -p` that are not options, or an option's value,
    // choose tests by name, as nextest's own filter does: a part of the
    // test's path. With a filter expression (`-E`), nextest's own reading
    // of the two together decides, and none is checked here.
    if others.iter().any(|word| {
        ["-E", "--filter-expr", "--filterset"].contains(&word.as_str())
            || word.starts_with("--filter-expr=")
            || word.starts_with("--filterset=")
            || (word.starts_with("-E") && word.len() > 2)
    }) {
        return Ok(());
    }
    // The words after `--` go to nextest as names as well; an option's
    // value, written after it, is none.
    let mut names = Vec::new();
    let mut option_value = false;
    for word in others.iter().chain(after) {
        if std::mem::take(&mut option_value) {
        } else if word.starts_with('-') {
            option_value = TAKES_A_VALUE.contains(&word.as_str());
        } else {
            names.push(word);
        }
    }
    for name in names {
        if tests.iter().any(|test| test.may_be_named(name)) {
            continue;
        }
        let crates: Vec<&str> = chosen.iter().map(|package| package.name.as_str()).collect();
        let mut known: Vec<&str> = tests.iter().map(|test| test.name.as_str()).collect();
        known.sort_unstable();
        known.dedup();
        let listed = if known.is_empty() {
            "it has none".to_owned()
        } else {
            let shown = known.len().min(12);
            format!(
                "its perf tests are {}{}",
                known[..shown].join(", "),
                if known.len() > shown { ", …" } else { "" }
            )
        };
        return Err(format!(
            "`{name}` names no perf test of {}, and nextest would find none to run after a \
             release build: {listed}. Nothing was dispatched.",
            crates.join(", ")
        ));
    }
    Ok(())
}

/// The options of nextest (and of the test binaries, after `--`) that a
/// `perf -p` run may be given whose value is the word after them. Any
/// other option is a flag, and the word after it a name.
const TAKES_A_VALUE: [&str; 17] = [
    "--test-threads",
    "-j",
    "--partition",
    "--retries",
    "--run-ignored",
    "--message-format",
    "--message-format-version",
    "--status-level",
    "--final-status-level",
    "--failure-output",
    "--success-output",
    "--max-fail",
    "--features",
    "-F",
    "--target",
    "--no-tests",
    "--skip",
];

/// A `perf_` test as its source holds it: the words of its file's path
/// under the crate (`tests`, `it`, `search`), the modules it is in within
/// the file, and its name. nextest names it by its modules from the test
/// binary's root and its name, which these words cover.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PerfTest {
    pub(crate) path: Vec<String>,
    pub(crate) name: String,
}

impl PerfTest {
    /// Whether nextest's filter `name` (a part of a test's path, such as
    /// `search::perf_`, `perf_index` or `tui`) may choose this test. It
    /// takes what may: the last `::` part of `name` in the test's name,
    /// or in a word of its path, and every other part in a word of its path.
    fn may_be_named(&self, name: &str) -> bool {
        let parts: Vec<&str> = name.split("::").filter(|part| !part.is_empty()).collect();
        let Some((last, modules)) = parts.split_last() else {
            return true;
        };
        let in_path = |part: &str| self.path.iter().any(|word| word.contains(part));
        (self.name.contains(last) || in_path(last)) && modules.iter().all(|module| in_path(module))
    }
}

/// The `perf_` tests of `package`, read from the `.rs` files under its
/// folder in the tree at `root`: each `fn perf_…`, with the words of its
/// file's path and the `mod` names of the file (a test's own module may be
/// any of them; [`PerfTest::may_be_named`] asks only whether a word is
/// there).
fn perf_tests_of(root: &Path, package: &Package) -> Result<Vec<PerfTest>> {
    let folder = Path::new(&package.manifest)
        .parent()
        .map_or_else(|| root.to_path_buf(), |parent| root.join(parent));
    let mut sources = Vec::new();
    for file in crate::runs::files_under(&folder)? {
        if file.extension().is_none_or(|extension| extension != "rs")
            || file.components().any(|part| part.as_os_str() == "target")
        {
            continue;
        }
        let text = std::fs::read_to_string(&file)
            .map_err(|error| format!("reading {}: {error}", file.display()))?;
        let relative = file.strip_prefix(&folder).unwrap_or(&file).to_path_buf();
        sources.push((relative, text));
    }
    // A file that a `#[path = "…"] mod NAME;` includes is the module NAME
    // of the file that includes it, wherever it lies.
    let mut included = std::collections::BTreeMap::new();
    for (relative, text) in &sources {
        for (target, name) in path_modules_in(text) {
            let target = normal(&relative.parent().unwrap_or(Path::new("")).join(target));
            let mut words = module_words(relative);
            words.push(name);
            included.insert(target, words);
        }
    }
    let mut tests = Vec::new();
    for (relative, text) in &sources {
        let found = perf_tests_in(text);
        if found.is_empty() {
            continue;
        }
        let mut path = included
            .get(relative)
            .cloned()
            .unwrap_or_else(|| module_words(relative));
        path.extend(modules_in(text));
        for name in found {
            tests.push(PerfTest {
                path: path.clone(),
                name,
            });
        }
    }
    Ok(tests)
}

/// The modules a file under a crate's folder is, as a test's name in
/// nextest begins with them: its path, less the target's folder and root
/// (`src`, `src/bin/NAME`, `tests/NAME` or `tests/NAME.rs`, and the same
/// for `benches` and `examples`, whose NAME is the binary's, not a module)
/// and a `lib`, `main` or `mod` file's own name.
fn module_words(relative: &Path) -> Vec<String> {
    let mut words: Vec<String> = relative
        .with_extension("")
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    let target = match words.first().map(String::as_str) {
        Some("src") if words.get(1).is_some_and(|word| word == "bin") => 3,
        Some("src") => 1,
        Some("tests" | "benches" | "examples") => 2,
        _ => 0,
    };
    words.drain(..target.min(words.len()));
    if words
        .last()
        .is_some_and(|word| ["lib", "main", "mod"].contains(&word.as_str()))
    {
        words.pop();
    }
    words
}

/// The `#[path = "TARGET"] mod NAME;` of a file's text: each TARGET, as
/// written, and NAME.
fn path_modules_in(text: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    while let Some(line) = lines.next() {
        let Some(target) = line
            .strip_prefix("#[path")
            .and_then(|rest| rest.split('"').nth(1))
        else {
            continue;
        };
        // Other attributes may come between, such as a `#[cfg(…)]`.
        let Some(module) = lines.by_ref().find(|line| !line.starts_with("#[")) else {
            break;
        };
        let name = module
            .trim_start_matches("pub(crate) ")
            .trim_start_matches("pub ")
            .strip_prefix("mod ")
            .map(|rest| rest.trim_end_matches(';').trim_end_matches('{').trim());
        if let Some(name) = name.filter(|name| !name.is_empty()) {
            found.push((target.to_owned(), name.to_owned()));
        }
    }
    found
}

/// `path` with its `.` and `..` worked out, as far as it can be.
fn normal(path: &Path) -> std::path::PathBuf {
    let mut out = std::path::PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                if !out.pop() {
                    out.push("..");
                }
            }
            other => out.push(other),
        }
    }
    out
}

/// The names of the `fn perf_…` in a file's text.
fn perf_tests_in(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("fn perf_") {
        let after = &rest[at + 3..];
        let name: String = after
            .chars()
            .take_while(|character| character.is_alphanumeric() || *character == '_')
            .collect();
        found.push(name.clone());
        rest = &after[name.len()..];
    }
    found
}

/// The names of the inline `mod NAME {` of a file's text.
fn modules_in(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim_start();
            let line = line
                .strip_prefix("pub(crate) ")
                .or_else(|| line.strip_prefix("pub "))
                .unwrap_or(line);
            let name = line.strip_prefix("mod ")?;
            let name: String = name
                .chars()
                .take_while(|character| character.is_alphanumeric() || *character == '_')
                .collect();
            (!name.is_empty()).then_some(name)
        })
        .collect()
}

/// Where the job writes a scratch test's file, as a dry run shows it: the
/// job puts the runner's temporary folder in place of the variable.
const SCRATCH_FOLDER: &str = "$RUNNER_TEMP/scratch";

/// The most characters a scratch test's file may have. GitHub takes 65,535
/// characters of a dispatch's inputs in all, and Windows takes a variable
/// (the job reads the file from `TRY_SCRATCH`) of 32,767: this leaves the
/// other inputs room under both.
const SCRATCH_MOST: usize = 32_000;

/// The characters of `text`, as the limit counts them: in UTF-16 units, as
/// Windows counts a variable's length, so that a character outside the
/// Basic Multilingual Plane (an emoji in a string) counts twice.
fn characters(text: &str) -> usize {
    text.encode_utf16().count()
}

/// What the workflow's job is told when the `scratch` input is empty.
const NO_SCRATCH: &str = "the `scratch` input is empty: a `scratch-test` run takes its file's \
                          text from it. `cargo xtask try --scratch CRATE FILE --dispatch BRANCH` \
                          sends it; by hand, `-f scratch=\"$(cat FILE)\"`. A run with `-f \
                          commit=` of a commit from before scratch tests on runners does not \
                          know the input. Nothing was built";

/// The words of a `scratch-test` command after its verb.
#[derive(Debug, Clone, PartialEq)]
struct ScratchWords {
    package: String,
    /// The file: a path locally, `NAME.rs` in the job.
    file: String,
    ignored: bool,
    include_ignored: bool,
    no_capture: bool,
}

impl ScratchWords {
    /// The flags, in a fixed order.
    fn flags(&self) -> Vec<String> {
        [
            (self.ignored, "--ignored"),
            (self.include_ignored, "--include-ignored"),
            (self.no_capture, "--no-capture"),
        ]
        .into_iter()
        .filter(|(given, _)| *given)
        .map(|(_, flag)| flag.to_owned())
        .collect()
    }
}

/// Reads `scratch-test CRATE FILE [--ignored|--include-ignored]
/// [--no-capture]`'s words after the verb, and refuses any other.
fn scratch_words(rest: &[String]) -> Result<ScratchWords> {
    let mut positional = Vec::new();
    let mut words = ScratchWords {
        package: String::new(),
        file: String::new(),
        ignored: false,
        include_ignored: false,
        no_capture: false,
    };
    for word in rest {
        match word.as_str() {
            "--ignored" => words.ignored = true,
            "--include-ignored" => words.include_ignored = true,
            "--no-capture" => words.no_capture = true,
            flag if flag.starts_with('-') => {
                return Err(format!(
                    "`{flag}`: a try run's scratch test takes `--ignored`, `--include-ignored` \
                     and `--no-capture`, and the `profile` input for the build"
                ));
            }
            other => positional.push(other.to_owned()),
        }
    }
    if words.ignored && words.include_ignored {
        return Err(
            "`--ignored` and `--include-ignored` are two answers to one question: give one"
                .to_owned(),
        );
    }
    let [package, file] = <[String; 2]>::try_from(positional).map_err(|_| {
        "`scratch-test` takes a crate and a file: `scratch-test CRATE FILE [--ignored]`".to_owned()
    })?;
    words.package = package;
    words.file = file;
    Ok(words)
}

/// Refuses a scratch file's NAME that is not of `a-z`, `0-9` and `_`,
/// starting with a letter: the job writes `NAME.rs` in a folder of its own,
/// and no path, drive or other folder can be made of such a name.
fn check_scratch_name(name: &str) -> Result<()> {
    let mut characters = name.chars();
    let sound = characters
        .next()
        .is_some_and(|first| first.is_ascii_lowercase())
        && characters.all(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
        });
    if !sound {
        return Err(format!(
            "`{name}` is not a scratch file's name: a-z, 0-9 and _ only, starting with a letter. \
             Nothing was built"
        ));
    }
    if windows_device(name) {
        return Err(format!(
            "`{name}` is not a scratch file's name: Windows reads `{name}.rs` as a device, not \
             a file. Rename the file. Nothing was built"
        ));
    }
    Ok(())
}

/// Whether Windows takes `NAME.rs` for a device (`nul.rs` is the device
/// `NUL`): `con`, `prn`, `aux`, `nul`, and `com` or `lpt` with a digit.
fn windows_device(name: &str) -> bool {
    ["con", "prn", "aux", "nul"].contains(&name)
        || ["com", "lpt"].iter().any(|stem| {
            name.strip_prefix(stem)
                .is_some_and(|digit| digit.len() == 1 && digit.chars().all(|c| c.is_ascii_digit()))
        })
}

/// Locally: the NAME a scratch file is sent as, made of its file's name
/// as `scratch-test` makes its module ([`crate::scratch_test::module_name`]),
/// and checked ([`check_scratch_name`]).
fn scratch_name_of(file: &Path) -> Result<String> {
    let module = crate::scratch_test::module_name(file)?;
    let name = module.strip_prefix("scratch_").unwrap_or(&module);
    check_scratch_name(name).map_err(|error| {
        format!(
            "{} cannot be sent as a scratch test: {error}. Name the file another way",
            file.display()
        )
    })?;
    Ok(name.to_owned())
}

/// In the job: the NAME of the word `NAME.rs` a `scratch-test` command
/// holds, checked again ([`check_scratch_name`]): the command is an input,
/// and anyone who can dispatch may type it.
fn sent_scratch_name(word: &str) -> Result<&str> {
    let name = word.strip_suffix(".rs").ok_or_else(|| {
        format!(
            "`{word}`: a try run's scratch file is `NAME.rs`, its text in the `scratch` input \
             (`cargo xtask try --scratch CRATE FILE` sends both). Nothing was built"
        )
    })?;
    check_scratch_name(name)?;
    Ok(name)
}

/// Refuses a scratch file's text that is empty or over [`SCRATCH_MOST`]
/// characters, naming `what`.
fn check_scratch_text(text: &str, what: &str) -> Result<()> {
    if text.is_empty() {
        return Err(format!("{what} is empty: a scratch test has tests to run"));
    }
    let size = characters(text);
    if size > SCRATCH_MOST {
        return Err(format!(
            "{what} has {size} characters, and a try run takes a scratch file of {SCRATCH_MOST} \
             at most: GitHub takes 65,535 characters of a dispatch's inputs in all, and Windows \
             a variable of 32,767. Nothing was dispatched"
        ));
    }
    Ok(())
}

/// In the job: writes `text`, the `scratch` input, to `folder/NAME.rs`, NAME
/// checked from `word` ([`sent_scratch_name`]), and returns the file's path.
/// Nothing but that file, in that folder, is written.
fn write_scratch(folder: &Path, word: &str, text: Option<&str>) -> Result<std::path::PathBuf> {
    let name = sent_scratch_name(word)?;
    let text = text.filter(|text| !text.is_empty()).ok_or(NO_SCRATCH)?;
    check_scratch_text(text, "the `scratch` input")?;
    std::fs::create_dir_all(folder)
        .map_err(|error| format!("could not make {}: {error}", folder.display()))?;
    let path = folder.join(format!("{name}.rs"));
    std::fs::write(&path, text)
        .map_err(|error| format!("could not write {}: {error}", path.display()))?;
    Ok(path)
}

/// The variable the workflow gives the `scratch` input in.
const SCRATCH_VARIABLE: &str = "TRY_SCRATCH";

/// In the job: writes the `scratch` input, read with `variable` from
/// [`SCRATCH_VARIABLE`], to the runner's temporary folder (`RUNNER_TEMP`) as
/// the `NAME.rs` that `words`, the command's, name ([`write_scratch`]), and
/// puts its path in `command` in place of the one a dry run shows.
fn scratch_for_job(
    command: &mut [String],
    words: &[String],
    variable: impl Fn(&str) -> Option<String>,
) -> Result<()> {
    let runner_temp = variable("RUNNER_TEMP")
        .filter(|folder| !folder.is_empty())
        .ok_or(
            "a `scratch-test` run is a runner's: RUNNER_TEMP is not set. Locally, run `cargo \
             xtask scratch-test`, or `cargo xtask try --scratch CRATE FILE --dry-run`",
        )?;
    let word = scratch_words(words.get(1..).unwrap_or_default())?.file;
    let text = variable(SCRATCH_VARIABLE);
    let folder = Path::new(&runner_temp).join("scratch");
    let written = write_scratch(&folder, &word, text.as_deref())?;
    let placeholder = format!("{SCRATCH_FOLDER}/{word}");
    for argument in command {
        if *argument == placeholder {
            *argument = written.display().to_string();
        }
    }
    Ok(())
}

/// What the inputs come to: the inputs, the command the job runs, and what
/// is worth saying of how they were read.
#[derive(Debug)]
struct Plan {
    inputs: Inputs,
    command: Vec<String>,
    /// Lines to print before the command: the crates `--dependents` added,
    /// the commit, and in a dry run what the workflow's other inputs mean.
    notes: Vec<String>,
}

/// Reads the inputs, resolves `--dependents` (`packages` reads the
/// workspace's packages, and is asked only then) and makes the command, and
/// refuses what the job would refuse: all of it before anything is built.
fn plan(arguments: &[String], packages: impl FnOnce() -> Result<Vec<Package>>) -> Result<Plan> {
    let mut inputs = Inputs::parse(arguments)?;
    let mut notes = Vec::new();
    if inputs.dry_run
        && inputs
            .words
            .first()
            .is_some_and(|verb| verb == "scratch-test")
    {
        inputs.read_scratch(|file| {
            std::fs::read_to_string(file)
                .map_err(|error| format!("could not read {}: {error}", file.display()))
        })?;
    }
    if let Some(expanded) = inputs.resolve_dependents(packages)? {
        notes.push(expanded.said());
    }
    let command = if inputs.is_final() && inputs.part.is_none() {
        // A dry run or a dispatch of a final run: what each of its jobs
        // runs when nothing is left out, each checked as that job will check
        // it. A dispatch says what is left out once it has read the diff.
        let lines = inputs.final_lines()?;
        if inputs.dispatch.is_none() || inputs.full {
            notes.extend(lines);
        }
        if inputs.dispatch.is_none() {
            notes.push(
                "a dispatch leaves out what the branch's diff cannot affect, and says what; \
                 `--full` runs all of this"
                    .to_owned(),
            );
        }
        if !inputs.dry_run {
            return Err(NO_PART.to_owned());
        }
        Vec::new()
    } else if inputs.shared_out() {
        // A dry run or a dispatch of a run shared out: each share's job and
        // the gathering, each checked as that job will check it.
        notes.extend(inputs.share_lines()?);
        if !inputs.dry_run {
            return Err(NO_SHARE.to_owned());
        }
        Vec::new()
    } else {
        inputs.command()?
    };
    if let Some(commit) = &inputs.commit {
        notes.push(format!(
            "commit {commit}: the branch's side of the run is that commit, whose own `xtask` \
             runs the command"
        ));
    }
    if inputs.dry_run {
        if inputs.os.is_none() && !inputs.is_final() {
            notes.push(
                "os: not given, so both, a job on Linux and one on Windows (the workflow's \
                 default); `--os linux`, `windows` or `linux-22.04` runs one"
                    .to_owned(),
            );
        }
        if inputs.dispatch.is_none()
            && let Some(against) = inputs.against.as_deref()
            && !commit_hash(against)
        {
            notes.push(format!(
                "against {against}: `try --dispatch` would resolve it to its commit, as GitHub \
                 has it then, and pass the hash; a dry run asks GitHub nothing"
            ));
        }
        if let Some(text) = &inputs.scratch {
            notes.push(format!(
                "scratch: {}, {} characters, goes in the `scratch` input; the job writes it to \
                 {SCRATCH_FOLDER}/ and nowhere else",
                inputs.words.get(2).map_or("", String::as_str),
                characters(text)
            ));
        }
        if let Some(testkit @ ("profile" | "starts")) = inputs.testkit.as_deref()
            && inputs.against.is_some()
        {
            notes.push(format!(
                "testkit={testkit} is not set for an `against` run: the workflow leaves it out"
            ));
        }
        if inputs
            .words
            .first()
            .is_some_and(|verb| verb == "partial-landlock")
            && inputs.os.as_deref() != Some("linux-22.04")
        {
            notes.push(
                "partial-landlock runs on os=linux-22.04, the one runner whose kernel has the \
                 partial case"
                    .to_owned(),
            );
        }
    }
    Ok(Plan {
        inputs,
        command,
        notes,
    })
}

/// Whether a final run's part `part` may run here: its A/B is Windows', and
/// the others are Linux's. A job given another runner's part is a matrix
/// that went wrong, and must not measure the wrong system.
fn check_runner(part: &str, on_windows: bool) -> Result<()> {
    let wanted = FINAL_PARTS
        .iter()
        .find(|each| each.part == part)
        .ok_or_else(|| format!("`{part}` is not a part of a final run"))?;
    let windows = wanted.runs_on.starts_with("windows");
    if windows == on_windows {
        Ok(())
    } else {
        Err(format!(
            "part {part} of a final run is {}, which runs on {}, and this runner is {}: \
             nothing was built",
            wanted.what,
            wanted.runs_on,
            if on_windows { "Windows" } else { "Linux" }
        ))
    }
}

/// Whether the checked-out tree is the commit asked for: `head` is what
/// `HEAD` names there. A run that was asked for one commit must never
/// measure another.
fn check_checkout(commit: &str, head: &str) -> Result<()> {
    if head.trim() == commit {
        Ok(())
    } else {
        Err(format!(
            "the checkout is at {}, not at the commit asked for ({commit}): nothing was built",
            head.trim()
        ))
    }
}

/// The commit `HEAD` names in the tree at `root`.
fn head_commit(root: &Path) -> Result<String> {
    let output = std::process::Command::new("git")
        .args(["rev-parse", "HEAD"])
        .current_dir(root)
        .output()
        .map_err(|error| format!("could not ask git for HEAD: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "git could not say what HEAD is: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

/// `cargo xtask try …`
/// The arguments of `gh` that dispatch the `try` workflow on `branch` with
/// `inputs`: each input that is set, as `-f name=value`, and nothing for
/// one left at its default.
fn dispatch_arguments(branch: &str, inputs: &Inputs) -> Vec<String> {
    let mut arguments: Vec<String> = ["workflow", "run", "try", "--ref", branch]
        .map(str::to_owned)
        .to_vec();
    let mut field = |name: &str, value: String| {
        arguments.push("-f".to_owned());
        arguments.push(format!("{name}={value}"));
    };
    field("command", inputs.words.join(" "));
    if let Some(os) = &inputs.os {
        field("os", os.clone());
    }
    if inputs.profile != "ci" {
        field("profile", inputs.profile.clone());
    }
    for (name, value) in [
        ("count", inputs.count.map(|value| value.to_string())),
        ("load", inputs.load.map(|value| value.to_string())),
        ("cores", inputs.cores.map(|value| value.to_string())),
    ] {
        if let Some(value) = value {
            field(name, value);
        }
    }
    if !inputs.filters.is_empty() {
        field("filter", inputs.filters.join("; "));
    }
    if let Some(against) = &inputs.against {
        field("against", against.clone());
    }
    if let Some(label) = &inputs.label {
        field("label", label.clone());
    }
    if let Some(commit) = &inputs.commit {
        field("commit", commit.clone());
    }
    if let Some(narrow) = &inputs.narrow {
        field("narrow", narrow.word());
    }
    if let Some(shards) = inputs.shards {
        field("shards", shards.to_string());
    }
    if inputs.show_output {
        field("capture", "no".to_owned());
    }
    if let Some(testkit) = inputs
        .testkit
        .as_deref()
        .filter(|testkit| *testkit != "none")
    {
        field("testkit", testkit.to_owned());
    }
    if let Some(text) = &inputs.scratch {
        field("scratch", text.clone());
    }
    arguments
}

/// The dispatch's arguments as they are printed: a scratch file's text is
/// said by its size, not shown.
fn shown_arguments(arguments: &[String]) -> Vec<String> {
    arguments
        .iter()
        .map(|argument| match argument.strip_prefix("scratch=") {
            Some(text) => format!("scratch=<{} characters>", characters(text)),
            None => argument.clone(),
        })
        .collect()
}

/// The runs of `after` that are not in `before`: the ones a dispatch made.
fn new_runs(before: &[u64], after: &[u64]) -> Vec<u64> {
    after
        .iter()
        .filter(|run| !before.contains(run))
        .copied()
        .collect()
}

/// The ids of the `try` workflow's latest dispatched runs on `branch`.
fn dispatched_runs(branch: &str) -> Result<Vec<u64>> {
    let listed = crate::runs::gh(&[
        "run",
        "list",
        "--workflow",
        "try",
        "--branch",
        branch,
        "--event",
        "workflow_dispatch",
        "--limit",
        "20",
        "--json",
        "databaseId",
    ])?;
    let value: serde_json::Value =
        serde_json::from_str(&listed).map_err(|error| format!("gh run list: {error}"))?;
    Ok(value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|run| run.get("databaseId")?.as_u64())
        .collect())
}

/// The runs of `listed` (`gh run list --json databaseId,status,createdAt`)
/// that may have sat queued with no jobs past `limit_minutes` at `now`: those
/// not finished and older than the limit. Whether a job of one has started is
/// asked of each after ([`crate::runs::queued_note`]).
fn waiting_too_long(listed: &str, now: u64, limit_minutes: u64) -> Result<Vec<u64>> {
    let value: serde_json::Value =
        serde_json::from_str(listed).map_err(|error| format!("gh run list: {error}"))?;
    Ok(value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|run| {
            let id = run.get("databaseId")?.as_u64()?;
            let status = run.get("status")?.as_str()?;
            let created = crate::runs::seconds_of(run.get("createdAt")?.as_str()?)?;
            crate::runs::sat_queued(status, created, now, 0, limit_minutes).map(|_| id)
        })
        .collect())
}

/// What to say of each run of the `try` workflow on `branch` that has sat
/// queued with no jobs for longer than `limit_minutes`: the dispatch's own is
/// new, and an earlier one that GitHub has not given a runner says the new
/// one may wait as long.
fn queued_on(branch: &str, limit_minutes: u64) -> Result<Vec<String>> {
    let listed = crate::runs::gh(&[
        "run",
        "list",
        "--workflow",
        "try",
        "--branch",
        branch,
        "--limit",
        "20",
        "--json",
        "databaseId,status,createdAt",
    ])?;
    let now = crate::runs::now_seconds();
    let mut notes = Vec::new();
    for run in waiting_too_long(&listed, now, limit_minutes)? {
        let viewed = crate::runs::gh(&[
            "run",
            "view",
            &run.to_string(),
            "--json",
            "workflowName,status,createdAt,jobs",
        ])?;
        notes.extend(crate::runs::queued_note(&viewed, run, now, limit_minutes)?);
    }
    Ok(notes)
}

/// Dispatches the workflow on `branch` with `inputs`, and prints the run it
/// made: the runs dispatched on the branch are listed before and after, and
/// the new one is the one this made. GitHub lists a run a few seconds
/// after it is dispatched, so the list is asked again, every two seconds,
/// for at most a minute. Two runs dispatched on the branch at once are both
/// named.
#[expect(
    clippy::disallowed_methods,
    reason = "a command at a desk that waits for GitHub to list a run it dispatched, not a test"
)]
fn dispatch(branch: &str, inputs: &Inputs) -> Result<()> {
    let before = dispatched_runs(branch)?;
    let arguments = dispatch_arguments(branch, inputs);
    println!("$ gh {}", shown_arguments(&arguments).join(" "));
    let sent: Vec<&str> = arguments.iter().map(String::as_str).collect();
    crate::runs::gh(&sent)?;
    for _ in 0..30 {
        let made = new_runs(&before, &dispatched_runs(branch)?);
        if !made.is_empty() {
            for run in &made {
                println!(
                    "dispatched: run {run}. Wait for it with `gh run watch {run}`, and read \
                     it with `cargo xtask try-result {run}`."
                );
            }
            if made.len() > 1 {
                println!(
                    "{} runs appeared on {branch} since the dispatch: another was dispatched \
                     at the same moment. Tell them apart by their inputs (`gh run view RUN`).",
                    made.len()
                );
            }
            let limit = inputs
                .queued_warn
                .unwrap_or(crate::runs::QUEUED_WARN_MINUTES);
            match queued_on(branch, limit) {
                Ok(notes) => {
                    for note in notes {
                        println!("{note}");
                    }
                }
                Err(error) => println!("(could not look for runs that sat queued: {error})"),
            }
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
    Err(format!(
        "the workflow was dispatched on {branch}, and no new run of it was listed within a \
         minute: `gh run list --workflow try --branch {branch}` shows it when GitHub does"
    ))
}

/// The variable that names the file a job's whole output goes to: set by
/// `try.yml`'s Windows step.
const LOG_VARIABLE: &str = "TRY_LOG";

/// Runs `command` with its output, both streams in the order they are
/// written, in the file `log`, waits for it and for nothing else, and gives
/// its exit code.
///
/// The output goes to a file and not through a pipe because a pipe ends only
/// when every process that holds it has closed it, and a process a test
/// started and left behind holds what the test was given. A final run once
/// waited 13 minutes after its report, until its step's limit, for one `git`
/// (run 51406134985).
fn logged(command: &mut std::process::Command, log: &Path) -> Result<ExitCode> {
    let failed = |error: std::io::Error| format!("the run's log {}: {error}", log.display());
    let file = std::fs::File::create(log).map_err(failed)?;
    let same = file.try_clone().map_err(failed)?;
    let status = command
        .env_remove(LOG_VARIABLE)
        .stdout(file)
        .stderr(same)
        .status()
        .map_err(|error| format!("could not run the command: {error}"))?;
    // A code this process cannot give, or a run something ended, is a
    // failure and never 0.
    Ok(match status.code() {
        Some(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        None => ExitCode::FAILURE,
    })
}

pub(crate) fn main(arguments: &[String]) -> ExitCode {
    if let Some(log) = std::env::var_os(LOG_VARIABLE).filter(|log| !log.is_empty()) {
        let ended = std::env::current_exe()
            .map_err(|error| format!("could not find this xtask to run it again: {error}"))
            .and_then(|exe| {
                logged(
                    std::process::Command::new(exe).arg("try").args(arguments),
                    Path::new(&log),
                )
            });
        return ended.unwrap_or_else(|message| {
            eprintln!("xtask: {message}");
            ExitCode::FAILURE
        });
    }
    match run(arguments) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("xtask: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(arguments: &[String]) -> Result<ExitCode> {
    let read = || Ok(crate::workspace::metadata(&crate::workspace::root())?.packages);
    let plan = plan(arguments, read)?;
    if plan.inputs.dry_run {
        // A dry run, or a dispatch, which is checked as one is: what only
        // the tree can say, before a runner spends a build on it.
        check_with_tree(&plan.inputs.words, &read()?, &|package| {
            perf_tests_of(&crate::workspace::root(), package)
        })?;
    }
    for note in &plan.notes {
        println!("{note}");
    }
    if let Some(branch) = plan.inputs.dispatch.clone() {
        let (inputs, said) = for_dispatch(plan.inputs, github_commit)?;
        if let Some(said) = said {
            println!("{said}");
        }
        let inputs = if inputs.is_final() {
            narrowed_dispatch(inputs, &branch)?
        } else {
            inputs
        };
        // A final run's jobs are said above.
        if !inputs.is_final() && !inputs.shared_out() {
            println!("$ cargo xtask {}", inputs.command()?.join(" "));
        }
        return dispatch(&branch, &inputs).map(|()| ExitCode::SUCCESS);
    }
    if !plan.command.is_empty() {
        println!("$ cargo xtask {}", plan.command.join(" "));
    }
    if plan.inputs.dry_run {
        println!("(a dry run: nothing was built or run)");
        return Ok(ExitCode::SUCCESS);
    }
    if let Some(part) = &plan.inputs.part {
        check_runner(part, cfg!(windows))?;
    }
    if let Some(commit) = &plan.inputs.commit {
        check_checkout(commit, &head_commit(&crate::workspace::root())?)?;
    }
    if let Some(part) = plan.inputs.part.clone() {
        return final_job(&plan.inputs, &part);
    }
    let mut plan = plan;
    if plan
        .inputs
        .words
        .first()
        .is_some_and(|verb| verb == "scratch-test")
    {
        scratch_for_job(&mut plan.command, &plan.inputs.words, |name| {
            std::env::var(name).ok()
        })?;
    }
    let plan = plan;
    if reads_the_corpus(&plan.command) {
        // A measurement of real code reads the pinned corpus: the same
        // bytes on a runner as at a desk. It is fetched, or found in place
        // and checked, before anything is built.
        crate::corpus::ensure_for_try()?;
    }
    crate::steps::append_job_summary(&format!(
        "### `cargo xtask {}`\n\n{}",
        plan.command.join(" "),
        plan.notes
            .iter()
            .map(|note| format!("{note}\n\n"))
            .collect::<String>()
    ));
    let (first, rest) = plan.command.split_first().ok_or("nothing to run")?;
    // Its exit code says more than pass or fail.
    if first == "mutate" {
        return Ok(crate::mutate::main(rest));
    }
    let variables = variables_for(first, plan.inputs.commit.as_deref());
    if !variables.is_empty() {
        return run_as_child(&plan.command, &variables);
    }
    crate::run(first, rest).map(|()| ExitCode::SUCCESS)
}

/// What a final run of `head` against `base` (a commit's hash) runs, read
/// from the repository at `url` and from this tree, with how many crates
/// the workspace has. Whatever goes wrong is a full run that says so.
fn decide_final(
    url: Result<String>,
    head: &str,
    base: Option<&str>,
    earlier: Option<&Earlier>,
) -> (Decision, usize) {
    let root = crate::workspace::root();
    let tree = match Tree::read(&root) {
        Ok(tree) => tree,
        Err(error) => return (Decision::full(&error), 0),
    };
    let crates = tree.crates();
    let decided = || -> Result<Decision> {
        let base = base.filter(|base| commit_hash(base)).ok_or(
            "the job was not given the commit it compares with, and a branch's name may have \
             moved",
        )?;
        let url = url?;
        let folder = crate::workspace::metadata(&root)?
            .target_directory
            .join("final")
            .join("commits.git");
        let commits = Commits::fetch(&folder, &url, &[head, base])?;
        let Some(earlier) = earlier else {
            return Ok(final_run::decide(&tree, &commits, head, base, None));
        };
        match Commits::fetch(&folder, &url, &[&earlier.head, &earlier.base]) {
            Ok(commits) => Ok(final_run::decide(
                &tree,
                &commits,
                head,
                base,
                Some(earlier),
            )),
            Err(error) => {
                let mut decision = final_run::decide(&tree, &commits, head, base, None);
                decision.not_reused = Some(error);
                Ok(decision)
            }
        }
    };
    (decided().unwrap_or_else(|why| Decision::full(&why)), crates)
}

/// The inputs of a final run as they are dispatched: whole with `--full`,
/// and otherwise allowed to leave out what the diff cannot affect, and to
/// stand on the run `--reuse` names. It prints what the jobs will find,
/// which each of them works out again from its own tree: what is printed
/// here binds none of them.
fn narrowed_dispatch(mut inputs: Inputs, branch: &str) -> Result<Inputs> {
    if inputs.full {
        println!("FULL final run (asked for with --full)");
        return Ok(inputs);
    }
    let earlier = match inputs.reuse {
        Some(run) => Some(final_run::earlier_of(run, &final_run::read_halves(run)?)?),
        None => None,
    };
    let head = match &inputs.commit {
        Some(commit) => commit.clone(),
        None => github_commit(branch)?.trim().to_owned(),
    };
    let url = crate::runs::gh(&["api", "repos/{owner}/{repo}", "--jq", ".clone_url"])
        .map(|url| url.trim().to_owned());
    let (decision, crates) = decide_final(url, &head, inputs.against.as_deref(), earlier.as_ref());
    for line in decision.lines(crates) {
        println!("{line}");
    }
    println!("(each job works this out again from its own checkout, and runs what it finds)");
    inputs.narrow = Some(earlier.map_or(Narrow::Diff, Narrow::Reuse));
    Ok(inputs)
}

/// What the `narrow` input lets a job do: leave out what the diff cannot
/// affect, and stand on the A/B it names. An input that is empty, or that
/// this does not read, is the whole run.
fn allowed(narrow: Option<&Narrow>) -> std::result::Result<Option<&Earlier>, Decision> {
    match narrow {
        None => Err(Decision::full(
            "the run was not asked to leave anything out",
        )),
        Some(Narrow::Unread(why)) => Err(Decision::full(&format!(
            "what the run was asked to leave out was not read: {why}"
        ))),
        Some(Narrow::Diff) => Ok(None),
        Some(Narrow::Reuse(earlier)) => Ok(Some(earlier)),
    }
}

/// A job of a final run: works out what its part runs, says it, runs it,
/// and, for a half of the A/B, leaves the record of what it did.
fn final_job(inputs: &Inputs, part: &str) -> Result<ExitCode> {
    let root = crate::workspace::root();
    let head = head_commit(&root)?;
    let (decision, crates) = match allowed(inputs.narrow.as_ref()) {
        Err(whole) => (whole, 0),
        Ok(earlier) => decide_final(repository_url(), &head, inputs.against.as_deref(), earlier),
    };
    let said = decision.lines(crates);
    for line in &said {
        println!("{line}");
    }
    crate::steps::append_job_summary(&format!("```text\n{}\n```\n\n", said.join("\n")));

    let Some(half) = Half::of_part(part) else {
        let runs = if part == "size" {
            decision.size
        } else {
            decision.tests
        };
        if !runs {
            println!("part {part}: nothing to run");
            return Ok(ExitCode::SUCCESS);
        }
        return run_final_command(inputs, part, None);
    };
    // The base is what the A/B builds, whatever the input called it.
    let base = head_commit(&root.join(AB_BASE))?;
    if let Some(against) = inputs.against.as_deref().filter(|text| commit_hash(text)) {
        check_checkout(against, &base)?;
    }
    let mut record = Record {
        part: half.part().to_owned(),
        head,
        base,
        label: inputs.label_of(inputs.against.as_deref().unwrap_or(FINAL_AGAINST)),
        crates: None,
        did: Did::Began,
        said,
    };
    let selected = match decision.ab {
        Ab::Full(_) => None,
        Ab::Crates { crates, .. } => Some(crates),
        Ab::Skipped => {
            record.did = Did::Skipped;
            record.write(&root)?;
            println!("part {part}: nothing to run");
            return Ok(ExitCode::SUCCESS);
        }
        Ab::Reused(earlier) => {
            println!("part {part}: not run, run {}'s A/B stands", earlier.run);
            record.crates.clone_from(&earlier.ran);
            record.did = Did::Reused(earlier);
            record.write(&root)?;
            return Ok(ExitCode::SUCCESS);
        }
    };
    if half == Half::System {
        println!(
            "(tier 1 in this job's own tables is the start probe's tests, which measure this \
             runner; `try-result` leaves them out)"
        );
    }
    record.crates.clone_from(&selected);
    record.write(&root)?;
    let ended = run_final_command(inputs, part, selected.as_deref())?;
    if ended == ExitCode::SUCCESS {
        record.did = Did::Ran;
    }
    // Written again whatever happened: the A/B may clear its folder.
    record.write(&root)?;
    Ok(ended)
}

/// Runs a final run's part, of `crates` or of every crate.
fn run_final_command(inputs: &Inputs, part: &str, crates: Option<&[String]>) -> Result<ExitCode> {
    let command = inputs.for_part(part, crates)?.command()?;
    let shown = format!("cargo xtask {}", command.join(" "));
    println!("$ {shown}");
    crate::steps::append_job_summary(&format!("### `{shown}`\n\n"));
    let verb = command.first().map_or("", String::as_str);
    run_as_child(&command, &variables_for(verb, inputs.commit.as_deref()))
}

/// The repository a runner's job is of.
fn repository_url() -> Result<String> {
    let variable = |name: &str| {
        std::env::var(name)
            .ok()
            .filter(|value| !value.is_empty())
            .ok_or_else(|| format!("{name} is not set: not a runner's job"))
    };
    Ok(format!(
        "{}/{}",
        variable("GITHUB_SERVER_URL")?,
        variable("GITHUB_REPOSITORY")?
    ))
}

/// The variable that tells the tests their directories may be left on a
/// hosted runner (`cineris_testkit::scratch::KEEP`, which a test holds this
/// to).
const KEEP_DIRECTORIES: &str = "CINERIS_TESTKIT_KEEP_DIRECTORIES";

/// The variables a command needs set: [`commit_variable`]'s, and for the
/// runs of the tests as the blocking job makes them (`ci`, the tiers' run;
/// `ab`, an A/B of the tests or of the whole job) [`KEEP_DIRECTORIES`], so
/// that they measure the job as it is. A stress run and a break's are not
/// told, and remove what their tests made: they repeat the tests.
fn variables_for<'a>(verb: &str, commit: Option<&'a str>) -> Vec<(&'static str, &'a str)> {
    let mut variables: Vec<(&'static str, &'a str)> =
        commit_variable(verb, commit).into_iter().collect();
    if matches!(verb, "ci" | "ab") {
        variables.push((KEEP_DIRECTORIES, "1"));
    }
    variables
}

/// The variable a command run for `commit` needs set to it, when the
/// command reads the commit it measured from the environment: `size` writes
/// `GITHUB_SHA` in its record, which on a runner is the head of the ref the
/// run was dispatched on, not the commit checked out. The workflow cannot
/// set it (GitHub's own `GITHUB_*` variables are not overridden), so `try`
/// runs the command as a child of its own with it set.
fn commit_variable<'a>(verb: &str, commit: Option<&'a str>) -> Option<(&'static str, &'a str)> {
    match (verb, commit) {
        ("size", Some(commit)) => Some(("GITHUB_SHA", commit)),
        _ => None,
    }
}

/// `cargo xtask COMMAND…` as a child of this `xtask`, with `variables`
/// set, and its exit code.
fn run_as_child(command: &[String], variables: &[(&str, &str)]) -> Result<ExitCode> {
    let exe = std::env::current_exe()
        .map_err(|error| format!("could not find this xtask to run it again: {error}"))?;
    let status = std::process::Command::new(exe)
        .args(command)
        .envs(variables.iter().copied())
        .status()
        .map_err(|error| format!("could not run `cargo xtask {}`: {error}", command.join(" ")))?;
    Ok(if status.success() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// Whether a command is the crates' ignored `perf_` tests (`perf -p CRATE`,
/// alone or as a comparison of two trees), or a scratch file's ignored tests
/// (a measurement, alone or compared), which may measure the corpus of real
/// code.
fn reads_the_corpus(command: &[String]) -> bool {
    command.first().is_some_and(|verb| verb == "scratch-test")
        && command
            .iter()
            .any(|word| word == "--ignored" || word == "--include-ignored")
        || command.first().is_some_and(|verb| verb == "perf-ab")
        || command.first().is_some_and(|verb| verb == "test")
            && command
                .windows(2)
                .any(|pair| pair[0] == "--profile" && pair[1] == "perf")
}

#[cfg(test)]
mod tests {
    use super::{
        Earlier, FINAL_PARTS, Half, Inputs, NIGHTLY_JOBS, Narrow, PerfTest, SCRATCH_VARIABLE,
        check_checkout, check_runner, check_runner_ref, check_scratch_name, check_with_tree,
        dispatch_arguments, for_dispatch, job_words, label_of, module_words, modules_in, new_runs,
        path_modules_in, perf_tests_in, perf_tests_of, plan, resolve_against, scratch_for_job,
        scratch_name_of, sent_scratch_name, shown_arguments, url_path, waiting_too_long,
        write_scratch,
    };
    use crate::workspace::{DepKind, Dependency, Package};
    use std::path::Path;

    #[test]
    fn a_dispatch_passes_each_input_that_is_set_and_no_other() {
        let parse = |words: &[&str]| {
            Inputs::parse(
                &words
                    .iter()
                    .map(|word| (*word).to_owned())
                    .collect::<Vec<_>>(),
            )
        };
        let inputs = parse(&[
            "--command",
            "test -p cineris-core",
            "--os",
            "windows",
            "--against",
            "main",
            "--count",
            "5",
            "--filter",
            "test(/a/); test(=b)",
            "--testkit",
            "none",
            "--dispatch",
            "my-branch",
        ])
        .unwrap();
        assert!(inputs.dry_run, "a dispatch is checked as a dry run is");
        assert_eq!(
            dispatch_arguments("my-branch", &inputs),
            [
                "workflow",
                "run",
                "try",
                "--ref",
                "my-branch",
                "-f",
                "command=test -p cineris-core",
                "-f",
                "os=windows",
                "-f",
                "count=5",
                "-f",
                "filter=test(/a/); test(=b)",
                "-f",
                "against=main",
            ]
        );
        let other = parse(&[
            "--command",
            "startup",
            "--profile",
            "dist",
            "--capture",
            "no",
            "--testkit",
            "starts",
            "--dispatch",
            "b",
        ])
        .unwrap();
        let said = dispatch_arguments("b", &other).join(" ");
        assert!(said.contains("-f profile=dist"), "{said}");
        assert!(said.contains("-f capture=no"), "{said}");
        assert!(said.contains("-f testkit=starts"), "{said}");
        assert!(parse(&["--command", "test", "--dispatch", "a b"]).is_err());
    }

    #[test]
    fn against_is_resolved_to_its_commit_at_dispatch_and_a_hash_passes_as_it_is() {
        let asked = std::cell::RefCell::new(Vec::new());
        let github = |reference: &str| {
            asked.borrow_mut().push(reference.to_owned());
            Ok(format!("{HASH}\n"))
        };
        assert_eq!(
            resolve_against("main", github),
            Ok((
                HASH.to_owned(),
                Some("against main is 0123456789ab (resolved at dispatch)".to_owned())
            ))
        );
        assert_eq!(asked.borrow().as_slice(), ["main"]);
        // A full hash is not asked about.
        let other = "fedcba9876543210fedcba9876543210fedcba98";
        assert_eq!(
            resolve_against(other, |_| Err("not asked".to_owned())),
            Ok((other.to_owned(), None))
        );
        // A ref GitHub does not know, and an answer that is not a hash.
        let error = resolve_against("no-such-branch", |_| Err("HTTP 422".to_owned())).unwrap_err();
        assert!(
            error.contains("`--against no-such-branch` names no commit")
                && error.contains("nothing was dispatched")
                && error.contains("HTTP 422"),
            "{error}"
        );
        let error = resolve_against("main", |_| Ok("0123abc".to_owned())).unwrap_err();
        assert!(error.contains("not a full commit hash"), "{error}");
        // The workflow and `try` take the hash as `against`, and the report
        // calls it by its first twelve digits.
        let command = try_command(&["--command", "test -p x", "--against", HASH]).unwrap();
        assert!(
            command.starts_with("ab --base ../ab-base --label 0123456789ab --top 20"),
            "{command}"
        );
        let command = try_command(&["--command", "perf -p x", "--against", HASH]).unwrap();
        assert!(command.contains("--label 0123456789ab "), "{command}");
        assert_eq!(label_of("main"), "main");
        // What is dispatched is the hash, and nothing is when the ref does
        // not resolve.
        let inputs = Inputs::parse(
            &["--command", "test", "--against", "main", "--dispatch", "b"].map(str::to_owned),
        )
        .unwrap();
        let (inputs, said) = for_dispatch(inputs, |_| Ok(HASH.to_owned())).unwrap();
        assert_eq!(
            said.as_deref(),
            Some("against main is 0123456789ab (resolved at dispatch); the report calls it main")
        );
        let sent = dispatch_arguments("b", &inputs).join(" ");
        assert!(
            sent.ends_with(&format!("-f against={HASH} -f label=main")),
            "{sent}"
        );
        // On the runner: the hash is the ref checked out, and the name the
        // user typed is what the report calls it, `-f against=main` and all.
        let command = try_command(&[
            "--command",
            "test -p x",
            "--against",
            HASH,
            "--label",
            "main",
        ])
        .unwrap();
        assert!(
            command.starts_with("ab --base ../ab-base --label main --top 20"),
            "{command}"
        );
        let command = try_command(&[
            "--command",
            "perf -p x",
            "--against",
            HASH,
            "--label",
            "main",
        ])
        .unwrap();
        assert!(command.contains("--label main "), "{command}");
        assert!(
            try_command(&["--command", "test", "--label", "main"])
                .unwrap_err()
                .contains("goes with `--against`")
        );
        // A label given is kept, and a hash given needs none.
        let inputs = Inputs::parse(
            &[
                "--command",
                "test",
                "--against",
                "main",
                "--label",
                "trunk",
                "--dispatch",
                "b",
            ]
            .map(str::to_owned),
        )
        .unwrap();
        let (inputs, _) = for_dispatch(inputs, |_| Ok(HASH.to_owned())).unwrap();
        assert_eq!(inputs.label.as_deref(), Some("trunk"));
        let inputs = Inputs::parse(
            &["--command", "test", "--against", HASH, "--dispatch", "b"].map(str::to_owned),
        )
        .unwrap();
        let (inputs, said) = for_dispatch(inputs, |_| Err("not asked".to_owned())).unwrap();
        assert_eq!((inputs.label, said), (None, None));
        let inputs = Inputs::parse(
            &["--command", "test", "--against", "gone", "--dispatch", "b"].map(str::to_owned),
        )
        .unwrap();
        assert!(for_dispatch(inputs, |_| Err("HTTP 422".to_owned())).is_err());
        assert_eq!(url_path("step/x-1.2"), "step/x-1.2");
        assert_eq!(url_path("a#b&c"), "a%23b%26c");
    }

    #[test]
    fn a_dry_run_says_it_would_resolve_against_and_asks_nothing() {
        let arguments = |words: &[&str]| {
            words
                .iter()
                .map(|word| (*word).to_owned())
                .collect::<Vec<_>>()
        };
        let planned = plan(
            &arguments(&["--command", "test", "--dry-run", "--against", "main"]),
            || Ok(Vec::new()),
        )
        .unwrap();
        assert!(
            planned
                .notes
                .iter()
                .any(|note| note.contains("against main: `try --dispatch` would resolve it")),
            "{:?}",
            planned.notes
        );
        // A hash needs no resolving, and a run on the runner says nothing.
        for words in [
            &["--command", "test", "--dry-run", "--against", HASH][..],
            &["--command", "test", "--against", "main"],
        ] {
            let planned = plan(&arguments(words), || Ok(Vec::new())).unwrap();
            assert!(
                !planned
                    .notes
                    .iter()
                    .any(|note| note.contains("would resolve")),
                "{words:?}: {:?}",
                planned.notes
            );
        }
    }

    #[test]
    fn a_dispatch_takes_a_queued_limit_and_finds_the_runs_that_waited_past_it() {
        let parse = |words: &[&str]| {
            Inputs::parse(
                &words
                    .iter()
                    .map(|word| (*word).to_owned())
                    .collect::<Vec<_>>(),
            )
        };
        for flag in ["--queued-warn", "--queued-limit"] {
            let inputs = parse(&["--command", "test", "--dispatch", "b", flag, "25"]).unwrap();
            assert_eq!(inputs.queued_warn, Some(25), "{flag}");
        }
        let error = parse(&["--command", "test", "--queued-warn", "25"]).unwrap_err();
        assert!(error.contains("goes with `--dispatch`"), "{error}");
        assert!(parse(&["--command", "test", "--dispatch", "b", "--queued-warn", "0"]).is_err());
        // Not an input of the workflow: it is not dispatched.
        let inputs = parse(&[
            "--command",
            "test",
            "--dispatch",
            "b",
            "--queued-warn",
            "25",
        ])
        .unwrap();
        assert!(
            !dispatch_arguments("b", &inputs)
                .join(" ")
                .contains("queued")
        );

        let now = crate::runs::seconds_of("2026-11-16T11:00:00Z").unwrap();
        let listed = r#"[
            {"databaseId":1,"status":"queued","createdAt":"2026-11-16T10:30:00Z"},
            {"databaseId":2,"status":"queued","createdAt":"2026-11-16T10:55:00Z"},
            {"databaseId":3,"status":"in_progress","createdAt":"2026-11-16T10:00:00Z"},
            {"databaseId":4,"status":"completed","createdAt":"2026-11-16T09:00:00Z"}]"#;
        assert_eq!(waiting_too_long(listed, now, 10), Ok(vec![1, 3]));
        assert_eq!(waiting_too_long(listed, now, 45), Ok(vec![3]));
        assert!(waiting_too_long("{", now, 10).is_err());
    }

    #[test]
    fn the_run_a_dispatch_made_is_the_one_not_listed_before_it() {
        assert_eq!(new_runs(&[3, 2, 1], &[4, 3, 2, 1]), [4]);
        assert_eq!(new_runs(&[3, 2, 1], &[3, 2, 1]), Vec::<u64>::new());
        assert_eq!(new_runs(&[], &[5, 6]), [5, 6]);
    }

    #[test]
    fn capture_no_shows_a_passing_tests_output_and_goes_only_where_it_means_that() {
        assert_eq!(
            try_command(&["--command", "test -p cineris-tui", "--capture", "no"]).unwrap(),
            "ci --tiers --top 20 -p cineris-tui -- --no-capture"
        );
        assert_eq!(
            try_command(&[
                "--command",
                "test -p cineris-tui",
                "--capture",
                "no",
                "--filter",
                "test(/frame/)"
            ])
            .unwrap(),
            "ci --tiers --top 20 -p cineris-tui -- -E test(/frame/) --no-capture"
        );
        assert!(
            try_command(&["--command", "stress -p x", "--capture", "no"])
                .unwrap()
                .contains("--no-capture")
        );
        assert_eq!(
            try_command(&["--command", "test -p x", "--capture", "yes"]).unwrap(),
            try_command(&["--command", "test -p x"]).unwrap()
        );
        for (arguments, said) in [
            (
                &[
                    "--command",
                    "test -p x",
                    "--capture",
                    "no",
                    "--against",
                    "main",
                ][..],
                "leave it out of an `against` run",
            ),
            (
                &["--command", "ci", "--capture", "no"][..],
                "goes with `test` or",
            ),
            (
                &["--command", "test", "--capture", "maybe"][..],
                "`--capture maybe`",
            ),
        ] {
            let error = try_command(arguments).unwrap_err();
            assert!(error.contains(said), "{arguments:?}: {error}");
        }
    }

    fn try_command(arguments: &[&str]) -> Result<String, String> {
        let arguments: Vec<String> = arguments.iter().map(|word| (*word).to_owned()).collect();
        Inputs::parse(&arguments)?
            .command()
            .map(|command| command.join(" "))
    }

    #[test]
    fn only_the_crates_perf_tests_fetch_the_corpus_of_real_code() {
        let command = |text: &str, profile: &str| {
            Inputs::parse(&[
                "--command".to_owned(),
                text.to_owned(),
                "--profile".to_owned(),
                profile.to_owned(),
            ])
            .unwrap()
            .command()
            .unwrap()
        };
        for profile in ["ci", "release", "dist"] {
            for fetches in ["perf -p cineris-index", "perf -p cineris-index warm"] {
                assert!(
                    super::reads_the_corpus(&command(fetches, profile)),
                    "{fetches} in {profile}"
                );
            }
        }
        // A `test` of a release build is `test --cargo-profile release
        // --profile ci`: it names a profile and is not a perf run.
        for (other, profile) in [
            ("test", "ci"),
            ("test", "release"),
            ("test -p cineris-index", "release"),
            ("test -p cineris-index", "ci"),
            ("stress -p cineris-index", "ci"),
            ("perf --only editor", "ci"),
            ("startup", "release"),
        ] {
            assert!(
                !super::reads_the_corpus(&command(other, profile)),
                "{other} in {profile}"
            );
        }
    }

    #[test]
    fn a_test_run_is_the_blocking_jobs_with_the_tier_report() {
        assert_eq!(
            try_command(&[
                "--command",
                "test -p cineris-tools shell::",
                "--profile",
                "",
                "--count",
                ""
            ]),
            Ok("ci --tiers --top 20 -p cineris-tools -- shell::".to_owned())
        );
        assert_eq!(
            try_command(&["--command", "test"]),
            Ok("ci --tiers --top 20".to_owned())
        );
        assert_eq!(
            try_command(&["--command", "test -p cineris-base", "--profile", "release"]),
            Ok("test --cargo-profile release --profile ci -p cineris-base".to_owned())
        );
    }

    #[test]
    fn a_count_makes_a_test_run_a_stress_run() {
        assert_eq!(
            try_command(&[
                "--command",
                "test -p cineris-tools shell::cmd",
                "--count",
                "100"
            ]),
            Ok("stress --count 100 --cargo-profile ci -p cineris-tools shell::cmd".to_owned())
        );
        assert_eq!(
            try_command(&[
                "--command",
                "stress -p cineris-testkit",
                "--count",
                "50",
                "--load",
                "6",
                "--cores",
                "2"
            ]),
            Ok(
                "stress --count 50 --cargo-profile ci -p cineris-testkit --load 6 --cores 2"
                    .to_owned()
            )
        );
        // A count in the command wins.
        assert_eq!(
            try_command(&[
                "--command",
                "stress -p cineris-agent --count 300",
                "--count",
                "5"
            ]),
            Ok("stress --cargo-profile ci -p cineris-agent --count 300".to_owned())
        );
    }

    #[test]
    fn filters_and_nextest_options_reach_nextest_as_they_are_meant() {
        // Several filter expressions, spaces and all, each one argument.
        let arguments: Vec<String> = [
            "--command",
            "test --package=cineris-tools -pcineris-agent --run-ignored only shell::",
            "--filter",
            "test(/shell::/) & !test(=slow) ; package(cineris-agent) ;",
        ]
        .map(str::to_owned)
        .to_vec();
        let command = Inputs::parse(&arguments).unwrap().command().unwrap();
        assert_eq!(
            command,
            [
                "ci",
                "--tiers",
                "--top",
                "20",
                "-p",
                "cineris-tools",
                "-p",
                "cineris-agent",
                "--",
                "--run-ignored",
                "only",
                "shell::",
                "-E",
                "test(/shell::/) & !test(=slow)",
                "-E",
                "package(cineris-agent)"
            ]
        );
        assert_eq!(
            try_command(&[
                "--command",
                "test -p cineris-tools",
                "--count",
                "20",
                "--filter",
                "test(~shell)"
            ]),
            Ok("stress --count 20 --cargo-profile ci -p cineris-tools -E test(~shell)".to_owned())
        );
        assert_eq!(
            try_command(&[
                "--command",
                "test",
                "--profile",
                "release",
                "--filter",
                "test(=a)"
            ]),
            Ok("test --cargo-profile release --profile ci -E test(=a)".to_owned())
        );
        // Before a `--` of the command's own, which sends what follows to the
        // test binary.
        assert_eq!(
            try_command(&[
                "--command",
                "stress -p x -- --exact",
                "--filter",
                "test(=a)"
            ]),
            Ok("stress --count 100 --cargo-profile ci -p x -E test(=a) -- --exact".to_owned())
        );
        assert_eq!(
            try_command(&[
                "--command",
                "test -p x shell:: -- --exact",
                "--filter",
                "test(=a)"
            ]),
            Ok("ci --tiers --top 20 -p x -- shell:: -E test(=a) -- --exact".to_owned())
        );
        for (arguments, expected) in [
            (
                &["--command", "test", "--filter", "test(x); rm -rf /'"][..],
                "does not pass on",
            ),
            (
                &["--command", "test", "--filter", "test($HOME)"],
                "does not pass on",
            ),
            (
                &["--command", "perf", "--filter", "test(x)"],
                "goes with `test` or `stress`",
            ),
        ] {
            let error = try_command(arguments).unwrap_err();
            assert!(error.contains(expected), "{arguments:?}: {error}");
        }
    }

    #[test]
    fn against_makes_a_test_run_an_ab_run_of_the_two_refs() {
        assert_eq!(
            try_command(&[
                "--command",
                "test -p cineris-core",
                "--against",
                "main",
                "--count",
                "6",
                "--filter",
                "test(/slow/)"
            ]),
            Ok("ab --base ../ab-base --label main --top 20 --keep-going --count 6 -p cineris-core -- -E test(/slow/)"
                .to_owned())
        );
        assert_eq!(
            try_command(&["--command", "test", "--against", "origin/main"]),
            Ok("ab --base ../ab-base --label origin/main --top 20 --keep-going".to_owned())
        );
        for (arguments, expected) in [
            (
                &["--command", "stress -p x", "--against", "main"][..],
                "goes with `test`",
            ),
            (
                &[
                    "--command",
                    "test",
                    "--against",
                    "main",
                    "--profile",
                    "release",
                ],
                "in the ci profile",
            ),
            (&["--command", "test", "--against", "a b"], "not a ref"),
            (
                &["--command", "test", "--against", "main", "--load", "2"],
                "not an A/B run",
            ),
        ] {
            let error = try_command(arguments).unwrap_err();
            assert!(error.contains(expected), "{arguments:?}: {error}");
        }
    }

    #[test]
    fn startup_is_measured_on_a_release_build() {
        assert_eq!(
            try_command(&["--command", "startup", "--profile", "dist", "--count", "40"]),
            Ok("startup --profile dist --runs 40".to_owned())
        );
        let error = try_command(&["--command", "startup"]).unwrap_err();
        assert!(error.contains("release build"), "{error}");
        let error =
            try_command(&["--command", "startup --rounds 3", "--profile", "dist"]).unwrap_err();
        assert!(error.contains("goes with the `against` input"), "{error}");
        let error = try_command(&[
            "--command",
            "startup --base ../elsewhere",
            "--profile",
            "dist",
        ])
        .unwrap_err();
        assert!(error.contains("`--base` is the `against` input"), "{error}");
    }

    #[test]
    fn against_makes_startup_an_ab_of_the_two_trees_on_one_runner() {
        assert_eq!(
            try_command(&[
                "--command",
                "startup",
                "--profile",
                "dist",
                "--against",
                "main"
            ]),
            Ok("startup --profile dist --base ../ab-base --label main".to_owned())
        );
        // The count is each row's runs in a round, as for `startup` alone;
        // the rounds are the command's.
        assert_eq!(
            try_command(&[
                "--command",
                "startup --rounds 7",
                "--profile",
                "release",
                "--against",
                "origin/main",
                "--count",
                "20"
            ]),
            Ok(
                "startup --profile release --base ../ab-base --label origin/main --runs 20 \
                 --rounds 7"
                    .to_owned()
            )
        );
        for (command, expected) in [
            (
                "startup --check",
                "`--check` does not go with a start-up A/B",
            ),
            (
                "startup --budget linux",
                "`--budget` does not go with a start-up A/B",
            ),
            (
                "startup --workspace .",
                "`--workspace` does not go with a start-up A/B",
            ),
            ("startup --rounds 1", "not a number from 2 to 20"),
            (
                "startup --base ../elsewhere",
                "`--base` is the `against` input",
            ),
            ("startup --label x", "`--label` is the `label` input"),
        ] {
            let error = try_command(&[
                "--command",
                command,
                "--profile",
                "dist",
                "--against",
                "main",
            ])
            .unwrap_err();
            assert!(error.contains(expected), "{command}: {error}");
        }
        let error = try_command(&["--command", "startup", "--against", "main"]).unwrap_err();
        assert!(error.contains("release build"), "{error}");
    }

    #[test]
    fn perf_and_ci_take_their_words_as_they_are() {
        assert_eq!(
            try_command(&["--command", "perf --runs 5"]),
            Ok("perf --runs 5".to_owned())
        );
        assert_eq!(
            try_command(&["--command", "ci --tiers -p cineris-llm"]),
            Ok("ci --tiers -p cineris-llm".to_owned())
        );
    }

    #[test]
    fn perf_with_a_crate_is_that_crates_ignored_perf_tests_in_release_and_nothing_else() {
        let tests = "--run-ignored only -E test(/(^|::)perf_/) --no-capture --test-threads 1";
        assert_eq!(
            try_command(&["--command", "perf -p cineris-index"]),
            Ok(format!(
                "test --cargo-profile release --profile perf -p cineris-index {tests}"
            ))
        );
        // The workflow's own default profile is `ci`: still a release build.
        assert_eq!(
            try_command(&[
                "--command",
                "perf --package=cineris-index -pcineris-session",
                "--profile",
                "ci"
            ]),
            Ok(format!(
                "test --cargo-profile release --profile perf -p cineris-index -p cineris-session {tests}"
            ))
        );
        assert_eq!(
            try_command(&["--command", "perf -p cineris-index", "--profile", "dist"]),
            Ok(format!(
                "test --cargo-profile dist --profile perf -p cineris-index {tests}"
            ))
        );
        // A name after the crate narrows the tests: nextest takes a test that
        // matches the name and the filter.
        assert_eq!(
            try_command(&["--command", "perf -p cineris-index warm"]),
            Ok(format!(
                "test --cargo-profile release --profile perf -p cineris-index {tests} warm"
            ))
        );
        // Without a crate it is step 20's measurement, as it was.
        assert_eq!(
            try_command(&["--command", "perf --only editor"]),
            Ok("perf --only editor".to_owned())
        );
        for (arguments, expected) in [
            (
                &["--command", "perf -p cineris-index", "--count", "3"][..],
                "runs each perf test once",
            ),
            (
                &["--command", "perf -p cineris-index", "--filter", "test(x)"],
                "goes with `test` or `stress`",
            ),
            (
                &["--command", "perf -p cineris-index", "--load", "2"],
                "go with a stress run",
            ),
            (
                &["--command", "perf --only editor", "--against", "main"],
                "name them with -p",
            ),
        ] {
            let error = try_command(arguments).unwrap_err();
            assert!(error.contains(expected), "{arguments:?}: {error}");
        }
    }

    #[test]
    fn the_nightlys_jobs_run_as_the_nightly_runs_them() {
        for job in NIGHTLY_JOBS {
            assert_eq!(try_command(&["--command", job]), Ok(job.to_owned()));
            for (arguments, expected) in [
                (&["--command", job, "--count", "3"][..], "as it does there"),
                (&["--command", &format!("{job} --x")], "as it does there"),
                (
                    &["--command", job, "--profile", "release"],
                    "as it does there",
                ),
                (&["--command", job, "--against", "main"], "as it does there"),
                (
                    &["--command", job, "--filter", "test(x)"],
                    "goes with `test`",
                ),
            ] {
                let error = try_command(arguments).unwrap_err();
                assert!(error.contains(expected), "{arguments:?}: {error}");
            }
        }
    }

    #[test]
    fn what_a_try_run_does_not_run_is_refused() {
        for (arguments, expected) in [
            (&["--command", "fmt"][..], "not a command a try run runs"),
            (&["--command", ""], "say what to run"),
            (&["--command", "test; curl evil"], "has a character"),
            (&["--command", "test $(id)"], "has a character"),
            (&["--command", "test -p 'x'"], "has a character"),
            (
                &["--command", "test", "--profile", "dev"],
                "ci, release or dist",
            ),
            (&["--command", "test", "--count", "0"], "a number from 1"),
            (&["--command", "test", "--count", "lots"], "a number from 1"),
            (
                &["--command", "test", "--load", "4"],
                "go with a stress run",
            ),
            (
                &["--command", "startup", "--cores", "2", "--profile", "dist"],
                "go with a stress run",
            ),
            (&["--command"], "needs a value"),
            (&["--shell", "x"], "unknown flag"),
        ] {
            let error = try_command(arguments).unwrap_err();
            assert!(error.contains(expected), "{arguments:?}: {error}");
        }
    }

    // The commit, `mutate`, `--dependents`, and what cannot be passed on.

    const HASH: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn a_commit_is_a_full_lower_case_hash_or_nothing() {
        let parse = |commit: &str| {
            Inputs::parse(&[
                "--command".to_owned(),
                "test".to_owned(),
                "--commit".to_owned(),
                commit.to_owned(),
            ])
        };
        assert_eq!(parse(HASH).unwrap().commit.as_deref(), Some(HASH));
        assert_eq!(parse("").unwrap().commit, None);
        assert_eq!(parse("  ").unwrap().commit, None);
        for bad in [
            "main",
            "0123456",
            // 39 and 41 digits.
            &HASH[..39],
            &format!("{HASH}0"),
            // Upper case, a letter past f, and the flag-looking.
            &HASH.to_uppercase(),
            &format!("{}g", &HASH[..39]),
            "--help",
            &format!("{}; id", &HASH[..30]),
        ] {
            let error = parse(bad).unwrap_err();
            assert!(error.contains("40 hexadecimal digits"), "{bad}: {error}");
        }
    }

    #[test]
    fn the_checkout_must_be_the_commit_asked_for() {
        assert_eq!(check_checkout(HASH, &format!("{HASH}\n")), Ok(()));
        let error = check_checkout(HASH, "fedcba9876543210fedcba9876543210fedcba98\n").unwrap_err();
        assert!(error.contains("not at the commit asked for"), "{error}");
        assert!(check_checkout(HASH, "").is_err());
    }

    #[test]
    fn mutate_runs_the_breaks_to_the_end_with_the_options_it_may_have() {
        assert_eq!(
            try_command(&["--command", "mutate tooling-7"]),
            Ok("mutate --minutes 0 tooling-7".to_owned())
        );
        assert_eq!(
            try_command(&[
                "--command",
                "mutate step-12 step-14/deny --jobs 2 --again --no-compile-check"
            ]),
            Ok(
                "mutate --minutes 0 step-12 step-14/deny --jobs 2 --again --no-compile-check"
                    .to_owned()
            )
        );
        assert_eq!(
            try_command(&["--command", "mutate -j 3 --file mutations/x.breaks"]),
            Ok("mutate --minutes 0 -j 3 --file mutations/x.breaks".to_owned())
        );
        // A budget stops starting breaks within the job; `--minutes 0` beside
        // it is what `mutate` takes.
        assert_eq!(
            try_command(&["--command", "mutate step-12 --budget 30m"]),
            Ok("mutate --minutes 0 step-12 --budget 30m".to_owned())
        );
        assert_eq!(
            try_command(&["--command", "mutate step-12 --budget 50m"]),
            Ok("mutate --minutes 0 step-12 --budget 50m".to_owned()),
            "the most a try run's budget may be"
        );
        let error = try_command(&["--command", "mutate step-12 --budget 51m"]).unwrap_err();
        assert!(error.contains("50 minutes at most"), "{error}");
        assert!(try_command(&["--command", "mutate step-12 --budget soon"]).is_err());
        for (arguments, expected) in [
            (
                &["--command", "mutate step-12", "--against", "main"][..],
                "`--against` does not go with `mutate`",
            ),
            (
                &["--command", "mutate step-12", "--count", "3"],
                "`--count` does not go with `mutate`",
            ),
            (
                &["--command", "mutate step-12", "--load", "3"],
                "`--load` does not go with `mutate`",
            ),
            (
                &["--command", "mutate step-12", "--cores", "2"],
                "`--cores` does not go with `mutate`",
            ),
            (
                &["--command", "mutate step-12", "--filter", "test(x)"],
                "goes with `test` or `stress`",
            ),
            (
                &["--command", "mutate step-12", "--profile", "release"],
                "the ci profile",
            ),
            (&["--command", "mutate"], "name the breaks to run"),
            (&["--command", "mutate --jobs 2"], "name the breaks to run"),
            (&["--command", "mutate --check step-12"], "runs no break"),
            (&["--command", "mutate --report step-12"], "runs no break"),
            (&["--command", "mutate --tests step-12"], "runs no break"),
            (
                &["--command", "mutate --minutes 5 step-12"],
                "gives `--minutes 0` itself",
            ),
            (
                &["--command", "mutate --fast step-12"],
                "not an option a try run gives",
            ),
            (&["--command", "mutate step-12 --jobs"], "needs a value"),
            // What `mutate` itself would say of the number.
            (
                &["--command", "mutate step-12 --jobs 99"],
                "a number from 1 to 16",
            ),
        ] {
            let error = try_command(arguments).unwrap_err();
            assert!(error.contains(expected), "{arguments:?}: {error}");
        }
    }

    #[test]
    fn mutate_changed_takes_only_a_ref_a_runners_checkout_has() {
        for taken in [
            "origin/main",
            "origin/main~3",
            "refs/tags/v1",
            "HEAD",
            "HEAD~2",
            "HEAD^",
            "4a1d05e1",
            "4a1d05e1f00d4a1d05e1f00d4a1d05e1f00d4a1d",
            "4a1d05e~1",
            "4A1D05E1",
        ] {
            assert_eq!(check_runner_ref(taken), Ok(()), "{taken}");
        }
        for refused in ["main", "main~1", "feature/x", "v1", "4a1d05", "HEADS"] {
            let error = check_runner_ref(refused).unwrap_err();
            let base = refused.split('~').next().unwrap();
            assert!(
                error.contains(&format!("name `origin/{base}`")),
                "{refused}: {error}"
            );
        }
        // As the dry run and the job read it.
        let error = planned(&["--command", "mutate tooling-13 --changed main"]).unwrap_err();
        assert!(error.contains("`origin/main`"), "{error}");
        let (command, _) =
            planned(&["--command", "mutate tooling-13 --changed origin/main"]).unwrap();
        assert!(command.ends_with("--changed origin/main"), "{command}");
        // A dispatch resolves the ref on GitHub, which knows `main` and not
        // `origin/main`.
        for dispatched in ["main", "main~1", "refs/heads/main", "HEADS"] {
            let words = format!("mutate tooling-13 --changed {dispatched}");
            assert!(
                planned(&["--dispatch", "b", "--command", &words]).is_ok(),
                "{dispatched}"
            );
        }
        let error = planned(&[
            "--dispatch",
            "b",
            "--command",
            "mutate tooling-13 --changed origin/main",
        ])
        .unwrap_err();
        assert!(
            error.contains("GitHub has no `origin/`: name `main`"),
            "{error}"
        );
        for (head, named) in [("HEAD", "`b`"), ("HEAD~3", "`b~3`")] {
            let words = format!("mutate tooling-13 --changed {head}");
            let error = planned(&["--dispatch", "b", "--command", &words]).unwrap_err();
            assert!(
                error.contains(&format!("not `b`'s: name {named}")),
                "{head}: {error}"
            );
        }
        // The dry run's refusal names the dispatch's form as well.
        let error = planned(&["--command", "mutate tooling-13 --changed main"]).unwrap_err();
        assert!(
            error.contains("With `--dispatch`, `main` is right as it is"),
            "{error}"
        );
    }

    #[test]
    fn a_dry_run_with_no_os_says_both_runners_will_run_it() {
        let (_, notes) = planned(&["--dry-run", "--command", "test -p base"]).unwrap();
        assert!(
            notes
                .iter()
                .any(|note| note.starts_with("os: not given, so both")),
            "{notes:?}"
        );
        let (_, notes) =
            planned(&["--dry-run", "--command", "test -p base", "--os", "linux"]).unwrap();
        assert!(
            !notes.iter().any(|note| note.starts_with("os:")),
            "{notes:?}"
        );
        // A final run's jobs are fixed: no os is asked of it.
        let (_, notes) = planned(&["--dry-run", "--final"]).unwrap();
        assert!(
            !notes.iter().any(|note| note.starts_with("os:")),
            "{notes:?}"
        );
    }

    fn perf_test(path: &[&str], name: &str) -> PerfTest {
        PerfTest {
            path: path.iter().map(|word| (*word).to_owned()).collect(),
            name: name.to_owned(),
        }
    }

    #[test]
    fn the_tree_refuses_a_crate_it_has_not_and_a_perf_name_no_test_holds() {
        let packages = workspace();
        let words =
            |text: &str| -> Vec<String> { text.split_whitespace().map(str::to_owned).collect() };
        let perf = |package: &Package| -> Result<Vec<PerfTest>, String> {
            Ok(match package.name.as_str() {
                "base" => vec![
                    perf_test(&["search"], "perf_search_a_large_tree"),
                    perf_test(&["index", "tests"], "perf_index_build"),
                ],
                _ => Vec::new(),
            })
        };
        let check = |text: &str| check_with_tree(&words(text), &packages, &perf);
        for taken in [
            "test -p base",
            "test -p base -p stats shell::",
            "stress -p stats --count 3",
            "test --package=other",
            "test -pbase",
            "perf -p base",
            "perf -p base perf_search",
            "perf -p base search::perf_",
            "perf -p base search",
            "perf -p base index::tests::perf_index",
            "perf -p base index::tests",
            "perf -p base -- --exact",
            // A filter expression, and options' values.
            "perf -p base -E test(=perf_index_build)",
            "perf -p base -E test(=perf_index_build) perf_not_by_its_name",
            "perf -p base --filter-expr=test(=x) perf_none",
            "perf -p base -Etest(=x) perf_none",
            "perf -p base --filterset test(=x) perf_none",
            "perf -p base -- --exact search::perf_search_a_large_tree",
            "perf -p base --test-threads 1 perf_search",
            "perf -p base --partition count:1/2",
            "size --check",
            "ci -p nothing-checked-here",
            "mutate tooling-13",
        ] {
            assert_eq!(check(taken), Ok(()), "{taken}");
        }
        for (refused, expected) in [
            (
                "test -p no-such",
                "`-p no-such` is no crate of this workspace",
            ),
            ("stress -p base -p nope --count 3", "`-p nope`"),
            ("test --package=nope", "`-p nope`"),
            ("perf -p nope", "`-p nope`"),
            (
                "perf -p base perf_no_such",
                "`perf_no_such` names no perf test of base",
            ),
            ("perf -p base other::perf_search", "`other::perf_search`"),
            // The target's folders are no part of a test's name.
            ("perf -p base it", "`it` names no perf test"),
            // A flag takes no value, and the words after `--` are names too.
            (
                "perf -p base --no-capture perf_nope",
                "`perf_nope` names no perf test",
            ),
            (
                "perf -p base -- perf_nope",
                "`perf_nope` names no perf test",
            ),
            (
                "perf -p base -- --exact perf_nope",
                "`perf_nope` names no perf test",
            ),
            ("perf -p base tests::perf_search", "`tests::perf_search`"),
            (
                "perf -p stats perf_x",
                "of stats, and nextest would find none to run after a release build: it has none",
            ),
        ] {
            let error = check(refused).unwrap_err();
            assert!(error.contains(expected), "{refused}: {error}");
        }
        // The crates are listed, and a perf test's names.
        let error = check("test -p nope").unwrap_err();
        assert!(
            error.contains("its crates are agent, base, core, "),
            "{error}"
        );
        let error = check("perf -p base perf_no_such").unwrap_err();
        assert!(
            error.contains("its perf tests are perf_index_build, perf_search_a_large_tree."),
            "{error}"
        );
    }

    #[test]
    fn perf_tests_are_read_from_the_crates_sources_with_their_files_and_modules() {
        for (file, words) in [
            ("tests/it/search.rs", &["search"][..]),
            ("tests/it/main.rs", &[]),
            ("tests/it/app/screen.rs", &["app", "screen"]),
            ("tests/single.rs", &[]),
            ("src/lib.rs", &[]),
            ("src/index/mod.rs", &["index"]),
            ("src/index/tests.rs", &["index", "tests"]),
            ("src/bin/tool/main.rs", &[]),
            ("src/bin/tool/args.rs", &["args"]),
            ("benches/speed.rs", &[]),
        ] {
            assert_eq!(module_words(Path::new(file)), words, "{file}");
        }
        assert_eq!(
            path_modules_in(
                "#[path = \"../../examples/demo/app.rs\"]\n#[cfg(unix)]\nmod demo;\n#[path = \"x.rs\"]\npub(crate) mod other;\n"
            ),
            [
                ("../../examples/demo/app.rs".to_owned(), "demo".to_owned()),
                ("x.rs".to_owned(), "other".to_owned())
            ]
        );

        let text = "fn perf_one() {}\n#[test]\n#[ignore]\nfn perf_two_words() {}\nfn not_perf_three() {}\nfn helper_perf_() {}\n\
                    mod inner {\n    fn perf_four() {}\n}\npub(crate) mod shown;\n";
        assert_eq!(
            perf_tests_in(text),
            ["perf_one", "perf_two_words", "perf_four"]
        );
        assert_eq!(modules_in(text), ["inner", "shown"]);

        let root = std::env::temp_dir().join(format!("xtask-try-perf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let folder = root.join("crates/base");
        std::fs::create_dir_all(folder.join("tests/it")).unwrap();
        std::fs::create_dir_all(folder.join("src")).unwrap();
        std::fs::write(folder.join("Cargo.toml"), "").unwrap();
        std::fs::write(
            folder.join("tests/it/search.rs"),
            "#[test]\n#[ignore]\nfn perf_search() {}\n",
        )
        .unwrap();
        std::fs::write(folder.join("src/lib.rs"), "fn plain() {}\n").unwrap();
        std::fs::write(folder.join("tests/it/notes.txt"), "fn perf_not_rust() {}\n").unwrap();
        // A file of examples a test binary includes as a module of its own.
        std::fs::create_dir_all(folder.join("examples/editor-demo")).unwrap();
        std::fs::write(
            folder.join("tests/it/main.rs"),
            "mod search;\n#[path = \"../../examples/editor-demo/app.rs\"]\nmod demo;\n",
        )
        .unwrap();
        std::fs::write(
            folder.join("examples/editor-demo/app.rs"),
            "#[test]\n#[ignore]\nfn perf_demo() {}\n",
        )
        .unwrap();
        let base = workspace()
            .into_iter()
            .find(|package| package.name == "base")
            .unwrap();
        let mut tests = perf_tests_of(&root, &base).unwrap();
        tests.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(
            tests,
            [
                perf_test(&["demo"], "perf_demo"),
                perf_test(&["search"], "perf_search")
            ]
        );
        let _ = std::fs::remove_dir_all(root);
    }

    /// base <- tools <- agent <- core; stats dev-uses base; other alone.
    fn workspace() -> Vec<Package> {
        let package = |name: &str, edges: &[(&str, DepKind)]| Package {
            name: name.to_owned(),
            manifest: format!("crates/{name}/Cargo.toml"),
            publish_disabled: true,
            dependencies: edges
                .iter()
                .map(|(to, kind)| Dependency {
                    name: (*to).to_owned(),
                    kind: *kind,
                    in_workspace: true,
                    default_features: true,
                    features: Vec::new(),
                    optional: false,
                })
                .collect(),
            targets: Vec::new(),
            features: Vec::new(),
        };
        vec![
            package("core", &[("agent", DepKind::Normal)]),
            package("agent", &[("tools", DepKind::Normal)]),
            package("tools", &[("base", DepKind::Normal)]),
            package("base", &[]),
            package("stats", &[("base", DepKind::Dev)]),
            package("other", &[]),
        ]
    }

    fn planned(arguments: &[&str]) -> Result<(String, Vec<String>), String> {
        let arguments: Vec<String> = arguments.iter().map(|word| (*word).to_owned()).collect();
        plan(&arguments, || Ok(workspace())).map(|plan| (plan.command.join(" "), plan.notes))
    }

    #[test]
    fn dependents_become_the_crates_the_job_runs_and_are_named() {
        let (command, notes) =
            planned(&["--command", "test --dependents -p tools shell::"]).unwrap();
        assert_eq!(
            command,
            "ci --tiers --top 20 -p agent -p core -p tools -- shell::"
        );
        assert_eq!(
            notes,
            ["--dependents: tools and 2 crate(s) whose tests can see it: agent, core"]
        );
        // A change to the base reaches the crate that dev-uses it.
        let (command, _) = planned(&["--command", "test --dependents -pbase"]).unwrap();
        assert_eq!(
            command,
            "ci --tiers --top 20 -p agent -p base -p core -p stats -p tools"
        );
        // With a count, in the release profile, for an A/B, a stress run and
        // the perf tests: each takes the crates.
        let (command, _) = planned(&[
            "--command",
            "test --dependents -p tools",
            "--against",
            "main",
            "--count",
            "3",
        ])
        .unwrap();
        assert_eq!(
            command,
            "ab --base ../ab-base --label main --top 20 --keep-going --count 3 -p agent -p core -p tools"
        );
        let (command, _) =
            planned(&["--command", "stress --dependents -p tools --count 9"]).unwrap();
        assert_eq!(
            command,
            "stress --cargo-profile ci --count 9 -p agent -p core -p tools"
        );
        let (command, _) = planned(&[
            "--command",
            "test --dependents -p tools",
            "--profile",
            "release",
        ])
        .unwrap();
        assert_eq!(
            command,
            "test --cargo-profile release --profile ci -p agent -p core -p tools"
        );
        let (command, _) = planned(&["--command", "perf --dependents -p tools warm"]).unwrap();
        assert!(
            command.contains("-p agent -p core -p tools --run-ignored only"),
            "{command}"
        );
        // A crate with nothing built on it adds none, and says so.
        let (_, notes) = planned(&["--command", "test --dependents -p other"]).unwrap();
        assert_eq!(
            notes,
            ["--dependents: other and 0 crate(s) whose tests can see it: none"]
        );
    }

    #[test]
    fn dependents_that_cannot_be_resolved_are_refused_before_anything_is_built() {
        for (arguments, expected) in [
            (
                &["--command", "test --dependents"][..],
                "needs the crates whose dependents to test",
            ),
            (
                &["--command", "test --dependents -p nope"],
                "`nope` is not a package",
            ),
            (
                &["--command", "ci --dependents -p tools"],
                "goes with `test`, `stress` or `perf -p`, not `ci`",
            ),
            (
                &[
                    "--command",
                    "startup --dependents -p tools",
                    "--profile",
                    "dist",
                ],
                "not `startup`",
            ),
            (
                &["--command", "advisories --dependents -p tools"],
                "not `advisories`",
            ),
        ] {
            let error = planned(arguments).unwrap_err();
            assert!(error.contains(expected), "{arguments:?}: {error}");
        }
        // The flag after the command's own `--` is for the test binaries.
        let (command, notes) = planned(&["--command", "test -p tools -- --dependents"]).unwrap();
        assert_eq!(command, "ci --tiers --top 20 -p tools -- -- --dependents");
        assert!(notes.is_empty());
        // The workspace is read only when the flag is there.
        let arguments = ["--command".to_owned(), "test -p tools".to_owned()];
        let command = plan(&arguments, || panic!("no --dependents: no workspace read"));
        assert!(command.is_ok());
    }

    #[test]
    fn a_word_that_nextest_would_not_take_is_refused_with_its_reason() {
        for (arguments, word, why) in [
            (
                &["--command", "test -p x --tiers"][..],
                "--tiers",
                "tier report",
            ),
            (&["--command", "test -p x --top 5"], "--top", "lists 20"),
            (
                &["--command", "test -p x --profile fast"],
                "--profile",
                "`try` chooses nextest's profile",
            ),
            (
                &["--command", "test -p x --cargo-profile dist"],
                "--cargo-profile",
                "`profile` input",
            ),
            (
                &["--command", "test -p x --count 3"],
                "--count",
                "`count` input",
            ),
            (
                &["--command", "test -p x --load=3"],
                "--load=3",
                "`load` input",
            ),
            (
                &["--command", "test -p x --keep-going"],
                "--keep-going",
                "cargo xtask ab",
            ),
            (
                &["--command", "test -p x --filter test(a)"],
                "--filter",
                "`filter` input",
            ),
            (
                &["--command", "stress -p x --cargo-profile dist"],
                "--cargo-profile",
                "`profile` input",
            ),
            (
                &["--command", "stress -p x --tiers"],
                "--tiers",
                "tier report",
            ),
            (
                &["--command", "perf -p x --profile fast"],
                "--profile",
                "chooses nextest's profile",
            ),
            (
                &["--command", "test -p x --tiers", "--against", "main"],
                "--tiers",
                "tier report",
            ),
            (
                &["--command", "test -p x --commit abc"],
                "--commit",
                "`commit` input",
            ),
            // With `against` a count is rounds, not a stress run's: the word
            // is not the stress run's own.
            (
                &[
                    "--command",
                    "test -p x --count 3",
                    "--against",
                    "main",
                    "--count",
                    "4",
                ],
                "--count",
                "`count` input",
            ),
            // What `try`'s runs give nextest already, which it refuses
            // twice: found before the two trees of an A/B are built.
            (
                &["--command", "test -p x --locked", "--against", "main"],
                "--locked",
                "`--locked` already",
            ),
            (
                &["--command", "test --workspace"],
                "--workspace",
                "given twice",
            ),
            (
                &["--command", "test -p x --no-tests=pass"],
                "--no-tests=pass",
                "given twice",
            ),
            // A short option with its value joined to it.
            (
                &["--command", "test -p x -Pfast"],
                "-Pfast",
                "nextest's profile",
            ),
        ] {
            let error = try_command(arguments).unwrap_err();
            assert!(
                error.contains(&format!("`{word}` cannot be passed on")) && error.contains(why),
                "{arguments:?}: {error}"
            );
            assert!(error.contains("Nothing was built"), "{error}");
        }
        // What is the stress run's own is allowed in one, and a `--` ends
        // the words that are nextest's.
        assert!(try_command(&["--command", "stress -p x --count 5 --load 2 --cores 1"]).is_ok());
        assert!(
            try_command(&["--command", "test -p x --count 5", "--count", "9"]).is_ok(),
            "a test with a count is a stress run"
        );
        assert!(try_command(&["--command", "test -p x -- --profile"]).is_ok());
        // A crate that is named like an option is a crate.
        assert!(try_command(&["--command", "test -p top"]).is_ok());
        // The real nextest options pass.
        assert!(
            try_command(&[
                "--command",
                "test -p x --run-ignored only --no-capture -E test(a)"
            ])
            .is_ok()
        );
    }

    #[test]
    fn what_the_commands_own_parser_would_refuse_is_refused_here() {
        for (arguments, command, expected) in [
            (
                &["--command", "ci --nope"][..],
                "ci",
                "`ci --nope` is not a form of `ci`",
            ),
            (
                &["--command", "ci lint test"],
                "ci",
                "`ci lint test` is not a form of `ci`",
            ),
            (
                &["--command", "ci --tiers --top many"],
                "ci",
                "`--top many` is not a number",
            ),
            (
                &["--command", "stress -p x --stress-count 3"],
                "stress",
                "is set by this command",
            ),
            (
                &["--command", "test", "--against", "main", "--count", "100"],
                "ab",
                "a number of rounds from 2 to 50",
            ),
            (
                &["--command", "stress --count 3"],
                "stress",
                "say which crates to stress",
            ),
            (
                &["--command", "perf --nope"],
                "perf",
                "unknown argument `--nope`",
            ),
            (
                &["--command", "startup foo", "--profile", "dist"],
                "startup",
                "names no binary",
            ),
            (
                &[
                    "--command",
                    "startup --profile release",
                    "--profile",
                    "dist",
                ],
                "startup",
                "a second `--profile`",
            ),
            (
                &["--command", "startup --runs 0", "--profile", "dist"],
                "startup",
                "not a number above zero",
            ),
            (
                &["--command", "startup --budget moon", "--profile", "dist"],
                "startup",
                "desktop, linux or windows",
            ),
        ] {
            let error = try_command(arguments).unwrap_err();
            assert!(
                error.contains(&format!("`cargo xtask {command}` would refuse this"))
                    && error.contains(expected),
                "{arguments:?}: {error}"
            );
        }
        for arguments in [
            &["--command", "ci lint"][..],
            &["--command", "ci test"],
            &["--command", "ci"],
            &["--command", "ci --tiers --top 3 -p x -- -E test(a)"],
            &[
                "--command",
                "startup --check --budget windows",
                "--profile",
                "dist",
            ],
            &["--command", "stress -p x --first-seed 7 -- --exact"],
        ] {
            assert!(try_command(arguments).is_ok(), "{arguments:?}");
        }
    }

    #[test]
    fn a_dry_run_and_the_workflows_other_inputs_are_read() {
        let parse = |words: &[&str]| {
            let arguments: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
            Inputs::parse(&arguments)
        };
        let inputs = parse(&[
            "--command",
            "test",
            "--dry-run",
            "--os",
            "linux-22.04",
            "--testkit",
            "profile",
        ])
        .unwrap();
        assert!(inputs.dry_run);
        assert_eq!(inputs.os.as_deref(), Some("linux-22.04"));
        assert_eq!(inputs.testkit.as_deref(), Some("profile"));
        assert!(!parse(&["--command", "test"]).unwrap().dry_run);
        assert_eq!(parse(&["--command", "test", "--os", ""]).unwrap().os, None);
        for (words, expected) in [
            (
                &["--command", "test", "--os", "macos"][..],
                "both, linux, windows, linux-22.04",
            ),
            (
                &["--command", "test", "--testkit", "all"],
                "none, profile or starts",
            ),
        ] {
            let error = parse(words).unwrap_err();
            assert!(error.contains(expected), "{words:?}: {error}");
        }
        // Notes of a dry run only.
        let arguments: Vec<String> = [
            "--command",
            "test",
            "--dry-run",
            "--against",
            "main",
            "--testkit",
            "profile",
        ]
        .map(str::to_owned)
        .to_vec();
        let planned = plan(&arguments, || Ok(Vec::new())).unwrap();
        assert!(
            planned
                .notes
                .iter()
                .any(|note| note.contains("testkit=profile is not set"))
        );
        let mut starts = arguments.clone();
        *starts.last_mut().unwrap() = "starts".to_owned();
        let planned = plan(&starts, || Ok(Vec::new())).unwrap();
        assert!(
            planned
                .notes
                .iter()
                .any(|note| note.contains("testkit=starts is not set"))
        );
        let arguments: Vec<String> = [
            "--command",
            "partial-landlock",
            "--dry-run",
            "--os",
            "linux",
        ]
        .map(str::to_owned)
        .to_vec();
        let planned = plan(&arguments, || Ok(Vec::new())).unwrap();
        assert!(
            planned
                .notes
                .iter()
                .any(|note| note.contains("os=linux-22.04"))
        );
        assert_eq!(planned.command, ["partial-landlock"]);
    }

    #[test]
    fn against_makes_a_crates_perf_run_a_comparison_of_the_two_trees() {
        assert_eq!(
            try_command(&["--command", "perf -p cineris-index", "--against", "main"]),
            Ok(
                "perf-ab --base ../ab-base --label main --cargo-profile release -p cineris-index"
                    .to_owned()
            )
        );
        // Several crates, a test's name, dist, and a count of rounds (three
        // at least: with two, ranges of one tree often do not overlap).
        assert_eq!(
            try_command(&[
                "--command",
                "perf -p cineris-index -pcineris-tools warm",
                "--against",
                "origin/main",
                "--profile",
                "dist",
                "--count",
                "1"
            ]),
            Ok(
                "perf-ab --base ../ab-base --label origin/main --cargo-profile dist --count 3 \
                -p cineris-index -p cineris-tools warm"
                    .to_owned()
            )
        );
        assert_eq!(
            try_command(&[
                "--command",
                "perf -p cineris-index",
                "--against",
                "main",
                "--profile",
                "release",
                "--count",
                "5"
            ]),
            Ok(
                "perf-ab --base ../ab-base --label main --cargo-profile release --count 5 \
                -p cineris-index"
                    .to_owned()
            )
        );
        for (arguments, expected) in [
            (
                &[
                    "--command",
                    "perf -p x --run-ignored all",
                    "--against",
                    "main",
                ][..],
                "no other option",
            ),
            (
                &["--command", "perf -p x", "--against", "main", "--load", "2"],
                "go with a stress run",
            ),
            (
                &[
                    "--command",
                    "perf -p x",
                    "--against",
                    "main",
                    "--count",
                    "21",
                ],
                "from 3 to 20",
            ),
            (
                &["--command", "perf -p x --against y", "--against", "main"],
                "no other option",
            ),
            (&["--command", "perf -p x", "--against", "a b"], "not a ref"),
        ] {
            let error = try_command(arguments).unwrap_err();
            assert!(error.contains(expected), "{arguments:?}: {error}");
        }
    }

    #[test]
    fn only_a_perf_comparison_and_a_perf_run_fetch_the_corpus() {
        let command = |words: &[&str]| {
            let arguments: Vec<String> = words.iter().map(|word| (*word).to_owned()).collect();
            Inputs::parse(&arguments).unwrap().command().unwrap()
        };
        assert!(super::reads_the_corpus(&command(&[
            "--command",
            "perf -p cineris-index",
            "--against",
            "main"
        ])));
        assert!(!super::reads_the_corpus(&command(&[
            "--command",
            "test -p cineris-index",
            "--against",
            "main"
        ])));
    }

    /// The target `size` builds for on this runner when none is named.
    fn size_target() -> &'static str {
        if cfg!(target_os = "linux") {
            " --target x86_64-unknown-linux-musl"
        } else {
            ""
        }
    }

    #[test]
    fn a_size_run_takes_its_options_and_the_profile_chooses_the_build() {
        let musl = size_target();
        assert_eq!(
            try_command(&["--command", "size --check --against-main"]),
            Ok(format!("size --check --against-main{musl}"))
        );
        assert_eq!(
            try_command(&["--command", "size", "--profile", "release"]),
            Ok(format!("size --profile release{musl}"))
        );
        // The breakdown reads an ELF binary's symbols: a Linux runner's.
        let breakdown = try_command(&[
            "--command",
            "size --breakdown --top 10",
            "--profile",
            "dist",
        ]);
        if cfg!(target_os = "linux") {
            assert_eq!(
                breakdown,
                Ok(format!("size --breakdown --top 10 --profile dist{musl}"))
            );
        } else {
            assert!(
                breakdown
                    .as_ref()
                    .is_err_and(|error| error.contains("--breakdown")),
                "{breakdown:?}"
            );
        }
        // A feature set is passed on as it is given, checked as `size` checks it.
        assert_eq!(
            try_command(&[
                "--command",
                "size --no-default-features --features mcp",
                "--profile",
                "release"
            ]),
            Ok(format!(
                "size --no-default-features --features mcp --profile release{musl}"
            ))
        );
        for (command, expected) in [
            ("size --features -x", "is not a feature's name"),
            (
                "size --check --no-default-features",
                "the budgets are of the shipped binary",
            ),
        ] {
            let error = try_command(&["--command", command]).unwrap_err();
            assert!(error.contains(expected), "{command}: {error}");
        }
        // A target that is named is the one built.
        let own = if cfg!(target_os = "linux") {
            "x86_64-unknown-linux-musl"
        } else {
            "x86_64-pc-windows-msvc"
        };
        assert_eq!(
            try_command(&["--command", &format!("size --target {own}")]),
            Ok(format!("size --target {own}"))
        );
    }

    #[test]
    fn a_size_run_refuses_what_makes_no_sense_before_anything_is_built() {
        let other_os = if cfg!(target_os = "linux") {
            "x86_64-pc-windows-msvc"
        } else {
            "x86_64-unknown-linux-musl"
        };
        for (arguments, expected) in [
            (
                &["--command", "size --check", "--profile", "release"][..],
                "the budgets are of the shipped binary",
            ),
            (
                &["--command", "size --against-main", "--profile", "release"],
                "records the `dist` build",
            ),
            (
                &["--command", "size --profile dist"],
                "the `profile` input chooses",
            ),
            (&["--command", "size --at abc123"], "use the `commit` input"),
            (&["--command", "size --nope"], "usage: cargo xtask size"),
            (
                &["--command", "size", "--against", "main"],
                "`size`'s own `--against-main`",
            ),
            (&["--command", "size", "--count", "3"], "builds once"),
            (
                &["--command", "size", "--filter", "test(x)"],
                "goes with `test` or `stress`",
            ),
            (&["--command", "size --top 0"], "is not a number above zero"),
        ] {
            let error = try_command(arguments).unwrap_err();
            assert!(error.contains(expected), "{arguments:?}: {error}");
        }
        let error = try_command(&["--command", &format!("size --target {other_os}")]).unwrap_err();
        assert!(
            error.contains("is not a target this runner builds for"),
            "{error}"
        );
        // The breakdown reads symbols with `nm`: a Windows binary has none.
        let windows = if cfg!(target_os = "linux") {
            "size --breakdown --target x86_64-pc-windows-msvc"
        } else {
            "size --breakdown"
        };
        let error = try_command(&["--command", windows]).unwrap_err();
        assert!(
            error.contains("for the Linux targets") || error.contains("not a target this runner"),
            "{error}"
        );
    }

    #[test]
    fn a_commit_is_said_in_the_plan() {
        let arguments: Vec<String> = ["--command", "test -p cineris-base", "--commit", HASH]
            .map(str::to_owned)
            .to_vec();
        let planned = plan(&arguments, || Ok(Vec::new())).unwrap();
        assert_eq!(
            planned.command,
            ["ci", "--tiers", "--top", "20", "-p", "cineris-base"]
        );
        assert!(planned.notes[0].contains(HASH), "{:?}", planned.notes);
    }

    #[test]
    fn a_final_dry_run_shows_each_of_its_four_jobs_and_what_it_runs() {
        let (command, notes) = planned(&["--final", "--dry-run"]).unwrap();
        assert_eq!(command, "", "the jobs' commands are the notes");
        let jobs: Vec<&String> = notes
            .iter()
            .filter(|note| note.starts_with("try-"))
            .collect();
        assert_eq!(jobs.len(), 4, "{notes:?}");
        assert!(
            jobs[0].starts_with("try-windows (the Windows A/B of tiers 1 and 2")
                && jobs[0].ends_with(
                    "part ab-tiers): $ cargo xtask ab --base ../ab-base --label main --top 20 \
                     --keep-going -- -E not test(/(^|::)sys_/)"
                ),
            "{}",
            jobs[0]
        );
        assert!(
            jobs[1].starts_with("try-windows-system (the Windows A/B of tier 3")
                && jobs[1].contains(
                    "part ab-system): $ cargo xtask ab --base ../ab-base --label main --top 20 \
                     --keep-going -- -E (test(/(^|::)sys_/)) or (kind(lib)"
                ),
            "{}",
            jobs[1]
        );
        assert!(
            jobs[2].starts_with("try-linux-22.04 (the tests on Linux 22.04")
                && jobs[2]
                    .ends_with("part tests): $ cargo xtask ci --tiers --top 20 --time-not-judged"),
            "{}",
            jobs[2]
        );
        assert!(
            jobs[3].starts_with("try-linux (the binary's size")
                && jobs[3].ends_with(&format!(
                    "part size): $ cargo xtask size --check --against-main{}",
                    size_target()
                )),
            "{}",
            jobs[3]
        );
        assert!(
            notes
                .iter()
                .any(|note| note.contains("would resolve it to its commit")),
            "main is resolved at a dispatch: {notes:?}"
        );
        // `--command final` is the same run; a count and an against reach
        // the A/B alone.
        let (_, notes) = planned(&[
            "--command",
            "final",
            "--dry-run",
            "--count",
            "3",
            "--against",
            "my-base",
        ])
        .unwrap();
        for half in &notes[..2] {
            assert!(
                half.contains("--label my-base --top 20 --keep-going --count 3 -- -E"),
                "{notes:?}"
            );
        }
        assert!(
            notes[2].ends_with("ci --tiers --top 20 --time-not-judged"),
            "{notes:?}"
        );
        assert!(!notes[3].contains("--count"), "{notes:?}");
        // The whole run is what a dry run shows, and it says that a dispatch
        // leaves some out.
        assert!(
            notes.iter().any(|note| note.contains("`--full` runs all")),
            "{notes:?}"
        );
    }

    #[test]
    fn a_final_runs_job_runs_the_part_it_is_given_and_nothing_else() {
        let part = |name: &str| {
            planned(&[
                "--command",
                "final",
                "--part",
                name,
                "--against",
                HASH,
                "--label",
                "main",
                "--count",
                "4",
                "--commit",
                HASH,
            ])
            .map(|(command, _)| command)
        };
        assert_eq!(
            part("ab-tiers").unwrap(),
            "ab --base ../ab-base --label main --top 20 --keep-going --count 4 -- -E not \
             test(/(^|::)sys_/)"
        );
        assert!(part("ab-system").unwrap().starts_with(
            "ab --base ../ab-base --label main --top 20 --keep-going --count 4 -- -E \
                     (test(/(^|::)sys_/)) or ("
        ));
        assert_eq!(
            part("tests").unwrap(),
            "ci --tiers --top 20 --time-not-judged"
        );
        assert_eq!(
            part("size").unwrap(),
            format!("size --check --against-main{}", size_target())
        );
        let error = planned(&["--final"]).unwrap_err();
        assert!(
            error.contains("each given its part by the workflow"),
            "{error}"
        );
        let error = planned(&["--final", "--part", "all"]).unwrap_err();
        assert!(
            error.contains("ab-tiers, ab-system, tests, size"),
            "{error}"
        );
        // The part of a final run from before its A/B was split.
        assert!(planned(&["--final", "--part", "ab"]).is_err());
        // A job given no `against` (a dispatch by hand) is told so before
        // anything is built, and does not look for a base that is not there.
        let error = planned(&["--command", "final", "--part", "ab-system"]).unwrap_err();
        assert!(error.contains("needs `-f against=main`"), "{error}");
        assert_eq!(
            planned(&["--command", "final", "--part", "tests"])
                .unwrap()
                .0,
            "ci --tiers --top 20 --time-not-judged",
            "the other parts need none"
        );
    }

    #[test]
    fn a_final_run_refuses_the_inputs_that_would_change_a_part() {
        for (arguments, said) in [
            (&["--final", "--os", "windows"][..], "`--os"),
            (&["--final", "--filter", "test(=a)"], "`--filter`"),
            (&["--final", "--load", "2"], "`--load`"),
            (&["--final", "--cores", "2"], "`--cores`"),
            (&["--final", "--capture", "no"], "`--capture no`"),
            (&["--final", "--testkit", "profile"], "`--testkit`"),
            (&["--final", "--profile", "dist"], "`--profile"),
            (&["--command", "final -p x"], "takes no words"),
            (
                &["--command", "test", "--part", "ab-tiers"],
                "goes with `--final`",
            ),
            (&["--command", "test", "--full"], "goes with `--final`"),
            (
                &["--command", "test", "--narrow", "yes"],
                "goes with `--final`",
            ),
            (
                &["--final", "--dispatch", "b", "--full", "--reuse", "42"],
                "does not go with `--reuse`",
            ),
            (
                &["--final", "--part", "size", "--full", "--narrow", "yes"],
                "does not go with `--reuse` or `--narrow`",
            ),
            (&["--final", "--reuse", "42"], "goes with `--dispatch`"),
            (
                &["--final", "--dispatch", "b", "--reuse", "main"],
                "is not a run's id",
            ),
            (
                &[
                    "--final",
                    "--dispatch",
                    "b",
                    "--reuse",
                    "42",
                    "--against",
                    "other",
                ],
                "leave `--against` out",
            ),
            // A job is told what it may leave out; a dispatch works it out.
            (
                &["--final", "--dispatch", "b", "--narrow", "yes"],
                "what the workflow tells a final run's job",
            ),
        ] {
            let error = Inputs::parse(&strings(arguments)).unwrap_err();
            assert!(error.contains(said), "{arguments:?}: {error}");
        }
        // `--testkit none` is the default, and no change.
        assert!(Inputs::parse(&strings(&["--final", "--testkit", "none"])).is_ok());
    }

    #[test]
    fn a_final_dispatch_sends_final_and_main_resolved_and_no_os() {
        let inputs =
            Inputs::parse(&strings(&["--final", "--count", "3", "--dispatch", "b"])).unwrap();
        let (inputs, said) = for_dispatch(inputs, |_| Ok(HASH.to_owned())).unwrap();
        assert!(
            said.unwrap()
                .ends_with("(resolved at dispatch); the report calls it main")
        );
        assert_eq!(
            dispatch_arguments("b", &inputs).join(" "),
            format!(
                "workflow run try --ref b -f command=final -f count=3 -f against={HASH} \
                 -f label=main"
            ),
            "a dispatch that says nothing of narrowing is the whole run"
        );
        // What it may leave out goes in an input of its own, so that the
        // command, which the workflow's conditions read, is always `final`.
        for (narrow, word) in [
            (Narrow::Diff, "yes".to_owned()),
            (
                Narrow::Reuse(Earlier {
                    run: 42,
                    head: HASH.to_owned(),
                    base: HASH.to_owned(),
                    ran: None,
                }),
                format!("42:{HASH}:{HASH}:all"),
            ),
        ] {
            let sent = Inputs {
                narrow: Some(narrow.clone()),
                ..inputs.clone()
            };
            let arguments = dispatch_arguments("b", &sent);
            assert!(arguments.contains(&"command=final".to_owned()));
            assert!(
                arguments.contains(&format!("narrow={word}")),
                "{arguments:?}"
            );
            // And a job reads it back.
            let read =
                Inputs::parse(&strings(&["--final", "--part", "size", "--narrow", &word])).unwrap();
            assert_eq!(read.narrow, Some(narrow));
        }
        // Empty is what the workflow passes for a run dispatched by hand.
        let whole =
            Inputs::parse(&strings(&["--final", "--part", "size", "--narrow", ""])).unwrap();
        assert_eq!(whole.narrow, None);
        assert!(super::allowed(None).unwrap_err().is_full());
        // So is anything it does not read: never a run with less in it, and
        // never a guess.
        for odd in [
            "no",
            "YES",
            "yes please",
            "true",
            "all",
            "42",
            "42:main:main:all",
            &format!("42:{HASH}:{HASH}"),
            &format!("42:{HASH}:{HASH}:"),
        ] {
            let read =
                Inputs::parse(&strings(&["--final", "--part", "size", "--narrow", odd])).unwrap();
            let whole = super::allowed(read.narrow.as_ref()).unwrap_err();
            assert!(whole.is_full(), "{odd}: {whole:?}");
        }
        let yes = super::allowed(Some(&Narrow::Diff));
        assert_eq!(yes, Ok(None));
    }

    /// The A/B of a few crates: each half builds and runs those, and nothing
    /// else changes.
    #[test]
    fn a_narrowed_half_names_its_crates_and_the_other_parts_are_whole() {
        let inputs = Inputs::parse(&strings(&[
            "--final",
            "--part",
            "ab-tiers",
            "--against",
            HASH,
            "--label",
            "main",
        ]))
        .unwrap();
        let crates = ["cineris-cli".to_owned(), "cineris-core".to_owned()];
        let of = |part: &str| {
            inputs
                .for_part(part, Some(&crates))
                .unwrap()
                .command()
                .unwrap()
                .join(" ")
        };
        assert_eq!(
            of("ab-tiers"),
            "ab --base ../ab-base --label main --top 20 --keep-going -p cineris-cli -p \
             cineris-core -- -E not test(/(^|::)sys_/)"
        );
        let system = of("ab-system");
        assert!(
            system.contains(
                "-p cineris-cli -p cineris-core -p cineris-base -p cineris-term -p cineris-tools \
                 -- -E (test(/(^|::)sys_/) and (package(=cineris-cli) or \
                 package(=cineris-core))) or ("
            ),
            "{system}"
        );
        assert_eq!(of("tests"), "ci --tiers --top 20 --time-not-judged");
        assert!(!of("size").contains("-p "));
    }

    /// A final run's tests on Linux 22.04 are the one job whose time is not
    /// judged. The required jobs run `ci test`, which takes no such option,
    /// and no workflow names it.
    #[test]
    fn only_a_final_runs_tests_on_22_04_are_not_judged_on_time() {
        let command = |arguments: &[&str]| planned(arguments).unwrap().0;
        assert!(!command(&["--command", "test"]).contains("not-judged"));
        assert!(!command(&["--command", "test -p cineris-base"]).contains("not-judged"));
        let refused = planned(&["--command", "ci --tiers --time-not-judged"]).unwrap_err();
        assert!(
            refused.contains("a final run's tests on Linux 22.04"),
            "{refused}"
        );
        for part in FINAL_PARTS {
            let command = command(&[
                "--command",
                "final",
                "--part",
                part.part,
                "--against",
                "main",
            ]);
            assert_eq!(
                command.contains("--time-not-judged"),
                part.job == "linux-22.04",
                "{command}"
            );
        }
        for form in [
            &["test", "--time-not-judged"][..],
            &["test", "tiers", "--from-archive", "x", "--time-not-judged"],
            &["--time-not-judged"],
            &["--tiers", "--time-not-judged", "-p", "x"],
            &["--tiers", "--time-not-judged", "--from", "x.xml"],
        ] {
            let form: Vec<String> = form.iter().map(|&word| word.to_owned()).collect();
            assert!(
                crate::checks::check_ci_arguments(&form).is_err(),
                "{form:?}"
            );
        }
        let workflows = crate::workspace::root().join(".github/workflows");
        for file in std::fs::read_dir(workflows).unwrap() {
            let file = file.unwrap().path();
            let text = std::fs::read_to_string(&file).unwrap();
            assert!(!text.contains("time-not-judged"), "{}", file.display());
        }
    }

    #[test]
    fn a_size_of_a_commit_records_that_commit_and_no_other() {
        assert_eq!(
            super::commit_variable("size", Some(HASH)),
            Some(("GITHUB_SHA", HASH))
        );
        assert_eq!(super::commit_variable("size", None), None, "the ref's head");
        assert_eq!(super::commit_variable("ci", Some(HASH)), None);
    }

    /// The runs of the tests as the job makes them leave their directories
    /// on a hosted runner, as the job does; a stress run and a break's,
    /// which repeat the tests, are not told to.
    #[test]
    fn only_the_jobs_runs_of_the_tests_are_told_to_leave_their_directories() {
        let keep = (super::KEEP_DIRECTORIES, "1");
        assert_eq!(super::variables_for("ci", None), [keep]);
        assert_eq!(super::variables_for("ab", None), [keep]);
        for repeats in ["stress", "mutate", "perf", "startup"] {
            assert_eq!(super::variables_for(repeats, None), [], "{repeats}");
        }
        assert_eq!(
            super::variables_for("size", Some(HASH)),
            [("GITHUB_SHA", HASH)]
        );
        // The test kit's own name for it.
        assert_eq!(super::KEEP_DIRECTORIES, cineris_testkit::scratch::KEEP);
    }

    /// A command's whole output is in the file, both streams in order, and
    /// its exit code is the command's own.
    #[test]
    fn sys_a_logged_run_ends_with_the_commands_own_code_and_all_it_said() {
        let log = std::env::temp_dir().join(format!("xtask-try-log-{}", std::process::id()));
        let run = |script: &str| {
            let mut command = if cfg!(windows) {
                let mut command = std::process::Command::new("cmd");
                command.arg("/C");
                command
            } else {
                let mut command = std::process::Command::new("sh");
                command.arg("-c");
                command
            };
            command.arg(script).env("TRY_LOG", "the job's");
            let ended = super::logged(&mut command, &log);
            (ended, std::fs::read_to_string(&log).unwrap_or_default())
        };
        let (ended, said) = run("echo one&& echo two>&2&& echo three&& exit 7");
        assert_eq!(ended, Ok(std::process::ExitCode::from(7)));
        assert_eq!(
            said.split_whitespace().collect::<Vec<_>>(),
            ["one", "two", "three"]
        );
        let (ended, said) = run("echo fine");
        assert_eq!(ended, Ok(std::process::ExitCode::SUCCESS));
        assert_eq!(said.trim(), "fine");
        // The command is not told of the file: it would start itself again.
        let shown = if cfg!(windows) {
            "echo [%TRY_LOG%]"
        } else {
            "echo [$TRY_LOG]"
        };
        assert!(!run(shown).1.contains("the job's"));
        // A log that cannot be made runs nothing and is no pass.
        let nowhere = log.join("no").join("folder");
        let _ = std::fs::remove_file(&log);
        let mut command = std::process::Command::new("cargo");
        assert!(super::logged(command.arg("--version"), &nowhere).is_err());
    }

    #[test]
    fn a_final_part_runs_only_on_its_own_system() {
        assert!(check_runner("ab-tiers", true).is_ok());
        assert!(check_runner("ab-system", true).is_ok());
        assert!(check_runner("ab-system", false).is_err());
        assert!(check_runner("tests", false).is_ok());
        assert!(check_runner("size", false).is_ok());
        let error = check_runner("ab-tiers", false).unwrap_err();
        assert!(error.contains("windows-latest"), "{error}");
        assert!(check_runner("size", true).is_err());
        assert!(check_runner("other", true).is_err());
    }

    /// The JSON of the final run's matrix in `try.yml`: what follows
    /// `inputs.command == 'final' && '`, up to the next quote.
    fn final_matrix(workflow: &str) -> serde_json::Value {
        let start = workflow
            .find("inputs.command == 'final' && '")
            .expect("try.yml chooses a matrix for a final run")
            + "inputs.command == 'final' && '".len();
        let end = start + workflow[start..].find('\'').expect("the JSON ends");
        serde_json::from_str(&workflow[start..end]).expect("the matrix is JSON")
    }

    #[test]
    fn the_workflows_final_matrix_is_the_final_runs_parts() {
        let workflow = include_str!("../../.github/workflows/try.yml");
        let matrix = final_matrix(workflow);
        let entries = matrix.as_array().expect("a list of jobs");
        assert_eq!(entries.len(), FINAL_PARTS.len());
        for (entry, part) in entries.iter().zip(FINAL_PARTS) {
            assert_eq!(entry["name"], part.job, "{entry}");
            assert_eq!(entry["os"], part.runs_on, "{entry}");
            assert_eq!(entry["part"], part.part, "{entry}");
        }
        // Each job is told its part, and only a final run's job.
        assert!(
            workflow
                .contains("TRY_PART: ${{ inputs.command == 'final' && matrix.runner.part || '' }}"),
            "the part reaches the job"
        );
        // Only the A/B's job checks out a base; only the size job has the
        // token; each run step stops under its job's limit, so that the
        // upload after it runs.
        assert_eq!(
            workflow
                .matches(
                    "if: inputs.against != '' && (inputs.command != 'final' || startsWith(matrix.runner.part, 'ab-'))"
                )
                .count(),
            2,
            "the base's checkout and its move"
        );
        assert_eq!(
            workflow
                .matches(
                    "GH_TOKEN: ${{ (startsWith(inputs.command, 'size') || inputs.command == 'final' && matrix.runner.part == 'size') && github.token || '' }}"
                )
                .count(),
            2
        );
        assert!(workflow.contains(
            "timeout-minutes: ${{ contains(format(' {0} ', inputs.command), ' --job ') && 240 || (startsWith(inputs.command, 'mutate') && 90 || ((inputs.command == 'final' || inputs.against != '') && 60 || 45)) }}"
        ));
        assert_eq!(
            workflow
                .matches(
                    "timeout-minutes: ${{ contains(format(' {0} ', inputs.command), ' --job ') && 230 || (startsWith(inputs.command, 'mutate') && 80 || ((inputs.command == 'final' || inputs.against != '') && 50 || 35)) }}"
                )
                .count(),
            2,
            "each run step, ten minutes under its job"
        );
        assert_eq!(
            super::MUTATE_STEP_MINUTES,
            80,
            "the run step's limit for mutate"
        );
        assert_eq!(
            workflow.matches("added+=(--part \"$TRY_PART\")").count()
                + workflow
                    .matches("$added += @('--part', $env:TRY_PART)")
                    .count(),
            2,
            "both runners pass it on"
        );
        // Windows' step waits for the command and not for whoever holds its
        // output: no pipe after it, its own exit code, and the log printed
        // by a step that runs whatever became of this one.
        let (_, windows) = workflow.split_once("- name: Run (Windows)\n").unwrap();
        let (windows, after) = windows.split_once("\n      - name: ").unwrap();
        assert!(!windows.contains(" | "), "{windows}");
        assert!(windows.contains("TRY_LOG: ${{ runner.temp }}/try-output.log\n"));
        assert!(
            windows.contains("            @added\n          # `cargo` that could not be started")
        );
        assert!(
            windows.contains(
                "if ($null -eq $LASTEXITCODE) { exit 1 }\n          exit $LASTEXITCODE\n"
            )
        );
        assert!(after.starts_with(
            "Print the output, and name what the run left behind (Windows)\n        if: ${{ \
             !cancelled() && runner.os == 'Windows' }}\n"
        ));
        // What a job may leave out reaches both runners, and is empty, the
        // whole run, unless a dispatch fills it.
        assert_eq!(
            workflow.matches("TRY_NARROW: ${{ inputs.narrow }}").count(),
            2
        );
        assert_eq!(
            workflow
                .matches("added+=(--narrow \"$TRY_NARROW\")")
                .count()
                + workflow
                    .matches("$added += @('--narrow', $env:TRY_NARROW)")
                    .count(),
            2
        );
        let (_, input) = workflow.split_once("\n      narrow:\n").unwrap();
        let (input, _) = input.split_once("\n      scratch:\n").unwrap();
        assert!(input.contains("Empty: the full run."), "{input}");
        assert!(input.ends_with("default: \"\""), "{input}");
        // The halves' records are kept.
        assert!(workflow.contains("            target/ab/final.json\n"));
        // Each half's job is the one its reader looks for.
        for half in Half::BOTH {
            let part = FINAL_PARTS
                .iter()
                .find(|part| part.part == half.part())
                .expect("a part for each half");
            assert_eq!(format!("try-{}", part.job), half.job());
        }
    }

    #[test]
    fn a_job_ab_is_test_job_with_against_and_its_options_go_to_ab_job() {
        assert_eq!(
            try_command(&[
                "--command",
                "test --job --setup-head .github/x.sh --keep-build -p cineris-base",
                "--against",
                "main",
                "--count",
                "4",
            ])
            .unwrap(),
            "ab --job --base ../ab-base --label main --minutes 200 --count 4 --setup-head \
             .github/x.sh --keep-build -p cineris-base"
        );
        // An odd count gives one side the first place more often.
        let error = try_command(&[
            "--command",
            "test --job",
            "--against",
            "main",
            "--count",
            "3",
        ])
        .unwrap_err();
        assert!(error.contains("an even number of rounds"), "{error}");
        assert_eq!(
            try_command(&[
                "--command",
                "test --job --setup-base a.sh --setup-head b.sh",
                "--against",
                HASH,
                "--label",
                "main",
            ])
            .unwrap(),
            "ab --job --base ../ab-base --label main --minutes 200 --setup-base a.sh \
             --setup-head b.sh"
        );
        // The layout's A/B: one side from an archive, as `ab --job` takes it
        // (which checks the side's name and refuses it with -p).
        assert_eq!(
            try_command(&[
                "--command",
                "test --job --from-archive head --keep-build",
                "--against",
                "main",
                "--count",
                "4",
            ])
            .unwrap(),
            "ab --job --base ../ab-base --label main --minutes 200 --count 4 --keep-build \
             --from-archive head"
        );
        let error = try_command(&[
            "--command",
            "test --job --from-archive head -p cineris-base",
            "--against",
            "main",
        ])
        .unwrap_err();
        assert!(error.contains("no -p"), "{error}");
        for (arguments, said) in [
            (
                &["--command", "test --job"][..],
                "it goes with the `against` input",
            ),
            (
                &["--command", "test --setup-base a.sh", "--against", "main"],
                "it goes with `--job`",
            ),
            (
                &[
                    "--command",
                    "test --job --setup-base a --setup-base b",
                    "--against",
                    "main",
                ],
                "given twice",
            ),
            (
                &[
                    "--command",
                    "test --job",
                    "--against",
                    "main",
                    "--capture",
                    "no",
                ],
                "`--capture no`",
            ),
        ] {
            let error = try_command(arguments).unwrap_err();
            assert!(error.contains(said), "{arguments:?}: {error}");
        }
        // After a `--` of the command's own, a word is the test binaries'.
        assert_eq!(
            job_words(&strings(&["-p", "x", "--", "--job"])).unwrap(),
            (None, strings(&["-p", "x", "--", "--job"]))
        );
    }

    fn strings(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    // ------------------------------------------------------------ shares

    #[test]
    fn a_share_runs_its_part_and_the_gathering_reads_the_records() {
        assert_eq!(
            try_command(&[
                "--command",
                "mutate step-12 --jobs 2",
                "--shards",
                "4",
                "--shard",
                "3"
            ]),
            Ok("mutate --minutes 0 step-12 --jobs 2 --shard 3/4".to_owned())
        );
        assert_eq!(
            try_command(&[
                "--command",
                "mutate step-12",
                "--shards",
                "4",
                "--gather",
                "/r/shards"
            ]),
            Ok("mutate --gather /r/shards --shards 4".to_owned())
        );
        // `--changed` names the breaks, shared out or not.
        assert_eq!(
            try_command(&["--command", "mutate --changed origin/main"]),
            Ok("mutate --minutes 0 --changed origin/main".to_owned())
        );
        // One share is the run itself, and the workflow's default.
        assert_eq!(
            try_command(&["--command", "mutate step-12", "--shards", "1"]),
            Ok("mutate --minutes 0 step-12".to_owned())
        );
        for (arguments, expected) in [
            (
                &["--command", "test", "--shards", "3"][..],
                "it goes with `mutate`",
            ),
            (
                &["--command", "final", "--shards", "2"],
                "it goes with `mutate`",
            ),
            (
                &["--command", "mutate step-12", "--shards", "11"],
                "a number from 1 to 10",
            ),
            (
                &[
                    "--command",
                    "mutate step-12",
                    "--shards",
                    "3",
                    "--shard",
                    "4",
                ],
                "a share from 1 to 3",
            ),
            (
                &["--command", "mutate step-12", "--shard", "1"],
                "go with `--shards` above 1",
            ),
            (
                &["--command", "mutate step-12", "--gather", "x"],
                "go with `--shards` above 1",
            ),
            (
                &[
                    "--command",
                    "mutate step-12",
                    "--shards",
                    "2",
                    "--shard",
                    "1",
                    "--gather",
                    "x",
                ],
                "not both",
            ),
            (
                &[
                    "--command",
                    "mutate step-12 --budget 30m",
                    "--shards",
                    "2",
                    "--shard",
                    "1",
                ],
                "`--budget` does not go with `shards`",
            ),
            (
                &["--command", "mutate step-12 --shard 1/2"],
                "gives each job its part",
            ),
            (&["--command", "mutate --changed"], "needs a ref"),
            (&["--command", "mutate --changed --jobs"], "is not a ref"),
        ] {
            let error = try_command(arguments).unwrap_err();
            assert!(error.contains(expected), "{arguments:?}: {error}");
        }
    }

    #[test]
    fn a_dry_run_of_a_run_shared_out_shows_each_share_and_the_gathering_and_dispatches_the_number()
    {
        let planned = plan(
            &strings(&[
                "--command",
                "mutate step-12",
                "--shards",
                "3",
                "--os",
                "both",
                "--dry-run",
            ]),
            || Ok(Vec::new()),
        )
        .unwrap();
        assert!(planned.command.is_empty());
        let lines: Vec<&str> = planned.notes.iter().map(String::as_str).collect();
        assert_eq!(
            lines,
            [
                "shard-linux-1 (share 1 of 3): $ cargo xtask mutate --minutes 0 step-12 --shard 1/3",
                "shard-linux-2 (share 2 of 3): $ cargo xtask mutate --minutes 0 step-12 --shard 2/3",
                "shard-linux-3 (share 3 of 3): $ cargo xtask mutate --minutes 0 step-12 --shard 3/3",
                "try-linux (the 3 shares' records gathered, on Linux): $ cargo xtask mutate --gather $RUNNER_TEMP/shards --shards 3",
                "shard-windows-1 (share 1 of 3): $ cargo xtask mutate --minutes 0 step-12 --shard 1/3",
                "shard-windows-2 (share 2 of 3): $ cargo xtask mutate --minutes 0 step-12 --shard 2/3",
                "shard-windows-3 (share 3 of 3): $ cargo xtask mutate --minutes 0 step-12 --shard 3/3",
                "try-windows (the 3 shares' records gathered, on Linux): $ cargo xtask mutate --gather $RUNNER_TEMP/shards --shards 3",
            ]
        );
        // Not told its part, a job refuses to run.
        let error = plan(
            &strings(&["--command", "mutate step-12", "--shards", "3"]),
            || Ok(Vec::new()),
        )
        .unwrap_err();
        assert!(
            error.contains("`--dry-run` shows what each runs"),
            "{error}"
        );

        let inputs = Inputs::parse(&strings(&[
            "--command",
            "mutate --changed main",
            "--shards",
            "5",
            "--os",
            "linux",
        ]))
        .unwrap();
        let (inputs, said) = for_dispatch(inputs, |reference| {
            assert_eq!(reference, "main");
            Ok("0123456789abcdef0123456789abcdef01234567".to_owned())
        })
        .unwrap();
        assert_eq!(
            inputs.words,
            [
                "mutate",
                "--changed",
                "0123456789abcdef0123456789abcdef01234567"
            ]
        );
        assert_eq!(
            said.as_deref(),
            Some("--changed: main is 0123456789ab (resolved at dispatch)")
        );
        let arguments = dispatch_arguments("x", &inputs);
        assert!(
            arguments.windows(2).any(|pair| pair == ["-f", "shards=5"]),
            "{arguments:?}"
        );
        let error = for_dispatch(
            Inputs::parse(&strings(&["--command", "mutate --changed gone"])).unwrap(),
            |_| Err("HTTP 422".to_owned()),
        )
        .unwrap_err();
        assert!(
            error.contains("`--changed gone` names no commit"),
            "{error}"
        );
    }

    /// The list of shares `try.yml`'s matrix gives for `shards` = `number`.
    fn shares_in_workflow(workflow: &str, number: usize) -> String {
        let marker = format!("inputs.shards == '{number}' && '");
        let start = workflow
            .find(&marker)
            .unwrap_or_else(|| panic!("try.yml has no matrix for {number} shares"))
            + marker.len();
        let end = start + workflow[start..].find('\'').unwrap();
        workflow[start..end].to_owned()
    }

    #[test]
    fn the_workflows_shares_are_the_numbers_try_takes_and_its_gathering_is_named_as_a_run_is() {
        let workflow = include_str!("../../.github/workflows/try.yml");
        for number in 2..=crate::mutate::shard::MOST {
            let expected: Vec<String> = (1..=number).map(|shard| shard.to_string()).collect();
            assert_eq!(
                shares_in_workflow(workflow, number),
                format!("[{}]", expected.join(",")),
                "{number} shares"
            );
        }
        let options: Vec<String> = (1..=crate::mutate::shard::MOST)
            .map(|number| format!("\"{number}\""))
            .collect();
        assert!(
            workflow.contains(&format!("options: [{}]", options.join(", "))),
            "the `shards` input's choices"
        );
        // Each share's job and its artifacts are named for it, and the
        // gathering is `try-<runner>`, as an unshared run's job is.
        for named in [
            "name: ${{ matrix.shard == 0 && format('try-{0}', matrix.runner.name) || format('shard-{0}-{1}', matrix.runner.name, matrix.shard) }}",
            "name: shard-record-${{ matrix.runner.name }}-${{ matrix.shard }}",
            "pattern: shard-record-${{ matrix.runner.name }}-*",
            "  gather:\n    name: try-${{ matrix.runner.name }}\n    needs: test\n",
        ] {
            assert!(workflow.contains(named), "{named}");
        }
        for (os, names) in super::SHARD_OSES {
            let listed: Vec<String> = names
                .iter()
                .map(|name| format!("{{\"name\":\"{name}\"}}"))
                .collect();
            let gathered = format!("[{}]", listed.join(","));
            // Each OS's list is the one its condition gives, and `both`'s
            // is the last, which any other value falls to.
            let chosen = if os == "both" {
                format!("|| '{gathered}') }}}}")
            } else {
                format!("inputs.os == '{os}' && '{gathered}'")
            };
            assert!(
                workflow.contains(&chosen),
                "the gathering's runners for os={os}: {chosen}"
            );
        }
        // The gathering runs after every share, failed ones too, for a run
        // shared out, and not after a cancel; a mutate run's checkout has
        // the history `--changed` reads.
        for exact in [
            "    if: ${{ !cancelled() && inputs.shards != '1' && startsWith(inputs.command, 'mutate') }}\n",
            "fetch-depth: ${{ startsWith(inputs.command, 'mutate') && '0' || '1' }}",
            "pattern: shard-record-${{ matrix.runner.name }}-*\n          path: ${{ runner.temp }}/shards\n",
        ] {
            assert!(workflow.contains(exact), "{exact}");
        }
        // Each share marks its record begun before anything can fail, and
        // uploads it, with its kept reports, over an earlier attempt's; the
        // gathering keeps the shares' reports for try-result.
        for exact in [
            "      - name: Mark the share as begun\n        if: matrix.shard != 0\n",
            "printf '{\"shard\":%d,\"of\":%d,\"os\":\"%s\",\"end\":null}\\n' \"$TRY_SHARD\" \"$TRY_SHARDS\" \"$TRY_OS\" > target/mutate/shard.json",
            "          path: |\n            target/mutate/shard.json\n            target/mutate/logs/baseline-*.junit.xml\n",
            "            ${{ runner.temp }}/try-output.log\n            ${{ runner.temp }}/shards/*/logs/baseline-*.junit.xml\n",
        ] {
            assert!(workflow.contains(exact), "{exact}");
        }
        assert_eq!(
            workflow.matches("upload-artifact@").count(),
            workflow.matches("          overwrite: true\n").count(),
            "every upload replaces an earlier attempt's"
        );
        let mark = workflow.find("Mark the share as begun").unwrap();
        let checkout = workflow.find("actions/checkout@").unwrap();
        let toolchain = workflow.find("rustup toolchain install").unwrap();
        assert!(
            checkout < mark && mark < toolchain,
            "after the checkout, which cleans the tree, and before anything that can fail"
        );
        // It reads this run's artifacts and no other's.
        let gather_job = &workflow[workflow.find("\n  gather:\n").unwrap()..];
        for never in ["run-id:", "github-token:", "repository:"] {
            assert!(
                !gather_job.contains(never),
                "the gathering's download has `{never}`"
            );
        }
        // The job and the gathering both pass the number on, and each share
        // its own.
        assert_eq!(
            workflow
                .matches("TRY_SHARD: ${{ matrix.shard != 0 && matrix.shard || '' }}")
                .count(),
            2
        );
        assert!(workflow.contains("added+=(--shards \"$TRY_SHARDS\")"));
        assert!(workflow.contains("$added += @('--shards', $env:TRY_SHARDS)"));
        assert!(workflow.contains("--shards \"$TRY_SHARDS\" --gather \"$RUNNER_TEMP/shards\""));
    }

    /// A scratch file of `text` in a folder of its own, named `name`.
    fn scratch_file(test: &str, name: &str, text: &str) -> std::path::PathBuf {
        let folder =
            std::env::temp_dir().join(format!("xtask-try-scratch-{test}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join(name);
        std::fs::write(&file, text).unwrap();
        file
    }

    fn owned(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn a_scratch_files_path_is_read_whatever_its_characters_and_not_sent() {
        // A folder with a space and a letter no word sent may hold; on
        // Windows, the system's own path has backslashes too.
        let folder = std::env::temp_dir().join(format!(
            "xtask-try-scratch-path-{} a+\u{e9}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("finding.rs");
        std::fs::write(&file, "#[test]\nfn t() {}\n").unwrap();
        let path = file.to_str().unwrap();
        let planned = plan(
            &owned(&["--scratch", "base", path, "--dry-run", "--os", "linux"]),
            || Ok(workspace()),
        );
        let _ = std::fs::remove_dir_all(&folder);
        let planned = planned.unwrap();
        assert_eq!(
            planned.command.join(" "),
            "scratch-test base $RUNNER_TEMP/scratch/finding.rs"
        );
        // The job, which reads no file, still refuses such a word.
        assert!(try_command(&["--command", &format!("scratch-test base {path}")]).is_err());
    }

    #[test]
    fn a_scratch_test_is_read_locally_and_sent_as_its_name_and_its_text() {
        let text = "#[test]\nfn the_finding() { assert!(true); }\n";
        let file = scratch_file("local", "Review_R4-check.rs", text);
        let path = file.to_str().unwrap();
        let planned = |arguments: &[&str]| {
            plan(&owned(arguments), || Ok(workspace()))
                .map(|plan| (plan.command.join(" "), plan.notes.join("\n"), plan.inputs))
        };
        let (command, notes, inputs) =
            planned(&["--scratch", "base", path, "--dry-run", "--os", "linux"]).unwrap();
        assert_eq!(
            command,
            "scratch-test base $RUNNER_TEMP/scratch/review_r4_check.rs"
        );
        assert!(
            notes.contains(&format!(
                "scratch: review_r4_check.rs, {} characters, goes in the `scratch` input",
                text.len()
            )),
            "{notes}"
        );
        assert_eq!(
            inputs.words,
            owned(&["scratch-test", "base", "review_r4_check.rs"])
        );
        assert_eq!(inputs.scratch.as_deref(), Some(text));
        // `--command` says the same; the profile becomes the build's, and the
        // flags pass.
        let (command, _, _) = planned(&[
            "--command",
            &format!("scratch-test base {path} --no-capture --ignored"),
            "--profile",
            "release",
            "--dry-run",
        ])
        .unwrap();
        assert_eq!(
            command,
            "scratch-test base $RUNNER_TEMP/scratch/review_r4_check.rs --cargo-profile release \
             --ignored --no-capture"
        );
        // A dispatch sends the name in the command and the text in `scratch`,
        // and prints the text's size, not the text.
        let (_, _, inputs) =
            planned(&["--scratch", "base", path, "--ignored", "--dispatch", "b"]).unwrap();
        let arguments = dispatch_arguments("b", &inputs);
        assert!(
            arguments.windows(2).any(|pair| pair[0] == "-f"
                && pair[1] == "command=scratch-test base review_r4_check.rs --ignored"),
            "{arguments:?}"
        );
        assert!(
            arguments.contains(&format!("scratch={text}")),
            "{arguments:?}"
        );
        let shown = shown_arguments(&arguments).join(" ");
        assert!(
            shown.contains(&format!("scratch=<{} characters>", text.len())),
            "{shown}"
        );
        assert!(!shown.contains("the_finding"), "{shown}");
        // `--ignored` is `--scratch`'s, and `--scratch` is a command.
        for (arguments, said) in [
            (
                &["--command", "test", "--ignored", "--dry-run"][..],
                "`--ignored` goes with `--scratch`",
            ),
            (
                &["--command", "test", "--scratch", "base", path, "--dry-run"],
                "not both",
            ),
            (&["--scratch", "base"], "needs a crate and a file"),
        ] {
            let error = planned(arguments).unwrap_err();
            assert!(error.contains(said), "{arguments:?}: {error}");
        }
        // A file that is not there is said, locally.
        let error = planned(&["--scratch", "base", "/no/such/f.rs", "--dry-run"]).unwrap_err();
        assert!(error.contains("could not read /no/such/f.rs"), "{error}");
        let _ = std::fs::remove_dir_all(file.parent().unwrap());
    }

    #[test]
    fn a_scratch_file_over_the_limit_or_empty_is_refused_locally_and_in_the_job() {
        let planned = |text: &str| {
            let file = scratch_file("limit", "f.rs", text);
            let outcome = plan(
                &owned(&["--scratch", "base", file.to_str().unwrap(), "--dry-run"]),
                || Ok(workspace()),
            )
            .map(|plan| plan.command.join(" "));
            let _ = std::fs::remove_dir_all(file.parent().unwrap());
            outcome
        };
        assert!(planned(&"x".repeat(32_000)).is_ok());
        // Characters, not bytes: GitHub and Windows count characters; and
        // Windows counts one outside the Basic Multilingual Plane twice.
        assert!(planned(&"é".repeat(32_000)).is_ok());
        let error = planned(&"\u{1F600}".repeat(16_001)).unwrap_err();
        assert!(error.contains("has 32002 characters"), "{error}");
        let error = planned(&"x".repeat(32_001)).unwrap_err();
        assert!(
            error.contains("has 32001 characters") && error.contains("of 32000 at most"),
            "{error}"
        );
        assert!(
            error.contains("65,535") && error.contains("32,767"),
            "{error}"
        );
        let error = planned("").unwrap_err();
        assert!(error.contains("is empty"), "{error}");
        // In the job too.
        let folder = std::env::temp_dir().join(format!(
            "xtask-try-scratch-job-limit-{}",
            std::process::id()
        ));
        let error = write_scratch(&folder, "f.rs", Some(&"x".repeat(32_001))).unwrap_err();
        assert!(error.contains("has 32001 characters"), "{error}");
        assert!(!folder.join("f.rs").exists());
    }

    #[test]
    fn a_scratch_files_name_is_sanitised_locally_and_checked_again_in_the_job() {
        let refused = [
            "../x", "a/b", "C:\\x", "", "X", "Finding", "1x", "_x", "x.y", "x-y", "nul", "con",
            "aux", "prn", "com1", "lpt9",
        ];
        for name in refused {
            // The rule both sides hold a name to.
            assert!(check_scratch_name(name).is_err(), "{name:?}");
            // The job, given the name in the command.
            let word = format!("{name}.rs");
            assert!(sent_scratch_name(&word).is_err(), "{word:?}");
            let error = try_command(&["--command", &format!("scratch-test base {word}")]);
            assert!(error.is_err(), "{word:?}: {error:?}");
        }
        for name in [
            "x",
            "finding",
            "review_r4_check",
            "a1_",
            "com",
            "com10",
            "console",
            "null",
        ] {
            check_scratch_name(name).unwrap();
            assert_eq!(sent_scratch_name(&format!("{name}.rs")), Ok(name));
        }
        // A word that is not `NAME.rs` at all.
        assert!(sent_scratch_name("x").is_err());
        assert!(sent_scratch_name("x.rs.rs").is_err());
        // Locally, the name sent is made of the file's own, as `scratch-test`
        // makes its module, so no folder, drive or case reaches the job...
        for (file, sent) in [
            ("../x.rs", "x"),
            ("a/b.rs", "b"),
            ("Finding.rs", "finding"),
            ("Review R4-check.rs", "review_r4_check"),
            ("C:\\x.rs", if cfg!(windows) { "x" } else { "c__x" }),
        ] {
            assert_eq!(
                scratch_name_of(Path::new(file)).as_deref(),
                Ok(sent),
                "{file}"
            );
        }
        // ... and refuses one that still makes no name.
        for file in ["1x.rs", "_x.rs", ".rs", "-.rs", ""] {
            assert!(scratch_name_of(Path::new(file)).is_err(), "{file:?}");
        }
    }

    #[test]
    fn the_job_writes_the_scratch_input_to_its_name_in_its_folder_and_nowhere_else() {
        // The folder is inside one of the test's own, so that a file a name
        // escaped to is seen there, and goes with it.
        let outer =
            std::env::temp_dir().join(format!("xtask-try-scratch-job-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&outer);
        let folder = outer.join("scratch");
        let text = "#[test]\nfn x() {}\n";
        let written = write_scratch(&folder, "finding.rs", Some(text)).unwrap();
        assert_eq!(written, folder.join("finding.rs"));
        assert_eq!(std::fs::read_to_string(&written).unwrap(), text);
        let listed: Vec<_> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(listed, ["finding.rs"]);
        // No input, or an empty one, is said: an older commit's `try` does
        // not know it, and a dispatch by hand may leave it out.
        for text in [None, Some("")] {
            let error = write_scratch(&folder, "other.rs", text).unwrap_err();
            assert!(error.contains("takes its file's text from it"), "{error}");
        }
        // A name that is not one writes nothing, inside the folder or out.
        for word in [
            "../escaped.rs",
            "a/b.rs",
            "C:\\x.rs",
            ".rs",
            "X.rs",
            "1x.rs",
        ] {
            assert!(write_scratch(&folder, word, Some(text)).is_err(), "{word}");
        }
        let listed: Vec<_> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(listed, ["finding.rs"]);
        let outside: Vec<_> = std::fs::read_dir(&outer)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(outside, ["scratch"]);
        let _ = std::fs::remove_dir_all(&outer);
    }

    #[test]
    fn a_scratch_test_against_a_ref_is_a_measurement_of_both_trees() {
        assert_eq!(
            try_command(&[
                "--command",
                "scratch-test cineris-index perf_x.rs --ignored",
                "--against",
                "main",
            ]),
            Ok(
                "perf-ab --base ../ab-base --label main --cargo-profile release -p \
                cineris-index --scratch $RUNNER_TEMP/scratch/perf_x.rs"
                    .to_owned()
            )
        );
        assert_eq!(
            try_command(&[
                "--command",
                "scratch-test cineris-index perf_x.rs --ignored",
                "--against",
                "main",
                "--profile",
                "dist",
                "--count",
                "5",
            ]),
            Ok(
                "perf-ab --base ../ab-base --label main --cargo-profile dist --count 5 -p \
                cineris-index --scratch $RUNNER_TEMP/scratch/perf_x.rs"
                    .to_owned()
            )
        );
        for (arguments, said) in [
            (
                &["--command", "scratch-test c f.rs", "--against", "main"][..],
                "give `--ignored`",
            ),
            (
                &[
                    "--command",
                    "scratch-test c f.rs --include-ignored",
                    "--against",
                    "main",
                ],
                "give `--ignored`",
            ),
            (
                &[
                    "--command",
                    "scratch-test c f.rs --ignored --include-ignored",
                    "--against",
                    "main",
                ],
                "two answers",
            ),
            (
                &["--command", "scratch-test c f.rs", "--count", "3"],
                "goes with `--against`",
            ),
            (
                &["--command", "scratch-test c f.rs", "--load", "3"],
                "stress run",
            ),
            (
                &["--command", "scratch-test c f.rs -- -E x"],
                "takes `--ignored`",
            ),
            (
                &["--command", "scratch-test c f.rs --cargo-profile ci"],
                "`--cargo-profile`",
            ),
            (&["--command", "scratch-test c"], "a crate and a file"),
            (
                &["--command", "scratch-test c f.rs g.rs"],
                "a crate and a file",
            ),
            (
                &["--command", "scratch-test c f.rs", "--capture", "no"],
                "`--capture no`",
            ),
        ] {
            let error = try_command(arguments).unwrap_err();
            assert!(error.contains(said), "{arguments:?}: {error}");
        }
        // Without one, the file as `scratch-test` runs it; ci adds no profile.
        assert_eq!(
            try_command(&["--command", "scratch-test c f.rs --include-ignored"]),
            Ok("scratch-test c $RUNNER_TEMP/scratch/f.rs --include-ignored".to_owned())
        );
    }

    #[test]
    fn a_scratch_tests_measurement_fetches_the_corpus_and_a_plain_one_does_not() {
        let command =
            |arguments: &[&str]| Inputs::parse(&owned(arguments)).unwrap().command().unwrap();
        assert!(super::reads_the_corpus(&command(&[
            "--command",
            "scratch-test c f.rs --ignored",
        ])));
        assert!(super::reads_the_corpus(&command(&[
            "--command",
            "scratch-test c f.rs --ignored",
            "--against",
            "main",
        ])));
        // The ignored tests run beside the others read it too.
        assert!(super::reads_the_corpus(&command(&[
            "--command",
            "scratch-test c f.rs --include-ignored",
        ])));
        for plain in ["scratch-test c f.rs", "scratch-test c f.rs --no-capture"] {
            assert!(
                !super::reads_the_corpus(&command(&["--command", plain])),
                "{plain}"
            );
        }
    }

    #[test]
    fn a_scratch_tests_crate_must_be_the_workspaces() {
        let none = |_: &Package| -> Result<Vec<PerfTest>, String> { Ok(Vec::new()) };
        check_with_tree(
            &owned(&["scratch-test", "base", "f.rs"]),
            &workspace(),
            &none,
        )
        .unwrap();
        let error = check_with_tree(
            &owned(&["scratch-test", "nope", "f.rs"]),
            &workspace(),
            &none,
        )
        .unwrap_err();
        assert!(
            error.contains("`nope` is no crate of this workspace"),
            "{error}"
        );
    }

    #[test]
    fn the_job_reads_the_scratch_input_from_its_variable_and_runs_the_file_it_wrote() {
        let folder =
            std::env::temp_dir().join(format!("xtask-try-scratch-variable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let runner_temp = folder.to_str().unwrap().to_owned();
        let text = "#[test]\n#[ignore]\nfn perf_x() {}\n";
        let variables = |runner: Option<&str>, scratch: Option<&str>| {
            let runner = runner.map(str::to_owned);
            let scratch = scratch.map(str::to_owned);
            move |name: &str| match name {
                "RUNNER_TEMP" => runner.clone(),
                SCRATCH_VARIABLE => scratch.clone(),
                _ => None,
            }
        };
        let words = owned(&["scratch-test", "cineris-index", "perf_x.rs", "--ignored"]);
        let mut command = Inputs::parse(&owned(&[
            "--command",
            "scratch-test cineris-index perf_x.rs --ignored",
            "--against",
            "main",
        ]))
        .unwrap()
        .command()
        .unwrap();
        scratch_for_job(
            &mut command,
            &words,
            variables(Some(&runner_temp), Some(text)),
        )
        .unwrap();
        let written = folder.join("scratch").join("perf_x.rs");
        assert_eq!(std::fs::read_to_string(&written).unwrap(), text);
        assert_eq!(command.last(), Some(&written.display().to_string()));
        assert!(
            !command.iter().any(|word| word.contains("$RUNNER_TEMP")),
            "{command:?}"
        );
        // No runner's folder, or no input, is refused, and nothing is run.
        let mut command = owned(&["scratch-test", "c", "$RUNNER_TEMP/scratch/f.rs"]);
        let words = owned(&["scratch-test", "c", "f.rs"]);
        for (runner, scratch, said) in [
            (None, Some(text), "RUNNER_TEMP is not set"),
            (Some(""), Some(text), "RUNNER_TEMP is not set"),
            (
                Some(runner_temp.as_str()),
                None,
                "the `scratch` input is empty",
            ),
            (
                Some(runner_temp.as_str()),
                Some(""),
                "takes its file's text from it",
            ),
        ] {
            let error =
                scratch_for_job(&mut command, &words, variables(runner, scratch)).unwrap_err();
            assert!(error.contains(said), "{runner:?} {scratch:?}: {error}");
        }
        assert!(!folder.join("scratch").join("f.rs").exists());
        // The workflow gives the input in that variable, to both run steps,
        // from `env:`.
        let workflow = include_str!("../../.github/workflows/try.yml");
        assert_eq!(
            workflow
                .matches(&format!("{SCRATCH_VARIABLE}: ${{{{ inputs.scratch }}}}"))
                .count(),
            2
        );
        let _ = std::fs::remove_dir_all(&folder);
    }
}
