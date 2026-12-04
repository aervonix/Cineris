//! The review of a self-written extension in the application (step 29,
//! `docs/steps/29/parts/dialog.md`): what the program gives the dialog to
//! show, worked out from the request's files alone, and the person's yes
//! signed with the key their password makes (`cineris_tui::app::Reviews`).
//!
//! - **Nothing the request words is drawn as it is.** The manifest is read
//!   from its files and put in the approval's words, the flags are the
//!   broad capabilities' rules, the hooks' sees are the harness's, and the
//!   authors' descriptions are quoted and escaped as theirs
//!   (`cineris_core::ext::review`, the core's and `cineris ext add`'s own
//!   functions).
//! - **One check of what is signed** ([`pins_exactly`]): the files hash to
//!   the request's hash, and the proposal pins exactly that extension at
//!   that hash, with the registration's hash rebuilt from what the review
//!   shows it registered. [`Reviews::shown`] refuses a review that fails it,
//!   and [`Reviews::sign`] checks it again on what it signs, the proposal
//!   the core made for a review put while the approvals were locked among
//!   them.
//! - **Every character that would act unseen is an escape** in every line
//!   of a file or a diff, with a count per file ([`file_lines`]).
//! - **The password and the key never leave [`Reviews::sign`]'s call.**

use std::collections::{BTreeMap, BTreeSet};

use cineris_base::{Password, in_code, visible, visible_counted};
use cineris_core::Core;
use cineris_core::ext::review::{ReviewRead, authors_words, hook_sees};
use cineris_protocol::methods::{
    ApprovalProposal, ExtensionReviewRequest, ReviewFile, ReviewThere, TrustResourceKind,
};
use cineris_tui::app::approvals::Refused;
use cineris_tui::app::reviews::{Reviews, ShownKind, ShownReview, ShownSection};

/// How many unchanged lines a diff shows around each change.
const CONTEXT: usize = 3;

/// The columns a tab of a file is drawn to: a tab is no escape, since it
/// starts no line and hides nothing, and is drawn as spaces to the next of
/// these.
const TAB_STOP: usize = 4;

/// What a review put while the approvals were locked says first: there is
/// no diff, since what the approvals approve could not be counted.
pub(crate) const LOCKED: &str = "Your approvals were locked when this was proposed, so the \
     version they approve is not known here: every file is shown whole.";

/// What a review says of the tests, above them.
pub(crate) const SIMULATED: &str = "The tests ran with the host's functions simulated: they \
     show what the script asked for in those cases, not what it will do.";

/// The application's reviews: the core of this process, whose functions
/// word an extension, and which proposes the pins for a review put while
/// the approvals were locked.
pub(crate) struct CoreReviews {
    pub(crate) core: Core,
    /// Whether the password may be asked now: `crate::approvals::may_ask`,
    /// or a test's answer.
    pub(crate) may_ask: crate::approvals::MayAsk,
}

impl Reviews for CoreReviews {
    fn shown(&self, request: &ExtensionReviewRequest) -> Result<ShownReview, String> {
        let read = checked(&self.core, request)?;
        Ok(shown(request, &read))
    }

    fn sign(
        &self,
        password: &Password,
        request: &ExtensionReviewRequest,
        set_up: bool,
    ) -> Result<String, Refused> {
        sign_with(&self.core, self.may_ask, password, request, set_up, || {
            self.core.propose_review(&request.session_id, &request.hash)
        })
    }
}

/// [`Reviews::sign`], with the proposal for a review that carries none
/// from `propose`, called once the approvals are open.
pub(crate) fn sign_with(
    core: &Core,
    may_ask: crate::approvals::MayAsk,
    password: &Password,
    request: &ExtensionReviewRequest,
    set_up: bool,
    propose: impl FnOnce() -> Result<ApprovalProposal, String>,
) -> Result<String, Refused> {
    may_ask().map_err(Refused::Failed)?;
    let read = checked(core, request).map_err(Refused::Failed)?;
    let key = if set_up {
        core.set_up_approvals(password.expose_bytes())
    } else {
        core.person_key(password.expose_bytes())
    }
    .map_err(crate::interactive::refused)?;
    core.open_approvals(&key)
        .map_err(crate::interactive::refused)?;
    let proposal = match &request.proposal {
        Some(proposal) => proposal.clone(),
        None => propose().map_err(|why| {
            Refused::Failed(format!("nothing could be proposed for you to sign: {why}"))
        })?,
    };
    // What the core proposed is checked as the request's is: exactly the
    // files shown, and what they registered.
    pins_exactly(request, &read, &proposal).map_err(Refused::Failed)?;
    let statement = cineris_core::signed::statement_of(&proposal)
        .map_err(|why| Refused::Failed(format!("what the review proposes does not read: {why}")))?;
    Ok(key.sign(&statement).to_string())
}

/// `request` worked out by the core's functions, and checked: its files
/// hash to its hash, and the proposal it carries, if any, pins exactly
/// them ([`pins_exactly`]).
fn checked(core: &Core, request: &ExtensionReviewRequest) -> Result<ReviewRead, String> {
    let read = core
        .review_read(request)
        .map_err(|why| format!("the proposal does not read: {why}"))?;
    if let Some(proposal) = &request.proposal {
        pins_exactly(request, &read, proposal)?;
    } else if read.hash != request.hash {
        return Err(hash_differs(&read));
    }
    Ok(read)
}

fn hash_differs(read: &ReviewRead) -> String {
    format!(
        "its files hash to {}, not to the hash the review names, so what would be approved is \
         not what is shown",
        short(&read.hash)
    )
}

/// The one check of what a yes signs, made by [`Reviews::shown`] and again
/// by [`Reviews::sign`] on the proposal it signs: the files shown hash to
/// the request's hash, and `proposal` is the user's pins with exactly one
/// pin of the extension, at that hash, carrying the registration's hash
/// rebuilt from what the review shows it registered (`read`).
///
/// # Errors
///
/// What differs, as a sentence.
pub(crate) fn pins_exactly(
    request: &ExtensionReviewRequest,
    read: &ReviewRead,
    proposal: &ApprovalProposal,
) -> Result<(), String> {
    if read.hash != request.hash {
        return Err(hash_differs(read));
    }
    let ApprovalProposal::UserPins { pins, .. } = proposal else {
        return Err("what the review proposes is not a change of your own pins".to_owned());
    };
    let of_it: Vec<_> = pins
        .iter()
        .filter(|pin| pin.kind == TrustResourceKind::Extension && pin.name == request.name)
        .collect();
    let [pin] = of_it.as_slice() else {
        return Err(format!(
            "what the review proposes pins `{}` {} times, not once",
            in_code(&request.name),
            of_it.len()
        ));
    };
    if pin.hash != read.hash {
        return Err(format!(
            "what the review proposes pins `{}` at {}, and the files shown hash to {}",
            in_code(&request.name),
            short(&pin.hash),
            short(&read.hash)
        ));
    }
    if pin.registration.as_deref() != Some(read.registration.as_str()) {
        return Err(format!(
            "what the review proposes pins `{}` with another registration than the one shown",
            in_code(&request.name)
        ));
    }
    Ok(())
}

/// The first twelve digits of a hash, as the pins' summaries show one.
fn short(hash: &str) -> String {
    visible(hash.get(..12).unwrap_or(hash)).into_owned()
}

/// A sentence of the harness's from one that starts in lowercase: its first
/// letter made a capital, and a full stop after it.
fn sentence(words: &str) -> String {
    let mut characters = words.chars();
    let mut out = characters
        .next()
        .map(|first| first.to_uppercase().collect::<String>())
        .unwrap_or_default();
    out.push_str(characters.as_str());
    if !out.ends_with('.') {
        out.push('.');
    }
    out
}

/// What the dialog shows of `request`, worked out as `read`.
pub(crate) fn shown(request: &ExtensionReviewRequest, read: &ReviewRead) -> ShownReview {
    let name = in_code(&request.name).into_owned();
    let flags: Vec<String> = read.flags.iter().map(|flag| sentence(flag)).collect();
    let mut sections = Vec::new();
    if request.proposal.is_none() {
        sections.push(words("The version you approved", vec![LOCKED.to_owned()]));
    }
    sections.push(words(
        "What it may do",
        read.words.lines().map(str::to_owned).collect(),
    ));
    sections.push(words("What it registered", registered(request)));
    sections.push(words(
        "What it adds to the system prompt",
        match &read.prompt {
            Some(prompt) => prompt.lines().map(str::to_owned).collect(),
            None => vec!["It adds nothing to the system prompt.".to_owned()],
        },
    ));
    sections.push(words("Its tests", tests(request)));
    if let Some(approved) = &request.approved {
        match &approved.files {
            Some(before) => sections.extend(diffs(before, &request.files, &read.main)),
            None => sections.push(words(
                "The change",
                vec![format!(
                    "The version you approved ({}) is named, and its files are not kept, so no \
                     diff can be shown: every file is shown whole.",
                    short(&approved.hash)
                )],
            )),
        }
    }
    for file in in_order(&request.files, &read.main) {
        let (lines, unseen) = file_lines(&file.text);
        sections.push(ShownSection {
            title: format!("`{}`", in_code(&file.path)),
            kind: ShownKind::File,
            lines,
            unseen,
        });
    }
    let replaces = replaces(request);
    let mut password_lines = flags.clone();
    password_lines.push(format!(
        "Approves the extension `{name}` as shown, its hash {}.",
        short(&read.hash)
    ));
    password_lines.push(replaces.clone());
    ShownReview {
        name,
        change: request.approved.is_some(),
        replaces,
        flags,
        sections,
        password_lines,
    }
}

fn words(title: &str, lines: Vec<String>) -> ShownSection {
    ShownSection {
        title: title.to_owned(),
        kind: ShownKind::Words,
        lines,
        unseen: 0,
    }
}

/// The request's files, the main module first, then by path.
fn in_order<'a>(files: &'a [ReviewFile], main: &str) -> Vec<&'a ReviewFile> {
    let mut ordered: Vec<&ReviewFile> = files.iter().collect();
    ordered.sort_by(|one, other| {
        (one.path != main, &one.path).cmp(&(other.path != main, &other.path))
    });
    ordered
}

/// What a yes replaces at the destination, and where it is written, as one
/// sentence.
fn replaces(request: &ExtensionReviewRequest) -> String {
    if request.destination.is_empty() {
        return "No folder could be worked out to write it in, so a yes writes nothing.".to_owned();
    }
    let at = format!("`{}`", in_code(&request.destination));
    let approved = request
        .approved
        .as_ref()
        .map(|approved| approved.hash.as_str());
    match &request.there {
        ReviewThere::Nothing(_) => format!("A yes writes it to {at}, where there is nothing now."),
        ReviewThere::Link(_) => {
            format!("A yes writes it to {at}, replacing the link there now, which is not followed.")
        }
        ReviewThere::File(_) => format!("A yes writes it to {at}, replacing the file there now."),
        ReviewThere::Folder(folder) if Some(folder.hash.as_str()) == approved => format!(
            "A yes writes it to {at}, replacing the version you approved, which is there now."
        ),
        ReviewThere::Folder(folder) => format!(
            "A yes writes it to {at}, replacing the folder there now ({}), which is not a \
             version you approved.",
            short(&folder.hash)
        ),
        ReviewThere::Unreadable(unreadable) => format!(
            "A yes writes it to {at}, replacing what is there now, which could not be read: {}.",
            visible(unreadable.why.trim_end_matches('.'))
        ),
        _ => format!("A yes writes it to {at}, replacing whatever is there now."),
    }
}

/// What it registered: each tool with its author's description and its
/// arguments' schema as data, each command with its arguments, each hook
/// with what it lets the extension see.
fn registered(request: &ExtensionReviewRequest) -> Vec<String> {
    let registered = &request.registered;
    let name = &request.name;
    let mut lines = Vec::new();
    for tool in &registered.tools {
        lines.push(format!(
            "The tool `{}`{}, which its author describes as: {}",
            in_code(&format!("{name}/{}", tool.name)),
            if tool.read_only {
                ", which its author says changes nothing (it decides nothing)"
            } else {
                ""
            },
            authors_words(&tool.description)
        ));
        lines.push(format!(
            "  Its arguments' schema: `{}`",
            in_code(&tool.input_schema.to_string())
        ));
    }
    for command in &registered.commands {
        let arguments = if command.arguments.is_empty() {
            String::new()
        } else {
            format!(
                ", taking {}",
                command
                    .arguments
                    .iter()
                    .map(|argument| format!("`{}`", in_code(argument)))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        lines.push(format!(
            "The command `/{}`{arguments}, which its author describes as: {}",
            in_code(&format!("{name}:{}", command.name)),
            authors_words(&command.description)
        ));
    }
    for hook in &registered.hooks {
        let on = if hook.tools.is_empty() {
            String::new()
        } else {
            format!(
                " on {}",
                hook.tools
                    .iter()
                    .map(|tool| format!("`{}`", in_code(tool)))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        let mut line = format!(
            "A hook on `{}`{on}, which sees {}",
            in_code(&hook.event),
            hook_sees(&hook.event)
        );
        if hook.observe {
            line.push_str("; it only observes, and is never waited for");
        }
        if let Some(ms) = hook.timeout_ms {
            line.push_str(&format!("; its time is {ms} ms"));
        }
        line.push('.');
        lines.push(line);
    }
    if lines.is_empty() {
        lines.push("It registered nothing.".to_owned());
    }
    lines
}

/// The tests, under [`SIMULATED`]: each with what it returned and its
/// host calls, every text of theirs shown as code.
fn tests(request: &ExtensionReviewRequest) -> Vec<String> {
    let mut lines = vec![SIMULATED.to_owned()];
    if request.tests.is_empty() {
        lines.push("The model gave no tests.".to_owned());
    }
    let code = |text: &str| format!("`{}`", in_code(text));
    for test in &request.tests {
        let mut line = format!(
            "{} {}",
            code(&test.name),
            if test.passed { "passed" } else { "failed" }
        );
        if let Some(returned) = &test.returned {
            line.push_str(&format!(", returning {}", code(returned)));
        }
        if let Some(expected) = &test.expected {
            line.push_str(&format!(", expected {}", code(expected)));
        }
        line.push('.');
        lines.push(line);
        for call in &test.calls {
            let mut line = format!("  {} with {}", code(&call.function), code(&call.arguments));
            if let Some(refused) = &call.refused {
                line.push_str(&format!(", refused: {}", code(refused)));
            }
            if let Some(result) = &call.result {
                line.push_str(&format!(", answered {}", code(result)));
            }
            if let Some(error) = &call.error {
                line.push_str(&format!(", answered the error {}", code(error)));
            }
            lines.push(line);
        }
        if let Some(left) = test.calls_left_out {
            lines.push(format!("  and {left} more calls, not kept"));
        }
    }
    lines
}

/// The lines of a file as the dialog shows them, and how many characters
/// they write as escapes: split at line feeds, a CRLF's carriage return
/// taken as part of the line's end, tabs drawn as spaces, and every other
/// character that acts unseen written as its escape and counted.
pub(crate) fn file_lines(text: &str) -> (Vec<String>, usize) {
    let mut unseen = 0;
    let lines = lines_of(text)
        .into_iter()
        .map(|line| {
            let (shown, count) = shown_line(line);
            unseen += count;
            shown
        })
        .collect();
    (lines, unseen)
}

/// One line of a file: tabs drawn as spaces, then made visible, counted.
fn shown_line(line: &str) -> (String, usize) {
    let mut expanded = String::with_capacity(line.len());
    let mut column = 0;
    for character in line.chars() {
        if character == '\t' {
            let to = TAB_STOP - column % TAB_STOP;
            expanded.extend(std::iter::repeat_n(' ', to));
            column += to;
        } else {
            expanded.push(character);
            column += 1;
        }
    }
    let (shown, count) = visible_counted(&expanded, &[]);
    (shown.into_owned(), count)
}

/// A text's lines: split at line feeds, without the carriage return of a
/// CRLF ending, a final line break ending the last line.
fn lines_of(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    text.strip_suffix('\n')
        .unwrap_or(text)
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect()
}

/// For a change: each file's unified diff against the approved version, in
/// the files' order, a file added or taken away diffed against nothing.
fn diffs(before: &[ReviewFile], after: &[ReviewFile], main: &str) -> Vec<ShownSection> {
    let old: BTreeMap<&str, &str> = before
        .iter()
        .map(|file| (file.path.as_str(), file.text.as_str()))
        .collect();
    let new: BTreeMap<&str, &str> = after
        .iter()
        .map(|file| (file.path.as_str(), file.text.as_str()))
        .collect();
    let mut paths: Vec<&str> = old
        .keys()
        .chain(new.keys())
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    paths.sort_by_key(|path| (*path != main, *path));
    let mut sections = Vec::new();
    for path in paths {
        let (was, is) = (old.get(path).copied(), new.get(path).copied());
        if was == is {
            continue;
        }
        let what = match (was, is) {
            (None, _) => "added",
            (_, None) => "taken away",
            _ => "changed",
        };
        let (lines, unseen) = diff_lines(was.unwrap_or(""), is.unwrap_or(""));
        sections.push(ShownSection {
            title: format!("`{}`, {what}", in_code(path)),
            kind: ShownKind::Diff,
            lines,
            unseen,
        });
    }
    sections
}

/// The unified diff of `old` against `new`, its lines escaped and counted
/// as a file's: each `@@ -a,b +c,d @@`, then its lines, each after a `-`,
/// a `+` or a space.
pub(crate) fn diff_lines(old: &str, new: &str) -> (Vec<String>, usize) {
    use similar::{Algorithm, DiffTag, capture_diff_slices, group_diff_ops};
    let old_lines = lines_of(old);
    let new_lines = lines_of(new);
    let ops = capture_diff_slices(Algorithm::Myers, &old_lines, &new_lines);
    let mut lines = Vec::new();
    let mut unseen = 0;
    for hunk in group_diff_ops(ops, CONTEXT) {
        let (Some(first), Some(last)) = (hunk.first(), hunk.last()) else {
            continue;
        };
        let (old_start, new_start) = (first.old_range().start, first.new_range().start);
        let (old_len, new_len) = (
            last.old_range().end - old_start,
            last.new_range().end - new_start,
        );
        let at = |start: usize, len: usize| if len == 0 { start } else { start + 1 };
        lines.push(format!(
            "@@ -{},{old_len} +{},{new_len} @@",
            at(old_start, old_len),
            at(new_start, new_len)
        ));
        for op in &hunk {
            let (tag, old_range, new_range) = op.as_tag_tuple();
            let mut push = |mark: char, line: &str| {
                let (shown, count) = shown_line(line);
                unseen += count;
                lines.push(format!("{mark}{shown}"));
            };
            match tag {
                DiffTag::Equal => old_lines[old_range].iter().for_each(|line| push(' ', line)),
                DiffTag::Delete => old_lines[old_range].iter().for_each(|line| push('-', line)),
                DiffTag::Insert => new_lines[new_range].iter().for_each(|line| push('+', line)),
                DiffTag::Replace => {
                    old_lines[old_range].iter().for_each(|line| push('-', line));
                    new_lines[new_range].iter().for_each(|line| push('+', line));
                }
            }
        }
    }
    (lines, unseen)
}

#[cfg(test)]
mod tests;
