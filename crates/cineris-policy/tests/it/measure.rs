//! Measuring what a decision costs. Not a check: the budget it bears on is
//! "tool call arguments complete → read-only tool started" in
//! `docs/performance-budgets.md`, and this prints the numbers that page
//! records.
//!
//! ```text
//! cargo test --release -p cineris-policy --test it -- --ignored --nocapture perf_
//! ```

use std::sync::Arc;
use std::time::{Duration, Instant};

use cineris_base::{PathOptions, PathResolver};
use cineris_policy::{Access, Engine, Request, default_sandbox};
use cineris_protocol::lease::{Effect, RuleAction};

use crate::{engine_with, parts, path, shell, user};

fn median(mut samples: Vec<Duration>) -> Duration {
    samples.sort();
    samples[samples.len() / 2]
}

fn time(runs: usize, mut work: impl FnMut()) -> (Duration, Duration) {
    // Once unmeasured, so that the first run's page faults are not counted.
    work();
    let samples: Vec<Duration> = (0..runs)
        .map(|_| {
            let start = Instant::now();
            work();
            start.elapsed()
        })
        .collect();
    let slowest = samples.iter().max().copied().unwrap_or_default();
    (median(samples), slowest)
}

/// Twenty rules, of the kinds a configuration has.
fn rules() -> Vec<cineris_policy::SourcedRule> {
    let mut rules = vec![
        user(Effect::Write, "**/.env*", RuleAction::Deny),
        user(Effect::Read, "secrets/**", RuleAction::Deny),
        user(Effect::Write, "migrations/**", RuleAction::Ask),
        user(Effect::Read, "~/notes/**", RuleAction::Allow),
        user(Effect::Exec, "git push --force*", RuleAction::Deny),
        user(Effect::Exec, "git push *", RuleAction::Ask),
        user(Effect::Network, "docs.rs", RuleAction::Allow),
        user(Effect::Ext, "docs/*", RuleAction::Allow),
    ];
    for command in [
        "cargo test *",
        "cargo build *",
        "cargo check *",
        "cargo clippy *",
        "cargo fmt *",
        "npm run *",
        "npm test *",
        "make *",
        "pytest *",
        "go test *",
        "just *",
        "rustfmt *",
    ] {
        rules.push(user(Effect::Exec, command, RuleAction::Allow));
    }
    rules
}

#[test]
#[ignore = "a measurement, run by hand in a release build"]
fn perf_deciding() {
    const RUNS: usize = 20_000;
    let engine = engine_with(|parts| parts.rules = rules());

    let read = [Access::Read {
        path: path("/work/app/src/main.rs"),
    }];
    let (read_median, read_max) = time(RUNS, || {
        drop(engine.decide(&Request {
            tool: "read",
            default: RuleAction::Allow,
            accesses: &read,
        }));
    });
    let (one_median, one_max) = time(RUNS, || drop(shell(&engine, "cargo test --workspace")));
    let line = "cd ./crates/cineris-policy && grep -n 'fn decide' src/engine.rs | sort | head -20 && git status";
    let (line_median, line_max) = time(RUNS, || drop(shell(&engine, line)));
    let (refused_median, refused_max) = time(RUNS, || {
        drop(shell(&engine, "cargo test $(echo --workspace)"))
    });

    // The same line with what it names followed on a real file system.
    let scratch = cineris_testkit::scratch!("perf_deciding");
    scratch.file("crates/cineris-policy/src/engine.rs", "fn decide() {}");
    // A directory of a thousand files, the most a pattern is expanded
    // against.
    for number in 0..1000 {
        scratch.file(format!("dist/{number}.js"), "");
    }
    let resolver = PathResolver::new(scratch.path(), PathOptions::new()).unwrap();
    let workspace = resolver.root().clone();
    let mut real = parts();
    real.rules = rules();
    real.sandbox_policy = default_sandbox(&workspace, &[], &[]);
    real.workspace = workspace.clone();
    real.home = None;
    real.rules
        .retain(|rule| !rule.rule.pattern.starts_with('~'));
    real.locate = Arc::new(resolver);
    let real = Engine::start(real).unwrap();
    let accesses = [
        Access::Exec {
            command: line.to_owned(),
            cwd: workspace.clone(),
        },
        Access::Write {
            path: workspace.clone(),
        },
    ];
    let (real_median, real_max) = time(RUNS, || {
        drop(real.decide(&Request {
            tool: "shell",
            default: RuleAction::Ask,
            accesses: &accesses,
        }));
    });
    let pattern = [Access::Exec {
        command: "rm -rf dist/*".to_owned(),
        cwd: workspace,
    }];
    let (pattern_median, pattern_max) = time(2000, || {
        drop(real.decide(&Request {
            tool: "shell",
            default: RuleAction::Ask,
            accesses: &pattern,
        }));
    });
    let (start_median, start_max) = time(2000, || {
        drop(engine_with(|parts| parts.rules = rules()));
    });

    for (name, median) in [
        ("read_in_the_workspace", read_median),
        ("one_command_allowed", one_median),
        ("five_commands_as_text", line_median),
        ("five_commands_on_disk", real_median),
        ("a_line_not_modelled", refused_median),
        ("a_pattern_of_1000_files", pattern_median),
        ("making_the_engine", start_median),
    ] {
        cineris_testkit::numbers::report(
            &format!("deciding.{name}"),
            median.as_secs_f64() * 1e6,
            "us",
        );
    }
    println!("deciding a planned call, release build, 20 rules, {RUNS} runs each:");
    println!(
        "  a read of a file in the workspace:        median {read_median:?}, slowest {read_max:?}"
    );
    println!(
        "  `cargo test --workspace` (an allow rule):  median {one_median:?}, slowest {one_max:?}"
    );
    println!(
        "  a line of five commands, paths as text:    median {line_median:?}, slowest {line_max:?}"
    );
    println!(
        "  the same, paths followed on disk:          median {real_median:?}, slowest {real_max:?}"
    );
    println!(
        "  a line that is not modelled:               median {refused_median:?}, slowest {refused_max:?}"
    );
    println!(
        "`rm -rf dist/*`, a thousand files listed:   median {pattern_median:?}, slowest {pattern_max:?}"
    );
    println!(
        "making the engine (compiling 20 rules):      median {start_median:?}, slowest {start_max:?}"
    );
}

/// What the check of the harness's own approving commands costs on one
/// line (the early review's L2): a line that never names Cineris, one that
/// does, a long one of quoted words that name it, and a nested one; each
/// against one analysis of the same line, which every command pays.
#[test]
#[ignore = "a measurement, run by hand in a release build"]
fn perf_the_check_of_the_harnesss_own_commands() {
    use cineris_policy::approving::refused;
    use cineris_policy::command::{ShellSyntax, analyse};
    const RUNS: usize = 2_000;
    let long = (0..400)
        .map(|at| format!("'cineris ext list {at}'"))
        .collect::<Vec<_>>()
        .join(" ");
    let long = format!("echo {long}");
    let lines = [
        (
            "plain",
            "cargo test --workspace -- --nocapture && git status".to_owned(),
        ),
        (
            "typical",
            "cineris ext list && cineris -p 'summarize the change' --output json".to_owned(),
        ),
        ("long", long),
        (
            "nested",
            "sh -c 'bash -lc \"cineris -p hi --output json\"'".to_owned(),
        ),
    ];
    for (name, line) in &lines {
        let (check, _) = time(RUNS, || {
            std::hint::black_box(refused(line, ShellSyntax::Posix, None));
        });
        let (one, _) = time(RUNS, || {
            std::hint::black_box(analyse(line, ShellSyntax::Posix));
        });
        println!(
            "{name} ({} bytes): the check {check:?}, one analysis {one:?}",
            line.len()
        );
        cineris_testkit::numbers::report(
            &format!("approving.{name}"),
            check.as_secs_f64() * 1e6,
            "us",
        );
    }
}

/// The approvals key made from the password at the standard cost, which a
/// person waits for at each unlock and each yes: Argon2id over 64 MiB in
/// three passes, then the key's own derivation.
#[test]
#[ignore = "a measurement, run by hand in a release build"]
fn perf_making_the_approvals_key() {
    use cineris_policy::signed::{Cost, KeyFile, PersonKey, Salt};
    let password = b"correct horse battery staple";
    let (file, _) = KeyFile::make(
        password,
        Salt::from_bytes([7; Salt::LEN]),
        Cost::STANDARD,
        cineris_protocol::Timestamp::new("2026-12-23T09:00:00Z"),
    )
    .unwrap();
    let (derived, slowest) = time(15, || {
        assert!(file.opens(&PersonKey::derive(password, &file).unwrap()));
    });
    println!("the approvals key from its password: median {derived:?}, slowest {slowest:?}");
    cineris_testkit::numbers::report("approvals.key_derived", derived.as_secs_f64() * 1e3, "ms");
}
