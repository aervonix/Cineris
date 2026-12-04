//! Every read and write MCP makes of the user's pins (`pins.toml`) and the
//! project's trust (`trust.toml`), in one place
//! (`docs/steps/30/answered.md`, point 4: no store of MCP's own).
//!
//! **A write is two calls: propose, then commit.** A change is proposed
//! when a person is asked for it ([`Stores::propose`]): the proposal holds
//! exactly what the yes writes, in words too, and the question carries it
//! (`ToolDefinitionDetail::pins`). The person's yes commits it
//! ([`Stores::commit`]), and nothing else does. Every change goes so,
//! removals included.
//!
//! **The signed approvals, built alongside, change this file alone:** the
//! stores' writes become `PinStore::propose(PinChange::Pin(def) |
//! PinChange::Unpin(kind, name))` and `TrustStore::propose(key,
//! TrustChange::Approve { defs, git } | DropPins { … })`, each giving a
//! `Proposal { statement, summary, … }`, then `commit(&Proposal,
//! &Signature, &Verifier)`, which builds the statement again under the
//! store's lock and answers `Moved` when anything changed, for the person
//! to be asked again ([`NotCommitted::Moved`]); and the reads take the
//! session's verifier (`PinStore::pins(Option<&Verifier>)`,
//! `TrustStore::project(key, Option<&Verifier>)`), with which only what
//! verifies is approved, and without which nothing of a project's MCP is.
//! Today, with no signing, the yes is the commit, and the stores write as
//! they allow now.

use cineris_policy::{Definition, PinStore, ProjectTrust, TrustStore, UserPins};
use cineris_protocol::ids::ProjectKey;
use cineris_protocol::methods::{PinWrite, TrustResourceKind};

/// The user's pins as `store` holds them now: `None` when the file cannot
/// be read, and then nothing of the user's is approved.
pub(crate) fn user_pins(store: &PinStore) -> Option<UserPins> {
    store.pins().ok()
}

/// What the user trusts of the project `key` now: `None` when the store
/// cannot be read, and then nothing of the project's is approved.
pub(crate) fn project_trust(store: &TrustStore, key: &ProjectKey) -> Option<ProjectTrust> {
    store.project(key).ok()
}

/// Where a session's MCP pins are kept: the user's pins, and the project's
/// trust with its key. `None` with no state directory.
#[derive(Debug, Clone, Default)]
pub(crate) struct Stores {
    /// `pins.toml`.
    pub(crate) user: Option<PinStore>,
    /// `trust.toml`, and the project's key.
    pub(crate) project: Option<(TrustStore, ProjectKey)>,
}

/// A change to the stores, which a person's yes is asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Change {
    /// Pins these in the user's pins.
    PinUsers(Vec<Definition>),
    /// Pins these with the trust of the session's project, which must be
    /// trusted.
    PinProjects(Vec<Definition>),
    /// Takes the user's pin of this kind and name away.
    #[cfg_attr(
        not(test),
        allow(
            dead_code,
            reason = "`cineris mcp remove`'s, in a later part of step 30"
        )
    )]
    UnpinUsers(TrustResourceKind, String),
    /// Takes the session's project's approval of each of these away, each
    /// only while it is still at the hash given (`TrustStore::drop_pins`,
    /// step 28's fixes).
    #[cfg_attr(
        not(test),
        allow(
            dead_code,
            reason = "`cineris mcp remove`'s of a project's server or tool, in a later part of \
                      step 30"
        )
    )]
    UnpinProjects(Vec<Definition>),
}

/// A change proposed to a person: what it writes, and the same in words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Proposal {
    change: Change,
    /// The project whose trust a `PinProjects` writes to.
    project: Option<ProjectKey>,
    /// What it does, a sentence each, for the question that asks for it.
    pub(crate) summary: Vec<String>,
}

impl Proposal {
    /// The pins it writes, in order, as its question lists them.
    pub(crate) fn writes(&self) -> Vec<PinWrite> {
        let pin = |definition: &Definition, project: Option<ProjectKey>| PinWrite {
            kind: definition.kind.clone(),
            name: definition.name.clone(),
            hash: definition.hash.to_string(),
            project,
        };
        match &self.change {
            Change::PinUsers(definitions) => definitions
                .iter()
                .map(|definition| pin(definition, None))
                .collect(),
            Change::PinProjects(definitions) => definitions
                .iter()
                .map(|definition| pin(definition, self.project.clone()))
                .collect(),
            Change::UnpinUsers(..) | Change::UnpinProjects(..) => Vec::new(),
        }
    }
}

/// Why a proposal was not committed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NotCommitted {
    /// What it would write changed since it was proposed: the person is to
    /// be asked again. (The signed stores' answer; never given today.)
    #[allow(dead_code, reason = "the signed stores' answer, once they are built")]
    Moved,
    /// It could not be written, in a sentence.
    Failed(String),
}

impl Stores {
    /// Proposes `change`, for a question to put to a person.
    pub(crate) fn propose(&self, change: Change) -> Proposal {
        let code = |name: &str| cineris_base::in_code(name).into_owned();
        let summary = match &change {
            Change::PinUsers(definitions) => definitions
                .iter()
                .map(|definition| {
                    format!(
                        "Pin the {} `{}` in your own pins, by the hash {}.",
                        definition.kind,
                        code(&definition.name),
                        definition.hash
                    )
                })
                .collect(),
            Change::PinProjects(definitions) => definitions
                .iter()
                .map(|definition| {
                    format!(
                        "Pin the {} `{}` with this project's trust, by the hash {}.",
                        definition.kind,
                        code(&definition.name),
                        definition.hash
                    )
                })
                .collect(),
            Change::UnpinUsers(kind, name) => {
                vec![format!(
                    "Take your pin of the {kind} `{}` away.",
                    code(name)
                )]
            }
            Change::UnpinProjects(definitions) => definitions
                .iter()
                .map(|definition| {
                    format!(
                        "Take this project's approval of the {} `{}` away, while it is at the \
                         hash {}.",
                        definition.kind,
                        code(&definition.name),
                        definition.hash
                    )
                })
                .collect(),
        };
        Proposal {
            project: self.project.as_ref().map(|(_, key)| key.clone()),
            change,
            summary,
        }
    }

    /// Commits `proposal`, on the person's yes to it. It writes a store:
    /// call it on the blocking pool.
    pub(crate) fn commit(&self, proposal: &Proposal) -> Result<(), NotCommitted> {
        let nowhere =
            || NotCommitted::Failed("there is no state directory to keep it in".to_owned());
        match &proposal.change {
            Change::PinUsers(definitions) => {
                let store = self.user.as_ref().ok_or_else(nowhere)?;
                for definition in definitions {
                    store
                        .pin(definition)
                        .map_err(|failure| NotCommitted::Failed(failure.to_string()))?;
                }
                Ok(())
            }
            Change::PinProjects(definitions) | Change::UnpinProjects(definitions) => {
                let (store, key) = self.project.as_ref().ok_or_else(nowhere)?;
                // Proposed for another project: never written to this one.
                if proposal.project.as_ref() != Some(key) {
                    return Err(NotCommitted::Failed(
                        "it was proposed for another project's trust".to_owned(),
                    ));
                }
                let written = if matches!(proposal.change, Change::PinProjects(_)) {
                    store.approve(key, definitions, false).map(drop)
                } else {
                    store.drop_pins(key, definitions).map(drop)
                };
                written.map_err(|failure| NotCommitted::Failed(failure.to_string()))
            }
            Change::UnpinUsers(kind, name) => {
                let store = self.user.as_ref().ok_or_else(nowhere)?;
                store
                    .unpin(kind, name)
                    .map(drop)
                    .map_err(|failure| NotCommitted::Failed(failure.to_string()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use cineris_base::{FakeClock, SharedClock};

    use super::*;

    /// A proposal names what it writes, and the store of each; committed,
    /// it is read back through the adapter. A project's pins need its trust;
    /// a removal is a proposal too.
    #[test]
    fn a_proposal_writes_what_it_names_once_committed() {
        let scratch = cineris_testkit::Scratch::outside("cineris-core-unit", "mcp_stores");
        let clock: SharedClock = Arc::new(FakeClock::starting_at("2026-11-27T10:00:00Z").unwrap());
        let pins = PinStore::new(scratch.path().join("pins.toml"), Arc::clone(&clock));
        let trust = TrustStore::new(scratch.path().join("trust.toml"), clock);
        let key = ProjectKey::new("k");
        let stores = Stores {
            user: Some(pins.clone()),
            project: Some((trust.clone(), key.clone())),
        };
        let tool = Definition::of(TrustResourceKind::McpTool, "docs/search", ["v1"]);

        let mine = stores.propose(Change::PinUsers(vec![tool.clone()]));
        let [write] = mine.writes().try_into().unwrap();
        assert_eq!(
            (write.kind.as_str(), write.name.as_str(), write.project),
            ("mcp_tool", "docs/search", None)
        );
        assert_eq!(write.hash, tool.hash.to_string());
        assert!(
            mine.summary[0].contains("in your own pins"),
            "{:?}",
            mine.summary
        );
        // Proposed, nothing is written.
        assert!(user_pins(&pins).unwrap().is_empty());
        stores.commit(&mine).unwrap();
        assert!(
            user_pins(&pins)
                .unwrap()
                .get(&tool.kind, &tool.name)
                .is_some()
        );

        let theirs = stores.propose(Change::PinProjects(vec![tool.clone()]));
        assert_eq!(theirs.writes()[0].project, Some(key.clone()));
        // Not trusted: nothing of the project's can be pinned.
        assert!(matches!(
            stores.commit(&theirs),
            Err(NotCommitted::Failed(_))
        ));
        trust.trust(&key, "~/w", &[], false).unwrap();
        stores.commit(&theirs).unwrap();
        assert_eq!(
            project_trust(&trust, &key)
                .unwrap()
                .pinned_of(&TrustResourceKind::McpTool),
            [("docs/search".to_owned(), tool.hash)]
        );

        // A project's approval goes by the hash given, and only by it.
        let other = Definition::of(TrustResourceKind::McpTool, "docs/search", ["v2"]);
        let stale = stores.propose(Change::UnpinProjects(vec![other]));
        assert!(stale.writes().is_empty());
        stores.commit(&stale).unwrap();
        assert_eq!(
            project_trust(&trust, &key)
                .unwrap()
                .pinned_of(&TrustResourceKind::McpTool)
                .len(),
            1,
            "at another hash: kept"
        );
        stores
            .commit(&stores.propose(Change::UnpinProjects(vec![tool.clone()])))
            .unwrap();
        assert!(
            project_trust(&trust, &key)
                .unwrap()
                .pinned_of(&TrustResourceKind::McpTool)
                .is_empty()
        );

        let removal = stores.propose(Change::UnpinUsers(tool.kind.clone(), tool.name.clone()));
        assert!(removal.writes().is_empty());
        stores.commit(&removal).unwrap();
        assert!(user_pins(&pins).unwrap().is_empty());
        // With no state directory, nothing is kept, and it says so.
        assert!(matches!(
            Stores::default().commit(&mine),
            Err(NotCommitted::Failed(_))
        ));
    }
}
