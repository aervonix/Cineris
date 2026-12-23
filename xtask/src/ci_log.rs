//! `cargo xtask ci-log`: a CI job's log, read through GitHub's jobs-logs
//! API (`docs/testing-and-ci.md`, "A CI run's test times").
//!
//! `gh run view --log-failed` prints nothing for the nightly workflow, and
//! its other forms download a whole run's logs as an archive. This asks for
//! one job's log, which GitHub serves as text, takes the escape codes out of
//! it, and prints all of it, the end of it, or only the lines that match a
//! pattern with a little around them. Below the logs it says what is already
//! known of each failed test and each tier over its budget that it showed
//! ([`crate::known`]). Nothing here writes to GitHub.
//!
//! The repository is `gh`'s own: `{owner}/{repo}` of the directory it is run
//! in, or `GH_REPO` when that is set, which is how it works in a tree with no `.git`.

use std::fmt::Write as _;

use serde_json::Value;

use crate::Result;
use crate::known::{self, Failures, Known};
use crate::pattern::Pattern;

const USAGE: &str = "\
usage: cargo xtask ci-log RUN|JOB [--job NAME] [--all] [--grep RE] [--context N] [--tail N]
                          [--no-known]

Prints a CI job's log, read through gh, with its escape codes taken out.

A RUN id lists the run's jobs and prints the log of each one that failed
(failed, timed out), or of each one that ran when none failed, and says so:
the log of the jobs whose names contain NAME with --job, which may be given
again, or of every job with --all. A JOB id prints
that job's log. Which an id is, is told by asking GitHub: a run's jobs first,
and a job's log when GitHub knows no such run.

--grep RE prints only the lines that match RE, each with its line number and
N lines (--context, 2 when not given) before and after it, as grep does.
RE is a small regular-expression dialect: literals, `.`, [classes], \\d \\w
\\s, ( ), |, * + ? {n,m}, ^ and $, and `(?i)` first for a match that ignores
case. --tail N prints the last N lines (of what --grep chose, when given).

When a line it printed names a failed test or a tier over its budget, it ends
with what is known of that: that the test failed on an A/B's base side too, that
it is a known flake and of which open item, or that it already fails in one of
main's last `ci` runs on the same system (at most 5 are read); or none of these,
or that main could not be read. --no-known leaves it out.

Where the tree has no .git, name the repository:
`GH_REPO=OWNER/REPO cargo xtask ci-log RUN`.";

/// How much of a job's log `--grep` shows around a line when not told.
const CONTEXT: usize = 2;

/// Which of a run's jobs to print.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Choice {
    /// The jobs that failed.
    Failed,
    /// Every job.
    All,
    /// The jobs whose names contain one of these, in any case.
    Named(Vec<String>),
}

/// What `cargo xtask ci-log` was asked for.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) id: u64,
    pub(crate) choice: Choice,
    pub(crate) grep: Option<String>,
    pub(crate) context: usize,
    pub(crate) tail: Option<usize>,
    /// Say what is known of the failures shown.
    pub(crate) known: bool,
}

impl Request {
    pub(crate) fn parse(arguments: &[String]) -> Result<Self> {
        let mut id = None;
        let mut names = Vec::new();
        let mut all = false;
        let mut request = Request {
            id: 0,
            choice: Choice::Failed,
            grep: None,
            context: CONTEXT,
            tail: None,
            known: true,
        };
        let mut words = arguments.iter();
        while let Some(word) = words.next() {
            let mut value = |what: &str| {
                words
                    .next()
                    .ok_or_else(|| format!("`{word}` needs {what}\n\n{USAGE}"))
            };
            let number = |flag: &str, text: &str| {
                text.parse::<usize>()
                    .map_err(|_| format!("`{flag} {text}` is not a number"))
            };
            match word.as_str() {
                "--job" => names.push(value("a job's name")?.clone()),
                "--all" => all = true,
                "--no-known" => request.known = false,
                "--grep" => request.grep = Some(value("a pattern")?.clone()),
                "--context" => request.context = number("--context", value("a number")?)?,
                "--tail" => request.tail = Some(number("--tail", value("a number")?)?),
                "--help" | "-h" => return Err(USAGE.to_owned()),
                other if id.is_none() && !other.starts_with('-') => {
                    id = Some(
                        other
                            .parse::<u64>()
                            .map_err(|_| format!("`{other}` is not a run's or a job's id"))?,
                    );
                }
                other => return Err(format!("unknown argument `{other}`\n\n{USAGE}")),
            }
        }
        request.id = id.ok_or_else(|| format!("say which run or job\n\n{USAGE}"))?;
        if all && !names.is_empty() {
            return Err("`--all` and `--job` choose differently: give one".to_owned());
        }
        request.choice = if all {
            Choice::All
        } else if names.is_empty() {
            Choice::Failed
        } else {
            Choice::Named(names)
        };
        if let Some(grep) = &request.grep {
            // A pattern that cannot be read is an error before GitHub is asked.
            Pattern::new(grep)?;
        }
        Ok(request)
    }
}

/// One job of a run, as GitHub lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Job {
    pub(crate) id: u64,
    pub(crate) name: String,
    /// `success`, `failure`, `cancelled`, `skipped`, `timed_out`; none while
    /// the job has not ended.
    pub(crate) conclusion: Option<String>,
}

impl Job {
    /// The job's log is worth reading as a failure's.
    fn failed(&self) -> bool {
        matches!(self.conclusion.as_deref(), Some("failure" | "timed_out"))
    }

    /// The job ran and ended, so it has a log: not skipped, and not still
    /// going.
    fn ran(&self) -> bool {
        self.conclusion
            .as_deref()
            .is_some_and(|conclusion| conclusion != "skipped")
    }
}

/// The jobs of `GET /repos/{owner}/{repo}/actions/runs/{id}/jobs`.
pub(crate) fn parse_jobs(json: &str) -> Result<Vec<Job>> {
    let value: Value = serde_json::from_str(json).map_err(|error| format!("the jobs: {error}"))?;
    let jobs = value
        .get("jobs")
        .and_then(Value::as_array)
        .ok_or("the answer has no `jobs`")?;
    Ok(jobs
        .iter()
        .filter_map(|job| {
            Some(Job {
                id: job.get("id")?.as_u64()?,
                name: job.get("name")?.as_str()?.to_owned(),
                conclusion: job
                    .get("conclusion")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            })
        })
        .collect())
}

/// The jobs `choice` names, in the order GitHub listed them: with no job
/// named, those that failed, or every one that ran when none failed (a
/// successful run's log is read as often as a failed one's: a time, a
/// warning, a line a test printed). A choice that finds nothing says what
/// there was.
pub(crate) fn choose<'a>(jobs: &'a [Job], choice: &Choice) -> Result<Vec<&'a Job>> {
    let chosen: Vec<&Job> = match choice {
        Choice::All => jobs.iter().collect(),
        Choice::Failed if !jobs.iter().any(Job::failed) => {
            jobs.iter().filter(|job| job.ran()).collect()
        }
        Choice::Failed => jobs.iter().filter(|job| job.failed()).collect(),
        Choice::Named(names) => jobs
            .iter()
            .filter(|job| {
                let name = job.name.to_lowercase();
                names
                    .iter()
                    .any(|wanted| name.contains(&wanted.to_lowercase()))
            })
            .collect(),
    };
    if chosen.is_empty() {
        return Err(match choice {
            Choice::Failed => format!(
                "no job of the run failed, and none ran to its end (each was skipped, or is still running); its jobs are\n{}\nname one with --job, or take every \
                 job with --all",
                listing(jobs)
            ),
            Choice::Named(names) => format!(
                "no job's name contains {}; the run's jobs are\n{}",
                names
                    .iter()
                    .map(|name| format!("`{name}`"))
                    .collect::<Vec<_>>()
                    .join(" or "),
                listing(jobs)
            ),
            Choice::All => "the run has no jobs".to_owned(),
        });
    }
    Ok(chosen)
}

/// The jobs, one a line: id, conclusion and name.
fn listing(jobs: &[Job]) -> String {
    let mut text = String::new();
    for job in jobs {
        let _ = writeln!(
            text,
            "  {}  {:<10}  {}",
            job.id,
            job.conclusion.as_deref().unwrap_or("not ended"),
            job.name
        );
    }
    text.trim_end().to_owned()
}

/// `text` without its terminal escape codes: CSI sequences (colours, cursor
/// moves, erasing), OSC sequences (titles, links) up to their bell or `ESC \`,
/// and the other two-character escapes. A byte-order mark GitHub puts at the
/// start of a log goes with them.
pub(crate) fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{feff}' => {}
            '\u{1b}' => match chars.next() {
                // Parameters, intermediates, and a final byte of `@` to `~`.
                Some('[') => {
                    for next in chars.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    while let Some(next) = chars.next() {
                        if next == '\u{7}' {
                            break;
                        }
                        if next == '\u{1b}' {
                            // `ESC \` ends it.
                            chars.next_if_eq(&'\\');
                            break;
                        }
                    }
                }
                // `ESC` and one more character (`ESC c`, `ESC 7`).
                _ => {}
            },
            other => out.push(other),
        }
    }
    out
}

/// A log's lines: the escape codes taken out, and no line ending.
pub(crate) fn log_lines(log: &str) -> Vec<String> {
    strip_ansi(log).lines().map(str::to_owned).collect()
}

/// The lines of `lines` that match `pattern`, each with `context` lines
/// either side, as `grep -n -C` prints them: a match as `N:line`, a line
/// around it as `N-line`, and `--` between groups that do not touch. Empty
/// when nothing matches. The count is of the matches.
pub(crate) fn grep(lines: &[String], pattern: &Pattern, context: usize) -> (String, usize) {
    let matched: Vec<usize> = (0..lines.len())
        .filter(|at| pattern.is_match(&lines[*at]))
        .collect();
    let mut text = String::new();
    // The line after the last one printed.
    let mut next = 0;
    for &at in &matched {
        let from = at.saturating_sub(context).max(next);
        let to = (at + context + 1).min(lines.len());
        if next > 0 && from > next {
            text.push_str("--\n");
        }
        for (line, content) in lines.iter().enumerate().take(to).skip(from) {
            let mark = if matched.binary_search(&line).is_ok() {
                ':'
            } else {
                '-'
            };
            let _ = writeln!(text, "{}{mark}{content}", line + 1);
        }
        next = to;
    }
    (text, matched.len())
}

/// What is printed of one job's log under the request.
pub(crate) fn render(log: &str, request: &Request) -> Result<String> {
    let lines = log_lines(log);
    let mut text = match &request.grep {
        None => {
            let mut text = lines.join("\n");
            text.push('\n');
            text
        }
        Some(pattern) => {
            let (text, count) = grep(&lines, &Pattern::new(pattern)?, request.context);
            if count == 0 {
                return Ok(format!(
                    "(no line of {} matches `{pattern}`)\n",
                    lines.len()
                ));
            }
            text
        }
    };
    if let Some(tail) = request.tail {
        let all: Vec<&str> = text.lines().collect();
        let skipped = all.len().saturating_sub(tail);
        let mut kept = String::new();
        if skipped > 0 {
            let _ = writeln!(kept, "(… {skipped} earlier lines left out)");
        }
        for line in &all[skipped..] {
            kept.push_str(line);
            kept.push('\n');
        }
        text = kept;
    }
    Ok(text)
}

/// Whether `gh` said GitHub knows no such thing.
fn not_found(error: &str) -> bool {
    error.contains("404") || error.contains("Not Found")
}

/// `cargo xtask ci-log …`
pub(crate) fn run(arguments: &[String]) -> Result<()> {
    let request = Request::parse(arguments)?;
    let id = request.id;
    let jobs = match crate::runs::gh(&[
        "api",
        &format!("repos/{{owner}}/{{repo}}/actions/runs/{id}/jobs?per_page=100"),
    ]) {
        Ok(json) => parse_jobs(&json)?,
        Err(error) if not_found(&error) => {
            let found = print_job(
                &Job {
                    id,
                    name: String::new(),
                    conclusion: None,
                },
                &request,
            )
            .map_err(|job_error| {
                format!("{id} is not a run ({error}) and its log could not be read as a job's: {job_error}")
            })?;
            print_known(&request, &[found], &|| run_of_job(id));
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    let chosen = choose(&jobs, &request.choice)?;
    if let Some(note) = none_failed_note(&jobs, &request.choice, chosen.len()) {
        println!("{note}");
    }
    let mut found = Vec::new();
    for job in chosen {
        found.push(print_job(job, &request)?);
    }
    print_known(&request, &found, &|| Ok(id));
    Ok(())
}

/// The run a job is of: asked only when something is to be compared with
/// the main branch's runs, which that run may be one of.
fn run_of_job(job: u64) -> Result<u64> {
    let run = crate::runs::gh(&[
        "api",
        &format!("repos/{{owner}}/{{repo}}/actions/jobs/{job}"),
        "--jq",
        ".run_id",
    ])?;
    run.trim()
        .parse()
        .map_err(|_| format!("GitHub gave no run for job {job}: {:?}", run.trim()))
}

/// Prints what is known of the failures each job's printed log named, below
/// every log. `itself` is the run the jobs are of.
fn print_known(request: &Request, found: &[(String, Failures)], itself: &dyn Fn() -> Result<u64>) {
    if !request.known || found.iter().all(|(_, failures)| failures.is_empty()) {
        return;
    }
    let main = known::GitHub::default();
    let mut known = Known::new(&main, itself);
    println!();
    for (whose, failures) in found {
        print!("{}", known.say(whose, failures));
    }
}

/// The failures that `printed`, what was printed of `log`, shows.
fn failures_shown(log: &str, printed: &str) -> Failures {
    known::failures_in_log(&log_lines(log), &|line| printed.contains(line))
}

/// What is said first when no job was named and none failed, so that a log
/// read is never taken for a failure's.
fn none_failed_note(jobs: &[Job], choice: &Choice, chosen: usize) -> Option<String> {
    (matches!(choice, Choice::Failed) && !jobs.iter().any(Job::failed)).then(|| {
        let running = jobs.iter().filter(|job| job.conclusion.is_none()).count();
        if running == 0 {
            format!("No job of the run failed: the log of each of the {chosen} job(s) that ran.")
        } else {
            format!(
                "No job of the run has failed so far, and {running} is still running: the log of \
                 each of the {chosen} job(s) that ended."
            )
        }
    })
}

/// Fetches one job's log and prints it under a heading; returns the job, as
/// it is named, and the failures the printed part shows.
fn print_job(job: &Job, request: &Request) -> Result<(String, Failures)> {
    let log = crate::runs::gh(&[
        "api",
        &format!("repos/{{owner}}/{{repo}}/actions/jobs/{}/logs", job.id),
    ])?;
    let heading = if job.name.is_empty() {
        format!("job {}", job.id)
    } else {
        format!(
            "job {} ({}, {})",
            job.name,
            job.id,
            job.conclusion.as_deref().unwrap_or("not ended")
        )
    };
    println!("==== {heading} ====");
    let printed = render(&log, request)?;
    print!("{printed}");
    let whose = if job.name.is_empty() {
        format!("job {}", job.id)
    } else {
        format!("`{}`", job.name)
    };
    Ok((whose, failures_shown(&log, &printed)))
}

#[cfg(test)]
mod tests {
    use super::{
        Choice, Job, Request, choose, grep, log_lines, none_failed_note, not_found, parse_jobs,
        render, strip_ansi,
    };
    use crate::pattern::Pattern;

    fn strings(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    /// What `GET …/actions/runs/N/jobs` returns, cut down to what is read.
    const JOBS: &str = r#"{"total_count":4,"jobs":[
        {"id":101,"name":"lint-linux","status":"completed","conclusion":"success"},
        {"id":102,"name":"test-windows","status":"completed","conclusion":"failure"},
        {"id":103,"name":"partial-landlock","status":"completed","conclusion":"timed_out"},
        {"id":104,"name":"test-linux","status":"in_progress","conclusion":null},
        {"name":"no id","conclusion":"failure"}]}"#;

    #[test]
    fn a_request_is_read_and_what_makes_no_sense_is_refused() {
        assert_eq!(
            Request::parse(&strings(&[
                "4242",
                "--job",
                "windows",
                "--job",
                "linux",
                "--grep",
                "FAIL",
                "--context",
                "4",
                "--tail",
                "30",
            ]))
            .unwrap(),
            Request {
                id: 4242,
                choice: Choice::Named(strings(&["windows", "linux"])),
                grep: Some("FAIL".to_owned()),
                context: 4,
                tail: Some(30),
                known: true,
            }
        );
        assert!(
            !Request::parse(&strings(&["7", "--no-known"]))
                .unwrap()
                .known
        );
        let plain = Request::parse(&strings(&["7"])).unwrap();
        assert_eq!(
            (plain.choice, plain.context, plain.tail),
            (Choice::Failed, 2, None)
        );
        assert_eq!(
            Request::parse(&strings(&["--all", "7"])).unwrap().choice,
            Choice::All
        );
        for (words, expected) in [
            (&[][..], "say which run or job"),
            (&["abc"], "is not a run's or a job's id"),
            (&["7", "8"], "unknown argument"),
            (&["7", "--all", "--job", "x"], "choose differently"),
            (&["7", "--grep"], "needs a pattern"),
            (&["7", "--grep", "(a"], "never closed"),
            (&["7", "--tail", "x"], "is not a number"),
            (&["7", "--follow"], "unknown argument"),
        ] {
            let error = Request::parse(&strings(words)).unwrap_err();
            assert!(error.contains(expected), "{words:?}: {error}");
        }
    }

    #[test]
    fn escape_codes_are_taken_out_and_the_text_between_them_is_not() {
        assert_eq!(strip_ansi("\u{1b}[31mred\u{1b}[0m plain"), "red plain");
        assert_eq!(strip_ansi("\u{1b}[1;38;5;208mbold\u{1b}[39;49m!"), "bold!");
        // Cursor moves and erasing end in other letters.
        assert_eq!(strip_ansi("a\u{1b}[2K\u{1b}[1Gb"), "ab");
        // A title or a link, ended by the bell or by `ESC \`.
        assert_eq!(strip_ansi("\u{1b}]0;title\u{7}x"), "x");
        assert_eq!(
            strip_ansi("\u{1b}]8;;https://x\u{1b}\\link\u{1b}]8;;\u{1b}\\"),
            "link"
        );
        assert_eq!(strip_ansi("\u{1b}7saved\u{1b}8"), "saved");
        // A byte-order mark, and a `[` that is not after an escape.
        assert_eq!(strip_ansi("\u{feff}2026 [warn] x"), "2026 [warn] x");
        // An escape cut off by the end of the text.
        assert_eq!(strip_ansi("end\u{1b}[3"), "end");
        assert_eq!(
            strip_ansi("ünïcode ✓ \u{1b}[32mok\u{1b}[0m"),
            "ünïcode ✓ ok"
        );
    }

    #[test]
    fn lines_end_at_either_line_ending() {
        assert_eq!(log_lines("a\r\nb\n\u{1b}[0mc"), ["a", "b", "c"]);
    }

    #[test]
    fn the_jobs_are_read_and_a_failed_run_is_its_failed_jobs() {
        let jobs = parse_jobs(JOBS).unwrap();
        // The entry with no id is passed over.
        assert_eq!(jobs.len(), 4);
        assert_eq!(
            jobs[3],
            Job {
                id: 104,
                name: "test-linux".to_owned(),
                conclusion: None
            }
        );
        let ids = |choice: &Choice| -> Vec<u64> {
            choose(&jobs, choice)
                .unwrap()
                .iter()
                .map(|job| job.id)
                .collect()
        };
        // Failed and timed out, in the order GitHub gave.
        assert_eq!(ids(&Choice::Failed), [102, 103]);
        assert_eq!(ids(&Choice::All), [101, 102, 103, 104]);
        // A name is part of the job's, in any case.
        assert_eq!(ids(&Choice::Named(strings(&["WINDOWS"]))), [102]);
        assert_eq!(
            ids(&Choice::Named(strings(&["test-", "landlock"]))),
            [102, 103, 104]
        );
        // A job's name has capitals of its own, as a matrix job's does.
        let capitals = parse_jobs(
            r#"{"jobs":[{"id":7,"name":"Test (Windows, Stable)","conclusion":"failure"}]}"#,
        )
        .unwrap();
        assert_eq!(
            choose(&capitals, &Choice::Named(strings(&["windows"]))).unwrap()[0].id,
            7
        );
        assert!(parse_jobs("{}").is_err());
        assert!(parse_jobs("not json").is_err());
    }

    #[test]
    fn a_choice_that_finds_nothing_lists_what_there_was() {
        let jobs = parse_jobs(JOBS).unwrap();
        let error = choose(&jobs, &Choice::Named(strings(&["macos"]))).unwrap_err();
        assert!(
            error.contains("`macos`") && error.contains("102  failure"),
            "{error}"
        );
        // A run none of whose jobs has ended yet has nothing to read.
        let running = [Job {
            id: 1,
            name: "lint".to_owned(),
            conclusion: None,
        }];
        let error = choose(&running, &Choice::Failed).unwrap_err();
        assert!(
            error.contains("no job of the run failed") && error.contains("lint"),
            "{error}"
        );
    }

    #[test]
    fn with_no_job_named_and_none_failed_every_job_that_ran_is_read_and_said_so() {
        let job = |id: u64, name: &str, conclusion: Option<&str>| Job {
            id,
            name: name.to_owned(),
            conclusion: conclusion.map(str::to_owned),
        };
        let passed = [
            job(1, "lint", Some("success")),
            job(2, "try-${{ matrix.runner.name }}", Some("skipped")),
            job(3, "test-windows", Some("success")),
            job(4, "pr-size", Some("cancelled")),
            job(5, "late", None),
        ];
        let ids: Vec<u64> = choose(&passed, &Choice::Failed)
            .unwrap()
            .iter()
            .map(|job| job.id)
            .collect();
        assert_eq!(
            ids,
            [1, 3, 4],
            "the jobs that ran, skipped and running ones aside"
        );
        assert_eq!(
            none_failed_note(&passed, &Choice::Failed, ids.len()).as_deref(),
            Some(
                "No job of the run has failed so far, and 1 is still running: the log of each \
                 of the 3 job(s) that ended."
            )
        );
        // A run with a failed job reads only that, with no note; a job
        // named, or --all, has no note either.
        let failed = [
            job(1, "lint", Some("success")),
            job(2, "test", Some("failure")),
        ];
        let ids: Vec<u64> = choose(&failed, &Choice::Failed)
            .unwrap()
            .iter()
            .map(|job| job.id)
            .collect();
        assert_eq!(ids, [2]);
        assert_eq!(none_failed_note(&failed, &Choice::Failed, 1), None);
        // A run still going says that a job may yet fail.
        assert_eq!(
            none_failed_note(&passed[..4], &Choice::Failed, 3).as_deref(),
            Some("No job of the run failed: the log of each of the 3 job(s) that ran.")
        );
        let mut skipped_all = passed.clone();
        for job in &mut skipped_all {
            job.conclusion = Some("skipped".to_owned());
        }
        let error = choose(&skipped_all, &Choice::Failed).unwrap_err();
        assert!(
            error.contains("none ran to its end (each was skipped"),
            "{error}"
        );
        assert_eq!(none_failed_note(&passed, &Choice::All, 5), None);
    }

    const LOG: &str = "start\nline 2\nline 3\nFAIL one\nline 5\nline 6\nline 7\nline 8\nline 9\nFAIL two\nFAIL three\nend\n";

    fn grepped(pattern: &str, context: usize) -> (String, usize) {
        grep(&log_lines(LOG), &Pattern::new(pattern).unwrap(), context)
    }

    #[test]
    fn grep_shows_each_match_with_its_neighbours_and_marks_the_gaps() {
        let (text, count) = grepped("FAIL", 1);
        assert_eq!(count, 3);
        assert_eq!(
            text,
            "3-line 3\n4:FAIL one\n5-line 5\n--\n9-line 9\n10:FAIL two\n11:FAIL three\n12-end\n"
        );
        // Groups of lines that overlap are one, and a match inside another's
        // lines is printed once.
        let (text, _) = grepped("FAIL", 2);
        assert_eq!(
            text,
            "2-line 2\n3-line 3\n4:FAIL one\n5-line 5\n6-line 6\n--\n8-line 8\n9-line 9\n\
             10:FAIL two\n11:FAIL three\n12-end\n"
        );
        let (text, _) = grepped("^start|end", 0);
        assert_eq!(text, "1:start\n--\n12:end\n");
        assert_eq!(grepped("nothing", 2), (String::new(), 0));
    }

    #[test]
    fn a_log_is_printed_whole_or_by_its_matches_or_by_its_end() {
        let request = |grep: Option<&str>, tail: Option<usize>| Request {
            id: 1,
            choice: Choice::All,
            grep: grep.map(str::to_owned),
            context: 0,
            tail,
            known: true,
        };
        let coloured = "\u{1b}[32mone\u{1b}[0m\ntwo\nthree\n";
        assert_eq!(
            render(coloured, &request(None, None)).unwrap(),
            "one\ntwo\nthree\n"
        );
        assert_eq!(
            render(coloured, &request(None, Some(2))).unwrap(),
            "(… 1 earlier lines left out)\ntwo\nthree\n"
        );
        assert_eq!(
            render(coloured, &request(Some("o$"), None)).unwrap(),
            "2:two\n"
        );
        assert_eq!(
            render(coloured, &request(Some("x"), None)).unwrap(),
            "(no line of 3 matches `x`)\n"
        );
    }

    #[test]
    fn only_a_failure_the_printed_lines_show_is_one_to_name() {
        let log = "\
2026-12-05T23:34:53.0816870Z Image: ubuntu-26.04
2026-12-05T23:44:04.0184300Z \u{1b}[31m        FAIL\u{1b}[0m [   1.266s] (2/3) demo::it a::one
2026-12-05T23:44:05.0184300Z \u{1b}[31m        FAIL\u{1b}[0m [   1.266s] (3/3) demo::it a::two
";
        let shown = |grep: Option<&str>, tail: Option<usize>| {
            let request = Request {
                id: 1,
                choice: Choice::All,
                grep: grep.map(str::to_owned),
                context: 0,
                tail,
                known: true,
            };
            let printed = render(log, &request).unwrap();
            super::failures_shown(log, &printed)
                .tests
                .into_iter()
                .map(|test| test.name)
                .collect::<Vec<_>>()
        };
        assert_eq!(shown(None, None), ["a::one", "a::two"]);
        assert_eq!(shown(Some("one$"), None), ["a::one"]);
        assert_eq!(shown(None, Some(1)), ["a::two"]);
        assert_eq!(shown(Some("Image"), None), Vec::<String>::new());
    }

    #[test]
    fn only_a_missing_run_sends_the_id_to_be_tried_as_a_job() {
        assert!(not_found("`gh api …` failed: gh: Not Found (HTTP 404)"));
        assert!(!not_found(
            "`gh api …` failed: HTTP 403: rate limit exceeded"
        ));
        assert!(!not_found(
            "could not run gh (is it installed?): no such file"
        ));
    }
}
