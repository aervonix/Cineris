//! Methods: every request one side can make of the other, with its
//! parameters and its result (`docs/architecture/11-rpc-protocol.md`).
//!
//! [`Op`] is what a front end asks of the core, and [`OpResult`] the answer.
//! [`ServerRequest`] is what the core asks of a front end, and
//! [`ServerResponse`] the answer. In-process front ends pass these values
//! over channels. `cineris-rpc` carries the same values as JSON-RPC requests
//! and responses, using [`Op::from_wire`] and its companions, and adds no
//! behaviour of its own.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::event::SessionEvent;
use crate::ids::{
    ApprovalId, ArtifactId, CallId, EntryId, ItemId, ProjectKey, ProviderId, SessionId, Timestamp,
    TurnId,
};
use crate::item::{Delivery, HookReason, Item, Plan, ReplacedArguments};
use crate::jsonrpc::{self, ErrorObject, Notification, Request, RequestId};
use crate::lease::{Effect, Rule};
use crate::message::Part;
use crate::model::ModelInfo;
use crate::open::{open_enum, open_union};
use crate::project::{DetectedCommand, EntryChange, NewEntry, PlanEdit, ProjectEntry};
use crate::session::{SandboxStatus, SessionSettings, SessionState, SessionSummary};
use crate::usage::{ProviderLimits, SessionUsage, UsageGroup, UsageRange, UsageReport};

/// The protocol version this build speaks. It changes only for a breaking
/// change. Everything else is added under a capability.
pub const PROTOCOL_VERSION: u32 = 1;

/// Every protocol version this build can speak, oldest first.
pub const SUPPORTED_PROTOCOL_VERSIONS: &[u32] = &[1];

/// The method of the one notification the server sends: a [`SessionEvent`].
pub const SESSION_EVENT: &str = "session/event";

/// The prefix of experimental methods, which may change without a version
/// bump. A client opts in to each by name in `initialize`.
pub const EXPERIMENTAL_PREFIX: &str = "x/";

/// A result with nothing in it. Written as `{}`, so fields can be added later.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Empty {}

// ---------------------------------------------------------------- handshake

open_enum! {
    /// What a client is to the sessions it opens.
    pub enum ClientRole {
        /// A person's front end. It receives approval and question requests,
        /// and its answer is final.
        User => "user",
        /// Another session's orchestration layer, driving this session. It
        /// receives requests first when no user has answered, and may answer
        /// only within its own grant. A session has at most one.
        Supervisor => "supervisor",
        /// Something that only watches. It is never asked anything.
        Observer => "observer",
    }
}

/// The name and version of one side of a connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PeerInfo {
    /// The program's name.
    pub name: String,
    /// Its version.
    pub version: String,
}

/// What a client can handle. A capability that is absent is `false`: the
/// server never sends what the client did not ask for.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ClientCapabilities {
    /// It answers `approval/request`.
    #[serde(default)]
    pub approvals: bool,
    /// It answers `question/ask`.
    #[serde(default)]
    pub questions: bool,
    /// It answers `trust/request`.
    #[serde(default)]
    pub trust: bool,
    /// It answers `extension/review` (since step 29): it can show a
    /// self-written extension's proposal whole and sign the person's yes
    /// with the key their password makes. Absent: `false`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub reviews: bool,
    /// It wants `item.delta` events.
    #[serde(default)]
    pub deltas: bool,
    /// The experimental features it opts in to, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub experimental: Vec<String>,
}

/// What a server offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ServerCapabilities {
    /// It stores sessions.
    #[serde(default)]
    pub sessions: bool,
    /// It was built with the MCP client.
    #[serde(default)]
    pub mcp: bool,
    /// It was built with extensions.
    #[serde(default)]
    pub extensions: bool,
    /// Whether its sandbox confines commands.
    pub sandbox: SandboxStatus,
    /// The experimental features it turned on for this connection: the ones
    /// the client asked for that it has.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub experimental: Vec<String>,
    /// Whether the person's approvals are open in the server when it
    /// answers `initialize` (since the signed approvals step): a password
    /// typed at the server's own terminal opened them. With them closed no
    /// yes the person signs can be kept there, and a front end that signs
    /// on its own side (`cineris attach`) says so rather than ask for the
    /// password. It informs and is not enforced: the server checks each
    /// signature itself. Absent is `false`.
    #[serde(default, skip_serializing_if = "is_false")]
    pub approvals_open: bool,
}

/// The first request on a connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct InitializeParams {
    /// The newest protocol version the client speaks.
    pub protocol_version: u32,
    /// The oldest protocol version the client speaks. Absent: only
    /// `protocol_version`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_protocol_version: Option<u32>,
    /// The client.
    pub client: PeerInfo,
    /// The client's role.
    pub role: ClientRole,
    /// What the client can handle.
    #[serde(default)]
    pub capabilities: ClientCapabilities,
}

/// The server's answer to `initialize`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct InitializeResult {
    /// The version the connection uses: the newest one both sides speak.
    pub protocol_version: u32,
    /// The server.
    pub server: PeerInfo,
    /// What the server offers.
    pub capabilities: ServerCapabilities,
}

/// The newest version in `supported` that lies within the client's range.
/// `None` means the two sides have no version in common, and `initialize`
/// fails with the code `unsupported_protocol_version`.
#[must_use]
pub fn negotiate_version(params: &InitializeParams, supported: &[u32]) -> Option<u32> {
    let newest = params.protocol_version;
    let oldest = params.min_protocol_version.unwrap_or(newest).min(newest);
    supported
        .iter()
        .copied()
        .filter(|version| (oldest..=newest).contains(version))
        .max()
}

// ----------------------------------------------------------------- sessions

/// Names a session: the parameters of every method that takes nothing else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SessionRef {
    /// The session.
    pub session_id: SessionId,
}

/// A result that is the session's state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SessionResult {
    /// The session's state.
    pub session: SessionState,
}

/// `session/new`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SessionNewParams {
    /// The workspace root: an absolute path on the server's machine.
    pub workspace: String,
    /// Where the session's commands start when they name no directory: an
    /// absolute path inside `workspace` (the directory the person started
    /// the harness in, below the root it found). Absent: the root. Kept in
    /// the session's log, so that a resumed session starts there too (since
    /// the follow-ups of step 23).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// The settings to start with. Anything absent comes from configuration.
    #[serde(default)]
    pub settings: SessionSettings,
    /// A title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Configuration overrides for this session, as the configuration file
    /// would have them. They rank as command-line flags do.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub config: Map<String, Value>,
    /// Whether to keep the session in memory only, with no log.
    #[serde(default)]
    pub ephemeral: bool,
}

/// `session/list`
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SessionListParams {
    /// Only sessions of this workspace. Absent: every workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// The most sessions to return.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// Where to continue: the `next_cursor` of the page before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

/// The result of `session/list`: the session added to last first (by
/// `updated_at`, the id breaking a tie), not the one made last.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SessionListResult {
    /// The sessions.
    pub sessions: Vec<SessionSummary>,
    /// Present when there are more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// `session/read`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SessionReadParams {
    /// The session.
    pub session_id: SessionId,
    /// Read only this item. An item in progress comes back with the content
    /// it has so far.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<ItemId>,
    /// The most items to return.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// Where to continue: the `next_cursor` of the page before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// For an export (since step 25): every item's text masked by the
    /// core's own secret filter, as the session log's writer masks it, the
    /// provider's blocks (`raw`) left out, and the items still in progress
    /// left out (named in `incomplete`). A session kept only in memory is
    /// masked the same. The result says it was masked (its `redacted`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub redacted: bool,
}

/// The result of `session/read`: items of the active branch, oldest first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SessionReadResult {
    /// The items.
    pub items: Vec<Item>,
    /// The ones among them that are still in progress.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub incomplete: Vec<ItemId>,
    /// Present when there are more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
    /// The `seq` of the last event sent for the session when the items were
    /// read. Events after it are not in this result.
    pub seq: u64,
    /// With `redacted`: how many values are masked in `items`, by the log
    /// as it was written or as they were read (since step 25).
    #[serde(default, skip_serializing_if = "masked_none")]
    pub masked: u32,
    /// The items were masked for an export, as `redacted` asked (since
    /// step 25). A client that asked for `redacted` writes nothing without
    /// it: a server that does not know the field reads the items unmasked,
    /// and its result reads `false` here.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub redacted: bool,
}

/// `session/fork`. Names where the new session ends by at most one of
/// `at` and `before`; with neither it keeps all of the session. Both are
/// refused (`invalid_params`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SessionForkParams {
    /// The session to fork.
    pub session_id: SessionId,
    /// The last item the new session keeps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<ItemId>,
    /// The item the new session ends just before (since step 25): it keeps
    /// what the session's log holds before that item's entry, and nothing
    /// of the item or after it. The id of a prompt that began a turn forks
    /// from before the turn's first entry: what the turn recorded before
    /// its prompt (the notices that waited for it, the epoch's map) is left
    /// out with it, and whatever the log holds between the turn before and
    /// the turn (that turn's last checkpoint, a plan the person edited) is
    /// kept. A core from before step 25 ignores it, and forks all of the
    /// session: its result's `before` is then absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<ItemId>,
}

/// The result of `session/fork`: the new session's state, and where it
/// ends when it was asked to end before an item (since the review of the
/// fixes of step 25's second pull request).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SessionForkResult {
    /// The new session's state.
    pub session: SessionState,
    /// The `before` of the request, given back when the new session ends
    /// just before that item. A client that asked for `before` takes a
    /// result without it for a fork of all of the session: a core that
    /// does not know the field ignores it, and forks all of the session,
    /// as `session/read`'s `redacted` is given back for the same reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<ItemId>,
}

/// `session/rewind`: moves the active branch back to an item, or to just
/// before one, putting files back if asked. The point is named by exactly
/// one of `to` and `before`: both, or neither, are refused
/// (`invalid_params`).
///
/// **It may ask a question** (since step 23). With `restore_files`, a file
/// edited since the harness left it is put back only if the person says so:
/// the session's `user` clients that answer questions are put one
/// `question/ask` naming those files, with the choices "Put them back" and
/// "Keep them as they are". No client to ask, no answer, a client that goes
/// away, the session's close and the core's end all keep the files. The
/// result comes once the question is settled; a session closed meanwhile is
/// not moved back (`session_not_open`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SessionRewindParams {
    /// The session.
    pub session_id: SessionId,
    /// The last item to keep on the active branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<ItemId>,
    /// The item of the active branch to go back to just before (since step
    /// 25): the active position becomes the entry the item's own follows,
    /// and everything from the item on is undone, nothing before it. The id
    /// of a prompt that began a turn goes back to before the turn's first
    /// entry, where `session/undo` goes back to when that turn is the last:
    /// the turn and every later one are undone, what the turn recorded
    /// before its prompt (the notices that waited for it, the epoch's map)
    /// with them, and what the log holds between the turn before and the
    /// turn (that turn's last checkpoint, a plan the person edited) is kept.
    /// A core from before step 25 refuses a rewind with `before` alone, for
    /// want of `to`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<ItemId>,
    /// Whether to put files back as they were at that point, from the
    /// snapshots of the turns that are undone.
    #[serde(default)]
    pub restore_files: bool,
    /// The `mark` of the plan `session/rewind_plan` gave, which the person
    /// was shown (since step 25). The plan is made again, and the rewind is
    /// refused (`plan_changed`), changing nothing, when it is not that one:
    /// when the point it goes back to, the active position it goes back
    /// from or its turns differ, and with `restore_files` also when what it
    /// would do to any file does. Absent: no plan is checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
}

/// `session/rewind_plan`: what `session/rewind` to the same point would do
/// now, changing nothing (since step 25). A front end shows it before it
/// asks whether to put files back: the turns it would undo, and each file
/// they changed with what it would go back to. The point is named as the
/// rewind names it, by exactly one of `to` and `before`. Refused as
/// `session/rewind` would be: `invalid_params` for both or neither,
/// `role_not_allowed` for an observer, `session_not_stored` for a session
/// with no log, `unknown_item`, `turn_running` while a turn runs, and
/// `history_changing` while another change of the history is under way (a
/// rewind's question still open).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SessionRewindPlanParams {
    /// The session.
    pub session_id: SessionId,
    /// The last item the rewind would keep on the active branch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<ItemId>,
    /// The item of the active branch the rewind would go back to just
    /// before, as `session/rewind`'s `before`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<ItemId>,
}

/// The result of `session/rewind_plan`: the plan the core would carry out
/// (`docs/architecture/07-sessions-and-context.md`, "Snapshots and undo").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SessionRewindPlanResult {
    /// The turns it would undo, wholly or in part, oldest first.
    pub turns: Vec<TurnId>,
    /// The files those turns changed, by name.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<RewindFile>,
    /// A checkpoint of those turns cannot be read: what they changed is not
    /// wholly known, and no file would be put back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unreadable: bool,
    /// The plan in a few characters: given back as `session/rewind`'s
    /// `plan`, it has that rewind refused when the plan has changed since.
    /// It holds the point the rewind goes back to, the active position it
    /// goes back from, the turns it undoes and what it does to each file.
    pub mark: String,
}

/// One file of a rewind's plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RewindFile {
    /// The file as the session's checkpoints name it: relative to the
    /// workspace's root, or absolute outside it.
    pub path: String,
    /// What it would go back to.
    pub to: RewindTarget,
    /// Whether it can be put back now.
    pub status: RewindFileStatus,
    /// Why it cannot be put back, when `status` is `cannot`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why_not: Option<RewindWhyNot>,
}

open_enum! {
    /// What a rewind would put a file back to.
    pub enum RewindTarget {
        /// Its content before the turns undone.
        Content => "content",
        /// No file: it did not exist then, and would be removed.
        Removed => "removed",
        /// Not known: a command changed it, and what it held before was
        /// not recorded. It is never removed or overwritten.
        NotRecorded => "not_recorded",
    }
}

open_enum! {
    /// Whether a file of a rewind's plan can be put back now.
    pub enum RewindFileStatus {
        /// It is as the harness left it: putting it back is safe.
        AsLeft => "as_left",
        /// It is already as it would be put back.
        Already => "already",
        /// It was changed after the harness left it: the rewind asks before
        /// it puts it back, and keeps it unless told otherwise.
        EditedSince => "edited_since",
        /// It cannot be put back, and is left as it is: `why_not` says why.
        Cannot => "cannot",
    }
}

open_enum! {
    /// Why a file of a rewind's plan cannot be put back.
    pub enum RewindWhyNot {
        /// What it held before is not known.
        NotRecorded => "not_recorded",
        /// Its earlier content was too large to keep.
        TooLarge => "too_large",
        /// Its earlier content is no longer in the session's store.
        Missing => "missing",
        /// A checkpoint of the turns undone cannot be read.
        Unreadable => "unreadable",
        /// A directory on its way, or the file itself, is now a link.
        ThroughALink => "through_a_link",
    }
}

/// `session/undo`: steps back before the session's last turn, its first
/// included, and records the step as an undo (since step 23).
///
/// **It may ask a question** (since step 23). With `restore_files`, a file
/// edited since the harness left it is put back only if the person says so:
/// the session's `user` clients that answer questions are put one
/// `question/ask` naming those files, with the choices "Put them back" and
/// "Keep them as they are". No client to ask, no answer, a client that goes
/// away, the session's close and the core's end all keep the files. The
/// result comes once the question is settled; a session closed meanwhile is
/// not moved back (`session_not_open`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SessionUndoParams {
    /// The session.
    pub session_id: SessionId,
    /// Whether to put files back as they were before the turn, from its
    /// snapshots.
    #[serde(default)]
    pub restore_files: bool,
}

/// `workspace/files`: the paths of a session's workspace, for a front end's
/// file completion (since step 23).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WorkspaceFilesParams {
    /// The session.
    pub session_id: SessionId,
    /// The most paths to return. Absent: the server's own limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

/// The result of `workspace/files`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WorkspaceFilesResult {
    /// The files, relative to the workspace's root with `/` between parts,
    /// the most recently changed first, as the ignore rules and the
    /// session's read rules leave them.
    pub paths: Vec<String>,
    /// Whether there were more than the limit.
    #[serde(default)]
    pub truncated: bool,
}

/// `project/detect`: the build, test and check commands a session's project
/// names in its own files (`Cargo.toml`, `package.json`'s scripts, a
/// `Makefile`'s targets, `go.mod`, `pyproject.toml`), for the first run's
/// last step (since step 25). A read, beside the lane, for any client that
/// has the session open, as `workspace/files` is: the files are read
/// through the session's path resolver and its read rules, and nothing is
/// kept, learned or run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProjectDetectParams {
    /// The session.
    pub session_id: SessionId,
}

/// The result of `project/detect`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProjectDetectResult {
    /// The commands found, by file in the order the files are looked at,
    /// each named once. Only lines of plain words that the command
    /// observer classes as a build, a test run or a check are given.
    pub commands: Vec<DetectedCommand>,
}

/// `session/compact`: an idle session compacts in a turn of its own that
/// sends nothing else; a running one at its next safe boundary. A turn
/// whose last request is under way has none left: when it ends, the turn
/// that follows takes the compaction at its first boundary, and when none
/// follows, a turn that only compacts runs. An interrupt drops it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SessionCompactParams {
    /// The session.
    pub session_id: SessionId,
    /// What the summary should keep in particular.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<String>,
}

/// `session/set`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SessionSetParams {
    /// The session.
    pub session_id: SessionId,
    /// What to change. Anything absent stays as it is.
    pub settings: SessionSettings,
}

// -------------------------------------------------------------------- turns

/// `turn/start`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TurnStartParams {
    /// The session.
    pub session_id: SessionId,
    /// The prompt: text and images.
    pub input: Vec<Part>,
    /// How to deliver it if a turn is running. Required then, and ignored
    /// when the session is idle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<Delivery>,
    /// A command to send in place of a prompt written out (since step 28):
    /// the core expands it, and the expanded text is the prompt, before
    /// any `prompt.submit` hook sees it. `input` then holds text parts
    /// only, or none: their text follows the expanded text, after a blank
    /// line, in the one prompt the hooks see (headless mode's standard
    /// input); an image or any other part is refused (`invalid_prompt`). A
    /// server that answers `commands/list` reads it; one that does not
    /// would take `input` alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<CommandCall>,
}

/// A command named in `turn/start` (since step 28).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CommandCall {
    /// Its name, as `commands/list` gives it, without the `/`.
    pub name: String,
    /// What was typed after the name: its arguments, as words, a word in
    /// double quotes holding spaces, and `name=value` for an argument by
    /// its name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub args: String,
}

/// `commands/list` (since step 28).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CommandsListParams {
    /// The session whose commands they are: its workspace's and the
    /// user's, and those of the extensions it has loaded.
    pub session_id: SessionId,
}

/// The result of `commands/list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CommandsListResult {
    /// The commands that may be sent, by name.
    pub commands: Vec<CommandInfo>,
    /// The commands found that are not used, and why.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_used: Vec<CommandNotUsed>,
}

/// One command `commands/list` gives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CommandInfo {
    /// Its name, without the `/`.
    pub name: String,
    /// Whose it is.
    pub source: crate::item::CommandSource,
    /// The extension whose script handles it, for an extension's command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extension: Option<String>,
    /// Its description, for a menu. Empty when it gives none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// The arguments it names, in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arguments: Vec<CommandArgument>,
    /// Its file, relative to the workspace for a project's, under `~` for
    /// the user's; absent for an extension's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// An argument a command names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CommandArgument {
    /// Its name.
    pub name: String,
    /// What it is when it is not given, if anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
}

/// A command found and not used, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CommandNotUsed {
    /// Its name, as it would be typed; empty when the file's name is none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Whose it is.
    pub source: crate::item::CommandSource,
    /// The extension it is of, for an extension's command.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extension: Option<String>,
    /// Its file, or the folder left out, as [`CommandInfo::path`] shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Why it is not used, in a sentence.
    pub reason: String,
}

open_enum! {
    /// What became of a prompt.
    pub enum Disposition {
        /// It started a turn.
        Started => "started",
        /// It will be delivered at the next safe boundary of the running turn.
        Steering => "steering",
        /// It will become a turn after the running one.
        Queued => "queued",
    }
}

/// The result of `turn/start`. It means "accepted": the turn ends with the
/// `turn.completed` event, and the result never carries the model's answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TurnStartResult {
    /// The turn the prompt belongs to: the one it started, the running one
    /// it steers, or the one it will start.
    pub turn_id: TurnId,
    /// What became of the prompt.
    pub disposition: Disposition,
}

/// `turn/interrupt`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TurnInterruptParams {
    /// The session.
    pub session_id: SessionId,
    /// Whether to stop running commands at once, without the polite
    /// interrupt and the grace that normally come first: what a second
    /// interrupt means. Absent or `false` is the ordinary interrupt, which
    /// stays safe to send twice.
    #[serde(default, skip_serializing_if = "is_false")]
    pub now: bool,
}

impl TurnInterruptParams {
    /// The ordinary interrupt of `session_id`'s running turn.
    #[must_use]
    pub fn new(session_id: SessionId) -> Self {
        Self {
            session_id,
            now: false,
        }
    }

    /// The interrupt that also kills running commands at once.
    #[must_use]
    pub fn now(session_id: SessionId) -> Self {
        Self {
            session_id,
            now: true,
        }
    }
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "the signature serde's `skip_serializing_if` calls"
)]
fn is_false(value: &bool) -> bool {
    !*value
}

/// The result of `turn/interrupt`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TurnInterruptResult {
    /// Whether a turn was running.
    #[serde(default)]
    pub interrupted: bool,
    /// Steering prompts that had not been delivered, handed back so the
    /// front end can put them in its editor. Queued prompts stay queued.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub undelivered: Vec<Vec<Part>>,
    /// Beside `undelivered`, one for each of its messages, when any came
    /// from a command (since step 28): the command it came from, or `null`.
    /// A front end puts back `/name args` for one, in place of its expanded
    /// text. Absent when none did.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub undelivered_commands: Vec<Option<crate::item::PromptCommand>>,
}

// ---------------------------------------------------- plan, usage, project

/// A result that is the plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PlanResult {
    /// The plan now.
    pub plan: Plan,
}

/// `plan/update`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PlanUpdateParams {
    /// The session.
    pub session_id: SessionId,
    /// The edits, applied in order.
    pub edits: Vec<PlanEdit>,
}

/// The result of `usage/get`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct UsageGetResult {
    /// The session's usage now.
    pub usage: SessionUsage,
}

/// `usage/report`. It reads local data only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct UsageReportParams {
    /// The period.
    pub range: UsageRange,
    /// How to group the rows, outermost first. Empty: by provider, then model.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub group_by: Vec<UsageGroup>,
    /// For the `session` range: the session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<SessionId>,
    /// Only this project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectKey>,
}

/// `usage/refresh`: asks the documented usage endpoint of each provider the
/// user turned the refresh on for (`usage.refresh`), with that provider's
/// own credential. Only a `user` client may call it. Added in step 16.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct UsageRefreshParams {
    /// Only these providers, each of which must be in `usage.refresh`.
    /// Empty: every provider in it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub providers: Vec<ProviderId>,
}

/// The result of `usage/refresh`: one entry for each provider asked.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct UsageRefreshResult {
    /// What each provider answered, in the order of `usage.refresh`.
    pub providers: Vec<RefreshOutcome>,
}

/// What one provider's usage endpoint answered.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct RefreshOutcome {
    /// The provider.
    pub provider: ProviderId,
    /// The figures, when the refresh worked. They are also kept, and
    /// `usage/report` shows them from then on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<ProviderLimits>,
    /// Why it did not. The figures kept from before stay as they were.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<crate::ErrorData>,
}

/// Names a project by a session of it, or by its workspace root. Exactly one
/// is set.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProjectListParams {
    /// A session of the project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<SessionId>,
    /// The project's workspace root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
}

/// A result that is project entries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProjectEntriesResult {
    /// The entries: all of them for `project/list`, the changed ones for
    /// `project/update`.
    pub entries: Vec<ProjectEntry>,
    /// What is wrong with the project's files, each in a sentence: a file
    /// that cannot be read as it is, and what is used in its place. Added
    /// in step 17.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
}

/// `project/update`, and `project/propose` (since the signed approvals'
/// second pull request).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProjectUpdateParams {
    /// A session of the project. Exactly one of this and `workspace` is set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<SessionId>,
    /// The project's workspace root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    /// The changes, applied in order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<EntryChange>,
    /// Entries the user writes, added after the changes. Each is active at
    /// once. Added in step 17.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub add: Vec<NewEntry>,
    /// The person's signature over the proposal `project/propose` gave for
    /// these same changes, 128 lowercase hexadecimal digits (since the
    /// signed approvals' second pull request). A change that grants (one
    /// that would let a command run without asking, or as a check at a
    /// turn's end: an accept, an edit, a promote or an add of a command
    /// entry) is refused without one, and with one that is not the person's
    /// key's over what the change would write now. A change that only
    /// narrows (a disable, a delete) or grants nothing (a fact, a
    /// convention) needs none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    /// The content hash the person was shown for each entry the changes
    /// grant (`ProjectProposeResult::shown`), since the signed approvals'
    /// second pull request: the change is refused when an entry's hash is
    /// another now.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shown: Vec<ShownEntry>,
}

/// An entry as the person was shown it: its id and its content hash,
/// lowercase hexadecimal (since the signed approvals' second pull request).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ShownEntry {
    /// The entry.
    pub id: EntryId,
    /// Its content hash.
    pub hash: String,
}

/// The result of `project/propose` (since the signed approvals' second pull
/// request): what `project/update` with the same changes would write of
/// the project's accepted entries, which the person signs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ProjectProposeResult {
    /// The project's accepted entries as the change would leave them
    /// (`ApprovalProposal::Knowledge`), absent when the change grants
    /// nothing and needs no signature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<ApprovalProposal>,
    /// What the change grants, a line each, for the person to read before
    /// they sign: for every entry that will run without asking, its command
    /// line, its folder and its purpose; and what is taken away for good.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub summary: Vec<String>,
    /// Each entry the change grants as it was shown: given back to
    /// `project/update`, which refuses the change when one is another now.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub shown: Vec<ShownEntry>,
}

// ------------------------------------------- catalog, configuration, status

/// The result of `models/list`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ModelsListResult {
    /// Every model of every configured provider.
    pub models: Vec<ModelInfo>,
}

/// `config/get`
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ConfigGetParams {
    /// The session whose effective configuration is wanted. Absent: the
    /// configuration without any project's layers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<SessionId>,
    /// Only these keys, in dotted form. Empty: everything.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keys: Vec<String>,
}

/// The result of `config/get`.
#[derive(Default, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ConfigGetResult {
    /// The effective configuration, as the configuration file would have it.
    /// Credentials are never in it.
    pub config: Map<String, Value>,
    /// Where each key of `config` came from, by the same dotted key. A key
    /// with no entry has its built-in default. Added in step 24.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub origins: BTreeMap<String, ConfigOrigin>,
    /// The settings profiles that may be chosen for the session (`/profile`):
    /// those the user's and the managed files define, and a project's only
    /// once the project is trusted. Added in step 24.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub profiles: Vec<String>,
    /// The profile in force: the one chosen for the session, or the one the
    /// files select. Added in step 24.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
}

open_enum! {
    /// The layer of the configuration a value came from
    /// (`docs/architecture/08-configuration.md`, "Layers").
    pub enum ConfigLayer {
        /// Built into the harness.
        Default => "default",
        /// The managed file an administrator writes.
        Managed => "managed",
        /// The user's own file.
        User => "user",
        /// The project's committed file.
        Project => "project",
        /// The project's local file, not committed.
        ProjectLocal => "project-local",
        /// A profile, from whichever file defines it.
        Profile => "profile",
        /// An environment variable.
        Environment => "environment",
        /// The command line, or a choice made in the session.
        CommandLine => "command-line",
    }
}

/// Where one value of the configuration came from. Added in step 24.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ConfigOrigin {
    /// The layer.
    pub layer: ConfigLayer,
    /// The file, as a person reads it (`~` for the home directory). Absent
    /// for a layer that is not a file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    /// The line in the file, from 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

/// `config/reload`. Every field may be left out: `{}` reloads every open
/// session and the core's own configuration, whether or not a file
/// changed. Before step 24 it took no parameters.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ConfigReloadParams {
    /// Only this session. Absent: every session this client has open, and
    /// the core's own configuration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<SessionId>,
    /// Load the session with this settings profile (`/profile`). Needs
    /// `session_id`, and a `user` client. The session's own choices of
    /// level, models and speeds give way to the profile's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// Reload only where a file, or the trust store, changed since it was
    /// last looked at: the check a front end makes when the terminal
    /// regains focus or a key is pressed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub changed_only: bool,
}

/// The result of `config/reload`, over every session it reloaded.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ConfigReloadResult {
    /// Keys whose new values are in force.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub applied: Vec<String>,
    /// Keys whose new values wait: for the session's next context epoch
    /// (a compaction, or the session opened again), for sessions opened
    /// from now on, or for the harness to be started again. `notes` says
    /// which.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending: Vec<String>,
    /// What was wrong with a file, or with what a change needs. When this is
    /// not empty the configuration in force stays as it was, except that
    /// trust taken away is taken away.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
    /// What to tell the person, a sentence each: what waits and for what,
    /// what trust held back or took away, which of the session's own
    /// choices a profile replaced. Added in step 24.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// `session/artifact`: a stored artifact of a session, such as the whole
/// output of a check. Added in step 24.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SessionArtifactParams {
    /// The session.
    pub session_id: SessionId,
    /// The artifact.
    pub artifact: ArtifactId,
}

/// The result of `session/artifact`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SessionArtifactResult {
    /// Its text, as stored, up to the server's limit. Not UTF-8 where it is
    /// stored is replaced with `U+FFFD`.
    pub text: String,
    /// Its whole size in bytes.
    pub bytes: u64,
    /// Whether `text` holds less than all of it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cut: bool,
}

/// `workspace/warm`: files a person named with `@` in a prompt not yet
/// sent, to be read ahead into the system's cache. Added in step 24.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct WorkspaceWarmParams {
    /// The session.
    pub session_id: SessionId,
    /// The files, relative to the workspace's root with `/` between parts.
    pub paths: Vec<String>,
}

open_enum! {
    /// How long an approval lasts.
    pub enum ApprovalScope {
        /// Until the session ends. Held in memory.
        Session => "session",
        /// For the project, in the user's per-project state.
        Project => "project",
    }
}

/// An approval the user gave earlier that still applies.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct StoredApproval {
    /// The approval's id.
    pub id: ApprovalId,
    /// The rule it added.
    pub rule: Rule,
    /// How long it lasts.
    pub scope: ApprovalScope,
    /// When it was given.
    pub created_at: Timestamp,
}

/// The result of `permissions/list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PermissionsListResult {
    /// The approvals in force for the session.
    pub approvals: Vec<StoredApproval>,
    /// The approvals the project's file holds that do not count in the
    /// session (since the signed approvals step): not signed by the
    /// person's key at this project, written by an older version, or held
    /// while the person's approvals are not open. Shown as such, never in
    /// force; the person's next signed "always allow" drops them, and they
    /// are never signed again in bulk.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_counting: Vec<StoredApproval>,
}

/// `permissions/revoke`
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PermissionsRevokeParams {
    /// The session.
    pub session_id: SessionId,
    /// The approvals to remove.
    pub ids: Vec<ApprovalId>,
}

open_enum! {
    /// The state of an MCP server or an extension.
    pub enum ComponentState {
        /// Starting.
        Starting => "starting",
        /// Working.
        Ready => "ready",
        /// It failed. `error` says how.
        Failed => "failed",
        /// Turned off in configuration.
        Disabled => "disabled",
        /// Its definition is new or changed, and waits for the user's approval.
        NeedsApproval => "needs_approval",
    }
}

/// The state of one MCP server or one extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ComponentStatus {
    /// Its configured name.
    pub name: String,
    /// Its state.
    pub state: ComponentState,
    /// How many tools it provides.
    #[serde(default)]
    pub tools: u32,
    /// What went wrong, for `failed`; why it waits, for `needs_approval`;
    /// why it is off, for `disabled`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// An extension's: whose it is (since step 28).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<ExtensionSource>,
    /// An extension's: how it stands against its approval, as a session
    /// judges it (since step 28).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standing: Option<ExtensionStanding>,
    /// An extension's: its folder, under `~` for the user's and relative to
    /// the workspace for a project's (since step 28).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// An extension's: the hash of its folder read whole, as it is pinned
    /// (since step 28).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
    /// An extension's: the names of its commands (since step 28).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<String>,
    /// An extension's: its hooks, each its event and the tools it is on
    /// (since step 28).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hooks: Vec<String>,
    /// An extension's: the gating hooks the session holds of it, failing,
    /// while it does not stand as it was approved (since step 28).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gates: Vec<HeldGate>,
}

open_enum! {
    /// Whose an extension is (since step 28).
    pub enum ExtensionSource {
        /// The user's own, in the configuration directory's `extensions`.
        User => "user",
        /// The project's, in the workspace's `.cineris/extensions`.
        Project => "project",
    }
}

open_enum! {
    /// How an extension stands against its approval (since step 28;
    /// `docs/architecture/12-extensions.md`, the table of how a found
    /// extension stands).
    pub enum ExtensionStanding {
        /// Approved at the hash it is found at.
        Approved => "approved",
        /// Approved at another hash: changed since; its gating hooks hold.
        Changed => "changed",
        /// Not approved by anything the person's key signed: never
        /// approved, or named only by a store's held list, whose gating
        /// hooks hold.
        NotApproved => "not_approved",
        /// Turned off in the user's configuration.
        TurnedOff => "turned_off",
        /// The store that holds its approval cannot be read.
        Unjudged => "unjudged",
        /// A project's of a name the user's folder of extensions takes.
        NotUsed => "not_used",
        /// A project's, and the project is not trusted.
        ProjectNotTrusted => "project_not_trusted",
        /// Pinned, and its folder is gone; its gating hooks hold.
        Gone => "gone",
        /// Its folder was found and could not be taken.
        LeftOut => "left_out",
    }
}

/// A gating hook a session holds of an extension that does not stand as it
/// was approved: on its event, its run fails, refusing what it gates
/// (since step 28).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct HeldGate {
    /// The hook's name: `<extension>/hook.<event>`.
    pub hook: String,
    /// Its event: `tool.before` or `prompt.submit`.
    pub event: String,
    /// Why it refuses, with the way out, as the model is told it.
    pub why: String,
}

/// `mcp/status`
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct McpStatusParams {
    /// The session whose servers are asked about, which the client has
    /// open (since step 30). Absent: the user's own servers, as their
    /// entries and approvals stand, none of them started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<SessionId>,
}

/// The result of `mcp/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct McpStatusResult {
    /// The servers.
    pub servers: Vec<ComponentStatus>,
}

/// `extensions/status`
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ExtensionsStatusParams {
    /// The session whose extensions are asked about, which the client has
    /// open (since step 28). Absent: the user's own, as a session with no
    /// project would find them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<SessionId>,
}

/// The result of `extensions/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ExtensionsStatusResult {
    /// The extensions: each the session found, left out or holds a gate
    /// of, with its standing (since step 28).
    pub extensions: Vec<ComponentStatus>,
    /// What could not be read, each a sentence: the user's pins or the trust
    /// store, the two stores of approvals (since step 28).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
}

/// `extensions/review` (since step 29): the person asks to review a user's
/// extension of the session whose files changed outside a proposal (its
/// folder's hash is not its pin's), or that was never approved, so that it
/// can be approved as it is now. Only a `user` client may call it. The
/// core reads the folder once, checks it, and puts `extension/review` to
/// the session's `user` clients that declared `reviews`, marked
/// `changed_outside`; it answers once that review is answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ExtensionsReviewParams {
    /// The session, which the client has open.
    pub session_id: SessionId,
    /// The extension's name: one of the user's own that the session holds.
    pub name: String,
}

/// The result of `extensions/review`: the person's answer to the review it
/// put, or why nothing was approved after it was put. A review that could
/// not be put at all is refused with an error instead.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ExtensionsReviewResult {
    /// Whether the person approved it, signed: pinned, its folder as they
    /// were shown it, and the session settled with it.
    #[serde(default)]
    pub approved: bool,
    /// Without `approved`: whether the person rejected it. Neither: nothing
    /// was approved, for the reason `said` gives (nobody answered, their
    /// front end could not complete the review, the pins could not be
    /// kept).
    #[serde(default, skip_serializing_if = "is_false")]
    pub rejected: bool,
    /// With `rejected`: the person's note, if they gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// What happened, in the core's words, for the front end to show.
    pub said: String,
}

// ---------------------------------------------- server → client requests

/// The detail of an approval for a command.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CommandDetail {
    /// The full command line. Nothing is shortened.
    pub command: String,
    /// The directory it would run in.
    pub cwd: String,
    /// Whether it would run outside the sandbox.
    #[serde(default)]
    pub outside_sandbox: bool,
}

/// The detail of an approval for a change to a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct DiffDetail {
    /// The file.
    pub path: String,
    /// The change, as a unified diff. Empty when it is left out.
    pub diff: String,
    /// Why the diff is left out, in a sentence: it is larger than a request
    /// carries, or the change cannot be worked out before the call runs.
    /// Absent when `diff` is the whole change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub omitted: Option<String>,
}

/// The detail of an approval for access to a path or a host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TargetDetail {
    /// The effect.
    pub effect: Effect,
    /// The path or the host.
    pub target: String,
}

/// The detail of an approval for an extension or MCP tool.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ToolDetail {
    /// The arguments the tool would be called with.
    pub arguments: Value,
}

/// The detail of the question about a call of an MCP server's tool that is
/// held for a person (since step 30): one new since its server was
/// approved, or changed since it was. It is put whatever the rules say, at
/// every level, and only a person answers it: a yes approves this
/// definition, pinned by `hash`, and runs this one call; a no refuses the
/// call. Only `allow_once` and `deny` are offered.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ToolDefinitionDetail {
    /// The tool's full name, `server/tool`.
    pub tool: String,
    /// Its definition as the server sent it (its name, title, description,
    /// schemas and annotations): the server's own text, nothing cleaned,
    /// for a front end to show whole, with what acts unseen made visible.
    pub definition: Value,
    /// The hash a yes pins the definition by.
    pub hash: String,
    /// Whether it is new or changed.
    pub held: ToolHold,
    /// The arguments this call would run with: through `tool_call`, the
    /// ones it passes on to the tool.
    pub arguments: Value,
    /// The pins a yes writes, in order: the change proposed, which the yes
    /// commits and nothing else.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pins: Vec<PinWrite>,
    /// What a yes would write, which the person signs (since the signed
    /// approvals step): the user's pins, or the project's entry, whole, as
    /// they would then be. Absent when the person's approvals are not open
    /// in the session, and then no yes can be kept. A front end that
    /// answers yes rebuilds the bytes signed from it, asks the person for
    /// their password, and answers with the signature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<ApprovalProposal>,
    /// What a yes changes, one line each, for the person to read before
    /// they sign.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub summary: Vec<String>,
}

/// A pin an answer writes (since step 30): of what kind, its name and the
/// hash it pins, and where.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PinWrite {
    /// What kind of thing is pinned.
    pub kind: TrustResourceKind,
    /// Its name: a tool's `server/tool`.
    pub name: String,
    /// The hash pinned.
    pub hash: String,
    /// The project whose trust holds it. Absent: the user's own pins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<ProjectKey>,
}

open_enum! {
    /// Why an MCP server's tool is held for a person (since step 30).
    pub enum ToolHold {
        /// Never approved: new since its server was approved.
        New => "new",
        /// Approved at another hash: changed since.
        Changed => "changed",
    }
}

open_union! {
    /// Exactly what an approval would let happen.
    pub enum ApprovalDetail [kind] {
        /// A command.
        Command(CommandDetail) => "command",
        /// A change to a file.
        Diff(DiffDetail) => "diff",
        /// Access to a path or a host.
        Target(TargetDetail) => "target",
        /// A call to an extension or MCP tool.
        Tool(ToolDetail) => "tool",
        /// A call to an MCP server's tool held for a person, with its
        /// definition (since step 30).
        ToolDefinition(Box<ToolDefinitionDetail>) => "tool_definition",
    }
}

open_enum! {
    /// An answer to an approval request. A note may go with any of them, and
    /// with `deny` it reaches the model as the reason.
    pub enum ApprovalChoice {
        /// This call only.
        AllowOnce => "allow_once",
        /// This call, and calls like it until the session ends.
        AllowSession => "allow_session",
        /// This call, and calls like it in this project from now on.
        AllowProject => "allow_project",
        /// Refuse. The call gets an error result.
        Deny => "deny",
    }
}

/// `approval/request`: may this tool call run?
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ApprovalRequest {
    /// The session.
    pub session_id: SessionId,
    /// The turn.
    pub turn_id: TurnId,
    /// The tool call.
    pub call_id: CallId,
    /// The tool's name.
    pub tool: String,
    /// The call in one line.
    pub summary: String,
    /// Exactly what would happen.
    pub detail: ApprovalDetail,
    /// The answers on offer.
    pub choices: Vec<ApprovalChoice>,
    /// Why the call needs an answer, a reason an entry: the rule that asks,
    /// the part of a command that is not on a safe list, a protected path.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub reasons: Vec<String>,
    /// The rules that `allow_session` or `allow_project` would add, so that
    /// a front end can show exactly what such an answer allows from then
    /// on. Empty when only this one call can be allowed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub adds: Vec<AddedRule>,
    /// The `tool.before` hooks that put the question (since step 28): each
    /// that answered `ask`, with its reason. A hook only narrows, so it may
    /// put a question about a call the rules alone would have allowed.
    /// `reasons` holds a line for each as well
    /// ([`HookReason::asking_line`]), and one for `replaced`
    /// ([`ReplacedArguments::reason_line`]), for a client that reads neither.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hooks: Vec<HookReason>,
    /// The arguments a hook put in place of the model's (since step 28),
    /// with the model's own as `original`: the call would run with the
    /// hook's, and `summary` and `detail` describe it so. Such a question
    /// is always put, whatever the rules say, and offers only `allow_once`
    /// and `deny`. (Boxed: it is rare, and every request would otherwise be
    /// its size.)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaced: Option<Box<ReplacedArguments>>,
    /// What `allow_project` would write, which the person signs (since the
    /// signed approvals step): the project's stored approvals, whole, as
    /// they would be after the yes (`ApprovalProposal::StoredApprovals`).
    /// Absent when the person's approvals are not open in the session, and
    /// then `allow_project` is not among the `choices`. A front end that
    /// answers `allow_project` rebuilds the bytes signed from it, asks the
    /// person for their password, and answers with the signature.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<ApprovalProposal>,
    /// What `allow_project` changes in the stored approvals, one line each,
    /// for the person to read before they sign: what it adds, and what it
    /// takes away for good (approvals withdrawn since the last signed write,
    /// and entries that do not count).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub signs: Vec<String>,
}

/// A rule an answer to an approval request would add: always an `allow`.
///
/// It only informs, so it is read as everything that informs is: an effect
/// this version does not know is kept as it was written, and a field it does
/// not know is ignored. It is never enforced: the rule an answer adds is the
/// one the server worked out, never what a client sends back. The enforced
/// `Rule`, which refuses both, is for rules that are applied
/// (`docs/decisions/0028-enforced-values-fail-closed.md`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct AddedRule {
    /// The effect it allows.
    pub effect: Effect,
    /// What it matches: a path glob, a command pattern, a host, or a
    /// `server/tool` name.
    #[serde(rename = "match")]
    pub pattern: String,
}

/// The answer to `approval/request`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ApprovalResponse {
    /// The choice: one of those on offer.
    pub choice: ApprovalChoice,
    /// A note for the model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// With an allow, to a question with a `proposal` (a held tool's,
    /// [`ToolDefinitionDetail`]): the person's signature over it, 128
    /// lowercase hexadecimal digits (since the signed approvals step). An
    /// allow without one, or with one that is not the person's key's over
    /// the proposal, keeps nothing: the call is not run, and the tool stays
    /// held and is asked about again at its next call.
    ///
    /// With `allow_project`, the person's signature over the request's own
    /// `proposal` (the stored approvals as they would be). One without it,
    /// or with one that does not check, keeps nothing and runs nothing: the
    /// call is refused, and the result says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

/// `question/ask`: a question for the user, from the agent or an extension.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct QuestionRequest {
    /// The session.
    pub session_id: SessionId,
    /// The turn, when the question belongs to one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<TurnId>,
    /// The question.
    pub question: String,
    /// Answers to pick from. Empty: free text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    /// The extension that asks. Absent: the agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extension: Option<String>,
}

/// The answer to `question/ask`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct QuestionResponse {
    /// The answer. Absent: the user declined to answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
}

open_enum! {
    /// A kind of project resource that can run code or grant permissions.
    pub enum TrustResourceKind {
        /// Permission rules that allow.
        Rules => "rules",
        /// A hook.
        Hook => "hook",
        /// An extension.
        Extension => "extension",
        /// An MCP server.
        McpServer => "mcp_server",
        /// One tool of an MCP server, named `server/tool` (since step 30).
        McpTool => "mcp_tool",
        /// Learned or shared commands used for the safe list.
        Commands => "commands",
        /// Git reading the repository's own configuration, which can name
        /// programs for git to run (since step 23).
        Repository => "repository",
        /// A setting of the project's that raises cost or widens access,
        /// held back until the project is trusted (since step 23).
        Settings => "settings",
        /// A change in the person's own configuration file that widens what
        /// runs without asking them, waiting for their signed yes: in the
        /// question about that file, whose `proposal` is of the unit
        /// `user_config` (since the signed approvals' third pull request).
        /// Its `name` is the key (a profile's as `profiles.<name>.<key>`, a
        /// hook's as `hooks.<name>`); its `detail` the value the file gives,
        /// what is in force meanwhile, and where the file sets it.
        UserSetting => "user_setting",
    }
}

/// One thing a project asks to be trusted with.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TrustResource {
    /// What kind of thing.
    pub kind: TrustResourceKind,
    /// Its name.
    pub name: String,
    /// What it would do, in full: the command, the rules.
    pub detail: String,
    /// Whether it was approved before and has changed since: a project's
    /// rules trusted as other rules, or (since step 28) an extension
    /// approved at another hash, whose `detail` says so too.
    #[serde(default)]
    pub changed: bool,
    /// The hash a yes pins it by, lowercase hexadecimal, where it is pinned
    /// by one (since the signed approvals step): an extension's folder, a
    /// hook's command, an MCP server's entry, or the project's rules, the
    /// same hash on each rule listed; for an approval listed as removed,
    /// the hash it was approved at. Absent for what is not pinned by a
    /// hash (git, a setting held back). It informs: what a yes signs is the request's `proposal`,
    /// and a front end that signs on its own side builds that itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hash: Option<String>,
}

/// `trust/request`: may this project's executable resources be used?
///
/// Since the signed approvals' third pull request it also asks about the
/// person's own configuration file, when the file widens what runs without
/// asking them past what they approved: its `proposal` is then of the unit
/// `user_config`, its `workspace` is the file, its resources are each of
/// the kind `user_setting`, and it is answered yes, signed, or not now
/// (`trusted` false, with neither `never` nor `keep`, which are refused).
/// Not now goes on as approved: the narrowings apply, and what widens
/// waits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TrustRequest {
    /// The session.
    pub session_id: SessionId,
    /// The project's workspace root; for a question about the person's own
    /// configuration, that file, as a person reads it.
    pub workspace: String,
    /// What it asks to be trusted with.
    pub resources: Vec<TrustResource>,
    /// The project is trusted already, and the question is about what is
    /// new in it: its rules changed (each resource marked `changed`), git,
    /// now that it is a repository, or (since step 28) an extension new in
    /// it or changed since it was approved (`changed`). `never` is not an
    /// answer to it; `keep` is (since the follow-ups of step 23), which of
    /// an extension is kept by the core for its run alone.
    #[serde(default, skip_serializing_if = "is_false")]
    pub trusted: bool,
    /// What a yes would write, which the person signs (since the signed
    /// approvals step): the project's whole entry as it would then be. A
    /// front end that answers yes rebuilds the bytes signed from it, asks
    /// the person for their password, and answers with the signature. A
    /// front end that reads the stores itself (`cineris attach`) builds the
    /// proposal again on its own side and signs only when the two are the
    /// same bytes, showing its own summary. The core puts no trust question
    /// without one; a yes to a question that had none would trust nothing,
    /// not even for the session.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<ApprovalProposal>,
    /// What a yes changes, one line each, for the person to read before
    /// they sign.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub summary: Vec<String>,
    /// No approval of the person's own configuration file verifies (since
    /// the second review of the signed approvals' third pull request): its
    /// store is missing, unsigned, another key's or unreadable, so the
    /// question cannot tell a first approval from one that was lost, and
    /// what a lost one kept, its `deny` rules among them, no longer
    /// applies. Set only on a question whose proposal is of the unit
    /// `user_config`. It changes the question's words only, never which
    /// answers are offered.
    #[serde(default, skip_serializing_if = "is_false")]
    pub unverified: bool,
}

/// A unit of a store of approvals as a yes would write it, which the
/// person signs whole (since the signed approvals step;
/// `docs/architecture/06-permissions-and-sandbox.md`, "Signed approvals").
/// Hashes are lowercase hexadecimal. The bytes signed are made from it by
/// `cineris_policy::signed`, in one way only, so that a front end and the
/// store agree on them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(tag = "unit", rename_all = "snake_case", deny_unknown_fields)]
pub enum ApprovalProposal {
    /// One project's trust and everything pinned with it.
    Project {
        /// The project's key.
        key: ProjectKey,
        /// The entry's revision after the change.
        revision: u64,
        /// The root, as it is shown to a person.
        root: String,
        /// Whether git may read the repository's own configuration.
        git_trusted: bool,
        /// Every pin of the entry after the change.
        pins: Vec<ProposedPin>,
        /// The entry's held list after the change: what earlier pins named
        /// that the person's key did not sign, kept only for their gates.
        /// It approves nothing, and is signed so that an entry added to it
        /// or taken out of it by another program makes the unit stop
        /// counting.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        held: Vec<ProposedPin>,
    },
    /// The user's own pins, all of them.
    UserPins {
        /// The revision after the change.
        revision: u64,
        /// Every pin after the change.
        pins: Vec<ProposedPin>,
        /// The held list after the change, as a project's entry has it.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        held: Vec<ProposedPin>,
    },
    /// One project's stored approvals ("always allow in this project"),
    /// all of them (since the second pull request of the signed approvals).
    /// A session checks the signature against the project key it computes
    /// itself, so a copy of the file in another project's place counts for
    /// nothing there.
    StoredApprovals {
        /// The project's key.
        key: ProjectKey,
        /// The revision after the change.
        revision: u64,
        /// Every approval after the change, each its id and whole rule.
        approvals: Vec<ProposedApproval>,
    },
    /// One project's accepted entries of what was learned
    /// (`projects/<key>/knowledge.toml`), all of them (since the second
    /// pull request of the signed approvals): the ledger of what may run
    /// without asking. A session checks the signature against the project
    /// key it computes itself.
    Knowledge {
        /// The project's key.
        key: ProjectKey,
        /// The revision after the change.
        revision: u64,
        /// Each accepted entry of the private store, by its id and content
        /// hash.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        accepted: Vec<ProposedEntry>,
        /// Each entry of the repository's shared file accepted here, by
        /// its content hash.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        decisions: Vec<ProposedDecision>,
    },
    /// The user's own configuration file, pinned whole (since the third
    /// pull request of the signed approvals): what of it may widen what
    /// runs without asking, in the canonical text `cineris-config` makes of
    /// it (`user-config.toml` in the state directory). The bytes signed are
    /// the revision, then that text, exactly as given. A front end does not
    /// show the content: the core lists each change that waits as a
    /// resource of the request (kind `user_setting`), every pinned value
    /// not at its approved one or its default among them, and the front
    /// end signs the content the core proposed.
    UserConfig {
        /// The revision after the change.
        revision: u64,
        /// The pinned content, in its canonical text.
        content: String,
    },
}

/// One accepted entry of [`ApprovalProposal::Knowledge`]: its id and
/// content hash, lowercase hexadecimal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ProposedEntry {
    /// The entry's id in the private store.
    pub id: EntryId,
    /// Its content hash.
    pub hash: String,
}

/// One accepted entry of the shared file, in [`ApprovalProposal::Knowledge`]:
/// its content hash, lowercase hexadecimal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ProposedDecision {
    /// Its content hash.
    pub hash: String,
}

/// One approval of [`ApprovalProposal::StoredApprovals`]: its id and the
/// whole rule it adds, as the protocol's enforced rule has it (effect,
/// match and action). When it was given is not signed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ProposedApproval {
    /// The approval's id: never given to another approval of the project.
    pub id: ApprovalId,
    /// The rule: always an `allow`.
    pub rule: Rule,
}

/// One pin of an [`ApprovalProposal`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ProposedPin {
    /// What kind of thing it is.
    pub kind: TrustResourceKind,
    /// Its name.
    pub name: String,
    /// The hash of what is approved.
    pub hash: String,
    /// The hash of what it registered, for an extension evaluated before
    /// the question.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registration: Option<String>,
}

/// The answer to `trust/request`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct TrustResponse {
    /// Whether the resources listed may be used.
    #[serde(default)]
    pub trusted: bool,
    /// With `trusted` false: remember the refusal, so that the project is
    /// not asked about at later starts either (since step 23). It is kept
    /// beside the trusted projects, and `cineris permissions trust` lifts it.
    /// An answer with both `trusted` and `never` is refused
    /// (`invalid_answer`), and the question stays open.
    #[serde(default, skip_serializing_if = "is_false")]
    pub never: bool,
    /// With `trusted` false, to a question about a project trusted already
    /// (the request's `trusted`): keep trusting it as it was, without what
    /// is new, and remember that, so that what is new is not asked about
    /// again while it stays as it is (since the follow-ups of step 23). An
    /// answer with `keep` and `trusted` or `never`, `keep` to a project not
    /// trusted, or `never` to one trusted, is refused (`invalid_answer`).
    #[serde(default, skip_serializing_if = "is_false")]
    pub keep: bool,
    /// With `trusted`, to a request with a `proposal`: the person's
    /// signature over it, 128 lowercase hexadecimal digits (since the
    /// signed approvals step). A yes without one, or with one that is not
    /// the person's key's over the proposal, trusts nothing, not even for
    /// the session, and the question stays open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
}

/// `extension/review` (since step 29): may this extension the model wrote,
/// which passed its checks, be approved? Put only to the session's `user`
/// clients that declared `reviews`. A front end works out the hash of the
/// files, the manifest in words, the broad capabilities and the prompt's
/// text itself, from the files it shows, and signs only what it showed
/// (`docs/steps/29/answered.md`, section 3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ExtensionReviewRequest {
    /// The session.
    pub session_id: SessionId,
    /// The turn whose call proposed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<TurnId>,
    /// The extension's name.
    pub name: String,
    /// The proposal's files, whole, by path.
    pub files: Vec<ReviewFile>,
    /// The hash of the files, lowercase hexadecimal: what the pin names.
    pub hash: String,
    /// The folder a yes writes the files to, as the person is shown paths:
    /// under `~` with `/` between names where it is in the home directory,
    /// and elsewhere as the system writes it (`\` on Windows).
    pub destination: String,
    /// What is at `destination` now, which a yes replaces, read afresh each
    /// time the review is put.
    pub there: ReviewThere,
    /// For a change of an extension the person approved: the version their
    /// pins approve now, counted with the session's key. Absent when the
    /// user's pins approve nothing of this name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved: Option<ReviewApproved>,
    /// What a yes writes, which the person signs: the user's pins with this
    /// extension pinned at `hash`, with what it registered.
    ///
    /// Absent, with `summary` empty, when the review was put while the
    /// person's approvals were locked, in a core whose front end in its own
    /// process can open them at the yes: the pins cannot be proposed
    /// without the person's open key, so that front end opens them with
    /// the password the yes is, has the core propose them then, checks that
    /// what it proposes pins exactly these files and this registration, and
    /// signs that. A yes to a review with no proposal is refused, as an
    /// unsigned yes is. A core reached over RPC never puts one: there
    /// nothing opens the approvals, and the tool is refused at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<ApprovalProposal>,
    /// What a yes changes, one line each, for the person to read before
    /// they sign.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub summary: Vec<String>,
    /// What its script registered when the checks evaluated it.
    pub registered: ReviewRegistered,
    /// Each test the model gave, with what it did. The tests ran with the
    /// host's functions simulated: they show what the script asked for in
    /// those cases, not what it will do.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tests: Vec<ReviewTest>,
    /// A review of files changed outside a proposal (since step 29's fourth
    /// pull request): put by `extensions/review`, for an extension of the
    /// user's whose folder no longer hashes to its pin, or that was never
    /// pinned, rather than for a proposal of the model's. A front end says
    /// so at the review's head: the files were changed by the person, or by
    /// a program, the model's commands included where nothing confines
    /// them. Such a review has no `turn_id` and no tests. Absent, or false,
    /// for a proposal's review.
    #[serde(default, skip_serializing_if = "is_false")]
    pub changed_outside: bool,
}

/// A folder at an [`ExtensionReviewRequest`]'s destination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReviewThereFolder {
    /// Its hash as an extension's folder, lowercase hexadecimal, read
    /// without following links: the hash a pin of it would name.
    pub hash: String,
}

/// Something at an [`ExtensionReviewRequest`]'s destination that could not
/// be read as an extension's folder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReviewThereUnreadable {
    /// Why, in words.
    pub why: String,
}

open_union! {
    /// What is at an extension review's destination now: what a yes
    /// replaces there.
    pub enum ReviewThere [kind] {
        /// Nothing: a yes makes the folder.
        Nothing(Empty) => "nothing",
        /// A link, which a yes unlinks and does not follow.
        Link(Empty) => "link",
        /// A file, not a folder.
        File(Empty) => "file",
        /// A folder, read as an extension's.
        Folder(ReviewThereFolder) => "folder",
        /// Something that could not be read as an extension's folder.
        Unreadable(ReviewThereUnreadable) => "unreadable",
    }
}

/// The version of an extension the user's pins approve now, for a review
/// of a change to it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReviewApproved {
    /// The approved version's hash, lowercase hexadecimal: the pin's.
    pub hash: String,
    /// The approved version's files, whole, by path, read from the copy
    /// kept when it was approved. Absent when no copy is kept or it does not
    /// hash to its name: a front end then says that the approved version's
    /// files are not kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub files: Option<Vec<ReviewFile>>,
}

/// One file of an [`ExtensionReviewRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReviewFile {
    /// Its path in the extension's folder, `/` between names.
    pub path: String,
    /// Its text, whole.
    pub text: String,
}

/// What an extension's script registered, as a review shows it. The
/// descriptions are its author's words.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReviewRegistered {
    /// Its tools.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ReviewTool>,
    /// Its commands.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub commands: Vec<ReviewCommand>,
    /// Its hooks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hooks: Vec<ReviewHook>,
}

/// A tool an extension registered: everything of it the registration's
/// hash covers, so that a front end can rebuild the hash the proposal pins
/// from what it shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReviewTool {
    /// Its name within the extension.
    pub name: String,
    /// Its author's description.
    pub description: String,
    /// The JSON Schema of its arguments, as the script gave it: data, shown
    /// as code.
    pub input_schema: serde_json::Value,
    /// What its author says: it changes nothing. It decides nothing.
    #[serde(default, skip_serializing_if = "is_false")]
    pub read_only: bool,
}

/// A command an extension registered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReviewCommand {
    /// The name typed after `/` and its extension's name.
    pub name: String,
    /// Its author's description.
    pub description: String,
    /// Its named arguments.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub arguments: Vec<String>,
}

/// A hook an extension registered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReviewHook {
    /// The event, as written (`tool.before`).
    pub event: String,
    /// What a hook on the event lets the extension see, in words.
    pub sees: String,
    /// For a tool event, the tools it runs on. Empty: every tool.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<String>,
    /// It only observes: never waited for, its answer not read.
    #[serde(default, skip_serializing_if = "is_false")]
    pub observe: bool,
    /// Its time, in milliseconds, when not the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
}

/// One test of a review, as the checks ran it. Every test of a proposal
/// that is put to the person passed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReviewTest {
    /// Its name, as the model gave it.
    pub name: String,
    /// Whether it passed.
    pub passed: bool,
    /// What came back, as compact JSON.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub returned: Option<String>,
    /// What was expected, if anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
    /// The host calls it made, in order, with their answers.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<ReviewCall>,
    /// How many of its calls were left out, to keep the checks' report
    /// within its size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calls_left_out: Option<u64>,
}

/// One host call a test's script made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ReviewCall {
    /// The function: `exec`, `fs.read`, `http.fetch`, ….
    pub function: String,
    /// Its arguments, as JSON.
    pub arguments: String,
    /// Why the manifest refused it, when it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
    /// What the script was given: a result, as JSON.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    /// Or the error it was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The answer to `extension/review`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ExtensionReviewResponse {
    /// Whether the person approved it.
    #[serde(default)]
    pub approved: bool,
    /// With `approved`: the person's signature over the request's
    /// `proposal`, 128 lowercase hexadecimal digits, as `trust/request`'s.
    /// A yes without one, or with one that is not the person's key's over
    /// exactly that proposal, approves nothing, and the question stays
    /// open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature: Option<String>,
    /// Without `approved`: the person's note, which reaches the model as
    /// their words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Without `approved`: why the front end answered without the person's
    /// answer, in its own words. It could not show the review, or could not
    /// sign the person's yes (their password could not be asked, or what
    /// it would sign was not what it showed). Such an answer is not the
    /// person's no: the core neither records it as one nor tells the model
    /// that they rejected it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed: Option<String>,
}

// ------------------------------------------------------- the method tables

/// Why a method call could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MethodError {
    /// No method has this name.
    UnknownMethod(String),
    /// The parameters or the result do not fit the method.
    Invalid {
        /// The method.
        method: &'static str,
        /// What was wrong, naming the field.
        message: String,
    },
}

impl std::fmt::Display for MethodError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::UnknownMethod(method) => write!(f, "unknown method `{method}`"),
            Self::Invalid { method, message } => write!(f, "`{method}`: {message}"),
        }
    }
}

impl std::error::Error for MethodError {}

impl MethodError {
    /// The JSON-RPC error that reports this to the sender of the request.
    #[must_use]
    pub fn to_error_object(&self) -> ErrorObject {
        ErrorObject {
            code: match self {
                Self::UnknownMethod(_) => jsonrpc::code::METHOD_NOT_FOUND,
                Self::Invalid { .. } => jsonrpc::code::INVALID_PARAMS,
            },
            message: self.to_string(),
            data: None,
        }
    }
}

/// The schema of one method, for the generated files.
#[cfg(feature = "schema")]
#[derive(Debug, Clone)]
pub struct MethodSchema {
    /// The method name.
    pub name: &'static str,
    /// What the method is for.
    pub doc: String,
    /// The schema of its parameters.
    pub params: schemars::Schema,
    /// The schema of its result.
    pub result: schemars::Schema,
}

/// A method's parameters or result, or an event, as JSON: written as text
/// and read back, so that each type is built for the text writer alone,
/// which the session log builds some of them for already, and not for
/// `serde_json::to_value`'s too: 17,536 bytes of the Linux binary at step
/// 29's close (`docs/measurements/binary-size.md`). The value is the same:
/// no type of the protocol holds an `f32`, whose text and value differ.
fn encoded<T: Serialize + ?Sized>(value: &T) -> Result<Value, serde_json::Error> {
    serde_json::from_str(&serde_json::to_string(value)?)
}

/// Reads parameters or a result. Absent and `null` both mean "an empty
/// object", so a method whose parameters are all optional may be called
/// with none.
fn read<T: serde::de::DeserializeOwned>(
    method: &'static str,
    value: Option<Value>,
) -> Result<T, MethodError> {
    let value = match value {
        None | Some(Value::Null) => Value::Object(Map::new()),
        Some(value) => value,
    };
    T::deserialize(value).map_err(|error| MethodError::Invalid {
        method,
        message: error.to_string(),
    })
}

/// Defines the request enum and the result enum of one direction, with the
/// mapping between method names and types.
macro_rules! methods {
    (
        $(#[doc = $doc:literal])*
        $request:ident;
        $(#[doc = $rdoc:literal])*
        $response:ident;
        $(
            $(#[doc = $vdoc:literal])*
            $variant:ident($params:ty) -> $result:ty => $name:literal
        ),+ $(,)?
    ) => {
        $(#[doc = $doc])*
        #[derive(Debug, Clone, PartialEq)]
        #[allow(
            clippy::large_enum_variant,
            reason = "a value is built once and matched once; boxing each payload would cost an allocation per call"
        )]
        pub enum $request {
            $(
                $(#[doc = $vdoc])*
                #[doc = ""]
                #[doc = concat!("Method `", $name, "`.")]
                $variant($params),
            )+
        }

        $(#[doc = $rdoc])*
        #[derive(Debug, Clone, PartialEq)]
        #[allow(
            clippy::large_enum_variant,
            reason = "a value is built once and matched once; boxing each payload would cost an allocation per call"
        )]
        pub enum $response {
            $(
                #[doc = concat!("The result of `", $name, "`.")]
                $variant($result),
            )+
        }

        impl $request {
            /// Every method name, in the order of the variants.
            pub const METHODS: &'static [&'static str] = &[$($name),+];

            /// The method name.
            #[must_use]
            pub fn method(&self) -> &'static str {
                match self {
                    $(Self::$variant(_) => $name,)+
                }
            }

            /// Reads a request from its method name and parameters.
            ///
            /// # Errors
            ///
            /// When the method is not known, or the parameters do not fit it.
            pub fn from_wire(method: &str, params: Option<Value>) -> Result<Self, MethodError> {
                match method {
                    $($name => read::<$params>($name, params).map(Self::$variant),)+
                    other => Err(MethodError::UnknownMethod(other.to_owned())),
                }
            }

            /// The parameters as JSON.
            ///
            /// # Errors
            ///
            /// When a value inside cannot be written as JSON, which the
            /// protocol's own types never cause.
            pub fn params(&self) -> Result<Value, serde_json::Error> {
                match self {
                    $(Self::$variant(params) => encoded(params),)+
                }
            }

            /// The JSON-RPC request that carries this.
            ///
            /// # Errors
            ///
            /// As [`Self::params`].
            pub fn to_request(&self, id: RequestId) -> Result<Request, serde_json::Error> {
                Ok(Request {
                    id,
                    method: self.method().to_owned(),
                    params: Some(self.params()?),
                })
            }

            /// The schema of every method.
            #[cfg(feature = "schema")]
            #[must_use]
            pub fn schemas(generator: &mut schemars::SchemaGenerator) -> Vec<MethodSchema> {
                vec![
                    $(MethodSchema {
                        name: $name,
                        doc: $crate::open::doc_text(&[$($vdoc),*]),
                        params: generator.subschema_for::<$params>(),
                        result: generator.subschema_for::<$result>(),
                    },)+
                ]
            }
        }

        impl $response {
            /// The method this is the result of.
            #[must_use]
            pub fn method(&self) -> &'static str {
                match self {
                    $(Self::$variant(_) => $name,)+
                }
            }

            /// Reads a result, given the method of the request it answers.
            ///
            /// # Errors
            ///
            /// When the method is not known, or the result does not fit it.
            pub fn from_wire(method: &str, result: Value) -> Result<Self, MethodError> {
                match method {
                    $($name => read::<$result>($name, Some(result)).map(Self::$variant),)+
                    other => Err(MethodError::UnknownMethod(other.to_owned())),
                }
            }

            /// The result as JSON.
            ///
            /// # Errors
            ///
            /// When a value inside cannot be written as JSON, which the
            /// protocol's own types never cause.
            pub fn result(&self) -> Result<Value, serde_json::Error> {
                match self {
                    $(Self::$variant(result) => encoded(result),)+
                }
            }
        }
    };
}

methods! {
    /// An operation: what a front end asks of the core. Each one is a
    /// JSON-RPC method from client to server.
    Op;
    /// The answer to an [`Op`].
    OpResult;

    /// The handshake. It must be the first request on a connection.
    Initialize(InitializeParams) -> InitializeResult => "initialize",
    /// Creates a session: workspace, models, level, overrides.
    SessionNew(SessionNewParams) -> SessionResult => "session/new",
    /// Opens a stored session. Returns its metadata and current state.
    SessionOpen(SessionRef) -> SessionResult => "session/open",
    /// Lists stored sessions.
    SessionList(SessionListParams) -> SessionListResult => "session/list",
    /// Reads items of a session from the log, in pages. Also how a client
    /// catches up after a gap in `seq` or an `item.resync`.
    SessionRead(SessionReadParams) -> SessionReadResult => "session/read",
    /// Makes a new session from a point in this one.
    SessionFork(SessionForkParams) -> SessionForkResult => "session/fork",
    /// Moves the active branch back to an earlier item.
    SessionRewind(SessionRewindParams) -> SessionResult => "session/rewind",
    /// What `session/rewind` to an item would do now, changing nothing.
    SessionRewindPlan(SessionRewindPlanParams) -> SessionRewindPlanResult => "session/rewind_plan",
    /// Steps back before the last turn, putting its files back if asked.
    SessionUndo(SessionUndoParams) -> SessionResult => "session/undo",
    /// Stops using a session on this connection. The session is kept.
    SessionClose(SessionRef) -> Empty => "session/close",
    /// Sends a prompt. If a turn is running, `delivery` says whether to
    /// steer it or to queue behind it.
    TurnStart(TurnStartParams) -> TurnStartResult => "turn/start",
    /// Cancels the running turn. It is not an error when none is running.
    /// With `now`, running commands are killed at once.
    TurnInterrupt(TurnInterruptParams) -> TurnInterruptResult => "turn/interrupt",
    /// Compacts now, with optional focus instructions.
    SessionCompact(SessionCompactParams) -> Empty => "session/compact",
    /// Changes a session's settings: models, reasoning level, speed, level.
    SessionSet(SessionSetParams) -> SessionResult => "session/set",
    /// Reads the plan.
    PlanGet(SessionRef) -> PlanResult => "plan/get",
    /// Applies a user's edits to the plan.
    PlanUpdate(PlanUpdateParams) -> PlanResult => "plan/update",
    /// Token, cost and cache figures for the session, live.
    UsageGet(SessionRef) -> UsageGetResult => "usage/get",
    /// Usage and cost for a range, grouped, with limits left.
    UsageReport(UsageReportParams) -> UsageReport => "usage/report",
    /// Asks the providers' usage endpoints that the user turned on, with
    /// each one's own credential. Only a `user` client.
    UsageRefresh(UsageRefreshParams) -> UsageRefreshResult => "usage/refresh",
    /// Reads the project profile and memory.
    ProjectList(ProjectListParams) -> ProjectEntriesResult => "project/list",
    /// Accepts, edits, disables, deletes or promotes entries.
    ProjectUpdate(ProjectUpdateParams) -> ProjectEntriesResult => "project/update",
    /// What `project/update` with the same changes would write of the
    /// accepted entries, for the person to sign (since the signed approvals'
    /// second pull request). Writes nothing. Only a `user` client.
    ProjectPropose(ProjectUpdateParams) -> ProjectProposeResult => "project/propose",
    /// Runs the project's checks now. The outcome arrives as events.
    VerifyRun(SessionRef) -> Empty => "verify/run",
    /// Reads the model catalog.
    ModelsList(Empty) -> ModelsListResult => "models/list",
    /// The commands a project's own files name, for the first run.
    ProjectDetect(ProjectDetectParams) -> ProjectDetectResult => "project/detect",
    /// Lists the workspace's files, for file completion.
    WorkspaceFiles(WorkspaceFilesParams) -> WorkspaceFilesResult => "workspace/files",
    /// Reads ahead files a person named, so that the model's first read of
    /// them finds them in the system's cache. Answers at once.
    WorkspaceWarm(WorkspaceWarmParams) -> Empty => "workspace/warm",
    /// Reads a stored artifact of a session.
    SessionArtifact(SessionArtifactParams) -> SessionArtifactResult => "session/artifact",
    /// Reads the effective configuration.
    ConfigGet(ConfigGetParams) -> ConfigGetResult => "config/get",
    /// Re-reads the configuration files, judges the project's trust again,
    /// and applies what changed to the open sessions.
    ConfigReload(ConfigReloadParams) -> ConfigReloadResult => "config/reload",
    /// Lists the approvals in force for a session.
    PermissionsList(SessionRef) -> PermissionsListResult => "permissions/list",
    /// Removes stored approvals.
    PermissionsRevoke(PermissionsRevokeParams) -> Empty => "permissions/revoke",
    /// The state of the MCP servers.
    McpStatus(McpStatusParams) -> McpStatusResult => "mcp/status",
    /// The state of the extensions.
    ExtensionsStatus(ExtensionsStatusParams) -> ExtensionsStatusResult => "extensions/status",
    /// Puts a review of a user's extension whose files changed outside a
    /// proposal to the person, and answers with their answer (since step
    /// 29). Only a `user` client.
    ExtensionsReview(ExtensionsReviewParams) -> ExtensionsReviewResult => "extensions/review",
    /// The custom commands a session may send, and those found and not
    /// used, with why. Only reads.
    CommandsList(CommandsListParams) -> CommandsListResult => "commands/list",
    /// Stops the server cleanly.
    Shutdown(Empty) -> Empty => "shutdown",
}

methods! {
    /// A request from the core to a front end. It pauses the turn until it
    /// is answered or times out. A client that did not declare the matching
    /// capability is never sent it.
    ServerRequest;
    /// The answer to a [`ServerRequest`].
    ServerResponse;

    /// Asks whether a tool call may run. Unanswered: deny.
    Approval(ApprovalRequest) -> ApprovalResponse => "approval/request",
    /// Asks the user a question. Unanswered: the asker is told "no answer".
    Question(QuestionRequest) -> QuestionResponse => "question/ask",
    /// Asks whether to trust a project's executable resources. Unanswered:
    /// not trusted.
    Trust(TrustRequest) -> TrustResponse => "trust/request",
    /// Asks the person to review, and sign, an extension the model wrote
    /// (since step 29). Unanswered: not approved.
    ExtensionReview(ExtensionReviewRequest) -> ExtensionReviewResponse => "extension/review",
}

/// A notification from the server.
#[derive(Debug, Clone, PartialEq)]
pub enum ServerNotification {
    /// `session/event`
    Event(Box<SessionEvent>),
    /// A notification method this version does not know. Receivers ignore it.
    Unknown(Notification),
}

impl ServerNotification {
    /// Reads a notification. An unknown method is not an error.
    ///
    /// # Errors
    ///
    /// When the method is `session/event` and its parameters are not an event.
    pub fn from_wire(notification: Notification) -> Result<Self, MethodError> {
        if notification.method == SESSION_EVENT {
            read::<SessionEvent>(SESSION_EVENT, notification.params)
                .map(|event| Self::Event(Box::new(event)))
        } else {
            Ok(Self::Unknown(notification))
        }
    }
}

impl SessionEvent {
    /// The `session/event` notification that carries this event.
    ///
    /// # Errors
    ///
    /// When a value inside cannot be written as JSON, which the protocol's
    /// own types never cause.
    pub fn to_notification(&self) -> Result<Notification, serde_json::Error> {
        Ok(Notification {
            method: SESSION_EVENT.to_owned(),
            params: Some(encoded(self)?),
        })
    }
}

/// Whether `session/read` masked nothing, so the field is left out.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip test takes a reference"
)]
fn masked_none(masked: &u32) -> bool {
    *masked == 0
}
