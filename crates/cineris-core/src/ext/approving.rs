//! A self-written extension's approval, once the person signed it
//! (`docs/steps/29/answered.md`, section 3, "What happens on the signature,
//! in this order", and section 5).
//!
//! `propose_extension` (`ext::propose`) puts the review to the person and
//! takes their signed yes; what that yes does is this module's: the
//! approved copy and the registration cache's entry, the pin committed with
//! the signature, the folder written from the snapshot in memory, and the
//! session settled at once. The tool holds it as an [`Approve`], so that its
//! own tests give it one of their own.

use cineris_ext::cache::Entry;
use cineris_ext::folder::Snapshot;
use cineris_policy::PinProposal;
use cineris_policy::signed::Signature;
use cineris_tools::BoxFuture;

/// What the person signed, for [`Approve::approve`].
///
/// `proposal` was made by `PinStore::propose` with
/// `PinChange::Pin(Approved { definition, registration: Some(entry.hash()) })`,
/// where `definition` is the extension `name` at `snapshot.hash()`; its
/// `view()` is what the review question carried, and `signature` is the
/// person's over its statement, checked when the answer came.
pub(crate) struct Approval {
    /// The extension's name, as the proposal gave it.
    pub(crate) name: String,
    /// The proposal's files: the snapshot the front end was shown and
    /// hashed, held in memory since the call's arguments, and the one
    /// written.
    pub(crate) snapshot: Snapshot,
    /// What its script registered, built in the core from the checks'
    /// report (`Report::checked`). Its hash is the pin's registration.
    pub(crate) entry: Entry,
    /// The change of the user's pins that the person signed.
    pub(crate) proposal: PinProposal,
    /// The person's signature over `proposal`'s statement.
    pub(crate) signature: Signature,
}

/// An approval done: written, pinned, and, unless `loaded` says why not,
/// loaded in the session.
#[derive(Debug)]
pub(crate) struct Approved {
    /// Where it was written, as the person is shown paths.
    pub(crate) destination: String,
    /// Whether its folder was written there. When not, it is pinned and
    /// held, and `loaded` says why.
    pub(crate) written: bool,
    /// What the session loaded of it at once, or why it did not load it (a
    /// name an MCP server took meanwhile; its folder not as pinned).
    pub(crate) loaded: Result<Loaded, String>,
    /// What a write left aside and could not remove, said to the person.
    pub(crate) left_aside: Option<String>,
}

/// What a loaded approval put in the session.
#[derive(Debug, Default)]
pub(crate) struct Loaded {
    /// Its tools, each by its full name (`name/tool`).
    pub(crate) tools: Vec<String>,
    /// Its commands, each as it is typed after `/` (`name:command`).
    pub(crate) commands: Vec<String>,
    /// Its hooks, by event.
    pub(crate) hooks: Vec<String>,
    /// Whether it has text for the system prompt, which joins at the next
    /// epoch.
    pub(crate) prompt: bool,
}

/// Why an approval did nothing.
#[derive(Debug)]
pub(crate) enum NotApproved {
    /// The store found the signature not the person's over the proposal
    /// (`PinError::NotSigned`): nothing was written.
    NotSigned(String),
    /// The user's pins moved since the proposal was made
    /// (`PinError::Moved`): nothing was written, and the person is asked
    /// again with the review shown afresh.
    Moved(String),
    /// Anything else, said to the person and the model.
    Failed(String),
}

/// Does what a signed yes to a self-written extension does, in the order
/// of section 3. The session's is `ext::approving`'s own; a test may give
/// the tool another.
pub(crate) trait Approve: Send + Sync {
    /// Writes, pins, and loads `approval` in the session.
    fn approve(&self, approval: Approval) -> BoxFuture<'_, Result<Approved, NotApproved>>;
}

pub(crate) mod copies;
#[cfg(feature = "test-hooks")]
pub mod seam;
mod session;

pub use session::{BEFORE_THE_FOLDER_IS_WRITTEN, BEFORE_THE_PIN_IS_COMMITTED};
pub(crate) use session::{Places, SessionApprove, write};
