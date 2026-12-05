//! `cargo xtask ci-times --sizes PR…`: each pull request's binary size, read
//! from its latest CI run's two size jobs (`pr-size-linux`,
//! `pr-size-windows`, `.github/workflows/ci.yml`). They keep no artifact:
//! what `size --check --against-main` printed in the job's log is the record,
//! and this reads it there, so that nobody opens two logs a pull request.
//!
//! The size job skips its build when the pull request does not change the
//! binary; a job not ended yet, or not made yet, is "not run yet".

use std::fmt::Write as _;

use serde_json::Value;

use crate::Result;
use crate::ci_log;
use crate::records::paired::without_time;

/// The two size jobs of the `ci` workflow, and the OS each is of.
const JOBS: [(&str, &str); 2] = [("pr-size-linux", "Linux"), ("pr-size-windows", "Windows")];

/// The step of the size job that builds and measures: skipped when the
/// pull request does not change the binary.
const BUILD_STEP: &str = "Release build, binary size against the budget and main";

/// What `size --check --against-main` printed: the binary's size, its
/// budget, and main's.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SizeLog {
    pub(crate) bytes: u64,
    /// The budget in mebibytes, as `size` prints it.
    pub(crate) budget: f64,
    pub(crate) main: Main,
    /// What `size` said of main's record: one not of the pull request's
    /// base.
    pub(crate) notes: Vec<String>,
    /// How the job ended, when it did not succeed: `size --check` prints
    /// the size and then fails on what it found in the binary (a home
    /// folder's path, a test hook), so a size read is no pass.
    pub(crate) ended: Option<String>,
}

/// Main's size as the log gives it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Main {
    Read {
        bytes: u64,
        run: u64,
        change: i64,
    },
    NotRead(String),
    /// No line about main: `size` was not asked to compare.
    None,
}

/// Reads the lines `size` prints (`docs/testing-and-ci.md`, "The binary's
/// size"), each with or without the time GitHub puts before it:
///
/// ```text
///   binary   19451160 bytes (18.55 MiB; budget 20 MiB)
///   main     19447064 bytes (run 47363308899): +4096 bytes
/// ```
///
/// `None` when the log has no `binary` line: nothing was measured.
pub(crate) fn parse_size_log(lines: &[String]) -> Option<SizeLog> {
    let mut found: Option<SizeLog> = None;
    for line in lines {
        let text = without_time(line).trim();
        if let Some(rest) = text.strip_prefix("binary ") {
            if let Some(size) = binary_line(rest.trim_start()) {
                found = Some(size);
            }
        } else if let Some(rest) = text.strip_prefix("main ") {
            let Some(size) = found.as_mut() else {
                continue;
            };
            let rest = rest.trim_start();
            if let Some(why) = rest.strip_prefix("not read: ") {
                size.main = Main::NotRead(why.to_owned());
            } else if let Some(read) = main_line(rest) {
                size.main = read;
            }
        } else if (text.starts_with("The record is of") || text.starts_with("The record names"))
            && let Some(size) = found.as_mut()
        {
            size.notes.push(text.to_owned());
        }
    }
    found
}

/// `19451160 bytes (18.55 MiB; budget 20 MiB)`; an older `size` said `MB`
/// for its mebibytes (pull request 150's run). A build with no budget (not
/// the shipped profile) is no size of the pull request's.
fn binary_line(text: &str) -> Option<SizeLog> {
    let (bytes, rest) = text.split_once(" bytes (")?;
    let budget: String = rest
        .split_once("budget ")?
        .1
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    Some(SizeLog {
        ended: None,
        bytes: bytes.trim().parse().ok()?,
        budget: budget.parse().ok()?,
        main: Main::None,
        notes: Vec::new(),
    })
}

/// `19447064 bytes (run 47363308899): +4096 bytes`.
fn main_line(text: &str) -> Option<Main> {
    let (bytes, rest) = text.split_once(" bytes (run ")?;
    let (run, rest) = rest.split_once("): ")?;
    let change = rest.strip_suffix(" bytes")?.trim_start_matches('+');
    Some(Main::Read {
        bytes: bytes.trim().parse().ok()?,
        run: run.trim().parse().ok()?,
        change: change.parse().ok()?,
    })
}

/// One size job of a run, as GitHub lists it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct SizeJob {
    pub(crate) id: u64,
    pub(crate) name: String,
    pub(crate) status: String,
    pub(crate) conclusion: Option<String>,
    /// How the build-and-measure step ended, when it has.
    pub(crate) build: Option<String>,
}

/// The jobs of `GET …/actions/runs/N/jobs`, each with its build step's end.
pub(crate) fn size_jobs(json: &str) -> Result<Vec<SizeJob>> {
    let value: Value = serde_json::from_str(json).map_err(|error| format!("the jobs: {error}"))?;
    let jobs = value
        .get("jobs")
        .and_then(Value::as_array)
        .ok_or("the answer has no `jobs`")?;
    Ok(jobs
        .iter()
        .filter_map(|job| {
            let text = |value: &Value, key: &str| {
                value.get(key).and_then(Value::as_str).map(str::to_owned)
            };
            let build = job
                .get("steps")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .find(|step| text(step, "name").as_deref() == Some(BUILD_STEP))
                .and_then(|step| text(step, "conclusion"));
            Some(SizeJob {
                id: job.get("id")?.as_u64()?,
                name: text(job, "name")?,
                status: text(job, "status").unwrap_or_default(),
                conclusion: text(job, "conclusion"),
                build,
            })
        })
        .collect())
}

/// What a pull request's size job came to, on one OS.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum State {
    Measured(SizeLog),
    /// The build was skipped: the pull request does not change the binary.
    NotBuilt,
    /// Not run yet, with what there is instead.
    NotYet(String),
    /// It will not run, or it ran and printed no size: why.
    Missing(String),
}

/// What a size job came to, when that can be told without its log: `None`
/// when the log must be read. `jobs` are the run's jobs; a matrix job that
/// was skipped before its matrix was made keeps its name unexpanded
/// (`pr-size-${{ matrix.name }}`), and then neither OS's job will run.
pub(crate) fn before_log(jobs: &[SizeJob], name: &str) -> Option<State> {
    let Some(job) = jobs.iter().find(|job| job.name == name) else {
        let skipped = jobs.iter().any(|job| {
            job.name.starts_with("pr-size-${{") && job.conclusion.as_deref() == Some("skipped")
        });
        return Some(if skipped {
            State::Missing("skipped: a job it needs did not pass".to_owned())
        } else {
            State::NotYet("not run yet: the run has no such job yet".to_owned())
        });
    };
    if job.status != "completed" {
        return Some(State::NotYet(format!(
            "not run yet: the job is {}",
            job.status.replace('_', " ")
        )));
    }
    match (job.conclusion.as_deref(), job.build.as_deref()) {
        // The build skipped by the job's own choice: the job passed. A
        // step before it that failed, or a cancel, skips it too.
        (Some("success"), Some("skipped")) => Some(State::NotBuilt),
        (Some(ended @ ("failure" | "timed_out")), Some("skipped")) => Some(State::Missing(
            format!("the job ended as {ended} before its build: a step before it failed"),
        )),
        (Some("skipped"), _) => Some(State::Missing("skipped".to_owned())),
        (Some("cancelled"), _) => Some(State::Missing("cancelled".to_owned())),
        _ => None,
    }
}

/// What a size job came to from its log's lines.
pub(crate) fn from_log(job: &SizeJob, lines: &[String]) -> State {
    match parse_size_log(lines) {
        Some(mut size) => {
            size.ended = job
                .conclusion
                .clone()
                .filter(|ended| ended != "success")
                .or_else(|| job.conclusion.is_none().then(|| "nothing".to_owned()));
            State::Measured(size)
        }
        None => State::Missing(format!(
            "its log shows no size (the job ended as {})",
            job.conclusion.as_deref().unwrap_or("nothing")
        )),
    }
}

/// The newest run of `GET …/actions/workflows/ci.yml/runs?head_sha=…`:
/// its id.
pub(crate) fn latest_run(json: &str) -> Result<Option<u64>> {
    let value: Value = serde_json::from_str(json).map_err(|error| format!("the runs: {error}"))?;
    let runs = value
        .get("workflow_runs")
        .and_then(Value::as_array)
        .ok_or("the answer has no `workflow_runs`")?;
    Ok(runs
        .iter()
        .filter_map(|run| {
            Some((
                run.get("created_at")?.as_str()?.to_owned(),
                run.get("id")?.as_u64()?,
            ))
        })
        .max()
        .map(|(_, id)| id))
}

/// A pull request's head commit, from `GET …/pulls/N`.
pub(crate) fn head_of_pull(json: &str) -> Result<String> {
    let value: Value =
        serde_json::from_str(json).map_err(|error| format!("the pull request: {error}"))?;
    value
        .get("head")
        .and_then(|head| head.get("sha"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| "the pull request names no head commit".to_owned())
}

/// One pull request's row of each OS: which run they are of, and each
/// OS's state.
pub(crate) struct Pull {
    pub(crate) number: u64,
    pub(crate) run: Option<u64>,
    pub(crate) states: Vec<(&'static str, State)>,
}

fn grouped(number: u64) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

/// Bytes in mebibytes (1,048,576 bytes), as `size` gives the budgets.
#[expect(
    clippy::cast_precision_loss,
    reason = "a binary's bytes are far below 2^52, where f64 is exact"
)]
fn mebibytes(bytes: u64) -> f64 {
    bytes as f64 / 1_048_576.0
}

fn signed_bytes(change: i64) -> String {
    let sign = if change < 0 { "−" } else { "+" };
    let kib = mebibytes(change.unsigned_abs()) * 1024.0;
    format!(
        "{sign}{} bytes ({sign}{kib:.1} KiB)",
        grouped(change.unsigned_abs())
    )
}

/// The table of `pulls`, one row an OS, and the notes below it.
pub(crate) fn table(pulls: &[Pull]) -> String {
    let mut text =
        String::from("| PR | OS | Size | Change against main | Budget |\n|---|---|---|---|---|\n");
    let mut notes = Vec::new();
    for pull in pulls {
        let who = match pull.run {
            Some(run) => format!("#{} (run {run})", pull.number),
            None => format!("#{}", pull.number),
        };
        for (os, state) in &pull.states {
            let (size, change, budget) = match state {
                State::Measured(size) => {
                    let mebibytes = mebibytes(size.bytes);
                    let mut over = if mebibytes > size.budget {
                        " **over the budget**".to_owned()
                    } else {
                        String::new()
                    };
                    if let Some(ended) = &size.ended {
                        over.push_str(&format!(" **the job ended as {ended}**"));
                    }
                    let change = match &size.main {
                        Main::Read { change, run, .. } => {
                            format!("{} (main's run {run})", signed_bytes(*change))
                        }
                        Main::NotRead(why) => {
                            notes.push(format!(
                                "#{} {os}: main's size not read: {why}",
                                pull.number
                            ));
                            "main not read".to_owned()
                        }
                        Main::None => "not compared".to_owned(),
                    };
                    for note in &size.notes {
                        notes.push(format!("#{} {os}: {note}", pull.number));
                    }
                    (
                        format!("{} bytes ({mebibytes:.2} MiB){over}", grouped(size.bytes)),
                        change,
                        format!("{:.0} MiB", size.budget),
                    )
                }
                State::NotBuilt => (
                    "not built: the binary did not change".to_owned(),
                    String::new(),
                    String::new(),
                ),
                State::NotYet(why) | State::Missing(why) => {
                    (why.clone(), String::new(), String::new())
                }
            };
            let _ = writeln!(text, "| {who} | {os} | {size} | {change} | {budget} |");
        }
    }
    if !notes.is_empty() {
        text.push('\n');
        for note in notes {
            let _ = writeln!(text, "- {note}");
        }
    }
    text
}

/// Reads pull request `number`'s latest CI run's size jobs through `gh`.
fn pull(number: u64) -> Result<Pull> {
    let gh = crate::runs::gh;
    let head = head_of_pull(&gh(&[
        "api",
        &format!("repos/{{owner}}/{{repo}}/pulls/{number}"),
    ])?)?;
    let run = latest_run(&gh(&[
        "api",
        &format!(
            "repos/{{owner}}/{{repo}}/actions/workflows/ci.yml/runs?head_sha={head}&per_page=20"
        ),
    ])?)?;
    let Some(run) = run else {
        let why = format!(
            "not run yet: no CI run of its head `{}`",
            head.chars().take(7).collect::<String>()
        );
        return Ok(Pull {
            number,
            run: None,
            states: JOBS
                .iter()
                .map(|(_, os)| (*os, State::NotYet(why.clone())))
                .collect(),
        });
    };
    let jobs = size_jobs(&gh(&[
        "api",
        &format!("repos/{{owner}}/{{repo}}/actions/runs/{run}/jobs?per_page=100"),
    ])?)?;
    let mut states = Vec::new();
    for (name, os) in JOBS {
        let state = match before_log(&jobs, name) {
            Some(state) => state,
            None => {
                let job = jobs
                    .iter()
                    .find(|job| job.name == name)
                    .ok_or_else(|| format!("run {run} has no job `{name}`"))?;
                let log = gh(&[
                    "api",
                    &format!("repos/{{owner}}/{{repo}}/actions/jobs/{}/logs", job.id),
                ])?;
                from_log(job, &ci_log::log_lines(&log))
            }
        };
        states.push((os, state));
    }
    Ok(Pull {
        number,
        run: Some(run),
        states,
    })
}

/// `cargo xtask ci-times --sizes PR… [--write FILE] [--section NAME]
/// [--heading TEXT]`.
pub(crate) fn sizes(
    numbers: &[u64],
    write: Option<&std::path::Path>,
    placing: &crate::records::Placing,
) -> Result<()> {
    let mut pulls = Vec::new();
    for number in numbers {
        pulls.push(pull(*number).map_err(|error| format!("#{number}: {error}"))?);
    }
    crate::records::sizes_times(&table(&pulls), write, placing)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_owned).collect()
    }

    /// The end of a real `pr-size-linux` log (pull request 159), as GitHub
    /// keeps it, the escape codes taken out.
    const LINUX: &str = "\
2026-12-04T17:14:55.1475666Z \n\
2026-12-04T17:14:55.1481284Z x86_64-unknown-linux-musl, `dist` profile
2026-12-04T17:14:55.1481983Z   binary   19451160 bytes (18.55 MiB; budget 20 MiB)
2026-12-04T17:14:55.1482398Z   crates   164
2026-12-04T17:14:56.7073846Z main: run 47363308899 (at c5a09b6), the main branch's latest `main` run (completed) that kept `size-x86_64-unknown-linux-musl`
2026-12-04T17:14:57.7648913Z   main     19447064 bytes (run 47363308899): +4096 bytes
2026-12-04T17:14:59.5048331Z   hooks    none of the test hooks, nor the test kit's signed trust
2026-12-04T17:15:00.1968144Z   paths    none under a home folder, cargo's home or this build's home
2026-12-04T17:15:00.2122731Z Post job cleanup.
";

    #[test]
    fn a_size_jobs_log_gives_the_size_the_budget_and_mains_change() {
        let size = parse_size_log(&lines(LINUX)).unwrap();
        assert_eq!(size.bytes, 19_451_160);
        assert!((size.budget - 20.0).abs() < 1e-9);
        assert_eq!(
            size.main,
            Main::Read {
                bytes: 19_447_064,
                run: 47_363_308_899,
                change: 4096
            }
        );
        assert!(size.notes.is_empty());

        // Smaller than main's, a record of another commit, and no time
        // before the lines.
        let smaller = "x86_64-pc-windows-msvc, `dist` profile\n  binary   23822336 bytes (22.72 MiB; budget 25 MiB)\n  main     23832576 bytes (run 9): -10240 bytes\n  The record is of `abc1234`, not of this pull request's base `def5678`: the difference holds what changed between the two.\n";
        let size = parse_size_log(&lines(smaller)).unwrap();
        assert_eq!(
            size.main,
            Main::Read {
                bytes: 23_832_576,
                run: 9,
                change: -10240
            }
        );
        assert_eq!(size.notes.len(), 1);
        assert!(size.notes[0].starts_with("The record is of `abc1234`"));

        let unread = "  binary   1 bytes (0.00 MiB; budget 20 MiB)\n  main     not read: no run of main kept it\n";
        assert_eq!(
            parse_size_log(&lines(unread)).unwrap().main,
            Main::NotRead("no run of main kept it".to_owned())
        );
        // An older `size`'s line, in `MB`, from pull request 150's run.
        let older = "2026-12-04T07:23:23.2491093Z   binary   18832632 bytes (17.96 MB; budget 20 MB)\n\
                     2026-12-04T07:23:30.7710980Z   main     18799864 bytes (run 47287508445): +32768 bytes\n";
        let size = parse_size_log(&lines(older)).unwrap();
        assert_eq!((size.bytes, size.budget), (18_832_632, 20.0));
        assert!(matches!(size.main, Main::Read { change: 32768, .. }));
        // A build with no budget is no size, and the step's own shell
        // lines (`binary=true`) are not one.
        assert_eq!(
            parse_size_log(&lines(
                "binary=true\n  binary   5 bytes (0.00 MiB)\n  main     5 bytes (run 1): +0 bytes\n"
            )),
            None
        );
        // A `main` line before any size, and a log with no size at all.
        assert_eq!(
            parse_size_log(&lines("  main     5 bytes (run 1): +1 bytes\n")),
            None
        );
        assert_eq!(parse_size_log(&lines("Post job cleanup.")), None);
    }

    /// What `GET …/runs/N/jobs` returns, cut down to what is read.
    const JOBS_JSON: &str = r#"{"jobs":[
        {"id":1,"name":"pr-size-linux","status":"completed","conclusion":"success",
         "steps":[{"name":"Run ./.github/actions/changes","conclusion":"success"},
                  {"name":"Release build, binary size against the budget and main","conclusion":"success"}]},
        {"id":2,"name":"pr-size-windows","status":"completed","conclusion":"success",
         "steps":[{"name":"Release build, binary size against the budget and main","conclusion":"skipped"}]},
        {"id":3,"name":"test-linux","status":"in_progress","conclusion":null,"steps":[]}]}"#;

    #[test]
    fn a_size_job_is_measured_not_built_not_run_yet_or_missing_with_why() {
        let jobs = size_jobs(JOBS_JSON).unwrap();
        assert_eq!(jobs[0].build.as_deref(), Some("success"));
        // Built: its log must be read.
        assert_eq!(before_log(&jobs, "pr-size-linux"), None);
        // The build step skipped: the binary did not change.
        assert_eq!(before_log(&jobs, "pr-size-windows"), Some(State::NotBuilt));
        // Not there yet.
        assert_eq!(
            before_log(&jobs, "pr-size-macos"),
            Some(State::NotYet(
                "not run yet: the run has no such job yet".to_owned()
            ))
        );
        let mut running = jobs.clone();
        running[0].status = "in_progress".to_owned();
        running[0].conclusion = None;
        assert_eq!(
            before_log(&running, "pr-size-linux"),
            Some(State::NotYet(
                "not run yet: the job is in progress".to_owned()
            ))
        );
        // Skipped before its matrix was made: neither will run.
        let skipped = size_jobs(
            r#"{"jobs":[{"id":4,"name":"pr-size-${{ matrix.name }}","status":"completed","conclusion":"skipped"}]}"#,
        )
        .unwrap();
        assert_eq!(
            before_log(&skipped, "pr-size-linux"),
            Some(State::Missing(
                "skipped: a job it needs did not pass".to_owned()
            ))
        );
        // A log with no size says how the job ended.
        assert_eq!(
            from_log(&jobs[0], &lines("nothing")),
            State::Missing("its log shows no size (the job ended as success)".to_owned())
        );
        assert!(matches!(
            from_log(&jobs[0], &lines(LINUX)),
            State::Measured(SizeLog { ended: None, .. })
        ));
    }

    #[test]
    fn a_size_job_that_failed_is_never_read_as_not_built_or_as_a_pass() {
        // A step before the build failed: the build is skipped, and the
        // binary did change.
        let failed_early = size_jobs(
            r#"{"jobs":[{"id":1,"name":"pr-size-linux","status":"completed","conclusion":"failure",
             "steps":[{"name":"Install the toolchain from rust-toolchain.toml, and the target","conclusion":"failure"},
                      {"name":"Release build, binary size against the budget and main","conclusion":"skipped"}]},
             {"id":2,"name":"pr-size-windows","status":"completed","conclusion":"cancelled",
             "steps":[{"name":"Release build, binary size against the budget and main","conclusion":"skipped"}]}]}"#,
        )
        .unwrap();
        assert_eq!(
            before_log(&failed_early, "pr-size-linux"),
            Some(State::Missing(
                "the job ended as failure before its build: a step before it failed".to_owned()
            ))
        );
        assert_eq!(
            before_log(&failed_early, "pr-size-windows"),
            Some(State::Missing("cancelled".to_owned()))
        );
        // It measured, then `size --check` failed on what it found.
        let mut failed_late = size_jobs(JOBS_JSON).unwrap().remove(0);
        failed_late.conclusion = Some("failure".to_owned());
        let state = from_log(&failed_late, &lines(LINUX));
        assert!(
            matches!(&state, State::Measured(SizeLog { ended: Some(ended), .. }) if ended == "failure"),
            "{state:?}"
        );
        let text = table(&[Pull {
            number: 1,
            run: Some(2),
            states: vec![("Linux", state)],
        }]);
        assert!(
            text.contains("19,451,160 bytes (18.55 MiB) **the job ended as failure** |"),
            "{text}"
        );
    }

    #[test]
    fn a_pull_requests_run_is_its_heads_newest() {
        assert_eq!(
            head_of_pull(r#"{"head":{"sha":"9d5124fe"}}"#).unwrap(),
            "9d5124fe"
        );
        assert!(head_of_pull("{}").is_err());
        let runs = r#"{"workflow_runs":[
            {"id":5,"created_at":"2026-12-05T08:00:00Z"},
            {"id":7,"created_at":"2026-12-05T08:46:25Z"},
            {"id":6,"created_at":"2026-12-05T08:30:00Z"}]}"#;
        assert_eq!(latest_run(runs).unwrap(), Some(7));
        assert_eq!(latest_run(r#"{"workflow_runs":[]}"#).unwrap(), None);
    }

    #[test]
    fn the_table_has_a_row_an_os_with_the_size_the_change_and_the_budget_or_why_not() {
        let measured = parse_size_log(&lines(LINUX)).unwrap();
        let over = SizeLog {
            bytes: 22_000_000,
            budget: 20.0,
            main: Main::NotRead("expired".to_owned()),
            notes: vec!["The record is of `a`".to_owned()],
            ended: None,
        };
        let text = table(&[
            Pull {
                number: 159,
                run: Some(47_382_133_109),
                states: vec![
                    ("Linux", State::Measured(measured)),
                    ("Windows", State::Measured(over)),
                ],
            },
            Pull {
                number: 160,
                run: Some(1),
                states: vec![("Linux", State::NotBuilt)],
            },
            Pull {
                number: 162,
                run: None,
                states: vec![(
                    "Linux",
                    State::NotYet("not run yet: the job is queued".to_owned()),
                )],
            },
        ]);
        assert!(
            text.starts_with(
                "| PR | OS | Size | Change against main | Budget |\n|---|---|---|---|---|\n\
                 | #159 (run 47382133109) | Linux | 19,451,160 bytes (18.55 MiB) | +4,096 bytes \
                 (+4.0 KiB) (main's run 47363308899) | 20 MiB |\n"
            ),
            "{text}"
        );
        assert!(
            text.contains(
                "| #159 (run 47382133109) | Windows | 22,000,000 bytes (20.98 MiB) **over the \
                 budget** | main not read | 20 MiB |\n"
            ),
            "{text}"
        );
        assert!(
            text.contains(
                "| #160 (run 1) | Linux | not built: the binary did not change |  |  |\n"
            ),
            "{text}"
        );
        assert!(
            text.contains("| #162 | Linux | not run yet: the job is queued |  |  |\n"),
            "{text}"
        );
        assert!(
            text.contains("- #159 Windows: main's size not read: expired\n"),
            "{text}"
        );
        assert!(
            text.contains("- #159 Windows: The record is of `a`\n"),
            "{text}"
        );
        assert_eq!(signed_bytes(-10240), "−10,240 bytes (−10.0 KiB)");
    }
}
