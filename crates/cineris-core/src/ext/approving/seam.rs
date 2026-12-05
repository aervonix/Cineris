//! What a test of the session's approval reaches it with, built only with
//! the test hooks (`cineris_core::ext::approving_for_tests`): the session's
//! own [`Approve`](super::Approve) given an approval the test made and
//! signed, as `propose_extension` gives it one; and a look at the gates of
//! the session's extensions, for a test that holds a switch of them at a
//! point.

use std::sync::Arc;

use cineris_agent::{HookEvent, ToolTarget};
use cineris_ext::cache::Entry;
use cineris_ext::folder::Snapshot;
use cineris_policy::PinProposal;
use cineris_policy::signed::Signature;
use cineris_protocol::SessionId;

use super::{Approval, Approve as _, NotApproved};
use crate::core::Core;
use crate::ext::ScriptHooks;

/// An approval as `propose_extension` gives the session's: what the
/// person signed, and the snapshot and entry it pins.
#[derive(Debug)]
pub struct Proposed {
    /// The extension's name.
    pub name: String,
    /// Its files, held in memory.
    pub snapshot: Snapshot,
    /// What its script registered.
    pub entry: Entry,
    /// The change of the user's pins signed.
    pub proposal: PinProposal,
    /// The signature over the proposal's statement.
    pub signature: Signature,
}

/// What a loaded approval put in the session: its tools by their full
/// names, its commands, its hooks' events, and whether it has prompt text.
pub type Put = (Vec<String>, Vec<String>, Vec<String>, bool);

/// What the session's approval did.
#[derive(Debug)]
pub enum Outcome {
    /// Written and pinned; loaded, or why not.
    Approved {
        /// Where it was written, as the person is shown it.
        destination: String,
        /// Its tools by their full names, its commands, its hooks' events
        /// and whether it has prompt text; or why it was not loaded.
        loaded: Result<Put, String>,
        /// What a write set aside and could not remove.
        left_aside: Option<String>,
    },
    /// The signature is not the person's over the proposal.
    NotSigned(String),
    /// The pins moved since the proposal was made.
    Moved(String),
    /// Anything else.
    Failed(String),
}

/// The gates of a session's extensions, looked at.
#[derive(Debug)]
pub struct Gates(Arc<ScriptHooks>);

impl Gates {
    /// Whether a hook, loaded or held, is on `event` for a call of `tool`.
    #[must_use]
    pub fn wants(&self, event: HookEvent, tool: &str) -> bool {
        self.0.wants(event, Some(ToolTarget { tool, names: None }))
    }

    /// Whether the held gates' lock, then the lock of the hooks on, is
    /// held now, by another thread.
    #[must_use]
    pub fn locked(&self) -> (bool, bool) {
        self.0.locked()
    }
}

impl Core {
    /// Gives `proposed` to the session's own approval, as
    /// `propose_extension` does on the person's signed yes.
    pub async fn approve_for_tests(&self, session: &SessionId, proposed: Proposed) -> Outcome {
        let live = match self.live(session) {
            Ok(live) => live,
            Err(failure) => return Outcome::Failed(format!("{failure:?}")),
        };
        let approval = Approval {
            settle: super::Settle::Now,
            name: proposed.name,
            snapshot: proposed.snapshot,
            entry: proposed.entry,
            proposal: proposed.proposal,
            signature: proposed.signature,
        };
        match live.approve.approve(approval).await {
            Ok(approved) => Outcome::Approved {
                destination: approved.destination,
                loaded: approved
                    .loaded
                    .map(|loaded| (loaded.tools, loaded.commands, loaded.hooks, loaded.prompt)),
                left_aside: approved.left_aside,
            },
            Err(NotApproved::NotSigned(why)) => Outcome::NotSigned(why),
            Err(NotApproved::Moved(why)) => Outcome::Moved(why),
            Err(NotApproved::Failed(why)) => Outcome::Failed(why),
        }
    }

    /// The gates of the session's extensions.
    #[must_use]
    pub fn gates_for_tests(&self, session: &SessionId) -> Option<Gates> {
        self.live(session)
            .ok()
            .map(|live| Gates(Arc::clone(&live.command_hooks.scripts)))
    }

    /// Whether a turn could start in the session now: nothing holds the
    /// lock a turn's start takes (a hand edit's yes holds it while it
    /// settles the session). `None` for a session not open.
    #[must_use]
    pub fn turn_start_free_for_tests(&self, session: &SessionId) -> Option<bool> {
        self.live(session)
            .ok()
            .map(|live| live.turn_start.try_lock().is_ok())
    }
}
