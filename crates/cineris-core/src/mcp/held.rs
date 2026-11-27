//! A session's held tools, and the pin a person's yes writes
//! (`docs/steps/30/answered.md`, point 3.6).
//!
//! A tool of a running server that is not pinned as it is now is held: the
//! lifecycle puts it here when it lists the server's tools
//! ([`HeldTools::judged`]), and the policy asks a person about any call of
//! it before the permission engine (`crate::policy`). A yes pins the
//! definition **by the hash the person was shown**, never by what the
//! server says at the moment of the answer: a tool listed again with
//! another definition while the question was open is not pinned
//! ([`Approval::ChangedMeanwhile`]).

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use cineris_mcp::Origin;
use cineris_mcp::Hold;
use cineris_policy::Definition;
use cineris_tools::Json;

use super::standing::{JudgedTool, ToolStanding};
use super::stores::{Change, NotCommitted, Proposal, Stores};

/// One held tool, as a person is asked about it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HeldTool {
    /// Its server's name.
    pub(crate) server: String,
    /// Whose its server is: where a yes pins it.
    pub(crate) origin: Origin,
    /// Its definition as its pin is of, named `server/tool`.
    pub(crate) definition: Definition,
    /// What is pinned of it, shown whole.
    pub(crate) shown: Json,
    /// Why it is held.
    pub(crate) hold: Hold,
}

/// What a person's yes to a held tool came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Approval {
    /// Pinned by the hash shown: the call runs.
    Pinned,
    /// Pinned already by the hash shown, by another question of this
    /// session: the call runs.
    Already,
    /// The tool is not held as it was shown any more: its server listed
    /// another definition, or stopped, while the question was open.
    /// Nothing is pinned, and the call does not run.
    ChangedMeanwhile,
    /// The pin could not be written: the call runs this once, as the
    /// person said, and the tool stays held. Why, in a sentence.
    NotKept(String),
}

/// The held tools of a session's running servers, by full name.
#[derive(Debug, Default)]
pub(crate) struct HeldTools {
    state: Mutex<State>,
    stores: Stores,
}

#[derive(Debug, Default)]
struct State {
    held: BTreeMap<String, HeldTool>,
    /// What a person's yes pinned in this session, by full name: a listing
    /// judged against a reading of the stores from before it does not hold
    /// it again.
    approved: BTreeMap<String, cineris_base::ContentHash>,
}

impl HeldTools {
    /// Held tools pinned, on a person's yes, in `stores`.
    pub(crate) fn new(stores: Stores) -> Self {
        Self {
            state: Mutex::default(),
            stores,
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Puts the tools `server` listed, judged: its held ones in place of
    /// what was held of it before. A tool a person approved in this session
    /// at that very hash is not held again.
    pub(crate) fn judged(&self, server: &str, origin: Origin, tools: &[JudgedTool]) {
        let mut state = self.state();
        let prefix = format!("{server}/");
        state.held.retain(|name, _| !name.starts_with(&prefix));
        for tool in tools {
            let ToolStanding::Held(hold) = tool.standing else {
                continue;
            };
            let name = &tool.definition.name;
            if state.approved.get(name) == Some(&tool.definition.hash) {
                continue;
            }
            state.held.insert(
                name.clone(),
                HeldTool {
                    server: server.to_owned(),
                    origin,
                    definition: tool.definition.clone(),
                    shown: tool.shown.clone(),
                    hold,
                },
            );
        }
    }

    /// What a yes to `held` writes, proposed for its question: its pin by
    /// the hash shown, in the user's pins for the user's server, with the
    /// project's trust for a project's.
    pub(crate) fn propose(&self, held: &HeldTool) -> Proposal {
        let pin = vec![held.definition.clone()];
        self.stores.propose(if held.origin.is_project() {
            Change::PinProjects(pin)
        } else {
            Change::PinUsers(pin)
        })
    }

    /// Forgets what is held of `server`: it stopped.
    pub(crate) fn stopped(&self, server: &str) {
        let prefix = format!("{server}/");
        self.state()
            .held
            .retain(|name, _| !name.starts_with(&prefix));
    }

    /// The held tool of this full name (`server/tool`), if it is held.
    pub(crate) fn held(&self, name: &str) -> Option<HeldTool> {
        self.state().held.get(name).cloned()
    }

    /// Commits `proposal`, what the question about `shown` proposed, the
    /// held tool as a person was shown it and said yes to, if it is still
    /// what is held of that name: by the hash shown. It writes a store: call
    /// it on the blocking pool.
    pub(crate) fn approve(&self, shown: &HeldTool, proposal: &Proposal) -> Approval {
        let name = &shown.definition.name;
        {
            let state = self.state();
            match state.held.get(name) {
                Some(now) if now.definition == shown.definition => {}
                None if state.approved.get(name) == Some(&shown.definition.hash) => {
                    return Approval::Already;
                }
                _ => return Approval::ChangedMeanwhile,
            }
        }
        // Written with no lock of this table held: a store's lock can be
        // waited for (`cineris_base::private::LOCK_WAIT`).
        match self.stores.commit(proposal) {
            Ok(()) => {}
            // The stores changed under the proposal: asked again.
            Err(NotCommitted::Moved) => return Approval::ChangedMeanwhile,
            Err(NotCommitted::Failed(why)) => return Approval::NotKept(why),
        }
        let mut state = self.state();
        // Listed again while the pin was written: what is held now is
        // judged against the stores as they are, by its next listing.
        if state
            .held
            .get(name)
            .is_some_and(|now| now.definition == shown.definition)
        {
            state.held.remove(name);
        }
        state.approved.insert(name.clone(), shown.definition.hash);
        Approval::Pinned
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use cineris_base::{FakeClock, SharedClock};
    use cineris_policy::{PinStore, TrustStore};
    use cineris_protocol::ids::ProjectKey;
    use cineris_protocol::methods::TrustResourceKind;
    use serde_json::json;

    use super::*;

    fn judged(name: &str, text: &str, standing: ToolStanding) -> JudgedTool {
        JudgedTool {
            definition: Definition::of(TrustResourceKind::McpTool, name, [text]),
            shown: json!({"name": name, "description": text}),
            standing,
        }
    }

    /// A yes pins the tool by the hash shown, in the user's pins for the
    /// user's server; it is then no longer held, and a listing judged
    /// against an older reading does not hold it again. A tool listed with
    /// another definition while the question was open is not pinned.
    #[test]
    fn a_yes_pins_by_the_hash_shown_and_only_while_it_is_what_is_held() {
        let scratch = cineris_testkit::Scratch::outside("cineris-core-unit", "mcp_held_yes");
        let clock: SharedClock = Arc::new(FakeClock::starting_at("2026-11-27T10:00:00Z").unwrap());
        let pins = PinStore::new(scratch.path().join("pins.toml"), clock);
        let held = HeldTools::new(Stores {
            user: Some(pins.clone()),
            project: None,
        });
        let first = judged("docs/search", "v1", ToolStanding::Held(Hold::New));
        held.judged(
            "docs",
            Origin::User,
            &[
                first.clone(),
                judged("docs/fetch", "f", ToolStanding::Approved),
            ],
        );
        assert!(held.held("docs/fetch").is_none(), "approved: not held");
        let shown = held.held("docs/search").expect("held");
        assert_eq!(shown.hold, Hold::New);

        // Listed again, changed, before the answer: nothing is pinned.
        held.judged(
            "docs",
            Origin::User,
            &[judged("docs/search", "v2", ToolStanding::Held(Hold::New))],
        );
        assert_eq!(
            held.approve(&shown, &held.propose(&shown)),
            Approval::ChangedMeanwhile
        );
        assert!(pins.pins().unwrap().is_empty(), "nothing pinned");

        // As shown: pinned by that hash.
        let shown = held.held("docs/search").unwrap();
        assert_eq!(
            held.approve(&shown, &held.propose(&shown)),
            Approval::Pinned
        );
        let pinned = pins.pins().unwrap();
        assert_eq!(
            pinned
                .get(&TrustResourceKind::McpTool, "docs/search")
                .unwrap()
                .hash,
            shown.definition.hash
        );
        assert!(held.held("docs/search").is_none());
        // A second question's yes about the same definition runs too.
        assert_eq!(
            held.approve(&shown, &held.propose(&shown)),
            Approval::Already
        );
        // A listing judged before the pin does not hold it again.
        held.judged(
            "docs",
            Origin::User,
            &[judged("docs/search", "v2", ToolStanding::Held(Hold::New))],
        );
        assert!(held.held("docs/search").is_none());
        // A server that stops takes its held tools with it.
        held.judged(
            "docs",
            Origin::User,
            &[judged("docs/other", "o", ToolStanding::Held(Hold::Changed))],
        );
        held.stopped("docs");
        assert!(held.held("docs/other").is_none());
    }

    /// A project's tool is pinned with the project's trust, never in the
    /// user's pins; with nowhere to keep it, the yes is not kept and says
    /// why.
    #[test]
    fn a_projects_tool_is_pinned_with_its_trust() {
        let scratch = cineris_testkit::Scratch::outside("cineris-core-unit", "mcp_held_project");
        let clock: SharedClock = Arc::new(FakeClock::starting_at("2026-11-27T10:00:00Z").unwrap());
        let pins = PinStore::new(scratch.path().join("pins.toml"), Arc::clone(&clock));
        let trust = TrustStore::new(scratch.path().join("trust.toml"), clock);
        let key = ProjectKey::new("k");
        trust.trust(&key, "~/w", &[], false).unwrap();
        let held = HeldTools::new(Stores {
            user: Some(pins.clone()),
            project: Some((trust.clone(), key.clone())),
        });
        let tool = judged("docs/search", "v1", ToolStanding::Held(Hold::New));
        held.judged("docs", Origin::ProjectMcpJson, std::slice::from_ref(&tool));
        let shown = held.held("docs/search").unwrap();
        assert_eq!(
            held.approve(&shown, &held.propose(&shown)),
            Approval::Pinned
        );
        assert!(pins.pins().unwrap().is_empty(), "not the user's");
        assert_eq!(
            trust
                .project(&key)
                .unwrap()
                .pinned_of(&TrustResourceKind::McpTool),
            [("docs/search".to_owned(), tool.definition.hash)]
        );

        let nowhere = HeldTools::new(Stores::default());
        nowhere.judged("docs", Origin::User, &[tool]);
        let shown = nowhere.held("docs/search").unwrap();
        assert!(matches!(
            nowhere.approve(&shown, &nowhere.propose(&shown)),
            Approval::NotKept(_)
        ));
        assert!(nowhere.held("docs/search").is_some(), "still held");
    }
}
