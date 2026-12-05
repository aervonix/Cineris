//! Rules for the GitHub Actions workflows (`docs/testing-and-ci.md`, "CI
//! layout"): actions are pinned by commit hash, every workflow's token is
//! read-only by default, a workflow that runs on pull requests has no secrets
//! but the owner's protected terms (for the owner guard) and can write
//! nothing, and the one thing any workflow may write is an
//! issue, from the job that reports a failure. And no script reads a value
//! someone typed: a workflow's inputs, and what an event carries, reach a
//! `run:` script through the environment, never as text pasted into it. A
//! workflow that reads the text of a test file from an input (`try`'s
//! `scratch`) is dispatched by hand only, reads no secret, gives its token to
//! `size` commands alone and writes nothing.

use super::Violation;

/// The one job that may hold a token that writes, and the one thing it may
/// write. The non-blocking workflows (`main`, `nightly`) open or update an
/// issue when they fail, because a failure nobody is told about is a failure
/// that is ignored. Everything else a workflow does needs to read only, and
/// a job that builds and runs code must not be the job that can write.
const REPORT_JOB: &str = "report";
const REPORT_PERMISSION: &str = "issues";

pub(crate) fn check(file: &str, text: &str) -> Vec<Violation> {
    let mut violations = Vec::new();
    let on_pull_requests = runs_on_pull_requests(text);
    let reads_scratch_input = reads_scratch(text);
    let mut states_permissions = false;
    let mut in_jobs = false;
    // The indent of the jobs' names, and of the current job's keys.
    let mut jobs_indent: Option<usize> = None;
    let mut job_indent: Option<usize> = None;
    let mut job: Option<&str> = None;
    // The indent of the `permissions:` key whose entries the lines are.
    let mut permissions_block: Option<usize> = None;
    // The indent of the `run:` key whose script the lines are in.
    let mut script: Option<usize> = None;

    for (index, raw_line) in text.lines().enumerate() {
        let line_number = Some(index + 1);
        // A script's lines are checked whole: `#` begins a comment in YAML
        // but not in every shell, and a typed value is no safer after one.
        let raw_indent = raw_line.len() - raw_line.trim_start().len();
        if script.is_some_and(|key| raw_line.trim().is_empty() || raw_indent > key) {
            if pastes_a_typed_value(raw_line) {
                violations.push(pasted(file, line_number));
            }
            if on_pull_requests && uses_a_secret_other_than_the_owners_terms(raw_line) {
                violations.push(secret_on_pull_requests(file, line_number));
            }
            continue;
        }
        script = None;
        if let Some((key, rest)) = run_key(raw_line) {
            if rest.starts_with('|') || rest.starts_with('>') || rest.is_empty() {
                script = Some(key);
            } else if pastes_a_typed_value(rest) {
                violations.push(pasted(file, line_number));
            }
        }
        // Comments are not rules.
        let line = raw_line.split(" #").next().unwrap_or(raw_line);
        if line.trim_start().starts_with('#') || line.trim().is_empty() {
            continue;
        }
        if let Some(value) = plain_value_that_is_not_one(line) {
            violations.push(Violation::new(
                file,
                line_number,
                format!(
                    "`{value}` is not a value YAML can read unquoted: a `: ` in it, or a `:` at \
                     its end, begins a mapping, and GitHub then reads the whole file as no \
                     workflow at all (no trigger, no job). Quote it, or end it otherwise \
                     (`combine::tests::sys_`, not `combine::`)."
                ),
            ));
        }
        let indent = line.len() - line.trim_start().len();
        if indent == 0 {
            in_jobs = line.trim_end() == "jobs:";
            jobs_indent = None;
            job = None;
            job_indent = None;
        } else if in_jobs && indent <= *jobs_indent.get_or_insert(indent) {
            // A job's name, with its keys below it: a job written on its
            // name's line (`size: { … }`) is one these rules cannot read.
            job = line.trim().strip_suffix(':');
            job_indent = None;
            if job.is_none() || indent < jobs_indent.unwrap_or(indent) {
                violations.push(Violation::new(
                    file,
                    line_number,
                    format!(
                        "`{}`: write each job in block style, its name on a line of its own \
                         and its keys below it, each job's name at the same indent, so that \
                         these rules read them.",
                        line.trim()
                    ),
                ));
            }
        } else if in_jobs && job.is_some() {
            job_indent.get_or_insert(indent);
        }
        if line.starts_with("permissions:") {
            states_permissions = true;
        }

        // The permission the line gives write access to, if it gives any:
        // read only as a `permissions:` key of the workflow or of a job, and
        // the entries below it, each `name: read`, `write` or `none`. Any
        // other form is refused, so that none goes unread.
        if permissions_block.is_some_and(|key| indent <= key) {
            permissions_block = None;
        }
        let mut written = None;
        if permissions_block.is_some() {
            match permission_entry(line) {
                Some((name, "write")) => written = Some(name),
                Some(_) => {}
                None => violations.push(Violation::new(
                    file,
                    line_number,
                    format!(
                        "`{}`: write each permission `name: read`, `write` or `none`, on a \
                         line of its own below `permissions:`, so that these rules read each \
                         of them.",
                        line.trim()
                    ),
                )),
            }
        } else if let Some(value) =
            permissions_value(line).filter(|_| indent == 0 || Some(indent) == job_indent)
        {
            match value {
                "" => permissions_block = Some(indent),
                "read-all" => {}
                "write-all" => written = Some("all"),
                value if value.replace(' ', "") == "{}" => {}
                value => violations.push(Violation::new(
                    file,
                    line_number,
                    format!(
                        "`permissions: {value}`: write a workflow's or a job's permissions one \
                         to a line (`permissions:`, then `  contents: read` below it), or `{{}}`, \
                         `read-all` or `write-all`, so that these rules read each of them."
                    ),
                )),
            }
        }

        if let Some(action) = used_action(line)
            && !action.starts_with("./")
            && !is_pinned(action)
        {
            violations.push(Violation::new(
                file,
                line_number,
                format!(
                    "`{action}` is not pinned by commit hash. Write `owner/action@<40-character \
                     commit hash> # vX.Y.Z`: a tag can be moved to different code, a hash cannot."
                ),
            ));
        }

        if on_pull_requests && uses_a_secret_other_than_the_owners_terms(line) {
            violations.push(secret_on_pull_requests(file, line_number));
        }

        if written.is_some() && reads_scratch_input {
            violations.push(scratch_refusal(
                file,
                line_number,
                "gives no permission that writes, in any job: its token is read-only",
            ));
        }
        if let Some(permission) = written {
            let in_report_job = job == Some(REPORT_JOB);
            if on_pull_requests {
                violations.push(Violation::new(
                    file,
                    line_number,
                    "a workflow that runs on pull requests has a read-only token. Work that \
                     must write belongs in a workflow that does not run on pull requests.",
                ));
            } else if permission != REPORT_PERMISSION || !in_report_job {
                violations.push(Violation::new(
                    file,
                    line_number,
                    format!(
                        "`{permission}: write` is not allowed here. A workflow's token is \
                         read-only, with one exception: the job named `{REPORT_JOB}` of a \
                         workflow that does not run on pull requests may have \
                         `{REPORT_PERMISSION}: write`, to open or update an issue when the \
                         workflow fails. It is given to that job alone, so that no job which \
                         builds or runs code holds a token that can write."
                    ),
                ));
            }
        }
    }

    if !states_permissions {
        violations.push(Violation::new(
            file,
            None,
            "a workflow states its token permissions at the top level, for example:\n    \
             permissions:\n      contents: read",
        ));
    }
    violations.extend(cache_writes(file, text));
    violations.extend(scratch_input(file, text));
    if on_pull_requests {
        violations.extend(other_runs_artifacts(file, text));
    }
    violations
}

/// The inputs of `actions/download-artifact` that reach past the run it is
/// in: another run's artifacts (`run-id`, with a token to read them) or
/// another repository's.
const OTHER_RUNS: [&str; 3] = ["run-id:", "github-token:", "repository:"];

/// In a workflow that runs on pull requests, a step that downloads an
/// artifact reads its own run's and no other's: the Windows test jobs run
/// the test binaries the build job of their run archived, and an archive
/// fetched from another run (a pull request's, into `main`'s run, say)
/// would be someone else's code run as this run's tests.
fn other_runs_artifacts(file: &str, text: &str) -> Vec<Violation> {
    let (steps, _) = steps(text);
    steps
        .into_iter()
        .filter(|step| {
            step.keys
                .iter()
                .find_map(|line| used_action(line))
                .is_some_and(|action| {
                    action
                        .to_ascii_lowercase()
                        .starts_with("actions/download-artifact@")
                })
        })
        .filter(|step| {
            step.all.iter().any(|line| {
                let line = line.trim_start();
                OTHER_RUNS.iter().any(|input| line.starts_with(input))
            })
        })
        .map(|step| {
            Violation::new(
                file,
                Some(step.line),
                format!(
                    "a workflow that runs on pull requests downloads the artifacts of its own run \
                     only: no {} on `actions/download-artifact`. Another run's artifact is \
                     another run's build",
                    OTHER_RUNS
                        .iter()
                        .map(|input| format!("`{}`", input.trim_end_matches(':')))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            )
        })
        .collect()
}

/// What a step that writes a cache must say: that only the main branch
/// writes it. A build cache is code the next run executes, so a cache a
/// pull request could write is a way for one pull request's build to reach
/// another's, or the main branch's (`docs/testing-and-ci.md`, "The
/// workspace's own build, cached"). Pull requests read caches; only the main
/// branch writes them.
const MAIN_ONLY: &str = "github.ref == 'refs/heads/main'";

/// The events whose runs build a pull request's code with `github.ref` set
/// to the main branch: a cache written there is the main branch's, from a
/// pull request. A workflow they start writes no cache at all.
const PULL_REQUEST_CODE_ON_MAIN: [&str; 3] =
    ["pull_request_target", "workflow_run", "issue_comment"];

/// The cache actions this rule knows how to judge. Any other action with
/// `cache` in its name is refused until it is taught here.
const KNOWN_CACHES: [&str; 3] = [
    "actions/cache/restore@",
    "actions/cache/save@",
    "swatinem/rust-cache@",
];

/// The steps that could write a cache from a run that is not the main
/// branch's: `actions/cache/save` with no `if:` that holds to the main
/// branch, `actions/cache` itself (which saves after every run that restored
/// nothing), rust-cache with a `save-if:` that is not `"false"` or the main
/// branch, a setup action told to cache, any other cache action, and any
/// cache written in a workflow that runs pull requests' code as the main
/// branch. Also a `steps:` key it cannot read as a block list.
fn cache_writes(file: &str, text: &str) -> Vec<Violation> {
    let (steps, unread) = steps(text);
    let mut violations: Vec<Violation> = unread
        .into_iter()
        .map(|line| {
            Violation::new(
                file,
                Some(line),
                "write `steps:` as a block list, one `- ` item a step: the rules read the \
                 steps to see that only the main branch writes a cache",
            )
        })
        .collect();
    let pull_request_code_on_main = text
        .lines()
        .map(|line| line.split('#').next().unwrap_or(line))
        .any(|line| {
            PULL_REQUEST_CODE_ON_MAIN
                .iter()
                .any(|event| has_word(line, event))
        });
    for step in steps {
        let Some(action) = step.keys.iter().find_map(|line| used_action(line)) else {
            continue;
        };
        let action = action.to_ascii_lowercase();
        // A key of the step itself, not a line of a value under `with:`.
        let key = |name: &str| {
            step.keys.iter().find_map(|line| {
                line.strip_prefix(name)
                    .map(|rest| rest.split(" #").next().unwrap_or(rest).trim())
            })
        };
        // An input under `with:`.
        let input = |name: &str| {
            step.all.iter().find_map(|line| {
                line.trim_start()
                    .strip_prefix(name)
                    .map(|rest| rest.split(" #").next().unwrap_or(rest).trim())
            })
        };
        let is_false =
            |value: Option<&str>| matches!(value, Some("\"false\"" | "'false'" | "false"));
        let rust_cache_saves =
            action.starts_with("swatinem/rust-cache@") && !is_false(input("save-if:"));
        let problem = if action.starts_with("actions/cache@") {
            Some(
                "`actions/cache` saves after any run that restored nothing, a pull request's \
                 too: restore with `actions/cache/restore` and save with `actions/cache/save` \
                 under `if: … && github.ref == 'refs/heads/main'`"
                    .to_owned(),
            )
        } else if action.starts_with("actions/cache/save@")
            && !key("if:").is_some_and(holds_to_main)
        {
            Some(format!(
                "a step that saves a cache runs only on the main branch: its `if:` has \
                 `{MAIN_ONLY}` as one of the conditions it joins with `&&` outside parentheses, and no `||`"
            ))
        } else if rust_cache_saves && !input("save-if:").is_some_and(holds_to_main) {
            Some(format!(
                "rust-cache saves after every run unless told: give it `save-if: \"false\"` or \
                 `save-if: ${{{{ {MAIN_ONLY} }}}}`"
            ))
        } else if action.starts_with("actions/setup-")
            && !matches!(input("cache:"), None | Some("" | "\"\"" | "''"))
            && !is_false(input("cache:"))
        {
            Some(
                "a setup action's `cache:` saves from any run: leave it out, and cache with \
                 `actions/cache/restore` and `actions/cache/save`"
                    .to_owned(),
            )
        } else if action.contains("cache")
            && !KNOWN_CACHES.iter().any(|known| action.starts_with(known))
        {
            Some(format!(
                "`{action}` is a cache action the rules do not know how to judge: use \
                 `actions/cache/restore` and `actions/cache/save`, or teach `rules::workflows` \
                 this one"
            ))
        } else if pull_request_code_on_main
            && (action.starts_with("actions/cache/save@") || rust_cache_saves)
        {
            // Whatever its condition says: `github.ref` is the main
            // branch's in these runs.
            Some(format!(
                "this workflow runs on {}, whose runs build a pull request's code with \
                 `github.ref` the main branch's: it writes no cache",
                PULL_REQUEST_CODE_ON_MAIN.join(", ")
            ))
        } else {
            None
        };
        if let Some(problem) = problem {
            violations.push(Violation::new(
                file,
                Some(step.line),
                format!(
                    "{problem}. Only the main branch writes a cache: a pull request's build \
                     could otherwise reach the next run's."
                ),
            ));
        }
    }
    violations
}

/// Whether a condition holds to the main branch and nothing else: one of
/// the conditions it joins with `&&`, outside any parentheses, is exactly
/// `github.ref == 'refs/heads/main'`, and it has no `||` that lets another
/// branch in.
fn holds_to_main(condition: &str) -> bool {
    let bare: String = condition.chars().filter(|c| !c.is_whitespace()).collect();
    // A whole value YAML quoted, and nothing inside it.
    let bare = ['"', '\'']
        .iter()
        .find_map(|quote| {
            bare.strip_prefix(*quote)
                .and_then(|inner| inner.strip_suffix(*quote))
        })
        .unwrap_or(&bare);
    let bare = bare
        .strip_prefix("${{")
        .and_then(|inner| inner.strip_suffix("}}"))
        .unwrap_or(bare);
    let main: String = MAIN_ONLY.chars().filter(|c| !c.is_whitespace()).collect();
    // `a && main || b` is `(a && main) || b`, true on any branch when `b`
    // is. A `!`, or a comparison, can only take in the test inside
    // parentheses or as a part of a longer conjunct, which is then not it.
    !bare.contains("||") && top_level_conjuncts(bare).any(|part| part == main)
}

/// The conditions an expression joins with `&&` outside parentheses and
/// quoted strings: `(a && b) && c` is `(a && b)` and `c`, and
/// `format('{0}', a && b)` one condition.
fn top_level_conjuncts(text: &str) -> impl Iterator<Item = &str> {
    let mut parts = Vec::new();
    let (mut depth, mut quoted, mut start) = (0_i32, false, 0);
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'\'' => quoted = !quoted,
            b'(' if !quoted => depth += 1,
            b')' if !quoted => depth -= 1,
            b'&' if !quoted && depth == 0 && bytes.get(at + 1) == Some(&b'&') => {
                parts.push(&text[start..at]);
                start = at + 2;
                at += 2;
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    parts.push(&text[start..]);
    parts.into_iter()
}

/// Whether `word` is in `line` as a word of its own.
fn has_word(line: &str, word: &str) -> bool {
    line.match_indices(word).any(|(at, _)| {
        let before = line[..at].chars().next_back();
        let after = line[at + word.len()..].chars().next();
        !before.is_some_and(|c| c.is_alphanumeric() || c == '_')
            && !after.is_some_and(|c| c.is_alphanumeric() || c == '_')
    })
}

/// A step of a workflow or action: its first line's number, its own keys
/// (the lines at its keys' indent, the item's dash taken off), and all its
/// lines.
struct Step<'a> {
    line: usize,
    keys: Vec<&'a str>,
    all: Vec<&'a str>,
}

/// The steps under every `steps:` key, read as YAML lays out a block list
/// (its items indented under the key or level with it, a dash on a line of
/// its own or before the item's first key), and the lines of `steps:` keys
/// given a value on their own line, which this does not read.
fn steps(text: &str) -> (Vec<Step<'_>>, Vec<usize>) {
    let mut found: Vec<Step<'_>> = Vec::new();
    let mut unread = Vec::new();
    // The indent of the `steps:` key whose list the lines are in, and of
    // its items once one is seen.
    let mut list: Option<(usize, Option<usize>)> = None;
    // The indent of the current step's keys, once known.
    let mut keys_at: Option<usize> = None;
    for (index, line) in text.lines().enumerate() {
        let indent = line.len() - line.trim_start().len();
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if let Some((key, items)) = list {
            let is_item = trimmed == "-" || trimmed.starts_with("- ");
            let at_items = items.map_or(indent >= key, |items| indent == items);
            if is_item && at_items {
                list = Some((key, Some(indent)));
                let rest = trimmed.strip_prefix('-').unwrap_or("");
                let content = rest.trim_start();
                keys_at = (!content.is_empty()).then(|| indent + 1 + (rest.len() - content.len()));
                found.push(Step {
                    line: index + 1,
                    keys: if content.is_empty() {
                        Vec::new()
                    } else {
                        vec![content]
                    },
                    all: vec![line],
                });
                continue;
            }
            if items.is_some_and(|items| indent > items)
                && let Some(step) = found.last_mut()
            {
                step.all.push(line);
                let at = *keys_at.get_or_insert(indent);
                if indent == at {
                    step.keys.push(trimmed);
                }
                continue;
            }
            list = None;
        }
        let key = trimmed.split(" #").next().unwrap_or(trimmed).trim_end();
        if key == "steps:" {
            list = Some((indent, None));
            keys_at = None;
        } else if key.starts_with("steps:") {
            unread.push(index + 1);
        }
    }
    (found, unread)
}

/// The rules an action of this repository (`.github/actions/*/action.yml`)
/// is held to: the actions it uses are pinned, and only the main branch
/// writes a cache, as in a workflow.
pub(crate) fn check_action(file: &str, text: &str) -> Vec<Violation> {
    let mut violations = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.split(" #").next().unwrap_or(line);
        if line.trim_start().starts_with('#') {
            continue;
        }
        if let Some(action) = used_action(line)
            && !action.starts_with("./")
            && !is_pinned(action)
        {
            violations.push(Violation::new(
                file,
                Some(index + 1),
                format!(
                    "`{action}` is not pinned by commit hash. Write `owner/action@<40-character \
                     commit hash> # vX.Y.Z`: a tag can be moved to different code, a hash cannot."
                ),
            ));
        }
    }
    violations.extend(cache_writes(file, text));
    // An action of the repository may be used by a workflow that runs on
    // pull requests: it reads its own run's artifacts only, as they do.
    violations.extend(other_runs_artifacts(file, text));
    violations
}

/// The one secret a workflow that runs on pull requests may read: the
/// owner's protected terms, which the owner guard looks for and which pay
/// for nothing (`docs/testing-and-ci.md`, "The owner guard"). It is given
/// to the environment variable of the same name and nothing else.
const OWNER_TERMS_LINE: &str = "OWNER_TERMS: ${{ secrets.OWNER_TERMS }}";

/// The value of a `key: value` line when it is unquoted and YAML cannot
/// read it as one: it holds `: ` or ends with `:`. Found when a step's
/// `run: cargo test … combine::` made the nightly workflow unreadable.
fn plain_value_that_is_not_one(line: &str) -> Option<&str> {
    let line = line.trim();
    let line = line.strip_prefix("- ").unwrap_or(line);
    let (key, value) = line.split_once(": ")?;
    if key.is_empty()
        || !key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return None;
    }
    let value = value.trim();
    let quoted_or_block = value
        .chars()
        .next()
        .is_none_or(|first| "\"'|>{[&*!".contains(first));
    (!quoted_or_block && (value.contains(": ") || value.ends_with(':'))).then_some(value)
}

/// The one expression that may give the token in a workflow that reads the
/// `scratch` input, lowercased and without spaces: `try.yml`'s, which gives
/// it to a `size` command, or a final run's size job, and to no other.
const SCRATCH_TOKEN: &str = "(startswith(inputs.command,'size')||inputs.command=='final'&&matrix.runner.part=='size')&&github.token||''";

/// Each `${{ … }}` of a line, lowercased and without spaces (expressions are
/// read without regard to case), and whether one is left open at the line's
/// end.
fn expressions(line: &str) -> (Vec<String>, bool) {
    let mut found = Vec::new();
    let mut rest = line;
    while let Some(start) = rest.find("${{") {
        let after = &rest[start + 3..];
        let Some(end) = after.find("}}") else {
            return (found, true);
        };
        found.push(
            after[..end]
                .chars()
                .filter(|character| !character.is_whitespace())
                .collect::<String>()
                .to_ascii_lowercase(),
        );
        rest = &after[end + 2..];
    }
    (found, false)
}

/// A workflow's lines as the `scratch` rule reads them: each with its number,
/// and whether it is inside a block scalar (`run: |`, `key: >-`), whose
/// text YAML takes as it is (no escape, no comment) and in which GitHub
/// still puts each expression's value. A whole-line comment outside one is
/// left out: GitHub reads no expression there.
fn scratch_lines(text: &str) -> Vec<(usize, &str, bool)> {
    let mut lines = Vec::new();
    // The indent of the key whose block scalar the lines are in.
    let mut block: Option<usize> = None;
    for (index, line) in text.lines().enumerate() {
        let indent = line.len() - line.trim_start().len();
        if block.is_some_and(|key| line.trim().is_empty() || indent > key) {
            lines.push((index + 1, line, true));
            continue;
        }
        block = None;
        let trimmed = line.trim_start();
        if trimmed.starts_with('#') || trimmed.is_empty() {
            continue;
        }
        let item = trimmed.strip_prefix("- ").map_or(trimmed, str::trim_start);
        if let Some((_, value)) = item.split_once(':') {
            let value = value.split(" #").next().unwrap_or_default().trim();
            if value.starts_with('|') || value.starts_with('>') {
                block = Some(indent + (trimmed.len() - item.len()));
            }
        }
        lines.push((index + 1, line, false));
    }
    lines
}

/// Whether a line outside a block scalar holds a double-quoted scalar (a key
/// or a value that begins with `"`, or a flow collection with one) with a
/// backslash in it: YAML reads its escapes (`\x65` is `e`) before GitHub
/// reads an expression, so the line may say what its text does not. A plain
/// or single-quoted scalar reads no escape, whatever quotes are inside it.
fn escapes_in_double_quotes(line: &str) -> bool {
    let trimmed = line.trim_start();
    let item = trimmed.strip_prefix("- ").map_or(trimmed, str::trim_start);
    let value = item
        .split_once(": ")
        .map_or("", |(_, value)| value.trim_start());
    let double = |scalar: &str| scalar.starts_with('"') && scalar.contains('\\');
    let flow = |scalar: &str| {
        scalar.starts_with(['{', '[']) && scalar.contains('"') && scalar.contains('\\')
    };
    double(item) || double(value) || flow(item) || flow(value)
}

/// Whether `expression` (lowercased, without spaces) hands over the context
/// `name` whole: named bare (`toJSON(github)`, `join(inputs, '')`), indexed
/// (`github['token']`) or filtered (`github.*`), where a field read by its
/// name (`github.token`, `inputs.scratch`) is not.
fn whole_context(expression: &str, name: &str) -> bool {
    expression.match_indices(name).any(|(at, _)| {
        let before = expression[..at].chars().next_back();
        let word_start = !before.is_some_and(|character| {
            character.is_ascii_alphanumeric() || "_.-".contains(character)
        });
        let mut after = expression[at + name.len()..].chars();
        let whole = match after.next() {
            Some('.') => after.next() == Some('*'),
            Some(character) => !(character.is_ascii_alphanumeric() || "_-".contains(character)),
            None => true,
        };
        word_start && whole
    })
}

/// Whether a line outside a block scalar is a key that names a `scratch`
/// input: `scratch:`, quoted or not, with or without a comment or a value.
fn declares_scratch(line: &str) -> bool {
    let trimmed = line.trim_start();
    let item = trimmed.strip_prefix("- ").unwrap_or(trimmed);
    item.split_once(':').is_some_and(|(key, _)| {
        key.trim()
            .trim_matches(['"', '\''])
            .eq_ignore_ascii_case("scratch")
    })
}

/// Whether a workflow reads, or may read, the `scratch` input: it declares an
/// input of that name; an expression names it in any case or form
/// (`inputs.scratch`, `inputs[ 'SCRATCH' ]`, `github.event.inputs.scratch`),
/// or hands over `inputs`, `github`, `github.event` or its `inputs` whole
/// (`toJSON(inputs)`, `inputs[…]`), or a filter of anything (`.*`); or
/// a line's double-quoted value has an escape, which may hide any of these.
pub(crate) fn reads_scratch(text: &str) -> bool {
    scratch_lines(text).into_iter().any(|(_, line, in_block)| {
        !in_block && (declares_scratch(line) || escapes_in_double_quotes(line))
            || expressions(line).0.iter().any(|expression| {
                expression.contains("scratch")
                    || expression.contains(".*")
                    || ["inputs", "github", "github.event", "github.event.inputs"]
                        .iter()
                        .any(|context| whole_context(expression, context))
            })
    })
}

/// Whether an expression may give the token: it names it, or hands over a
/// context that holds it or may (`github`, `env`, `steps`) whole, or a
/// filter of anything (`.*`).
fn may_give_the_token(expression: &str) -> bool {
    expression.contains("token")
        || expression.contains(".*")
        || expression.contains("tojson(")
        || ["github", "env", "steps"]
            .iter()
            .any(|context| whole_context(expression, context))
}

/// Whether a `uses:` line names `actions/checkout`, and the step it is in
/// says `persist-credentials: false` (a checkout keeps the token in the
/// repository's configuration otherwise, where the code it runs reads it).
fn checkout_keeps_the_token(lines: &[(usize, &str, bool)], at: usize) -> bool {
    let (_, line, _) = lines[at];
    let trimmed = line.trim_start();
    let item = trimmed.strip_prefix("- ").unwrap_or(trimmed);
    let Some(value) = item.strip_prefix("uses:") else {
        return false;
    };
    let value = value.split(" #").next().unwrap_or_default().trim();
    if !value
        .trim_matches(['"', '\''])
        .starts_with("actions/checkout@")
    {
        return false;
    }
    // The step begins at its `- `: this line, or the nearest line above with
    // less indent that begins one; it goes on while the lines are deeper.
    let indent = |line: &str| line.len() - line.trim_start().len();
    let first = if trimmed.starts_with("- ") {
        at
    } else {
        lines[..at]
            .iter()
            .rposition(|(_, above, _)| {
                above.trim_start().starts_with("- ") && indent(above) < indent(line)
            })
            .unwrap_or(at)
    };
    let dash = indent(lines[first].1);
    !lines[first..]
        .iter()
        .enumerate()
        .take_while(|(offset, (_, below, in_block))| {
            *offset == 0 || *in_block || indent(below) > dash
        })
        .any(|(_, (_, other, in_block))| {
            !in_block
                && other.split(" #").next().is_some_and(|other| {
                    other
                        .trim()
                        .trim_start_matches("- ")
                        .replace(['"', '\''], "")
                        == "persist-credentials: false"
                })
        })
}

/// Whether the workflow is started by `workflow_dispatch` alone: its `on:`
/// names that event and no other, on its line or as the only key below it.
fn dispatched_alone(text: &str) -> bool {
    let lines: Vec<&str> = text.lines().collect();
    let Some(at) = lines.iter().position(|line| {
        let key = line.split(':').next().unwrap_or_default();
        !line.starts_with([' ', '\t', '#']) && key.trim_matches(['"', '\'']) == "on"
    }) else {
        return false;
    };
    let value = lines[at].split_once(':').map_or("", |(_, value)| value);
    let value = value.split(" #").next().unwrap_or_default().trim();
    if !value.is_empty() {
        return ["workflow_dispatch", "[workflow_dispatch]"]
            .contains(&value.replace(' ', "").as_str());
    }
    let mut events = Vec::new();
    let mut indent = None;
    for line in &lines[at + 1..] {
        let text = line.split(" #").next().unwrap_or_default();
        if text.trim().is_empty() || text.trim_start().starts_with('#') {
            continue;
        }
        let this = text.len() - text.trim_start().len();
        if this == 0 {
            break;
        }
        if this <= *indent.get_or_insert(this) {
            events.push(
                text.trim()
                    .trim_end_matches(':')
                    .trim_matches(['"', '\''])
                    .to_owned(),
            );
        }
    }
    events == ["workflow_dispatch"]
}

/// A workflow that reads the `scratch` input runs code typed into a dispatch:
/// whoever can dispatch it can run that code already, from a branch, so it
/// must give the code nothing more than a branch's code has. It is started by
/// `workflow_dispatch` alone (no pull request, no other workflow's call); no
/// expression reads a secret, the token or the `github` context whole, except
/// [`SCRATCH_TOKEN`], which gives the token to a `size` command alone; and no
/// permission in it writes (which `check` reads, with the permissions'
/// blocks). Each check is of what it may be, not of what it must not: a form
/// the rule cannot read is refused.
fn scratch_input(file: &str, text: &str) -> Vec<Violation> {
    if !reads_scratch(text) {
        return Vec::new();
    }
    let mut violations = Vec::new();
    if !dispatched_alone(text) {
        violations.push(scratch_refusal(
            file,
            None,
            "is started by `workflow_dispatch` alone: no `pull_request`, `pull_request_target`, \
             `workflow_call` or other trigger",
        ));
    }
    let lines = scratch_lines(text);
    for (at, &(number, line, in_block)) in lines.iter().enumerate() {
        let number = Some(number);
        if !in_block {
            if escapes_in_double_quotes(line) {
                violations.push(scratch_refusal(
                    file,
                    number,
                    "writes no backslash in a double-quoted value outside a script: YAML reads \
                     its escapes before GitHub reads an expression, so the line would not say \
                     what it does. Quote it with single quotes, or leave it unquoted",
                ));
            }
            let trimmed = line.trim_start();
            let item = trimmed.strip_prefix("- ").unwrap_or(trimmed);
            let (key, value) = item.split_once(':').unwrap_or((item, ""));
            let key = key.trim().trim_matches(['"', '\'']);
            let value = value.split(" #").next().unwrap_or_default().trim();
            if key == "secrets" {
                violations.push(scratch_refusal(
                    file,
                    number,
                    "passes no secret to a called workflow (`secrets:`, `secrets: inherit`)",
                ));
            }
            if key == "uses" && value.contains(".github/workflows/") {
                violations.push(scratch_refusal(
                    file,
                    number,
                    "calls no other workflow (`uses:` of a `.github/workflows/` file), which this \
                     rule does not read",
                ));
            }
            if checkout_keeps_the_token(&lines, at) {
                violations.push(scratch_refusal(
                    file,
                    number,
                    "checks out with `persist-credentials: false` in each `actions/checkout` \
                     step, so that the token is not kept where the code it runs reads it",
                ));
            }
        }
        let (found, open) = expressions(line);
        if open {
            violations.push(scratch_refusal(
                file,
                number,
                "writes each expression (`${{ … }}`) on one line, so that this rule reads it",
            ));
        }
        for expression in &found {
            if expression.contains("secrets") {
                violations.push(scratch_refusal(file, number, "reads no secret"));
            }
            if may_give_the_token(expression) && expression != SCRATCH_TOKEN {
                violations.push(scratch_refusal(
                    file,
                    number,
                    &format!(
                        "gives the token (`github.token`, the `github`, `env` or `steps` \
                         context whole, a filter `.*`) only as `${{{{ {SCRATCH_TOKEN} }}}}`, to \
                         a `size` command alone"
                    ),
                ));
            }
        }
        // The token named outside an expression (a script's `github.token`
        // is no expression, but says what someone meant).
        let mut outside = line.to_ascii_lowercase();
        while let (Some(start), Some(end)) = (outside.find("${{"), outside.find("}}")) {
            if end < start {
                break;
            }
            outside.replace_range(start..end + 2, "");
        }
        if outside.contains("github.token") || outside.contains("secrets.") {
            violations.push(scratch_refusal(
                file,
                number,
                "names no secret and no token outside its one expression for a `size` command",
            ));
        }
    }
    violations
}

/// A refusal of the `scratch` rule.
fn scratch_refusal(file: &str, line: Option<usize>, what: &str) -> Violation {
    Violation::new(
        file,
        line,
        format!(
            "this workflow reads the `scratch` input, the text of a test file it builds and \
             runs, so it {what}"
        ),
    )
}

/// Whether a line reads a secret, other than in [`OWNER_TERMS_LINE`].
fn uses_a_secret_other_than_the_owners_terms(line: &str) -> bool {
    line.contains("secrets.") && line.trim() != OWNER_TERMS_LINE
}

/// Whether the workflow has a pull-request trigger. Such a workflow runs
/// code that anybody can propose.
fn runs_on_pull_requests(text: &str) -> bool {
    text.lines()
        .map(|line| line.split(" #").next().unwrap_or(line).trim())
        .any(|line| {
            line.starts_with("pull_request")
                || (line.starts_with("on:") && line.contains("pull_request"))
        })
}

/// A YAML scalar's text, its quotes taken off.
fn unquoted(text: &str) -> &str {
    text.trim().trim_matches(['"', '\'']).trim()
}

/// The value of a line that is a `permissions:` key, quoted or not, its
/// quotes taken off: empty when the entries are below it.
fn permissions_value(line: &str) -> Option<&str> {
    let (key, value) = line.trim().split_once(':')?;
    (unquoted(key) == "permissions").then(|| unquoted(value))
}

/// A permission written as these rules read one, `name: read`, `write` or
/// `none`, quoted or not: its name and its level.
fn permission_entry(line: &str) -> Option<(&str, &str)> {
    let (name, level) = line.trim().split_once(':')?;
    let (name, level) = (unquoted(name), unquoted(level));
    (!name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte == b'-')
        && ["read", "write", "none"].contains(&level))
    .then_some((name, level))
}

/// The indent of a `run:` key and what follows it on its line, if the line
/// is one: `run: cargo test`, or `- run: |` with the script below it.
fn run_key(line: &str) -> Option<(usize, &str)> {
    let trimmed = line.trim_start();
    let key = trimmed.trim_start_matches("- ");
    let rest = key.strip_prefix("run:")?;
    let indent = line.len() - key.len();
    Some((indent, rest.trim()))
}

/// Whether a script's text has a value someone typed pasted into it: a
/// workflow's input, or a part of the event (a branch's name, a pull
/// request's title). A value such as `"; curl … | sh"` would then be a
/// command. Through `env:`, the same value is a variable's content.
fn pastes_a_typed_value(script: &str) -> bool {
    // Every expression in the text, however it is written: `inputs.x`,
    // `(inputs.x)`, `inputs['x']`, `format('{0}', inputs.x)`,
    // `toJSON(inputs)`, and the parts of the event someone names.
    let mut rest = script;
    while let Some(start) = rest.find("${{") {
        let after = &rest[start + 3..];
        let end = after.find("}}").unwrap_or(after.len());
        let expression: String = after[..end]
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let typed = [
            "inputs",
            "github.event",
            "github.head_ref",
            "github.ref_name",
        ]
        .iter()
        .any(|name| expression.contains(name));
        if typed {
            return true;
        }
        rest = &after[end..];
    }
    false
}

fn secret_on_pull_requests(file: &str, line: Option<usize>) -> Violation {
    Violation::new(
        file,
        line,
        "a workflow that runs on pull requests uses no secret but the owner's protected \
         terms, as the line `OWNER_TERMS: ${{ secrets.OWNER_TERMS }}`. Its jobs run code \
         from the pull request, and nothing that blocks may need a paid API or a \
         credential (rule 9 in docs/build-plan.md).",
    )
}

fn pasted(file: &str, line: Option<usize>) -> Violation {
    Violation::new(
        file,
        line,
        "a `run:` script has a workflow input or a part of the event pasted into its text. \
         Give it to the step's `env:` and read the variable: a typed value pasted into a \
         script is code the script runs.",
    )
}

/// The action named by a `uses:` line, if the line is one.
fn used_action(line: &str) -> Option<&str> {
    let line = line.trim_start().trim_start_matches("- ").trim_start();
    let action = line.strip_prefix("uses:")?.trim();
    Some(action.trim_matches(['"', '\'']))
}

/// `owner/action@` followed by a full 40-character commit hash.
fn is_pinned(action: &str) -> bool {
    action.rsplit_once('@').is_some_and(|(_, reference)| {
        reference.len() == 40 && reference.bytes().all(|byte| byte.is_ascii_hexdigit())
    })
}

#[cfg(test)]
mod tests {
    use super::check;

    const HASH: &str = "0123456789abcdef0123456789abcdef01234567";

    fn messages(file: &str, text: &str) -> Vec<String> {
        check(file, text)
            .into_iter()
            .map(|violation| violation.to_string())
            .collect()
    }

    #[test]
    fn a_value_yaml_cannot_read_unquoted_is_refused() {
        let found = messages(
            ".github/workflows/x.yml",
            &workflow(
                "      - name: Plain, with a colon:here and (brackets)\n\
                 \x20       run: cargo test -p xtask -- --ignored combine::\n\
                 \x20     - name: Quoted\n\
                 \x20       run: \"echo a: b\"\n\
                 \x20     - name: An echo: of a mapping\n\
                 \x20       run: |\n\
                 \x20         echo a: b\n",
            ),
        );
        let refused: Vec<&String> = found
            .iter()
            .filter(|message| message.contains("YAML"))
            .collect();
        assert_eq!(refused.len(), 2, "{found:#?}");
        assert!(
            refused[0].contains("`cargo test -p xtask -- --ignored combine::`"),
            "{refused:?}"
        );
        assert!(
            refused[1].contains("`An echo: of a mapping`"),
            "{refused:?}"
        );
    }

    fn workflow(steps: &str) -> String {
        format!("name: ci\npermissions:\n  contents: read\njobs:\n  lint:\n    steps:\n{steps}")
    }

    #[test]
    fn an_action_pinned_by_hash_passes() {
        let text = workflow(&format!(
            "      - uses: actions/checkout@{HASH} # v7.0.1\n      - name: Cache\n        uses: \"Swatinem/rust-cache@{HASH}\"\n        with:\n          save-if: \"false\"\n      - uses: ./.github/actions/local\n"
        ));

        assert_eq!(
            messages(".github/workflows/ci.yml", &text),
            Vec::<String>::new()
        );
    }

    #[test]
    fn only_the_main_branch_writes_a_cache() {
        let cache = |step: &str| {
            let text = blocking(&format!(
                "      - uses: actions/checkout@{HASH} # v7.0.1\n{step}      - name: After\n        run: cargo build\n"
            ));
            messages(".github/workflows/ci.yml", &text)
        };
        let main = "github.ref == 'refs/heads/main'";
        // Held to the main branch, or saving nothing: passes.
        for step in [
            format!(
                "      - uses: actions/cache/restore@{HASH} # v6.1.0\n        with:\n          key: k\n"
            ),
            format!(
                "      - name: Save\n        if: success() && runner.os == 'Windows' && {main}\n        uses: actions/cache/save@{HASH} # v6.1.0\n        with:\n          key: k\n"
            ),
            format!(
                "      - uses: Swatinem/rust-cache@{HASH} # v2.9.3\n        with:\n          save-if: ${{{{ {main} }}}}\n"
            ),
            format!(
                "      - uses: Swatinem/rust-cache@{HASH} # v2.9.3\n        with:\n          shared-key: test\n          save-if: \"false\"\n"
            ),
        ] {
            assert_eq!(cache(&step), Vec::<String>::new(), "{step}");
        }
        // Any run could write: refused, at the step's first line.
        for step in [
            format!(
                "      - uses: actions/cache/save@{HASH} # v6.1.0\n        with:\n          key: k\n"
            ),
            format!(
                "      - if: {main} || github.event_name == 'pull_request'\n        uses: actions/cache/save@{HASH} # v6.1.0\n"
            ),
            format!(
                "      - if: \"!({main})\"\n        uses: actions/cache/save@{HASH} # v6.1.0\n"
            ),
            format!(
                "      - name: Both\n        if: {main}\n        uses: actions/cache@{HASH} # v6.1.0\n"
            ),
            format!(
                "      - uses: Swatinem/rust-cache@{HASH} # v2.9.3\n        with:\n          cache-bin: \"false\"\n"
            ),
            format!(
                "      - uses: Swatinem/rust-cache@{HASH} # v2.9.3\n        with:\n          save-if: ${{{{ true }}}}\n"
            ),
            // The test turned round without a `!`, or taken in by
            // parentheses or a function, or made true by an `||` after it.
            format!(
                "      - if: ({main}) == false\n        uses: actions/cache/save@{HASH} # v6.1.0\n"
            ),
            format!(
                "      - if: (success() && {main} && true) == false\n        uses: actions/cache/save@{HASH} # v6.1.0\n"
            ),
            format!(
                "      - if: format('{{0}}', success() && {main} && 'x')\n        uses: actions/cache/save@{HASH} # v6.1.0\n"
            ),
            format!(
                "      - if: {main} && success() || true\n        uses: actions/cache/save@{HASH} # v6.1.0\n"
            ),
            // The condition only in an input's text, not the step's `if:`.
            format!(
                "      - uses: actions/cache/save@{HASH} # v6.1.0\n        with:\n          key: |\n            if: {main}\n"
            ),
            // Names are not case-sensitive to GitHub.
            format!("      - uses: Actions/Cache/Save@{HASH} # v6.1.0\n"),
            format!("      - uses: swatinem/rust-cache@{HASH} # v2.9.3\n"),
            // A cache the rules do not know, and a setup action that caches.
            format!("      - uses: mozilla-actions/sccache-action@{HASH} # v0.0.9\n"),
            format!(
                "      - uses: actions/setup-node@{HASH} # v7.1.0\n        with:\n          node-version: 22\n          cache: npm\n"
            ),
        ] {
            let found = cache(&step);
            assert_eq!(found.len(), 1, "{step}: {found:#?}");
            assert!(
                found[0].starts_with(".github/workflows/ci.yml:12: "),
                "{found:?}"
            );
            assert!(
                found[0].contains("Only the main branch writes a cache"),
                "{found:?}"
            );
        }
        // A step of another job, after a job with no cache, is still read.
        let text = blocking(&format!(
            "      - run: cargo build\n  test:\n    steps:\n      - uses: actions/cache/save@{HASH} # v6.1.0\n"
        ));
        let found = messages(".github/workflows/ci.yml", &text);
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(
            found[0].starts_with(".github/workflows/ci.yml:14: "),
            "{found:?}"
        );
    }

    /// The same save, laid out in each way YAML allows, is found in each.
    #[test]
    fn a_cache_written_is_found_however_the_steps_are_laid_out() {
        let save = format!("uses: actions/cache/save@{HASH} # v6.1.0");
        for (layout, line) in [
            // Items level with the key.
            (
                format!("    steps:\n    - run: cargo build\n    - {save}\n"),
                12,
            ),
            // A comment after the key.
            (format!("    steps: # the build\n      - {save}\n"), 11),
            // A dash on a line of its own, and the step's keys under it.
            (
                format!(
                    "    steps:\n      - run: cargo build\n      -\n        name: Save\n        {save}\n"
                ),
                12,
            ),
            // In the job after one whose items were level with its key.
            (
                format!(
                    "    steps:\n    - run: cargo build\n  test:\n    steps:\n      - {save}\n"
                ),
                14,
            ),
        ] {
            let text = format!(
                "name: ci\non:\n  pull_request:\n  push:\n    branches: [main]\npermissions:\n  contents: read\njobs:\n  lint:\n{layout}"
            );
            let found = messages(".github/workflows/ci.yml", &text);
            assert_eq!(found.len(), 1, "{layout}: {found:#?}");
            assert!(
                found[0].starts_with(&format!(".github/workflows/ci.yml:{line}: ")),
                "{layout}: {found:?}"
            );
        }
        // Steps on one line are not read, and so refused.
        let text = format!(
            "name: ci\npermissions:\n  contents: read\njobs:\n  lint:\n    steps: [{{ {save} }}]\n"
        );
        let found = messages(".github/workflows/ci.yml", &text);
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(found[0].contains("block list"), "{found:?}");
    }

    /// A workflow that runs a pull request's code with `github.ref` the main
    /// branch's writes no cache, whatever the step's condition; an action
    /// of the repository is held to the rule, and to pins, as a workflow is.
    #[test]
    fn no_cache_is_written_where_a_pull_requests_code_runs_as_main_nor_by_an_action() {
        let main = "github.ref == 'refs/heads/main'";
        for event in ["pull_request_target", "workflow_run", "issue_comment"] {
            for step in [
                format!("      - if: {main}\n        uses: actions/cache/save@{HASH} # v6.1.0\n"),
                format!(
                    "      - uses: Swatinem/rust-cache@{HASH} # v2.9.3\n        with:\n          save-if: ${{{{ {main} }}}}\n"
                ),
            ] {
                let text = format!(
                    "name: x\non:\n  {event}:\npermissions:\n  contents: read\njobs:\n  build:\n    steps:\n{step}"
                );
                let found = messages(".github/workflows/x.yml", &text);
                assert_eq!(found.len(), 1, "{event}, {step}: {found:#?}");
                assert!(found[0].contains("writes no cache"), "{found:?}");
            }
            // Reading one is still allowed.
            let text = format!(
                "name: x\non: [{event}]\npermissions:\n  contents: read\njobs:\n  build:\n    steps:\n      - uses: actions/cache/restore@{HASH} # v6.1.0\n"
            );
            assert_eq!(
                messages(".github/workflows/x.yml", &text),
                Vec::<String>::new()
            );
        }

        let action = format!(
            "name: x\nruns:\n  using: composite\n  steps:\n    - uses: actions/cache/save@{HASH} # v6.1.0\n    - uses: actions/checkout@v7\n    - uses: ./.github/actions/other\n"
        );
        let found: Vec<String> = super::check_action(".github/actions/x/action.yml", &action)
            .into_iter()
            .map(|violation| violation.to_string())
            .collect();
        assert_eq!(found.len(), 2, "{found:#?}");
        assert!(
            found
                .iter()
                .any(|message| message.contains(":6: `actions/checkout@v7` is not pinned")),
            "{found:?}"
        );
        assert!(
            found.iter().any(|message| message.contains(":5: ")
                && message.contains("Only the main branch writes a cache")),
            "{found:?}"
        );
        // And the rules read the repository's actions.
        let found = crate::rules::file_rules(".github/actions/x/action.yml", action.as_bytes());
        assert_eq!(found.len(), 2, "{found:#?}");
    }

    /// A workflow that runs on pull requests reads its own run's artifacts
    /// and no other's; one that does not may read another's.
    #[test]
    fn a_pull_requests_workflow_downloads_only_its_own_runs_artifacts() {
        let own = format!(
            "      - uses: actions/download-artifact@{HASH} # v8.0.2\n        with:\n          name: windows-tests\n"
        );
        assert_eq!(
            messages(".github/workflows/ci.yml", &blocking(&own)),
            Vec::<String>::new()
        );
        for input in ["run-id: 1", "github-token: x", "repository: a/b"] {
            let other = format!("{own}          {input}\n");
            let found = messages(".github/workflows/ci.yml", &blocking(&other));
            assert_eq!(found.len(), 1, "{input}: {found:#?}");
            assert!(found[0].contains("artifacts of its own run"), "{found:?}");
            // Not a pull request's workflow: allowed.
            assert_eq!(
                messages(".github/workflows/main.yml", &workflow(&other)),
                Vec::<String>::new(),
                "{input}"
            );
            // An action of the repository, which a pull request's workflow
            // may use: refused.
            let action = format!(
                "name: x\nruns:\n  using: composite\n  steps:\n{}",
                other
                    .replace("\n      ", "\n    ")
                    .replacen("      - ", "    - ", 1)
            );
            let found = super::check_action(".github/actions/x/action.yml", &action);
            assert_eq!(found.len(), 1, "{input}: {found:#?}\n{action}");
        }
    }

    #[test]
    fn an_action_pinned_by_tag_or_branch_fails() {
        for reference in ["v7", "v7.0.1", "main", "0123456"] {
            let text = workflow(&format!("      - uses: actions/checkout@{reference}\n"));
            let found = messages(".github/workflows/nightly.yml", &text);

            assert_eq!(found.len(), 1, "{reference}");
            assert!(found[0].starts_with(".github/workflows/nightly.yml:7: `actions/checkout@"));
            assert!(found[0].contains("not pinned by commit hash"));
        }
    }

    /// A workflow that pull requests trigger.
    fn blocking(steps: &str) -> String {
        format!(
            "name: ci\non:\n  pull_request:\n  push:\n    branches: [main]\npermissions:\n  contents: read\njobs:\n  lint:\n    steps:\n{steps}"
        )
    }

    /// A workflow that pull requests cannot trigger, with a job that reports.
    fn non_blocking(report_permissions: &str) -> String {
        format!(
            "name: nightly\non:\n  schedule:\n    - cron: \"7 3 * * *\"\npermissions:\n  contents: read\njobs:\n  build:\n    steps:\n      - run: cargo build\n  report:\n    needs: [build]\n    permissions:\n{report_permissions}    steps:\n      - run: gh issue create\n"
        )
    }

    #[test]
    fn a_pull_request_workflow_has_no_secrets() {
        let step =
            "      - run: cargo test\n        env:\n          KEY: ${{ secrets.PROVIDER_KEY }}\n";

        let found = messages(".github/workflows/ci.yml", &blocking(step));
        assert_eq!(found.len(), 1);
        assert!(
            found[0]
                .contains("ci.yml:13: a workflow that runs on pull requests uses no secret but"),
            "{}",
            found[0]
        );

        // The by-hand workflow for live tests is where a key belongs.
        assert!(messages(".github/workflows/live.yml", &workflow(step)).is_empty());
    }

    #[test]
    fn the_owners_terms_are_the_one_secret_a_pull_request_may_read() {
        let guard = "      - run: cargo xtask owner-guard\n        env:\n          OWNER_TERMS: ${{ secrets.OWNER_TERMS }}\n";
        assert!(messages(".github/workflows/ci.yml", &blocking(guard)).is_empty());
        // Under another name, beside another secret, or in a command line,
        // it is a secret like any other.
        for line in [
            "          TERMS: ${{ secrets.OWNER_TERMS }}\n",
            "          OWNER_TERMS: ${{ secrets.OWNER_TERMS }}${{ secrets.KEY }}\n",
            "      - run: echo ${{ secrets.OWNER_TERMS }}\n",
            "          OWNER_TERMS: ${{ secrets.OWNER_TERMS_AND_MORE }}\n",
        ] {
            let step = format!("      - run: cargo xtask owner-guard\n        env:\n{line}");
            assert_eq!(
                messages(".github/workflows/ci.yml", &blocking(&step)).len(),
                1,
                "{line}"
            );
        }
    }

    #[test]
    fn a_pull_request_workflow_cannot_write() {
        for text in [
            "name: ci\non: [push, pull_request]\npermissions:\n  contents: write\njobs: {}\n",
            "name: ci\non:\n  pull_request_target:\npermissions:\n  contents: read\njobs:\n  report:\n    permissions:\n      issues: write\n",
        ] {
            let found = messages(".github/workflows/any-name.yml", text);
            assert_eq!(found.len(), 1, "{text}");
            assert!(found[0].contains("has a read-only token"), "{}", found[0]);
        }
    }

    #[test]
    fn the_report_job_of_a_non_blocking_workflow_may_write_issues() {
        let text = non_blocking("      issues: write\n");
        assert_eq!(
            messages(".github/workflows/nightly.yml", &text),
            Vec::<String>::new()
        );
    }

    #[test]
    fn nothing_else_may_write() {
        // Another permission in the report job.
        let found = messages(
            ".github/workflows/nightly.yml",
            &non_blocking("      issues: write\n      contents: write\n"),
        );
        assert_eq!(found.len(), 1);
        assert!(
            found[0].contains("nightly.yml:15: `contents: write` is not allowed here"),
            "{}",
            found[0]
        );

        // The right permission in the wrong job.
        let text = non_blocking("      issues: read\n").replace(
            "  build:\n",
            "  build:\n    permissions:\n      issues: write\n",
        );
        let found = messages(".github/workflows/nightly.yml", &text);
        assert_eq!(found.len(), 1);
        assert!(found[0].contains("`issues: write` is not allowed here"));
        assert!(found[0].contains("the job named `report`"));

        // At the top level, where every job would get it.
        let text = non_blocking("      issues: write\n").replace(
            "permissions:\n  contents: read\n",
            "permissions:\n  contents: read\n  issues: write\n",
        );
        let found = messages(".github/workflows/nightly.yml", &text);
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(found[0].contains("nightly.yml:7:"), "{}", found[0]);

        // Everything at once.
        let text = non_blocking("      issues: write\n").replace(
            "permissions:\n  contents: read\n",
            "permissions: write-all\n",
        );
        let found = messages(".github/workflows/nightly.yml", &text);
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(found[0].contains("`all: write` is not allowed here"));
    }

    #[test]
    fn a_typed_value_is_never_pasted_into_a_script() {
        let dispatched = |steps: &str| {
            format!(
                "name: try\non:\n  workflow_dispatch:\n    inputs:\n      command:\n        default: test\npermissions:\n  contents: read\njobs:\n  test:\n    steps:\n{steps}"
            )
        };
        // Through the environment: fine, and so is an input in a step's
        // condition or in a `with:` value.
        let through_env = dispatched(
            "      - name: Run\n        if: ${{ inputs.command != '' }}\n        env:\n          TRY: ${{ inputs.command }}\n          BASE: ${{ github.event.pull_request.base.sha }}\n        run: |\n          cargo xtask try --command \"$TRY\"\n          echo ${{ matrix.name }}\n      - uses: ./.github/actions/x\n        with:\n          what: ${{ inputs.command }}\n",
        );
        assert_eq!(
            messages(".github/workflows/try.yml", &through_env),
            Vec::<String>::new()
        );

        for (script, line) in [
            ("      - run: cargo xtask ${{ inputs.command }}\n", 12),
            (
                "      - name: Run\n        run: |\n          set -e\n          cargo xtask ${{inputs.command}}\n",
                15,
            ),
            (
                "      - run: >-\n          echo\n          ${{ github.event.inputs.command }}\n",
                14,
            ),
            (
                "      - run: |\n          git checkout ${{ github.head_ref }}\n",
                13,
            ),
            (
                "      - run: |\n          # ${{ github.event.pull_request.title }}\n",
                13,
            ),
            (
                "      - run: |\n\n          echo \"${{ github.event.pull_request.title }}\"\n",
                14,
            ),
            ("      - run: echo ${{ (inputs.command) }}\n", 12),
            (
                "      - run: echo ${{ format('{0}', inputs.command) }}\n",
                12,
            ),
            ("      - run: echo '${{ toJSON(inputs) }}'\n", 12),
            ("      - run: echo ${{ inputs['command'] }}\n", 12),
            ("      - run: echo ${{ github.ref_name }}\n", 12),
        ] {
            // The `scratch` rule's own refusals of a workflow that may read
            // the input whole are its test's.
            let found: Vec<String> = messages(".github/workflows/try.yml", &dispatched(script))
                .into_iter()
                .filter(|message| !message.contains("reads the `scratch` input"))
                .collect();
            assert_eq!(found.len(), 1, "{script}: {found:?}");
            assert!(
                found[0].starts_with(&format!(
                    ".github/workflows/try.yml:{line}: a `run:` script"
                )),
                "{script}: {found:?}"
            );
        }
        // A secret in a pull request's script is still found there.
        let secret = blocking("      - run: |\n          echo ${{ secrets.PROVIDER_KEY }}\n");
        let found = messages(".github/workflows/ci.yml", &secret);
        assert!(
            found.len() == 1 && found[0].contains("uses no secret but"),
            "{found:?}"
        );
        // A script ends where its block does.
        let after = dispatched(
            "      - run: |\n          cargo test\n        env:\n          X: ${{ inputs.command }}\n",
        );
        assert_eq!(
            messages(".github/workflows/try.yml", &after),
            Vec::<String>::new()
        );
        // Expressions that read nothing typed are fine in a script.
        let fine = dispatched(
            "      - run: cargo build ${{ runner.os == 'Windows' && '--release' || '' }} ${{ matrix.target }}\n",
        );
        assert_eq!(
            messages(".github/workflows/try.yml", &fine),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_permission_is_read_however_it_is_quoted_and_never_from_a_flow_mapping() {
        let head = "name: main\non:\n  push:\n    branches: [main]\npermissions:\n  contents: read\njobs:\n";
        let workflow = |permissions: &str| {
            format!("{head}  size:\n{permissions}    steps:\n      - run: cargo build\n")
        };
        let found =
            |permissions: &str| messages(".github/workflows/main.yml", &workflow(permissions));
        for fine in [
            "",
            "    permissions: {}\n",
            "    permissions: read-all\n",
            "    permissions:\n      contents: 'read'\n      id-token: none\n",
            // A quoted `write` that is not a permission's.
            "    env:\n      MODE: 'write'\n",
        ] {
            assert_eq!(found(fine), Vec::<String>::new(), "{fine}");
        }
        for quoted in [
            "    permissions:\n      actions: 'write'\n",
            "    permissions:\n      \"actions\": \"write\"\n",
            "    permissions:\n      actions : write\n",
            "    \"permissions\": 'write-all'\n",
        ] {
            let found = found(quoted);
            assert_eq!(found.len(), 1, "{quoted}: {found:?}");
            assert!(
                found[0].contains(": write` is not allowed here"),
                "{quoted}: {}",
                found[0]
            );
        }
        for flow in [
            "    permissions: { actions: write }\n",
            "    permissions: {actions: write, contents: write}\n",
            "    \"permissions\": [x]\n",
            "    permissions: *all\n",
            "    permissions: >-\n      write-all\n",
        ] {
            let found = found(flow);
            assert!(!found.is_empty(), "{flow}: {found:?}");
            assert!(
                found[0].contains("main.yml:9: `permissions: "),
                "{flow}: {}",
                found[0]
            );
            assert!(found[0].contains("one to a line"), "{flow}: {}", found[0]);
        }
        for unread in [
            "    permissions:\n      { contents: write }\n",
            "    permissions:\n      contents:\n        write\n",
            "    permissions:\n      write-all\n",
            "    permissions:\n      actions: &w write\n",
            "    permissions:\n      actions: !!str write\n",
            "    permissions:\n      actions: >-\n        write\n",
        ] {
            let found = found(unread);
            assert!(!found.is_empty(), "{unread}: {found:?}");
            assert!(
                found[0].contains("main.yml:10: `"),
                "{unread}: {}",
                found[0]
            );
            assert!(
                found[0].contains("write each permission `name: read`"),
                "{unread}: {}",
                found[0]
            );
        }
        // A job's keys at another indent, and jobs at another indent, are
        // read as well.
        let deeper = format!(
            "{head}  size:\n      permissions:\n        contents: write\n      steps:\n        - run: x\n"
        );
        let found = messages(".github/workflows/main.yml", &deeper);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].contains("`contents: write` is not allowed here"),
            "{}",
            found[0]
        );
        let jobs_deeper = format!(
            "{head}    size:\n        permissions:\n          contents: write\n        steps:\n          - run: x\n"
        );
        let found = messages(".github/workflows/main.yml", &jobs_deeper);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].contains("`contents: write` is not allowed here"),
            "{}",
            found[0]
        );
        // A job written on its name's line.
        let one_line = format!(
            "{head}  size: {{ runs-on: ubuntu-latest, permissions: {{ contents: write }}, steps: [ {{ run: x }} ] }}\n"
        );
        let found = messages(".github/workflows/main.yml", &one_line);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("main.yml:8: `size: { "), "{}", found[0]);
        assert!(
            found[0].contains("write each job in block style"),
            "{}",
            found[0]
        );
    }

    #[test]
    fn a_workflow_states_its_permissions() {
        let found = messages(".github/workflows/nightly.yml", "name: nightly\njobs: {}\n");

        assert_eq!(found.len(), 1);
        assert!(found[0].contains("states its token permissions"));
    }

    #[test]
    fn comments_are_not_checked() {
        let text = workflow("      # uses: actions/checkout@v7 would be wrong; secrets.X too\n");

        assert_eq!(
            messages(".github/workflows/ci.yml", &text),
            Vec::<String>::new()
        );
    }

    /// A workflow dispatched by hand that reads the `scratch` input, with
    /// `extra` added to its one job's run step, and `on` as its trigger.
    fn scratch_workflow(on: &str, extra: &str) -> String {
        format!(
            "name: try\non:\n{on}permissions:\n  contents: read\njobs:\n  test:\n    permissions:\n      contents: read\n      actions: read\n    steps:\n      - name: Run\n        env:\n          TRY_SCRATCH: ${{{{ inputs.scratch }}}}\n          GH_TOKEN: ${{{{ (startsWith(inputs.command, 'size') || inputs.command == 'final' && matrix.runner.part == 'size') && github.token || '' }}}}\n{extra}        run: cargo xtask try\n"
        )
    }

    const DISPATCH: &str =
        "  workflow_dispatch:\n    inputs:\n      scratch:\n        default: \"\"\n";

    fn scratch_refusals(text: &str) -> Vec<String> {
        messages(".github/workflows/try.yml", text)
            .into_iter()
            .filter(|message| message.contains("reads the `scratch` input"))
            .collect()
    }

    #[test]
    fn a_workflow_that_reads_a_scratch_test_is_dispatched_by_hand_and_holds_no_more() {
        // As it is, and as `try.yml` is.
        assert_eq!(
            messages(".github/workflows/try.yml", &scratch_workflow(DISPATCH, "")),
            Vec::<String>::new()
        );
        assert_eq!(
            scratch_refusals(include_str!("../../../.github/workflows/try.yml")),
            Vec::<String>::new()
        );
        // Any trigger but a dispatch, a call from another workflow included.
        for trigger in [
            "  pull_request:\n",
            "  pull_request_target:\n",
            "  workflow_call:\n",
        ] {
            let found = scratch_refusals(&scratch_workflow(&format!("{DISPATCH}{trigger}"), ""));
            assert_eq!(found.len(), 1, "{trigger}: {found:?}");
            assert!(found[0].contains("`workflow_dispatch` alone"), "{found:?}");
        }
        // A secret, in any form, and in a quoted value whose `#` is no
        // comment.
        for line in [
            "          KEY: ${{ secrets.PROVIDER_KEY }}\n",
            "          KEY: ${{ toJSON(secrets) }}\n",
            "          KEY: ${{ secrets['K'] }}\n",
            "          KEY: ${{ SECRETS.K }}\n",
            "          KEY: \"x #${{ secrets.K }}\"\n",
        ] {
            let found = scratch_refusals(&scratch_workflow(DISPATCH, line));
            assert!(
                found.iter().any(|each| each.contains("reads no secret")),
                "{line}: {found:?}"
            );
        }
        // The token given in any other expression, or the context whole.
        for line in [
            "          OTHER: github.token\n",
            "          OTHER: ${{ github.token }}\n",
            "          OTHER: ${{ startsWith(inputs.command, 'perf') && github.token || '' }}\n",
            "          OTHER: ${{ startsWith(inputs.command, 'size') && '' }}${{ github.token }}\n",
            "          OTHER: ${{ !startsWith(inputs.command, 'size') && github.token || '' }}\n",
            "          OTHER: ${{ startsWith(inputs.command, 'size') || github.token }}\n",
            "          OTHER: ${{ github['token'] }}\n",
            "          OTHER: ${{ GITHUB.TOKEN }}\n",
            "          OTHER: ${{ toJSON(github) }}\n",
            "          OTHER: ${{ github[format('{0}ken', 'to')] }}\n",
            "          OTHER: ${{ toJSON(env) }}\n",
            "          OTHER: ${{ toJSON(steps) }}\n",
            "          OTHER: ${{ github\n",
        ] {
            let found = scratch_refusals(&scratch_workflow(DISPATCH, line));
            assert!(!found.is_empty(), "{line}: {found:?}");
        }
        // The input read in another form still holds the workflow to this.
        for reading in [
            "${{ inputs.SCRATCH }}",
            "${{ inputs[ 'scratch' ] }}",
            "${{ toJSON(inputs) }}",
            "${{ github.event.inputs.scratch }}",
            "${{ inputs[format('scr{0}', 'atch')] }}",
            "${{ toJSON(github.event) }}",
            "${{ join(github.event.inputs, '') }}",
            "${{ toJSON(github) }}",
        ] {
            let text =
                scratch_workflow("  pull_request:\n", "").replace("${{ inputs.scratch }}", reading);
            let found = scratch_refusals(&text);
            assert!(
                found
                    .iter()
                    .any(|each| each.contains("`workflow_dispatch` alone")),
                "{reading}: {found:?}"
            );
        }
        // A declared input is held to this though nothing reads it in a form
        // the rule knows.
        let declared = scratch_workflow(&format!("{DISPATCH}  pull_request:\n"), "")
            .replace("${{ inputs.scratch }}", "\"\"");
        assert_eq!(scratch_refusals(&declared).len(), 1, "{declared}");
        // `on:` on one line: a dispatch alone, or with another trigger.
        let alone = scratch_workflow("", "").replace("on:\n", "on: workflow_dispatch\n");
        assert_eq!(scratch_refusals(&alone), Vec::<String>::new());
        let both =
            scratch_workflow("", "").replace("on:\n", "on: [workflow_dispatch, pull_request]\n");
        assert_eq!(scratch_refusals(&both).len(), 1, "{both}");
        // Round 2: what YAML reads before GitHub does, a called workflow,
        // a filter, a checkout that keeps the token.
        for (what, text) in [
            (
                "an escape hides a secret",
                scratch_workflow(DISPATCH, "          KEY: \"${{ secr\\x65ts.K }}\"\n"),
            ),
            (
                "an escape hides the token",
                scratch_workflow(DISPATCH, "          T: \"${{ github.tok\\x65n }}\"\n"),
            ),
            (
                "an escape hides the reading",
                scratch_workflow("  pull_request:\n", "")
                    .replace("${{ inputs.scratch }}", "\"${{ inputs.scr\\x61tch }}\""),
            ),
            (
                "secrets: inherit",
                format!(
                    "{}  call:\n    uses: ./.github/workflows/other.yml\n    with:\n      code: x\n",
                    scratch_workflow(DISPATCH, "")
                ),
            ),
            (
                "a filter reads the input",
                scratch_workflow(
                    "  workflow_dispatch:\n    inputs:\n      other:\n        default: \"\"\n  workflow_call:\n",
                    "",
                )
                .replace("${{ inputs.scratch }}", "${{ join(inputs.*, '') }}"),
            ),
            (
                "a declared input with a comment",
                scratch_workflow(
                    "  workflow_dispatch:\n    inputs:\n      \"scratch\": # the file\n        default: \"\"\n  workflow_call:\n",
                    "",
                )
                .replace("${{ inputs.scratch }}", "\"\""),
            ),
            (
                "the inputs whole",
                scratch_workflow("  pull_request:\n", "")
                    .replace("${{ inputs.scratch }}", "${{ join(inputs, '') }}"),
            ),
            (
                "a filter of github",
                scratch_workflow(DISPATCH, "          T: ${{ join(github.*, ',') }}\n"),
            ),
            (
                "a filter of a step's outputs",
                scratch_workflow(DISPATCH, "          T: ${{ join(steps.a.outputs.*, ',') }}\n"),
            ),
            (
                "a context handed over as JSON",
                scratch_workflow(DISPATCH, "          T: ${{ toJSON(job) }}\n"),
            ),
            (
                "github whole",
                scratch_workflow(DISPATCH, "          T: ${{ format('{0}', github) }}\n"),
            ),
            (
                "a checkout that keeps the token",
                scratch_workflow(DISPATCH, "").replace(
                    "    steps:\n",
                    "    steps:\n      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7\n",
                ),
            ),
            (
                "a checkout that keeps it, `with:` of another key",
                scratch_workflow(DISPATCH, "").replace(
                    "    steps:\n",
                    "    steps:\n      - name: Check out\n        uses: \"actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1\"\n        with:\n          fetch-depth: 0\n      - run: |\n          persist-credentials: false\n",
                ),
            ),
        ] {
            assert!(!scratch_refusals(&text).is_empty(), "{what}: {text}");
        }
        let inherit = format!(
            "{}  call:\n    secrets: inherit\n",
            scratch_workflow(DISPATCH, "")
        );
        assert!(
            scratch_refusals(&inherit)
                .iter()
                .any(|each| each.contains("`secrets: inherit`")),
            "{inherit}"
        );
        // A checkout that keeps no token, before or after `uses:`, passes.
        for step in [
            "      - uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7\n        with:\n          persist-credentials: false\n",
            "      - name: Check out\n        with:\n          persist-credentials: false\n        uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1\n",
        ] {
            let text = scratch_workflow(DISPATCH, "")
                .replace("    steps:\n", &format!("    steps:\n{step}"));
            assert_eq!(scratch_refusals(&text), Vec::<String>::new(), "{text}");
        }
        // A comment is no code, outside a script; inside one GitHub reads
        // it, and so does the rule.
        let commented = scratch_workflow(DISPATCH, "").replace(
            "permissions:\n  contents",
            "# This workflow reads no secrets., nor ${{ github.token }}.\npermissions:\n  contents",
        );
        assert_eq!(scratch_refusals(&commented), Vec::<String>::new());
        let scripted = scratch_workflow(DISPATCH, "").replace(
            "        run: cargo xtask try\n",
            "        run: |\n          # ${{ secrets.K }}\n          printf \"a\\x41\"\n",
        );
        let found = scratch_refusals(&scripted);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("reads no secret"), "{found:?}");
        // The other workflows, which use `toJSON(needs)`, secrets, and
        // quotes and backslashes in plain and single-quoted scripts, read
        // no scratch input.
        for (name, text) in [
            ("ci", include_str!("../../../.github/workflows/ci.yml")),
            ("main", include_str!("../../../.github/workflows/main.yml")),
            (
                "nightly",
                include_str!("../../../.github/workflows/nightly.yml"),
            ),
        ] {
            assert!(!super::reads_scratch(text), "{name}");
        }
        assert!(!super::escapes_in_double_quotes(
            "        run: '& \"$env:RUNNER_TEMP\\x\"'"
        ));
        assert!(super::escapes_in_double_quotes("  T: \"\\x41\""));
        assert!(super::escapes_in_double_quotes("  - \"k\\x41\": v"));
        assert!(super::escapes_in_double_quotes("  T: {a: \"\\x41\"}"));
        // A field read by its name is no context handed over whole.
        assert!(!super::whole_context("github.event.number", "github"));
        assert!(!super::whole_context("steps.a.outputs.b", "steps"));
        assert!(!super::whole_context("env.github_x", "github"));
        assert!(!super::whole_context("matrix.env", "env"));
        assert!(super::whole_context("join(github.*,',')", "github"));
        assert!(super::whole_context("tojson(env)", "env"));
        // A permission that writes, even the report job's; a value `write`
        // that is no permission is not one.
        let found = scratch_refusals(
            &scratch_workflow(DISPATCH, "")
                .replace("      actions: read\n", "      actions: write\n"),
        );
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("no permission that writes"), "{found:?}");
        let report = format!(
            "{}  report:\n    permissions:\n      issues: write\n    steps:\n      - run: gh issue create\n",
            scratch_workflow(DISPATCH, "")
        );
        let found = scratch_refusals(&report);
        assert_eq!(found.len(), 1, "{found:?}");
        let described = scratch_workflow(DISPATCH, "          MODE: write\n");
        assert_eq!(scratch_refusals(&described), Vec::<String>::new());
        // A workflow that does not read the input is not held to this, and
        // a comment that names it is no reading.
        let other = scratch_workflow("  pull_request:\n", "")
            .replace("${{ inputs.scratch }}", "\"\" # not inputs.scratch");
        assert_eq!(scratch_refusals(&other), Vec::<String>::new());
    }
}
