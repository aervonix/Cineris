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
//! - **One check of what is signed** ([`pins_exactly`], [`same_as_now`]):
//!   the files hash to the request's hash, the proposal pins exactly that
//!   extension at that hash, with the registration's hash rebuilt from what
//!   the review shows it registered, and it is exactly what the person's
//!   pins' store proposes now for that one approval, worked out afresh with
//!   their open key ([`Core::pins_now`]): no other pin, held list or
//!   revision than the store's. What else it changes (pins carried as
//!   held) is shown in the store's words, and a version diffed against is
//!   the one the pins approve. [`Reviews::shown`] refuses a review that
//!   fails it, and [`Reviews::sign`] checks it again on what it signs, the
//!   proposal the core made for a review put while the approvals were
//!   locked among them.
//! - **What was not shown is not signed.** A review put while the
//!   approvals were locked could not show what else a yes changes. When
//!   the password opens them and the approval would change more than this
//!   one pin, nothing is signed: the core puts the review again with what
//!   it changes (`Core::review_again`), and the person types their password
//!   once more. Neither the key nor the password is kept between the two.
//! - **Every character that would act unseen is an escape** in every line
//!   of a file or a diff, with a count per file ([`file_lines`]).
//! - **The password and the key never leave [`Reviews::sign`]'s call.**

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

use cineris_base::{Password, in_code, visible, visible_counted};
use cineris_core::Core;
use cineris_core::ext::review::{PinsNow, ReviewRead, authors_words, hook_sees};
use cineris_protocol::methods::{
    ApprovalProposal, ExtensionReviewRequest, ReviewFile, ReviewThere, TrustResourceKind,
};
use cineris_tui::app::approvals::Refused;
use cineris_tui::app::reviews::{Reviews, ShownKind, ShownReview, ShownSection};

/// How many unchanged lines a diff shows around each change.
const CONTEXT: usize = 3;

/// The columns a tab of a line's indentation is drawn to: there it is no
/// escape, since it only indents, and is drawn as spaces to the next of
/// these. Any other tab is its escape.
const TAB_STOP: usize = 4;

/// What a review put while the approvals were locked says first: there is
/// no diff, since what the approvals approve could not be counted.
pub(crate) const LOCKED: &str = "Your approvals were locked when this was proposed, so the \
     version they approve is not known here: every file is shown whole.";

/// What a review says under [`LOCKED`] while the approvals are still
/// locked as it is shown: what else a yes changes is not known either.
pub(crate) const LOCKED_ALSO: &str = "What else a yes would change in your approvals is not \
     known either. If it would change anything besides this approval, nothing is signed: the \
     review is put to you again with what it changes, and you are asked for your password once \
     more.";

/// The heading of what a yes changes in the person's approvals, in the
/// store's words.
pub(crate) const CHANGES: &str = "What a yes changes in your approvals";

/// What a review says of the tests, above them.
pub(crate) const SIMULATED: &str = "The tests ran with the host's functions simulated: they \
     show what the script asked for in those cases, not what it will do.";

/// What a review of files changed outside a proposal says in place of the
/// tests: it has none.
pub(crate) const HAND_EDIT_UNTESTED: &str = "These files come with no tests: their script was \
     parsed and evaluated once, in a process of its own, to read what it registers, and nothing \
     else of it ran.";

/// The application's reviews: the core of this process, whose functions
/// word an extension, and which proposes the pins for a review put while
/// the approvals were locked.
pub(crate) struct CoreReviews {
    pub(crate) core: Core,
    /// Whether the password may be asked now: `crate::approvals::may_ask`,
    /// or a test's answer.
    pub(crate) may_ask: crate::approvals::MayAsk,
    /// What each review shown was shown to change in the approvals (the
    /// store's lines), by session and hash: a review put while the
    /// approvals were locked is signed only over what it showed.
    pub(crate) changes_shown: Mutex<HashMap<(String, String), Vec<String>>>,
}

impl CoreReviews {
    /// The reviews of `core`, asking the password when `may_ask` lets it.
    pub(crate) fn new(core: Core, may_ask: crate::approvals::MayAsk) -> Self {
        Self {
            core,
            may_ask,
            changes_shown: Mutex::default(),
        }
    }

    fn shown_key(request: &ExtensionReviewRequest) -> (String, String) {
        (request.session_id.as_str().to_owned(), request.hash.clone())
    }
}

impl Reviews for CoreReviews {
    fn shown(&self, request: &ExtensionReviewRequest) -> Result<ShownReview, String> {
        let checked = checked(&self.core, request)?;
        let key = Self::shown_key(request);
        let mut shown_changes = self
            .changes_shown
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match &checked.now {
            Some(now) => shown_changes.insert(key, now.changes.clone()),
            None => shown_changes.remove(&key),
        };
        Ok(shown(request, &checked))
    }

    fn sign(
        &self,
        password: &Password,
        request: &ExtensionReviewRequest,
        set_up: bool,
    ) -> Result<String, Refused> {
        let shown_changes = self
            .changes_shown
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&Self::shown_key(request))
            .cloned();
        sign_with(
            &self.core,
            self.may_ask,
            password,
            request,
            set_up,
            Signing {
                shown_changes,
                propose: &|| self.core.propose_review(&request.session_id, &request.hash),
                again: &|| self.core.review_again(&request.session_id, &request.hash),
            },
        )
    }
}

/// What [`sign_with`] is given besides the password, for a review put while
/// the approvals were locked.
pub(crate) struct Signing<'a> {
    /// What the review was shown to change in the approvals, if it was
    /// shown that (the approvals were open as it was shown).
    pub(crate) shown_changes: Option<Vec<String>>,
    /// Has the core propose the pins, once the approvals are open.
    pub(crate) propose: &'a dyn Fn() -> Result<ApprovalProposal, String>,
    /// Has the core put the review again at its answer: whether it waits.
    pub(crate) again: &'a dyn Fn() -> bool,
}

/// [`Reviews::sign`], with the proposal for a review that carries none
/// from `signing.propose`, called once the approvals are open. The key is
/// made from `password` here and dropped on return: nothing of it is kept
/// for a review put again.
pub(crate) fn sign_with(
    core: &Core,
    may_ask: crate::approvals::MayAsk,
    password: &Password,
    request: &ExtensionReviewRequest,
    set_up: bool,
    signing: Signing<'_>,
) -> Result<String, Refused> {
    may_ask().map_err(Refused::Failed)?;
    let read = checked_against(core, request, false)
        .map_err(Refused::Failed)?
        .read;
    let key = if set_up {
        core.set_up_approvals(password.expose_bytes())
    } else {
        core.person_key(password.expose_bytes())
    }
    .map_err(crate::interactive::refused)?;
    core.open_approvals(&key)
        .map_err(crate::interactive::refused)?;
    // What the store proposes now, with the key just opened: what is signed
    // must be exactly that.
    let now = core
        .pins_now(request, &read)
        .map_err(Refused::Failed)?
        .ok_or_else(|| Refused::Failed("your approvals did not open".to_owned()))?;
    let proposal = match &request.proposal {
        Some(proposal) => {
            // The pins moved since the review was shown (another session
            // of the person's approved something): it is put again, as it
            // stands now.
            if let Err(why) = held_to_now(request, proposal, &now) {
                return Err(Refused::Failed(moved(&why, (signing.again)())));
            }
            proposal.clone()
        }
        None => {
            // Put while the approvals were locked, it showed no diff: a
            // change of a version they approve is put again, with its diff.
            if let Some(approved) = &now.approved {
                return Err(Refused::Failed(a_change(approved, (signing.again)())));
            }
            // What else the approval changes was shown only if they were
            // open as it was shown.
            if !now.also().is_empty() && signing.shown_changes.as_ref() != Some(&now.changes) {
                return Err(Refused::Failed(not_shown(&now, (signing.again)())));
            }
            (signing.propose)().map_err(|why| {
                Refused::Failed(format!("nothing could be proposed for you to sign: {why}"))
            })?
        }
    };
    // What the core proposed is checked as the request's is: exactly the
    // files shown, and what they registered, and what the store proposes.
    pins_exactly(request, &read, &proposal).map_err(Refused::Failed)?;
    if let Err(why) = same_as_now(&proposal, &now) {
        return Err(Refused::Failed(moved(&why, (signing.again)())));
    }
    let statement = cineris_core::signed::statement_of(&proposal)
        .map_err(|why| Refused::Failed(format!("what the review proposes does not read: {why}")))?;
    Ok(key.sign(&statement).to_string())
}

/// What a refusal that puts the review again ends with, or, where it no
/// longer waits (`again` false), that nothing was signed.
fn then_again(again: bool, with: &str) -> String {
    if again {
        format!(
            "It is put to you again, {with}, and you will be asked for your password once more."
        )
    } else {
        "It is no longer waiting, so nothing was signed or written.".to_owned()
    }
}

/// Why a yes signs nothing when the person's pins moved since the review
/// was shown (`why`), and whether it is put again.
fn moved(why: &str, again: bool) -> String {
    format!(
        "your approvals changed since the review was shown ({why}). {}",
        then_again(again, "as they stand now")
    )
}

/// Why a yes to a review put while the approvals were locked signs nothing
/// when it is a change of the version they approve (`approved`), which it
/// showed no diff of; and whether it is put again.
fn a_change(approved: &str, again: bool) -> String {
    format!(
        "it is a change of the version {} you approved, and your approvals were locked when it \
         was proposed, so the review could not show its diff. {}",
        short(approved),
        then_again(again, "with its diff")
    )
}

/// Why a yes to a review put while the approvals were locked signs
/// nothing: the approval would also change `now.also()`, which it did not
/// show; and whether it is put again (`again`).
fn not_shown(now: &PinsNow, again: bool) -> String {
    let also = now
        .also()
        .iter()
        .map(|line| line.trim_end_matches('.'))
        .collect::<Vec<_>>()
        .join("; ");
    let then = if again {
        "It is put to you again, with what it changes, and you will be asked for your password \
         once more."
    } else {
        "It is no longer waiting, so nothing was signed or written."
    };
    format!(
        "your approvals were locked when it was proposed, so the review could not show that \
         approving it also changes this: {also}. {then}"
    )
}

/// A review worked out and checked ([`checked`]): what its files are, and
/// what the person's pins say of it now, while their approvals are open.
pub(crate) struct Checked {
    pub(crate) read: ReviewRead,
    pub(crate) now: Option<PinsNow>,
}

/// `request` worked out by the core's functions, and checked: its files
/// hash to its hash, and the proposal it carries, if any, pins exactly
/// them ([`pins_exactly`]) and is what the store proposes now
/// ([`same_as_now`]), and the version it is diffed against is the one the
/// pins approve. A proposal can be checked only with the approvals open,
/// as the core that put it had them.
fn checked(core: &Core, request: &ExtensionReviewRequest) -> Result<Checked, String> {
    checked_against(core, request, true)
}

/// [`checked`], held to the pins now ([`held_to_now`]) only where
/// `against_now` says: `sign` holds it to them once the key is open, and
/// has a review whose pins moved since it was shown put again.
fn checked_against(
    core: &Core,
    request: &ExtensionReviewRequest,
    against_now: bool,
) -> Result<Checked, String> {
    let read = core
        .review_read(request)
        .map_err(|why| format!("the proposal does not read: {why}"))?;
    if read.hash != request.hash {
        return Err(hash_differs(&read));
    }
    if let Some(proposal) = &request.proposal {
        pins_exactly(request, &read, proposal)?;
    }
    let now = core.pins_now(request, &read)?;
    match (&now, &request.proposal) {
        (Some(now), Some(proposal)) => {
            if against_now {
                held_to_now(request, proposal, now)?;
            }
        }
        (None, Some(_)) => {
            return Err(
                "it carries a proposal, and your approvals are locked here, so what it \
                        would sign cannot be checked"
                    .to_owned(),
            );
        }
        (_, None) if request.approved.is_some() => {
            return Err(
                "it was put while your approvals were locked, and names a version they \
                        approve, which could not be known then"
                    .to_owned(),
            );
        }
        (_, None) => {}
    }
    Ok(Checked { read, now })
}

/// Holds a review that carries `proposal` to the pins now: the proposal is
/// what the store proposes ([`same_as_now`]), and the version it is diffed
/// against is the one the pins approve.
///
/// # Errors
///
/// What differs, as a sentence.
fn held_to_now(
    request: &ExtensionReviewRequest,
    proposal: &ApprovalProposal,
    now: &PinsNow,
) -> Result<(), String> {
    same_as_now(proposal, now)?;
    let named = request.approved.as_ref().map(|approved| &approved.hash);
    if named != now.approved.as_ref() {
        return Err(match named {
            Some(named) => format!(
                "it is shown as a change of the version {}, and your pins approve {}",
                short(named),
                now.approved
                    .as_deref()
                    .map_or_else(|| "none of it".to_owned(), short)
            ),
            None => "it is shown as new, and your pins approve a version of it".to_owned(),
        });
    }
    Ok(())
}

/// Holds `proposal` to what the person's pins' store proposes now for the
/// one approval (`now`): every pin, the held list and the revision, so that
/// a yes signs no change the review does not show.
///
/// # Errors
///
/// What differs, as a sentence.
pub(crate) fn same_as_now(proposal: &ApprovalProposal, now: &PinsNow) -> Result<(), String> {
    if *proposal == now.proposal {
        return Ok(());
    }
    Err(
        "what the review proposes is not what your pins' store proposes for this approval now, \
         so a yes would sign changes that are not shown"
            .to_owned(),
    )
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

/// What the dialog shows of `request`, worked out and checked as
/// `checked`.
pub(crate) fn shown(request: &ExtensionReviewRequest, checked: &Checked) -> ShownReview {
    let read = &checked.read;
    let now = checked.now.as_ref();
    let name = in_code(&request.name).into_owned();
    let flags: Vec<String> = read.flags.iter().map(|flag| sentence(flag)).collect();
    // The version the pins approve of the name, where it is known: from
    // the request's proposal, checked against the pins, or the pins now.
    let approved: Option<Option<&str>> = if request.proposal.is_some() {
        Some(
            request
                .approved
                .as_ref()
                .map(|approved| approved.hash.as_str()),
        )
    } else {
        now.map(|now| now.approved.as_deref())
    };
    let mut sections = Vec::new();
    if request.proposal.is_none() {
        let mut lines = vec![LOCKED.to_owned()];
        match now {
            None => lines.push(LOCKED_ALSO.to_owned()),
            Some(PinsNow {
                approved: Some(hash),
                ..
            }) => lines.push(format!(
                "Your approvals are open now: they approve the version {} of it, which a yes \
                 replaces.",
                short(hash)
            )),
            Some(_) => {
                lines.push("Your approvals are open now: they approve no version of it.".to_owned())
            }
        }
        sections.push(words("The version you approved", lines));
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
    if let Some(now) = now {
        sections.push(words(
            CHANGES,
            now.lines().iter().map(|line| sentence(line)).collect(),
        ));
    }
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
    let replaces = replaces(request, approved);
    let mut password_lines = flags.clone();
    password_lines.push(format!(
        "Approves the extension `{name}` as shown, its hash {}.",
        short(&read.hash)
    ));
    if let Some(now) = now {
        password_lines.extend(now.also().iter().map(|line| sentence(line)));
    }
    password_lines.push(replaces.clone());
    ShownReview {
        name,
        change: approved.is_some_and(|approved| approved.is_some()),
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
pub(crate) fn in_order<'a>(files: &'a [ReviewFile], main: &str) -> Vec<&'a ReviewFile> {
    main_first(files.iter().map(|file| file.path.as_str()).collect(), main)
        .into_iter()
        .filter_map(|path| file_at(files, path))
        .collect()
}

/// `paths` sorted, each once, with `main` first where it is among them:
/// with the plain sort of `&str`, which the binary has already, rather than
/// a sort of its own for each order (each instantiates the whole sort).
fn main_first<'a>(mut paths: Vec<&'a str>, main: &str) -> Vec<&'a str> {
    paths.sort_unstable();
    paths.dedup();
    if let Some(at) = paths.iter().position(|path| *path == main) {
        let path = paths.remove(at);
        paths.insert(0, path);
    }
    paths
}

/// The text of the file of `files` at `path`.
fn text_at<'a>(files: &'a [ReviewFile], path: &str) -> Option<&'a str> {
    file_at(files, path).map(|file| file.text.as_str())
}

/// The file of `files` at `path`: a proposal has few, and no path twice.
fn file_at<'a>(files: &'a [ReviewFile], path: &str) -> Option<&'a ReviewFile> {
    files.iter().find(|file| file.path == path)
}

/// What a yes replaces at the destination, and where it is written, as one
/// sentence. `approved` is the version the pins approve of the name, where
/// it is known (`None` while the approvals are locked): a folder there is
/// said to be or not to be that version only where it is.
fn replaces(request: &ExtensionReviewRequest, approved: Option<Option<&str>>) -> String {
    if request.destination.is_empty() {
        return "No folder could be worked out to write it in, so a yes writes nothing.".to_owned();
    }
    let at = format!("`{}`", in_code(&request.destination));
    let Some(approved) = approved else {
        if let ReviewThere::Folder(folder) = &request.there {
            return format!(
                "A yes writes it to {at}, replacing the folder there now ({}). Your approvals \
                 are locked, so whether it is a version you approved is not known here.",
                short(&folder.hash)
            );
        }
        return replaces(request, Some(None));
    };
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
    // A hand edit's review (step 29's fourth pull request): nobody gave
    // tests, and its script was only parsed and evaluated once.
    if request.changed_outside {
        return vec![HAND_EDIT_UNTESTED.to_owned()];
    }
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

/// One line of a file: the tabs of its indentation drawn as spaces, then
/// the rest made visible, counted. A tab after the indentation is its
/// escape and counted, since drawn as spaces it would make `"a\tb"` read
/// as `"a    b"`.
fn shown_line(line: &str) -> (String, usize) {
    let rest = line.trim_start_matches([' ', '\t']);
    let indentation = &line[..line.len() - rest.len()];
    let mut expanded = String::with_capacity(line.len());
    let mut column = 0;
    for character in indentation.chars() {
        let to = if character == '\t' {
            TAB_STOP - column % TAB_STOP
        } else {
            1
        };
        expanded.extend(std::iter::repeat_n(' ', to));
        column += to;
    }
    let (shown, count) = visible_counted(rest, &[]);
    expanded.push_str(&shown);
    (expanded, count)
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
pub(crate) fn diffs(before: &[ReviewFile], after: &[ReviewFile], main: &str) -> Vec<ShownSection> {
    let paths = main_first(
        before
            .iter()
            .chain(after)
            .map(|file| file.path.as_str())
            .collect(),
        main,
    );
    let mut sections = Vec::new();
    for path in paths {
        let (was, is) = (text_at(before, path), text_at(after, path));
        if was == is {
            continue;
        }
        let what = match (was, is) {
            (None, _) => "added",
            (_, None) => "taken away",
            _ => "changed",
        };
        let (mut lines, unseen) = diff_lines(was.unwrap_or(""), is.unwrap_or(""));
        if lines.is_empty() {
            lines.push(only_endings(was.unwrap_or(""), is.unwrap_or("")));
        }
        sections.push(ShownSection {
            title: format!("`{}`, {what}", in_code(path)),
            kind: ShownKind::Diff,
            lines,
            unseen,
        });
    }
    sections
}

/// What changed of a file whose lines are all the same: only how its lines
/// end, which no line of a diff shows.
fn only_endings(old: &str, new: &str) -> String {
    let crlf = |text: &str| text.matches("\r\n").count();
    let (before, after) = (crlf(old), crlf(new));
    if before != after {
        return format!(
            "Only its line endings changed: {before} of its lines ended with a carriage return \
             and a line feed before, and {after} do now."
        );
    }
    let (ended, ends) = (old.ends_with('\n'), new.ends_with('\n'));
    if ended != ends {
        return if ends {
            "Only its end changed: its last line ends with a line break now, and did not before."
                .to_owned()
        } else {
            "Only its end changed: its last line no longer ends with a line break.".to_owned()
        };
    }
    "Its lines are the same, and only how they end changed.".to_owned()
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
