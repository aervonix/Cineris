//! `propose_extension`: the model writes an extension, and the person
//! approves it, with their password, before any of it is written or loaded
//! (`docs/steps/29/answered.md`, sections 1, 3, 6 and 7).
//!
//! **The flow of a call, in this order:**
//!
//! 1. **Refused at once,** before any check and writing nothing: at the
//!    `read-only` level (an approval writes files), where no client of the
//!    session can sign a review (none of its `user` clients declared
//!    `reviews`), and where the person's approvals are not open in the core
//!    (nothing could be committed), unless a front end in the core's own
//!    process can open them at the yes ([`ProposeParts::unlocks`]; below).
//!    A `deny` rule on the tool refuses it
//!    before it runs, through its `ext` effect, as any rule on a tool's
//!    name does.
//! 2. **The snapshot** of its files, in memory ([`cineris_ext::proposal`]),
//!    then its name: a name a session finds on every system, its
//!    manifest's, and free: no project's extension and no MCP server holds
//!    it. A user's extension of the name is a change, and allowed. A
//!    proposal of the same hash as one the person rejected in this session
//!    is refused without asking.
//! 3. **The checks** ([`super::checks::Checks`]), in their child; a refusal
//!    goes back to the model in the checks' words.
//! 4. **The pin proposed:** the user's pins with this extension pinned at
//!    its snapshot's hash, with its registration's hash
//!    ([`cineris_policy::PinStore::propose`]).
//! 5. **The review asked** (`extension/review`), of the session's
//!    reviewers alone ([`crate::policy::EnginePolicy::put_review`]), with
//!    what a yes replaces at the destination and the version the user's
//!    pins approve now, read afresh at each ask. A yes
//!    reaches here only signed by the open key over exactly that proposal.
//! 6. **The answer acted on:** a rejection is quoted to the model and its
//!    hash remembered; an interrupt writes nothing; a signed yes is handed
//!    to [`Approve`], and a store that moved meanwhile is proposed and asked
//!    again, afresh.
//!
//! **While the approvals are locked, where a front end can open them**
//! (call 12, the third pull request): steps 1 to 3 run as above, and the
//! review is put with no proposal (step 4 cannot run without the open key).
//! The review is kept in the session's [`ReviewSlot`], with what to
//! propose. At the yes the front end opens the approvals with the password,
//! and `Core::propose_review` proposes the pins for that review with the
//! open key, keeps the proposal in the slot and gives it to the open
//! question, so that the answer's signature is checked against it where it
//! is given. A yes before is refused there, as an unsigned yes is. The
//! approval is then step 6's, over the slot's proposal; one whose pins
//! moved asks again, now with a proposal.
//!
//! **A failed answer is never the person's no** (`ExtensionReviewResponse`'s
//! `failed`): the front end could not show the review or sign the yes. When
//! the front end marked the review to be put again (`Core::review_again`),
//! it is, within the same count of asks as pins that moved; otherwise the
//! call ends with the front end's words, and nothing is recorded as
//! rejected. A plain no is the person's, and takes and ignores any mark.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use cineris_base::{CancelToken, ContentHash, PathResolver, SharedClock, in_code, visible};
use cineris_config::StateDir;
use cineris_ext::checks::{Input, Report, Test, shown_to_the_model};
use cineris_ext::folder::Snapshot;
use cineris_ext::manifest::Manifest;
use cineris_policy::signed::{Signature, Verifier};
use cineris_policy::{Approved as Pinned, Definition, PinChange, PinProposal, PinStore};
use cineris_protocol::lease::{Level, RuleAction};
use cineris_protocol::methods::{
    Empty, ExtensionReviewRequest, ReviewApproved, ReviewCall, ReviewCommand, ReviewFile,
    ReviewHook, ReviewRegistered, ReviewTest, ReviewThere, ReviewThereFolder,
    ReviewThereUnreadable, ReviewTool, TrustResourceKind, TurnStartResult,
};
use cineris_protocol::{SessionId, TurnId};
use cineris_tools::{
    BoxFuture, Concurrency, ConcurrencyClass, Effect, Plan, PlanCx, RunCx, SourceKind, Tool,
    ToolError, ToolOutput, ToolRegistry, ToolResult, ToolSpec, run_blocking,
};
use serde_json::Value as Json;

use super::approving::{Approval, Approve, Approved, NotApproved};
use super::found::{shown_path, with_paths_shown};
use crate::core::Inner;
use crate::policy::{EnginePolicy, PersonAnswer};
use crate::sandbox::SessionSandbox;

/// The tool's name.
pub(crate) const NAME: &str = "propose_extension";

/// The most bytes its arguments are, as JSON.
pub(crate) const MAX_ARGUMENT_BYTES: usize = 512 * 1024;

/// How many times one call asks the person, when the user's pins moved
/// under each signed yes: a store that moves under every yes is something
/// else's doing.
const ASKED_AT_MOST: usize = 3;

/// The tool's description, fixed text: nothing in it depends on what is
/// registered.
const DESCRIPTION: &str = "Proposes an extension of Cineris that you wrote, for the person to \
review. Nothing is written or loaded unless they approve it with their password. Use it when \
the person asks for a tool, a slash command, a hook or standing instructions that Cineris \
lacks.\n\nThe files: `extension.toml` (`api = 1`, `name` equal to `name`, `version`, `main`, an \
optional `prompt` file, and the capabilities it needs: `exec`, `read`, `write`, `net`, `ask`), \
and its JavaScript modules. The main module registers with `cineris.tool`, `cineris.command` \
and `cineris.on`. At most 64 files and 256 KiB; paths of ASCII letters, digits, `_`, `-` and \
`.`, joined by `/`.\n\nBefore the person sees it, its manifest is read, every module is parsed, \
the main module is evaluated once, and each test runs with the host's functions simulated: \
each test names a `target` (`{\"tool\": NAME}`, `{\"command\": NAME}` or `{\"hook\": \
{\"event\": EVENT, \"place\": 0}}`), its `input`, the `answers` the simulated host gives in \
turn (`{\"function\": \"exec\", \"result\": …}` or `{\"function\": …, \"error\": …}`), and \
optionally `expect` (`{\"result\": …}` or `{\"error_contains\": …}`). A failure comes back to \
you to fix. Once approved, its tools are called through `tool_call` as `name/tool`.\n\nTo \
change one of the person's own extensions, `action: \"source\"` with its `name` alone gives its \
files as they approved them; they may be asked first.";

/// A JSON reading error's words without where in the text it was: what
/// reading the same value from a JSON value would have said.
fn without_place(error: &serde_json::Error) -> String {
    let text = error.to_string();
    let place = format!(" at line {} column {}", error.line(), error.column());
    match text.strip_suffix(&place) {
        Some(words) => words.to_owned(),
        None => text,
    }
}

/// The proposal its arguments give, read strictly: a field it does not
/// know is refused, as its schema says.
fn read_arguments(args: &Json) -> Result<Call, ToolError> {
    let size = serde_json::to_vec(args).map_or(usize::MAX, |bytes| bytes.len());
    if size > MAX_ARGUMENT_BYTES {
        return Err(ToolError::invalid(format!(
            "`{NAME}`'s arguments are at most 512 KiB, and these are {size} bytes"
        )));
    }
    let invalid = |what: &str| ToolError::invalid(format!("`{NAME}`'s arguments: {what}"));
    let object = args
        .as_object()
        .ok_or_else(|| invalid("they are an object"))?;
    if let Some(unknown) = object
        .keys()
        .find(|key| !["action", "name", "files", "tests"].contains(&key.as_str()))
    {
        return Err(invalid(&format!(
            "`{}` is not one of them",
            shown_to_the_model(unknown)
        )));
    }
    let source = match object.get("action") {
        None | Some(Json::Null) => false,
        Some(Json::String(action)) if action == "propose" => false,
        Some(Json::String(action)) if action == "source" => true,
        Some(other) => {
            return Err(invalid(&format!(
                "`action` is `propose` or `source`, and `{}` is neither",
                shown_to_the_model(&other.to_string())
            )));
        }
    };
    let name = object
        .get("name")
        .and_then(Json::as_str)
        .ok_or_else(|| invalid("`name` is the extension's name, as text"))?
        .to_owned();
    if source {
        // A read names the extension and nothing else: no file or test
        // of a proposal goes with it.
        if let Some(given) = ["files", "tests"]
            .into_iter()
            .find(|key| object.get(*key).is_some_and(|value| !value.is_null()))
        {
            return Err(invalid(&format!(
                "`source` takes `name` alone, and `{given}` was given with it"
            )));
        }
        return Ok(Call::Source { name });
    }
    let listed = object
        .get("files")
        .and_then(Json::as_array)
        .ok_or_else(|| invalid("`files` is a list of `{path, text}`"))?;
    let mut files = BTreeMap::new();
    for file in listed {
        let pair = file
            .as_object()
            .filter(|file| file.len() == 2)
            .and_then(|file| Some((file.get("path")?.as_str()?, file.get("text")?.as_str()?)));
        let Some((path, text)) = pair else {
            return Err(invalid("each of `files` is `{path, text}`, both text"));
        };
        if files.insert(path.to_owned(), text.to_owned()).is_some() {
            return Err(invalid(&format!(
                "the file `{}` is given twice",
                shown_to_the_model(path)
            )));
        }
    }
    let tests = match object.get("tests") {
        None | Some(Json::Null) => Vec::new(),
        // Read from its JSON text as the checks' child reads its input, so
        // that the binary has one reader of tests, not a second one from a
        // JSON value (about 15 KiB). The error is said without the place in
        // that text, which the model never wrote.
        Some(tests) => {
            serde_json::from_slice::<Vec<Test>>(tests.to_string().as_bytes()).map_err(|error| {
                invalid(&format!(
                    "`tests` is not a list of tests: {}",
                    shown_to_the_model(&without_place(&error))
                ))
            })?
        }
    };
    Ok(Call::Propose(Proposal { name, files, tests }))
}

/// A planned call, as its arguments gave it.
#[derive(Debug)]
enum Call {
    /// `propose`, the default: an extension for the person's review.
    Propose(Proposal),
    /// `source`: the files of the user's approved extension `name`, as the
    /// person approved them (section 8).
    Source {
        /// The extension's name.
        name: String,
    },
}

/// A planned `source` read: the extension it names.
#[derive(Debug)]
struct SourceRead {
    name: String,
}

/// A proposal, as the arguments gave it.
#[derive(Debug)]
struct Proposal {
    name: String,
    files: BTreeMap<String, String>,
    tests: Vec<Test>,
}

/// What of the session and its core the tool works with.
pub(crate) struct ProposeParts {
    /// The core: the person's open key, and where the checks' child is
    /// started from. Weak, since the core holds the session.
    pub(crate) core: Weak<Inner>,
    /// The session's policy: its level, its clients, and its questions.
    pub(crate) policy: Arc<EnginePolicy>,
    /// The session's sandbox, through which the checks' child starts.
    pub(crate) sandbox: Arc<SessionSandbox>,
    /// The session's paths: the workspace.
    pub(crate) resolver: Arc<PathResolver>,
    /// The session's dynamic tools, whose MCP servers' names are taken.
    pub(crate) registry: Arc<ToolRegistry>,
    /// The user's configuration folder, whose `extensions/` a yes writes
    /// into, and whose names a proposal's may not differ from only in case.
    pub(crate) config: Option<PathBuf>,
    /// The user's pins (`pins.toml`), where there is a state directory.
    pub(crate) pins: Option<PathBuf>,
    /// The core's clock, which the pins' times are from.
    pub(crate) clock: SharedClock,
    /// The state directory, whose approved copies a review of a change
    /// shows the approved version from.
    pub(crate) state: Option<StateDir>,
    /// The user's folder of extensions, resolved as the session's finding
    /// resolves it: where a yes writes.
    pub(crate) users: Option<PathBuf>,
    /// The home directory, which a path the person is shown is under.
    pub(crate) home: Option<PathBuf>,
    /// Whether a front end in the core's own process can open the
    /// person's approvals at the yes (`CoreOptions::unlocks`): then a
    /// proposal made while they are locked is put with no proposal of the
    /// pins, rather than refused.
    pub(crate) unlocks: bool,
    /// The session's review put while the approvals were locked, which
    /// `Core::propose_review` proposes the pins for, and the turns in which
    /// the person named an extension through `/extend`.
    pub(crate) slot: Arc<ReviewSlot>,
    /// The session's extensions loaded now: which of the user's stand
    /// approved in it, which the `source` read reaches.
    pub(crate) scripts: Arc<super::ScriptHooks>,
}

/// The session's review waiting for its answer: the mark to put it again
/// at a failed answer, and, for one put with no proposal while the
/// person's approvals were locked (call 12), the proposal made for it once
/// they opened.
///
/// It lives with the session's tool, not in the policy's open question,
/// because what is committed is the store's own [`PinProposal`] (its base
/// and the file it writes), which the protocol's view of it cannot rebuild;
/// the open question is given the view, for the answer's check. The tool
/// runs alone, so a session has at most one review open.
///
/// It also keeps the session's marks of `/extend <name> …` (section 6):
/// each turn a person's `/extend` started or steered, with the user's
/// extension it named, which the `source` read takes as the person's
/// leave to read in that turn without asking.
#[derive(Default)]
pub(crate) struct ReviewSlot {
    waiting: Mutex<Option<Waiting>>,
    /// The latest [`NAMED_KEPT`] marks, oldest first.
    named: Mutex<std::collections::VecDeque<(TurnId, String)>>,
}

/// How many turns' marks of `/extend <name>` a session keeps: a turn
/// running and a few queued behind it.
const NAMED_KEPT: usize = 8;

/// A review waiting for its answer.
struct Waiting {
    hash: ContentHash,
    change: Vec<PinChange>,
    pins: PathBuf,
    clock: SharedClock,
    /// Put with no proposal, while the approvals were locked: the core
    /// proposes the pins for it at the yes ([`ReviewSlot::propose`]).
    locked: bool,
    /// The proposal made for a locked review, once there is one.
    proposal: Option<PinProposal>,
    /// Set by `Core::review_again`: the front end could not sign the yes
    /// over what it showed (the approval would also change what it did not
    /// show, the pins moved since, or a change was proposed while the
    /// approvals were locked, with no diff), and the failed answer it gives
    /// puts the review to the person again rather than ending the call. A
    /// plain no takes the mark and ignores it: it is the person's.
    again: bool,
}

impl ReviewSlot {
    /// Hands a prompt to the loop through `start`, and marks the turn it
    /// belongs to as one in which the person named their extension `name`
    /// through `/extend` (section 6). The mark is made under the same lock
    /// [`named_in`](Self::named_in) reads it by, before the lock is let go,
    /// so that no call of that turn can look between the prompt's handing
    /// and its mark. A prompt refused is marked nowhere.
    pub(crate) fn naming<E>(
        &self,
        name: String,
        start: impl FnOnce() -> Result<TurnStartResult, E>,
    ) -> Result<TurnStartResult, E> {
        let mut named = self.named.lock().unwrap_or_else(PoisonError::into_inner);
        let started = start()?;
        if named.len() == NAMED_KEPT {
            named.pop_front();
        }
        named.push_back((started.turn_id.clone(), name));
        Ok(started)
    }

    /// Whether the person named their extension `name` through `/extend`
    /// in the turn `turn`.
    pub(crate) fn named_in(&self, turn: &TurnId, name: &str) -> bool {
        self.named
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .any(|(marked, named)| marked == turn && named == name)
    }

    fn put(&self, waiting: Waiting) {
        *self.waiting.lock().unwrap_or_else(PoisonError::into_inner) = Some(waiting);
    }

    fn clear(&self) {
        *self.waiting.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Marks the review of `hash` waiting here to be put again at its
    /// answer, if that answer is a failed one: said whether it waits.
    pub(crate) fn ask_again(&self, hash: &str) -> bool {
        let mut slot = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        match slot.as_mut().filter(|locked| locked.hash.to_hex() == hash) {
            Some(locked) => {
                locked.again = true;
                true
            }
            None => false,
        }
    }

    /// Whether the review of `hash` was marked to be put again, which takes
    /// the mark.
    fn take_again(&self, hash: &ContentHash) -> bool {
        let mut slot = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        slot.as_mut()
            .filter(|locked| locked.hash == *hash)
            .is_some_and(|locked| std::mem::take(&mut locked.again))
    }

    /// The proposal made for the review, once there is one.
    fn proposal(&self) -> Option<PinProposal> {
        self.waiting
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(|locked| locked.proposal.clone())
    }

    /// Proposes the pins for the review of `hash` with `verifier`, the open
    /// key, keeps the proposal, and gives it to the open question through
    /// `give`; the same proposal again when one was made already. Blocks.
    ///
    /// # Errors
    ///
    /// Why not, as a sentence: no review of that hash waits, the pins could
    /// not be read or would not change, or the question is no longer open.
    pub(crate) fn propose(
        &self,
        hash: &str,
        verifier: &Verifier,
        give: impl FnOnce(cineris_protocol::methods::ApprovalProposal) -> bool,
    ) -> Result<cineris_protocol::methods::ApprovalProposal, String> {
        let mut slot = self.waiting.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(locked) = slot
            .as_mut()
            .filter(|locked| locked.locked && locked.hash.to_hex() == hash)
        else {
            return Err(
                "no review of those files waits for its proposal in this session".to_owned(),
            );
        };
        if let Some(made) = &locked.proposal {
            return Ok(made.view());
        }
        let store = PinStore::new(&locked.pins, Arc::clone(&locked.clock));
        let pin = match store.propose(&locked.change, verifier) {
            Ok(Some(pin)) => pin,
            Ok(None) => return Err("approving it would change nothing of the pins".to_owned()),
            Err(error) => return Err(format!("the pins could not be read: {error}")),
        };
        let view = pin.view();
        // Kept before the question is given it: a yes it then takes finds
        // it here.
        locked.proposal = Some(pin);
        if !give(view.clone()) {
            locked.proposal = None;
            return Err("the review is no longer open".to_owned());
        }
        Ok(view)
    }
}

/// Empties a [`ReviewSlot`] on every way out of a call.
struct Cleared<'a>(&'a ReviewSlot);

impl Drop for Cleared<'_> {
    fn drop(&mut self) {
        self.0.clear();
    }
}

/// `propose_extension`, in a session where a person may review.
pub(crate) struct ProposeTool {
    spec: ToolSpec,
    parts: ProposeParts,
    approve: Arc<dyn Approve>,
    /// The hashes the person rejected in this session: asked again,
    /// they are refused without asking.
    rejected: Mutex<BTreeSet<ContentHash>>,
    /// The versions, by their hash, that the model proposed and the person
    /// approved in this session: a `source` read of one is not asked while
    /// the version read is one of them (section 8). By version, never by
    /// name: a later version of the same name (the person's own edit, or
    /// one another process approved) is not the model's, and is asked
    /// (the independent review of the fourth pull request).
    proposed: Mutex<BTreeSet<ContentHash>>,
    /// One review at a time in the session, a proposal's or a hand edit's
    /// (`extensions/review`, which runs beside the turn): the
    /// [`ReviewSlot`] holds one.
    one: tokio::sync::Mutex<()>,
}

impl ProposeTool {
    /// The tool, which hands a signed yes to `approve`.
    pub(crate) fn new(parts: ProposeParts, approve: Arc<dyn Approve>) -> Self {
        Self {
            spec: spec(),
            parts,
            approve,
            rejected: Mutex::new(BTreeSet::new()),
            proposed: Mutex::new(BTreeSet::new()),
            one: tokio::sync::Mutex::new(()),
        }
    }

    /// The session's review waiting for its answer.
    pub(crate) fn slot(&self) -> &ReviewSlot {
        &self.parts.slot
    }
}

/// What one review puts to the person, and approves on their signed yes:
/// a proposal's, or a hand edit's.
struct Asking<'a> {
    name: &'a str,
    /// The files, whole, as the review shows them: the snapshot's.
    files: &'a BTreeMap<String, String>,
    /// The snapshot the person is shown, hashed, signed and written.
    snapshot: &'a Snapshot,
    /// What its checks found: its registration, and the tests' report.
    passed: &'a super::checks::Passed,
    session: SessionId,
    /// The turn whose call proposed it; none for a hand edit's.
    turn: Option<TurnId>,
    /// A hand edit's review: files changed outside a proposal. Put so that
    /// it ends when no reviewer is left in the session, or the session ends
    /// (`Policy::put_review`): it belongs to no turn that would end it.
    changed_outside: bool,
    /// When the session is settled after a yes.
    settle: crate::ext::approving::Settle,
    cancel: &'a CancelToken,
    person: &'a Arc<crate::person::Opened>,
    pins_file: &'a Path,
}

/// How a review ended.
enum Asked {
    /// The person's signed yes, acted on.
    Approved(Approved),
    /// The person's no, with their note.
    Rejected(Option<String>),
    /// Interrupted: nothing was written.
    Interrupted,
    /// Nothing approved, and why, ending with what was not done: refused
    /// (`denied`), or failed.
    Not { denied: bool, why: String },
}

mod hand_edit;

/// The tool's spec: fixed text, allowed by default (it has no effect of its
/// own, so no question but its review), and run alone.
pub(crate) fn spec() -> ToolSpec {
    ToolSpec::new(NAME, DESCRIPTION, schema())
        .permission(RuleAction::Allow)
        .concurrency(ConcurrencyClass::Exclusive)
}

/// The tool's argument schema, as JSON text read when the tool is made: in
/// a session that declares it only. Text and not `json!`, which builds the
/// value with code of its own (about 10 KiB of the shipped binary), where
/// text is read by a reader the binary has already.
const SCHEMA: &str = r#"{
    "type": "object",
    "properties": {
        "action": {
            "type": "string",
            "enum": ["propose", "source"],
            "description": "`propose`, the default, or `source`."
        },
        "name": {
            "type": "string",
            "description": "The extension's name, as its manifest gives it."
        },
        "files": {
            "type": "array",
            "description": "Every file of the extension, whole.",
            "items": {
                "type": "object",
                "properties": {
                    "path": { "type": "string" },
                    "text": { "type": "string" }
                },
                "required": ["path", "text"],
                "additionalProperties": false
            }
        },
        "tests": {
            "type": "array",
            "description": "At most 32 tests, run before the person is asked.",
            "items": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "target": { "type": "object" },
                    "input": {},
                    "answers": { "type": "array", "items": { "type": "object" } },
                    "expect": { "type": "object" }
                },
                "required": ["name", "target"],
                "additionalProperties": false
            }
        }
    },
    "required": ["name"],
    "additionalProperties": false
}"#;

fn schema() -> Json {
    // A literal, which `the_schema_is_the_text_read` reads in full: never
    // the default.
    serde_json::from_str(SCHEMA).unwrap_or_default()
}

impl Tool for ProposeTool {
    fn spec(&self) -> &ToolSpec {
        &self.spec
    }

    fn plan(&self, args: &Json, _cx: &PlanCx) -> Result<Plan, ToolError> {
        let proposal = match read_arguments(args)? {
            Call::Propose(proposal) => proposal,
            // A read: its `ext` effect is what a rule on the tool's name
            // matches, as a proposal's is. It changes nothing of the
            // session, and its own question is put as it runs.
            Call::Source { name } => {
                let summary = format!(
                    "Read the files of the extension `{}` as the person approved them",
                    shown_to_the_model(&name)
                );
                return Ok(Plan::new(summary, SourceRead { name })
                    .with_effect(Effect::Ext {
                        tool: NAME.to_owned(),
                    })
                    .with_concurrency(Concurrency::Exclusive));
            }
        };
        let summary = format!(
            "Propose the extension `{}` for the person's review",
            shown_to_the_model(&proposal.name)
        );
        // Its `ext` effect is what a rule on the tool's name matches: a
        // `deny` refuses it as any rule does, and its default allows it,
        // since its review is its one question.
        Ok(Plan::new(summary, proposal)
            .with_effect(Effect::Ext {
                tool: NAME.to_owned(),
            })
            .with_concurrency(Concurrency::Exclusive)
            .with_session_change())
    }

    fn run<'a>(
        &'a self,
        plan: Plan,
        cx: &'a RunCx,
        _out: &'a mut dyn ToolOutput,
    ) -> BoxFuture<'a, ToolResult> {
        Box::pin(async move {
            if let Some(read) = plan.args::<SourceRead>() {
                let name = read.name.clone();
                return self.source(&name, cx).await;
            }
            let proposal = match plan.into_args::<Proposal>() {
                Ok(proposal) => proposal,
                Err(error) => return error.into_result(),
            };
            self.propose(proposal, cx).await
        })
    }

    fn preview(&self, _plan: &Plan, _cx: &RunCx) -> Option<cineris_tools::Preview> {
        // It changes no file of the workspace.
        None
    }
}

/// Nothing was written: the end of every result that is not an approval.
const NOTHING_WRITTEN: &str = "Nothing was written, pinned or loaded.";

/// Why a review cannot be kept while the person's approvals are locked, in
/// a core whose front ends cannot open them at the yes.
pub(crate) const LOCKED_HERE: &str = "The person's approvals are not open in this session, so \
                                      nothing they approved could be kept.";

/// Why a review cannot be put to the person in a session of `policy` now,
/// before any check: its level is `read-only`, or no front end of it can
/// review and sign one. The tool's refusal, and `/extend`'s.
pub(crate) fn cannot_be_reviewed(policy: &EnginePolicy) -> Option<String> {
    if *policy.engine().level() == Level::ReadOnly {
        return Some(format!(
            "`{NAME}` is refused at the `read-only` level: an approval writes files, which that \
             level promises not to do. The person can change the level, or add an extension \
             with `cineris ext add`."
        ));
    }
    if policy.reviewers().is_empty() {
        return Some(
            "No front end of this session can review and sign an extension, so the person \
             cannot be asked to approve one here."
                .to_owned(),
        );
    }
    None
}

/// What is so once the store refused the person's yes: the approved copy
/// and the registration were kept by their hash, which load nothing and
/// are pruned when no pin names them, and nothing else was touched.
const NOTHING_PINNED: &str = "Nothing was pinned, written to the folder of extensions or loaded.";

impl ProposeTool {
    async fn propose(&self, proposal: Proposal, cx: &RunCx) -> ToolResult {
        if cx.cancel.is_cancelled() {
            return ToolResult::interrupted(format!(
                "`{NAME}` was interrupted before it started. {NOTHING_WRITTEN}"
            ));
        }
        // 1. What refuses it at once, before any check.
        let core = match self.may_ask() {
            Ok(core) => core,
            Err(refusal) => return refusal,
        };
        let Some(call) = cx.call.clone() else {
            return ToolResult::error(format!(
                "`{NAME}` runs only as a call of a turn, whose person can be asked. \
                 {NOTHING_WRITTEN}"
            ));
        };
        // While they are locked, only a front end in this process can open
        // them, at the yes (call 12); elsewhere nothing could be committed.
        if core.person.verifier().is_none() && !self.parts.unlocks {
            return ToolResult::denied(format!(
                "The person's approvals are not open in this session, so nothing they approved \
                 could be kept. They open them with their password: as a session opens, or at \
                 any approval they are asked for. {NOTHING_WRITTEN}"
            ));
        }
        let person = Arc::clone(&core.person);
        let Some(pins_file) = self.parts.pins.clone() else {
            return ToolResult::error(format!(
                "This session has no state directory, so no approval can be kept. \
                 {NOTHING_WRITTEN}"
            ));
        };
        // 2. The snapshot, and its name.
        let snapshot = match cineris_ext::proposal::snapshot(&proposal.files) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                return ToolResult::error(format!(
                    "The proposal was refused: {error}. {NOTHING_WRITTEN}"
                ));
            }
        };
        let manifest = match self.named(&proposal.name, &snapshot).await {
            Ok(manifest) => manifest,
            Err(why) => {
                return ToolResult::error(format!(
                    "The proposal was refused: {why}. {NOTHING_WRITTEN}"
                ));
            }
        };
        let hash = snapshot.hash();
        if self.was_rejected(&hash) {
            return ToolResult::denied(format!(
                "The person rejected this same proposal in this session, so it is not put to \
                 them again. Change it as their note asked, or ask them what they want. \
                 {NOTHING_WRITTEN}"
            ));
        }
        // 3. The checks.
        let launcher = {
            let sandbox = Arc::clone(&self.parts.sandbox);
            match run_blocking(&cx.cancel, move |_| sandbox.bare_launcher()).await {
                Ok(launcher) => launcher,
                Err(_) => return interrupted(),
            }
        };
        let checks = super::checks::Checks::new(&core, launcher);
        drop(core);
        let input = Input::proposal(
            proposal.name.clone(),
            proposal.files.clone(),
            proposal.tests,
            self.parts.resolver.root().to_string(),
        );
        let Some(checked) = cx
            .cancel
            .race(checks.run(&input, &manifest, &snapshot))
            .await
        else {
            return interrupted();
        };
        let passed = match checked {
            Ok(passed) => passed,
            Err(refused) => {
                return ToolResult::error(format!(
                    "The proposal did not pass its checks, so the person was not asked. {} \
                     {NOTHING_WRITTEN}",
                    refused.words()
                ));
            }
        };
        // One review at a time in a session: a hand edit's review may be
        // open beside the turn, and the slot holds one.
        let Some(_one) = cx.cancel.race(self.one.lock()).await else {
            return interrupted();
        };
        let asked = self
            .ask(Asking {
                name: &proposal.name,
                files: &proposal.files,
                snapshot: &snapshot,
                passed: &passed,
                session: call.session.clone(),
                turn: Some(call.turn.clone()),
                changed_outside: false,
                settle: crate::ext::approving::Settle::Now,
                cancel: &cx.cancel,
                person: &person,
                pins_file: &pins_file,
            })
            .await;
        match asked {
            Asked::Approved(approved) => {
                // The model wrote this version, as the person approved it:
                // a read of it in this session is not asked. A hand edit's
                // approval is not marked: the model did not write it.
                self.mark_proposed(hash);
                approved_result(&proposal.name, &approved)
            }
            Asked::Rejected(note) => {
                self.rejected
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(hash);
                ToolResult::denied(rejected(&proposal.name, note.as_deref()))
            }
            Asked::Interrupted => interrupted(),
            Asked::Not { denied: true, why } => ToolResult::denied(why),
            Asked::Not { denied: false, why } => ToolResult::error(why),
        }
    }

    /// Steps 4 to 6 of a call, and of a hand edit's review
    /// (`extensions/review`): the pin proposed, the review put, and the
    /// answer acted on, again while the user's pins moved under a signed
    /// yes or the front end marked the review to be put again. The caller
    /// holds [`Self::one`].
    async fn ask(&self, asking: Asking<'_>) -> Asked {
        let Asking {
            name,
            files,
            snapshot,
            passed,
            session,
            turn,
            changed_outside,
            settle,
            cancel,
            person,
            pins_file,
        } = asking;
        let hash = snapshot.hash();
        let not = |denied: bool, why: String| Asked::Not { denied, why };
        let definition = Definition {
            kind: TrustResourceKind::Extension,
            name: name.to_owned(),
            hash,
        };
        let change = [PinChange::Pin(Pinned {
            definition,
            registration: Some(passed.registration),
        })];
        // Why each ask before the last could not be kept.
        let mut asked: Vec<String> = Vec::new();
        let _cleared = Cleared(&self.parts.slot);
        for _ in 0..ASKED_AT_MOST {
            let store = PinStore::new(pins_file, Arc::clone(&self.parts.clock));
            let changes = change.to_vec();
            let places = ReviewPlaces::of(&self.parts, name);
            // The key read at each ask: a review asked again after the
            // approvals opened at a yes has its proposal.
            let verifier = person.verifier();
            if verifier.is_none() && !self.parts.unlocks {
                return not(true, format!("{LOCKED_HERE} {NOTHING_WRITTEN}"));
            }
            // What a yes replaces and what the pins approve now, read
            // afresh at each ask, beside the proposal. While the approvals
            // are locked there is no proposal yet, and the pins approve
            // nothing that can be counted.
            let proposed = run_blocking(cancel, move |_| {
                let Some(verifier) = verifier else {
                    return Ok(Some((None, places.read(&store, None))));
                };
                let pin = store.propose(&changes, &verifier)?;
                Ok::<_, cineris_policy::PinError>(
                    pin.map(|pin| (Some(pin), places.read(&store, Some(&verifier)))),
                )
            })
            .await;
            let (pin, shown) = match proposed {
                Ok(Ok(Some(proposed))) => proposed,
                Ok(Ok(None)) => {
                    return not(
                        false,
                        format!(
                            "Approving it would change nothing of the person's pins. \
                             {NOTHING_WRITTEN}"
                        ),
                    );
                }
                Ok(Err(error)) => {
                    return not(
                        false,
                        format!(
                            "The person's pins could not be read, so they were not asked: \
                             {error}. {NOTHING_WRITTEN}"
                        ),
                    );
                }
                Err(_) => return Asked::Interrupted,
            };
            // Each ask is a review of its own: no mark of an earlier one
            // carries over.
            self.parts.slot.put(Waiting {
                hash,
                change: change.to_vec(),
                pins: pins_file.to_path_buf(),
                clock: Arc::clone(&self.parts.clock),
                locked: pin.is_none(),
                proposal: None,
                again: false,
            });
            let mut request = review_request(
                (&session, turn.as_ref()),
                name,
                files,
                &hash,
                pin.as_ref(),
                shown,
                &passed.entry.registration,
                &passed.report,
            );
            request.changed_outside = changed_outside;
            let Some(answered) = cancel
                .race(self.parts.policy.put_review(request, changed_outside))
                .await
            else {
                return Asked::Interrupted;
            };
            let Some(answer) = answered else {
                return not(
                    true,
                    format!(
                        "Nobody answered the review of `{}`. {NOTHING_WRITTEN}",
                        in_code(name)
                    ),
                );
            };
            if !answer.approved {
                // The mark is taken whatever the answer: a plain no is the
                // person's, even one given as the front end set it.
                let again = self.parts.slot.take_again(&hash);
                if let Some(failed) = &answer.failed {
                    // Not the person's no: the front end could not show the
                    // review or sign their yes. Marked, it is put to them
                    // again, as a yes over pins that moved is; otherwise the
                    // call ends, and nothing is recorded as their answer.
                    if again {
                        asked.push(format!(
                            "their interface put it to them again: {}",
                            super::found::quoted_shown(failed)
                        ));
                        continue;
                    }
                    return not(
                        false,
                        format!(
                            "The person's interface could not complete the review of `{}`, in \
                             its own words: {}. This is not the person's answer, and nothing is \
                             recorded as one. {NOTHING_WRITTEN}",
                            in_code(name),
                            super::found::quoted_shown(failed)
                        ),
                    );
                }
                return Asked::Rejected(answer.note);
            }
            // Checked where it was given: the open key's, over this
            // proposal.
            let Some(signature) = answer.signature.as_deref().and_then(Signature::from_hex) else {
                return not(
                    false,
                    format!(
                        "The person's yes came without a signature that could be read. \
                         {NOTHING_WRITTEN}"
                    ),
                );
            };
            // Put with no proposal, the yes signs the one the core made for
            // it once the approvals opened; with none made, nothing was
            // signed (the question refuses such a yes before it reaches
            // here).
            let Some(pin) = pin.or_else(|| self.parts.slot.proposal()) else {
                return not(
                    false,
                    format!(
                        "The person's yes came before anything was proposed for them to sign. \
                         {NOTHING_WRITTEN}"
                    ),
                );
            };
            let approval = Approval {
                settle: settle.clone(),
                name: name.to_owned(),
                snapshot: snapshot.clone(),
                entry: passed.entry.clone(),
                proposal: pin,
                signature,
            };
            match self.approve.approve(approval).await {
                Ok(approved) => return Asked::Approved(approved),
                Err(NotApproved::Moved(why)) => {
                    asked.push(format!("their pins changed under their yes: {why}"));
                }
                Err(NotApproved::NotSigned(why)) => {
                    return not(
                        false,
                        format!(
                            "The person's signature was refused by their pins' store: {why}. \
                             {NOTHING_PINNED}"
                        ),
                    );
                }
                Err(NotApproved::Failed(why)) => {
                    return not(
                        false,
                        format!("The approval of `{}` failed: {why}", in_code(name)),
                    );
                }
            }
        }
        not(
            false,
            format!(
                "The review of `{}` was put to the person {ASKED_AT_MOST} times, and each time it \
                 could not be kept ({}). {NOTHING_PINNED}",
                in_code(name),
                asked.join("; ")
            ),
        )
    }

    /// The core, where the session may put a review now; otherwise the
    /// refusal, before any check: at `read-only`, and where no client of
    /// the session can sign.
    fn may_ask(&self) -> Result<Arc<Inner>, ToolResult> {
        if let Some(why) = cannot_be_reviewed(&self.parts.policy) {
            return Err(ToolResult::denied(format!("{why} {NOTHING_WRITTEN}")));
        }
        self.parts
            .core
            .upgrade()
            .ok_or_else(|| ToolResult::error(format!("The harness is ending. {NOTHING_WRITTEN}")))
    }

    /// The manifest of `snapshot`, whose name must be `name`, a name a
    /// session finds on every system, and free: no project's extension and
    /// no MCP server of the session holds it, with ASCII's case folded as
    /// discovery folds it.
    async fn named(&self, name: &str, snapshot: &Snapshot) -> Result<Manifest, String> {
        if let Some(why) = super::manage::folder_name_refused(name) {
            return Err(format!(
                "`{}` cannot be an extension's name: {why}",
                shown_to_the_model(name)
            ));
        }
        let manifest = Manifest::of(snapshot).map_err(|error| error.to_string())?;
        if manifest.name != name {
            return Err(format!(
                "the manifest's `name` is `{}`, and the proposal's name is `{}`: they must be the \
                 same",
                shown_to_the_model(&manifest.name),
                in_code(name)
            ));
        }
        if self
            .parts
            .registry
            .sources_of(SourceKind::Mcp)
            .iter()
            .any(|source| source.name.eq_ignore_ascii_case(name))
        {
            return Err(format!(
                "an MCP server of this session is named `{}`, and an extension may not take its \
                 name: choose another",
                in_code(name)
            ));
        }
        let resolver = Arc::clone(&self.parts.resolver);
        let config = self.parts.config.clone();
        let listed = run_blocking(&CancelToken::new(), move |_| {
            let workspace = resolver.root().to_fs_path();
            let mut roots = vec![cineris_ext::discover::Root::project(&workspace)];
            roots.extend(config.as_deref().map(cineris_ext::discover::Root::user));
            cineris_ext::discover::names(&roots, &resolver)
        })
        .await
        .map_err(|error| error.to_string())?;
        if listed.cut.contains(&cineris_ext::source::Source::Project) {
            return Err(
                "the project's folder of extensions could not be listed whole, so whether it \
                 holds an extension of that name is not known"
                    .to_owned(),
            );
        }
        if listed.cut.contains(&cineris_ext::source::Source::User) {
            return Err(
                "the user's folder of extensions could not be listed whole, so whether it holds \
                 an extension whose name differs from this one only in case is not known"
                    .to_owned(),
            );
        }
        // A user's extension whose name differs only in case is another
        // extension: on Windows the two would be one folder, and a yes would
        // replace it; elsewhere discovery would refuse both (section 2,
        // lint 3, as `ext add` refuses it).
        if let Some((_, other)) = listed.names.iter().find(|(source, other)| {
            *source == cineris_ext::source::Source::User
                && other != name
                && other.eq_ignore_ascii_case(name)
        }) {
            return Err(format!(
                "the user has an extension named `{}`, whose name differs from `{}` only in \
                 case: names that differ only in case are one name on Windows, so neither would \
                 be used. Choose another name, or propose a change to that extension under its \
                 own name",
                in_code(other),
                in_code(name)
            ));
        }
        if listed.names.iter().any(|(source, taken)| {
            *source == cineris_ext::source::Source::Project && taken.eq_ignore_ascii_case(name)
        }) {
            return Err(format!(
                "the project has an extension named `{}` (in `.cineris/extensions/`), which is \
                 changed in the project's files and approved through the project's trust: \
                 choose another name",
                in_code(name)
            ));
        }
        Ok(manifest)
    }

    fn was_rejected(&self, hash: &ContentHash) -> bool {
        self.rejected
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(hash)
    }
}

/// What the model is told before the files a `source` read gives: whose
/// they are, that they are the approved version from its kept copy and
/// not the folder as it is now, and how unseen characters are written.
fn source_heading(name: &str, hash: &ContentHash, files: usize, bytes: usize) -> String {
    format!(
        "These are the files of the extension `{}` as the person approved them (the version \
         {hash}, {}): read from the copy kept when they approved it, not from its folder as \
         it is now. Each character that acts unseen is written as its escape, and a file \
         that is not text is named and not shown. To change it, propose the whole new version \
         under the same name with `{NAME}`.",
        in_code(name),
        files_and_size(files, bytes)
    )
}

/// `3 files, 12 KiB`: how many files, and their size, as the person is
/// told what a read sends.
fn files_and_size(files: usize, bytes: usize) -> String {
    let files = if files == 1 {
        "1 file".to_owned()
    } else {
        format!("{files} files")
    };
    let size = if bytes < 1024 {
        format!("{bytes} bytes")
    } else {
        format!("{} KiB", bytes.div_ceil(1024))
    };
    format!("{files}, {size}")
}

/// The files of an approved copy as the model is given them: each under a
/// line naming its path, its text with every character that acts unseen
/// written as its escape (variation selectors included, as the checks'
/// texts are), its lines and tabs kept; a file that is not UTF-8 is named
/// with its size, and not shown.
fn source_text(files: &[(String, Vec<u8>)]) -> String {
    let mut text = String::new();
    for (path, content) in files {
        let path = cineris_base::visible_to_the_model(path);
        match std::str::from_utf8(content) {
            Ok(content) => {
                let shown = cineris_base::visible_keeping(content, &['\n', '\t']);
                let shown = cineris_base::selectors_escaped(&shown);
                text.push_str(&format!("\n\n--- `{path}` ---\n{shown}"));
            }
            Err(_) => text.push_str(&format!(
                "\n\n--- `{path}`: not text, {} bytes, not shown ---",
                content.len()
            )),
        }
    }
    text
}

impl ProposeTool {
    /// Remembers `hash`, a version the model proposed and the person
    /// approved in this session, so that a `source` read of that version is
    /// not asked.
    fn mark_proposed(&self, hash: ContentHash) {
        self.proposed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(hash);
    }

    /// `source`: the files of the user's extension `name` that stands
    /// approved in this session, as the person approved them (section 8),
    /// read from its approved copy at the hash its pin approves now, checked
    /// by that hash; never from its folder. A project's, a held one, an
    /// unknown name, a copy that is not kept or does not hash, and the
    /// approvals locked are refused, with nothing read. It is asked of a
    /// person each time ("allow once" or "deny"), unless the version read
    /// is one the model proposed and the person approved in this session,
    /// or the person named it through `/extend` in this turn; with no
    /// person to ask, it is refused.
    async fn source(&self, name: &str, cx: &RunCx) -> ToolResult {
        let shown = in_code(name);
        if cx.cancel.is_cancelled() {
            return ToolResult::interrupted(format!(
                "`{NAME}` was interrupted before it read anything."
            ));
        }
        let Some(call) = cx.call.clone() else {
            return ToolResult::error(format!(
                "`{NAME}` reads an extension's files only as a call of a turn, whose person can \
                 be asked."
            ));
        };
        let loaded = self.parts.scripts.extensions();
        let users = loaded.iter().find(|one| {
            one.name() == name && one.approved().source == cineris_ext::source::Source::User
        });
        let Some(extension) = users else {
            if loaded.iter().any(|one| {
                one.name() == name && one.approved().source == cineris_ext::source::Source::Project
            }) {
                return ToolResult::denied(format!(
                    "`{shown}` is this project's extension, in `.cineris/extensions/` of the \
                     workspace: read its files there with `read`. `source` reads only the \
                     person's own extensions."
                ));
            }
            let why = self
                .parts
                .scripts
                .why_not_loaded(name)
                .map(|why| format!(" It is not loaded in this session: {why}"))
                .unwrap_or_default();
            return ToolResult::denied(format!(
                "No extension of the person's own named `{shown}` stands approved in this \
                 session, so nothing was read.{why} Only the files of a version they approved \
                 are given, never a held or changed one."
            ));
        };
        let loaded_hash = extension.approved().hash;
        let Some(core) = self.parts.core.upgrade() else {
            return ToolResult::error("The harness is ending, so nothing was read.".to_owned());
        };
        let Some(verifier) = core.person.verifier() else {
            return ToolResult::denied(
                "The person's approvals are not open in this session, so which version of it \
                 they approve cannot be read, and nothing was read."
                    .to_owned(),
            );
        };
        drop(core);
        let (Some(pins), Some(state)) = (self.parts.pins.clone(), self.parts.state.clone()) else {
            return ToolResult::error(
                "This session has no state directory, where the approved versions are kept, so \
                 nothing was read."
                    .to_owned(),
            );
        };
        // The pin that approves it now, read with the open key, and the
        // copy of that version, checked by its hash: never the folder.
        let store = PinStore::new(&pins, Arc::clone(&self.parts.clock));
        let wanted = name.to_owned();
        let read = run_blocking(&cx.cancel, move |_| {
            let pinned = store
                .pins(Some(&verifier))
                .map_err(|error| format!("the person's pins could not be read: {error}"))?
                .get(&TrustResourceKind::Extension, &wanted)
                .map(|pin| pin.hash);
            let Some(hash) = pinned.filter(|hash| *hash == loaded_hash) else {
                return Err(
                    "the version this session loaded is not the one the person's pins approve \
                     now"
                    .to_owned(),
                );
            };
            let copy = super::approving::copies::read(&state, &hash).map_err(|why| {
                format!(
                    "the copy of the version they approved, kept when they approved it, cannot \
                     be read ({why}), and nothing is read from its folder in its place"
                )
            })?;
            let files: Vec<(String, Vec<u8>)> = copy
                .files()
                .map(|(path, content)| (path.to_owned(), content.to_vec()))
                .collect();
            Ok((copy.hash(), files))
        })
        .await;
        let (hash, files) = match read {
            Ok(Ok(read)) => read,
            Ok(Err(why)) => {
                return ToolResult::error(format!("The files of `{shown}` were not read: {why}."));
            }
            Err(_) => {
                return ToolResult::interrupted(format!(
                    "`{NAME}` was interrupted before it read anything."
                ));
            }
        };
        let bytes: usize = files.iter().map(|(_, content)| content.len()).sum();
        let exempt = self
            .proposed
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains(&loaded_hash)
            || self.parts.slot.named_in(&call.turn, name);
        if !exempt {
            let asked = format!(
                "The agent asks to read the files of the extension `{shown}` as you approved \
                 them: {}, sent to the model's provider.",
                files_and_size(files.len(), bytes)
            );
            let question = self.parts.policy.put_to_a_person(
                &call,
                NAME,
                format!("Read the files of the extension `{shown}` as you approved them"),
                serde_json::json!({ "action": "source", "name": name }),
                vec![asked],
            );
            let Some(answered) = cx.cancel.race(question).await else {
                return ToolResult::interrupted(format!(
                    "`{NAME}` was interrupted while the person was asked, and nothing was read."
                ));
            };
            match answered {
                PersonAnswer::Allowed => {}
                PersonAnswer::Denied(note) => {
                    let note = note
                        .as_deref()
                        .map(str::trim)
                        .filter(|note| !note.is_empty())
                        .map(|note| {
                            format!(
                                " Their note, in their words: \"{}\".",
                                shown_to_the_model(note)
                            )
                        })
                        .unwrap_or_default();
                    return ToolResult::denied(format!(
                        "The person did not allow the files of `{shown}` to be read.{note}"
                    ));
                }
                PersonAnswer::Nobody => {
                    return ToolResult::denied(format!(
                        "Reading the files of `{shown}` is asked of the person, and nobody here \
                         can be asked, so nothing was read."
                    ));
                }
                PersonAnswer::Unanswered => {
                    return ToolResult::denied(format!(
                        "Nobody answered in time whether the files of `{shown}` may be read, so \
                         nothing was read."
                    ));
                }
            }
        }
        let mut text = source_heading(name, &hash, files.len(), bytes);
        text.push_str(&source_text(&files));
        ToolResult::success(text)
    }
}

fn interrupted() -> ToolResult {
    ToolResult::interrupted(format!("`{NAME}` was interrupted. {NOTHING_WRITTEN}"))
}

/// What the model is told of a rejection: the person's note, as their
/// words.
fn rejected(name: &str, note: Option<&str>) -> String {
    let note = note.map(str::trim).filter(|note| !note.is_empty());
    match note {
        Some(note) => format!(
            "The person rejected `{}`. Their note, in their words: \"{}\". {NOTHING_WRITTEN} \
             The same proposal is not put to them again in this session.",
            in_code(name),
            shown_to_the_model(note)
        ),
        None => format!(
            "The person rejected `{}`, with no note. {NOTHING_WRITTEN} The same proposal is not \
             put to them again in this session.",
            in_code(name)
        ),
    }
}

/// What the model is told of an approval.
fn approved_result(name: &str, approved: &Approved) -> ToolResult {
    let name = in_code(name);
    let mut lines = vec![if approved.written {
        format!(
            "The person approved `{name}`. It was written to {} and pinned.",
            approved.destination
        )
    } else {
        format!(
            "The person approved `{name}`, and it was pinned, but its folder {} could not be \
             written.",
            approved.destination
        )
    }];
    match &approved.loaded {
        Ok(loaded) => {
            if loaded.tools.is_empty() {
                lines.push("It registered no tools.".to_owned());
            } else {
                lines.push(format!(
                    "Its tools are callable now through `tool_call`, under `{name}/`, each by its \
                     full name: {}.",
                    loaded
                        .tools
                        .iter()
                        .map(|tool| format!("`{}`", in_code(tool)))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            if !loaded.commands.is_empty() {
                lines.push(format!(
                    "Its commands are in the menu: {}.",
                    loaded
                        .commands
                        .iter()
                        .map(|command| format!("`/{}`", in_code(command)))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            if !loaded.hooks.is_empty() {
                lines.push(format!(
                    "Its hooks are on their events from now: {}.",
                    loaded
                        .hooks
                        .iter()
                        .map(|event| format!("`{}`", in_code(event)))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            if loaded.prompt {
                lines.push("Its text joins the system prompt from the next epoch.".to_owned());
            }
        }
        Err(why) => lines.push(format!("It was not loaded in this session: {why}.")),
    }
    if let Some(aside) = &approved.left_aside {
        lines.push(aside.clone());
    }
    ToolResult::success(lines.join(" "))
}

/// Where a review of the extension `name` looks: its destination, the
/// approved copies, and the home directory paths are shown under.
struct ReviewPlaces {
    name: String,
    users: Option<PathBuf>,
    state: Option<StateDir>,
    home: Option<PathBuf>,
}

/// What a review shows of the destination and of the approved version, read
/// at the ask it goes with.
struct ReviewShown {
    destination: String,
    there: ReviewThere,
    approved: Option<ReviewApproved>,
}

impl ReviewPlaces {
    fn of(parts: &ProposeParts, name: &str) -> Self {
        Self {
            name: name.to_owned(),
            users: parts.users.clone(),
            state: parts.state.clone(),
            home: parts.home.clone(),
        }
    }

    /// What is at the destination now, as `cineris ext add` reads it (a
    /// link is not followed, a folder is read unfollowed and hashed), and
    /// the version the user's pins approve now, counted with `verifier`,
    /// with its files from its approved copy. Blocks.
    /// With no key (the approvals locked), nothing the pins approve can be
    /// counted, and no approved version is named.
    fn read(&self, store: &PinStore, verifier: Option<&Verifier>) -> ReviewShown {
        let home = self.home.as_deref();
        let (destination, there) = match &self.users {
            None => (
                String::new(),
                ReviewThere::Unreadable(ReviewThereUnreadable {
                    why: "no configuration directory could be worked out to write it in".to_owned(),
                }),
            ),
            Some(users) => {
                let target = users.join(&self.name);
                (shown_path(&target, home), there_now(&target, home))
            }
        };
        let approved = verifier
            .and_then(|verifier| store.pins(Some(verifier)).ok())
            .and_then(|pins| {
                pins.get(&TrustResourceKind::Extension, &self.name)
                    .map(|pin| pin.hash)
            })
            .map(|hash| ReviewApproved {
                hash: hash.to_hex(),
                files: self
                    .state
                    .as_ref()
                    .and_then(|state| super::approving::copies::read(state, &hash).ok())
                    .map(|copy| {
                        copy.files()
                            .map(|(path, content)| ReviewFile {
                                path: path.to_owned(),
                                text: String::from_utf8_lossy(content).into_owned(),
                            })
                            .collect()
                    }),
            });
        ReviewShown {
            destination,
            there,
            approved,
        }
    }
}

/// What is at `target` now, which a yes replaces. Blocks.
#[expect(
    clippy::disallowed_methods,
    reason = "it looks at the file system on the blocking pool"
)]
fn there_now(target: &Path, home: Option<&Path>) -> ReviewThere {
    match std::fs::symlink_metadata(target) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            ReviewThere::Nothing(Empty {})
        }
        Err(error) => ReviewThere::Unreadable(ReviewThereUnreadable {
            why: visible(&with_paths_shown(&error.to_string(), &[target], home)).into_owned(),
        }),
        Ok(found) if found.file_type().is_symlink() => ReviewThere::Link(Empty {}),
        Ok(found) if found.is_dir() => match Snapshot::read_unfollowed(target).0 {
            Ok(there) => ReviewThere::Folder(ReviewThereFolder {
                hash: there.hash().to_hex(),
            }),
            Err(why) => ReviewThere::Unreadable(ReviewThereUnreadable {
                why: visible(&with_paths_shown(&why.to_string(), &[target], home)).into_owned(),
            }),
        },
        Ok(_) => ReviewThere::File(Empty {}),
    }
}

/// The review of the proposal of `name` and `files`, at `hash`, for the
/// person to sign `pin`, with what a yes replaces, what it registered and
/// its tests.
#[expect(
    clippy::too_many_arguments,
    reason = "each is a part of the review, read at a different step of the call"
)]
fn review_request(
    (session, turn): (&SessionId, Option<&TurnId>),
    name: &str,
    files: &BTreeMap<String, String>,
    hash: &ContentHash,
    pin: Option<&PinProposal>,
    shown: ReviewShown,
    registration: &cineris_ext::registration::Registration,
    report: &Report,
) -> ExtensionReviewRequest {
    ExtensionReviewRequest {
        session_id: session.clone(),
        turn_id: turn.cloned(),
        name: name.to_owned(),
        files: files
            .iter()
            .map(|(path, text)| ReviewFile {
                path: path.clone(),
                text: text.clone(),
            })
            .collect(),
        hash: hash.to_hex(),
        destination: shown.destination,
        there: shown.there,
        approved: shown.approved,
        proposal: pin.map(PinProposal::view),
        summary: pin.map(|pin| pin.summary().to_vec()).unwrap_or_default(),
        registered: ReviewRegistered {
            tools: registration
                .tools
                .iter()
                .map(|tool| ReviewTool {
                    name: tool.name.clone(),
                    description: tool.description.clone(),
                    input_schema: tool.input.clone(),
                    read_only: tool.read_only,
                })
                .collect(),
            commands: registration
                .commands
                .iter()
                .map(|command| ReviewCommand {
                    name: command.name.clone(),
                    description: command.description.clone(),
                    arguments: command.arguments.clone(),
                })
                .collect(),
            hooks: registration
                .hooks
                .iter()
                .map(|hook| ReviewHook {
                    event: hook.event.clone(),
                    sees: cineris_ext::event::Event::parse(&hook.event)
                        .map_or("an event this build does not know", |event| event.sees())
                        .to_owned(),
                    tools: hook.tools.clone(),
                    observe: hook.observe,
                    timeout_ms: hook.timeout_ms,
                })
                .collect(),
        },
        tests: report
            .tests
            .iter()
            .map(|test| ReviewTest {
                name: test.name.clone(),
                passed: test.passed,
                returned: test.returned.clone(),
                expected: test.expected.clone(),
                calls: test
                    .calls
                    .iter()
                    .map(|call| ReviewCall {
                        function: call.function.clone(),
                        arguments: call.arguments.clone(),
                        refused: call.refused.clone(),
                        result: call.answer.as_ref().ok().cloned(),
                        error: call.answer.as_ref().err().cloned(),
                    })
                    .collect(),
                calls_left_out: (test.calls_left_out > 0)
                    .then(|| u64::try_from(test.calls_left_out).unwrap_or(u64::MAX)),
            })
            .collect(),
        changed_outside: false,
    }
}

/// A recording [`Approve`] for the harness's own tests (`test-hooks`): it
/// keeps what each signed yes handed it, and answers as it is told.
#[cfg(feature = "test-hooks")]
pub mod recording {
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex, PoisonError};

    use cineris_ext::cache::Entry;
    use cineris_ext::folder::Snapshot;
    use cineris_protocol::methods::ApprovalProposal;
    use cineris_tools::BoxFuture;

    use super::super::approving::{Approval, Approve, Approved, Loaded, NotApproved};

    /// What one signed yes handed the approval.
    #[derive(Debug, Clone)]
    pub struct Given {
        /// The extension's name.
        pub name: String,
        /// The snapshot to be written.
        pub snapshot: Snapshot,
        /// What it registered.
        pub entry: Entry,
        /// The proposal signed, as the review carried it.
        pub proposal: ApprovalProposal,
        /// The signature, as hexadecimal.
        pub signature: String,
    }

    /// What the recorder answers to a yes.
    #[derive(Debug, Clone)]
    pub enum Then {
        /// Approved, written to this place, and loaded with these tools.
        Approved {
            /// Where it was written.
            destination: String,
            /// Its tools' full names.
            tools: Vec<String>,
        },
        /// The user's pins moved meanwhile.
        Moved,
        /// The store refused the signature.
        NotSigned,
        /// It failed, for this reason.
        Failed(String),
    }

    /// A recording approval: the core's sessions hand it every signed yes
    /// (`Core::approve_with`).
    #[derive(Debug, Default)]
    pub struct Recorder {
        given: Mutex<Vec<Given>>,
        then: Mutex<VecDeque<Then>>,
    }

    impl Recorder {
        /// A recorder that answers each yes with the next of `then`, and
        /// fails once they are used up.
        #[must_use]
        pub fn answering(then: impl IntoIterator<Item = Then>) -> Arc<Self> {
            Arc::new(Self {
                given: Mutex::new(Vec::new()),
                then: Mutex::new(then.into_iter().collect()),
            })
        }

        /// What each yes handed it, in order.
        #[must_use]
        pub fn given(&self) -> Vec<Given> {
            self.given
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        }
    }

    impl Approve for Recorder {
        fn approve(&self, approval: Approval) -> BoxFuture<'_, Result<Approved, NotApproved>> {
            self.given
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(Given {
                    name: approval.name,
                    snapshot: approval.snapshot,
                    entry: approval.entry,
                    proposal: approval.proposal.view(),
                    signature: approval.signature.to_string(),
                });
            let then = self
                .then
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .pop_front();
            Box::pin(async move {
                match then {
                    Some(Then::Approved { destination, tools }) => Ok(Approved {
                        destination,
                        written: true,
                        loaded: Ok(Loaded {
                            tools,
                            ..Loaded::default()
                        }),
                        left_aside: None,
                        at_next_turn: false,
                    }),
                    Some(Then::Moved) => Err(NotApproved::Moved("the pins moved".to_owned())),
                    Some(Then::NotSigned) => {
                        Err(NotApproved::NotSigned("not the person's".to_owned()))
                    }
                    Some(Then::Failed(why)) => Err(NotApproved::Failed(why)),
                    None => Err(NotApproved::Failed("the recorder has no answer".to_owned())),
                }
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::approving::{Approved, Loaded};
    use super::{
        Call, MAX_ARGUMENT_BYTES, approved_result, files_and_size, read_arguments, schema,
        source_heading, source_text,
    };

    /// The model is told the folder was written only when it was: an
    /// approval whose folder could not be written says it is pinned, and
    /// why it is not loaded.
    #[test]
    fn the_result_says_the_folder_was_written_only_when_it_was() {
        let approved = |written, loaded| Approved {
            destination: "`~/.config/cineris/extensions/probe`".to_owned(),
            written,
            loaded,
            left_aside: None,
            at_next_turn: false,
        };
        let text = approved_result("probe", &approved(true, Ok(Loaded::default()))).text();
        assert!(text.contains("It was written to"), "{text}");
        let text = approved_result(
            "probe",
            &approved(
                false,
                Err("its folder is not as you approved it".to_owned()),
            ),
        )
        .text();
        assert!(!text.contains("It was written to"), "{text}");
        assert!(text.contains("could not be written"), "{text}");
        assert!(text.contains("not as you approved it"), "{text}");
    }

    /// The schema's text reads, as the value it was written as with `json!`
    /// before: the definition the model is given is the same, byte for byte.
    #[test]
    fn the_schema_is_the_text_read() {
        let written = json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["propose", "source"],
                    "description": "`propose`, the default, or `source`."
                },
                "name": {
                    "type": "string",
                    "description": "The extension's name, as its manifest gives it."
                },
                "files": {
                    "type": "array",
                    "description": "Every file of the extension, whole.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "path": { "type": "string" },
                            "text": { "type": "string" }
                        },
                        "required": ["path", "text"],
                        "additionalProperties": false
                    }
                },
                "tests": {
                    "type": "array",
                    "description": "At most 32 tests, run before the person is asked.",
                    "items": {
                        "type": "object",
                        "properties": {
                            "name": { "type": "string" },
                            "target": { "type": "object" },
                            "input": {},
                            "answers": { "type": "array", "items": { "type": "object" } },
                            "expect": { "type": "object" }
                        },
                        "required": ["name", "target"],
                        "additionalProperties": false
                    }
                }
            },
            "required": ["name"],
            "additionalProperties": false
        });
        assert_eq!(schema(), written);
        assert_eq!(
            serde_json::to_string(&schema()).unwrap(),
            serde_json::to_string(&written).unwrap()
        );
    }

    fn of_size(text: usize) -> serde_json::Value {
        json!({
            "name": "probe",
            "files": [{ "path": "big.txt", "text": "x".repeat(text) }],
        })
    }

    /// Arguments over 512 KiB are refused before they are read; at the cap
    /// they are read. (A model's stream ends well before, at its output's
    /// limit, so the loop's own test cannot reach the cap.)
    #[test]
    fn arguments_over_512_kib_are_refused() {
        let overhead = serde_json::to_vec(&of_size(0)).unwrap().len();
        let at_the_cap = of_size(MAX_ARGUMENT_BYTES - overhead);
        assert_eq!(
            serde_json::to_vec(&at_the_cap).unwrap().len(),
            MAX_ARGUMENT_BYTES
        );
        assert!(read_arguments(&at_the_cap).is_ok());
        let over = of_size(MAX_ARGUMENT_BYTES - overhead + 1);
        let refused = read_arguments(&over).unwrap_err().to_string();
        assert!(refused.contains("at most 512 KiB"), "{refused}");
    }

    /// Tests that are not tests are refused with the reader's words alone,
    /// the same words a reading of the JSON value gives: no line or column
    /// of a text the model never wrote.
    #[test]
    fn tests_that_are_not_tests_are_refused_without_a_place() {
        for tests in [
            json!([{ "target": { "tool": "t" } }]),
            json!([{ "target": { "tool": "t" }, "input": {}, "unknown": 1 }]),
            json!("not a list"),
        ] {
            let refused = read_arguments(&json!({ "name": "p", "files": [], "tests": tests }))
                .unwrap_err()
                .to_string();
            let from_value = serde_json::from_value::<Vec<cineris_ext::checks::Test>>(tests)
                .unwrap_err()
                .to_string();
            assert!(!refused.contains(" at line "), "{refused}");
            assert!(
                refused.contains(&cineris_ext::checks::shown_to_the_model(&from_value)),
                "{refused}\n{from_value}"
            );
        }
    }

    /// A field the schema does not have, an action other than `propose`
    /// or `source`, and a file given twice are refused.
    #[test]
    fn arguments_are_read_strictly() {
        for (case, arguments) in [
            (
                "unknown field",
                json!({ "name": "p", "files": [], "source": "x" }),
            ),
            (
                "action",
                json!({ "name": "p", "files": [], "action": "fetch" }),
            ),
            (
                "twice",
                json!({ "name": "p", "files": [
                    { "path": "a", "text": "" }, { "path": "a", "text": "" }
                ] }),
            ),
            ("no name", json!({ "files": [] })),
        ] {
            assert!(read_arguments(&arguments).is_err(), "{case}");
        }
        assert!(read_arguments(&json!({ "name": "p", "files": [], "action": "propose" })).is_ok());
    }

    /// `source` names the extension and nothing else: a read with files or
    /// tests is refused, and one without a name; with its name alone it is
    /// a read of that name, never a proposal.
    #[test]
    fn a_source_read_takes_its_name_alone() {
        match read_arguments(&json!({ "action": "source", "name": "tracker" })) {
            Ok(Call::Source { name }) => assert_eq!(name, "tracker"),
            other => panic!("{other:?}"),
        }
        for (case, arguments) in [
            (
                "files",
                json!({ "action": "source", "name": "p", "files": [] }),
            ),
            (
                "tests",
                json!({ "action": "source", "name": "p", "tests": [] }),
            ),
            ("no name", json!({ "action": "source" })),
        ] {
            assert!(read_arguments(&arguments).is_err(), "{case}");
        }
        assert!(matches!(
            read_arguments(&json!({ "name": "p", "files": [] })),
            Ok(Call::Propose(_))
        ));
    }

    /// The question says how many files and how much a read sends: bytes
    /// under a KiB, KiB rounded up from there.
    #[test]
    fn the_question_counts_the_files_and_their_size() {
        assert_eq!(files_and_size(1, 10), "1 file, 10 bytes");
        assert_eq!(files_and_size(2, 1023), "2 files, 1023 bytes");
        assert_eq!(files_and_size(2, 1024), "2 files, 1 KiB");
        assert_eq!(files_and_size(3, 12 * 1024 - 100), "3 files, 12 KiB");
        assert_eq!(files_and_size(3, 12 * 1024 + 1), "3 files, 13 KiB");
    }

    /// What a read gives is made visible before it reaches the model: each
    /// character that acts unseen written as its escape, a variation
    /// selector included (even after a letter, where the screen would keep
    /// it), a line's own breaks and tabs kept; a file that is not text is
    /// named, and none of it given. The heading says these are the approved
    /// files, by their version.
    #[test]
    fn the_files_given_are_made_visible() {
        let files = vec![
            (
                "main.js".to_owned(),
                "if (a\u{202e}) {\n\treturn 1;\u{200b}\r\n}\nconst b = 'a\u{fe0f}';\n"
                    .as_bytes()
                    .to_vec(),
            ),
            ("icon.bin".to_owned(), vec![0xff, 0xfe, 0x00]),
        ];
        let text = source_text(&files);
        assert!(text.contains("--- `main.js` ---\n"), "{text}");
        assert!(
            text.contains("if (a\\u{202e}) {\n\treturn 1;\\u{200b}\\r\n}"),
            "{text}"
        );
        assert!(text.contains("'a\\u{fe0f}'"), "{text}");
        assert!(
            text.contains("--- `icon.bin`: not text, 3 bytes, not shown ---"),
            "{text}"
        );
        for unseen in ['\u{202e}', '\u{200b}', '\u{fe0f}', '\r', '\u{ff}'] {
            assert!(!text.contains(unseen), "{unseen:?} in {text}");
        }
        let hash = cineris_base::ContentHash::of(b"version");
        let heading = source_heading("tracker", &hash, 3, 12 * 1024);
        assert!(
            heading.contains("`tracker` as the person approved them"),
            "{heading}"
        );
        assert!(heading.contains(&hash.to_string()), "{heading}");
        assert!(heading.contains("3 files, 12 KiB"), "{heading}");
        assert!(heading.contains("not from its folder"), "{heading}");
    }
}
