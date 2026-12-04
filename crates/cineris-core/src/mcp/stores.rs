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
//! **Signed** (the signed approvals step): a change is the store's own
//! proposal, `PinStore::propose` or `TrustStore::propose`, worked out with
//! the key the person's approvals are open with, read afresh at each
//! proposal, commit and look and never kept: approvals opened in the
//! middle of a session count from then on. The question carries it whole
//! (`ToolDefinitionDetail::proposal`), with what it changes in words, and
//! the yes commits it only with the person's signature over it, checked
//! with that key: an allow with none, or with one that is not theirs,
//! writes nothing ([`NotCommitted::Unsigned`]). A store that changed since
//! the proposal writes nothing, and the person is asked again
//! ([`NotCommitted::Moved`]). With the approvals not open, nothing can be
//! proposed, and no yes is kept. The reads take the same key: only what
//! verifies is approved, and without it nothing of the user's pins or of a
//! project's MCP is.

use std::sync::Arc;

use cineris_policy::signed::{Signature, Verifier};
use cineris_policy::{
    Definition, PinChange, PinError, PinProposal, PinStore, ProjectTrust, TrustChange, TrustError,
    TrustProposal, TrustStore, UserPins,
};
use cineris_protocol::ids::ProjectKey;
use cineris_protocol::methods::{ApprovalProposal, PinWrite, TrustResourceKind};

use crate::person::Opened;

/// The user's pins as `store` holds them now, checked with `verifier`, the
/// session's key: `None` when the file cannot be read, and then nothing of
/// the user's is approved.
pub(crate) fn user_pins(store: &PinStore, verifier: Option<&Verifier>) -> Option<UserPins> {
    store.pins(verifier).ok()
}

/// What the user trusts of the project `key` now, checked with `verifier`,
/// the session's key: `None` when the store cannot be read, and then
/// nothing of the project's is approved.
pub(crate) fn project_trust(
    store: &TrustStore,
    key: &ProjectKey,
    verifier: Option<&Verifier>,
) -> Option<ProjectTrust> {
    store.project(key, verifier).ok()
}

/// Where a session's MCP pins are kept: the user's pins, and the project's
/// trust with its key (`None` with no state directory), and the core's
/// opened approvals, whose key a yes is checked with.
#[derive(Debug, Clone, Default)]
pub(crate) struct Stores {
    /// `pins.toml`.
    user: Option<PinStore>,
    /// `trust.toml`, and the project's key.
    project: Option<(TrustStore, ProjectKey)>,
    /// The core's opened approvals: the key a change is worked out
    /// against, and its signature checked with, read at each proposal,
    /// commit and look and never kept here.
    person: Arc<Opened>,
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
    UnpinUsers(TrustResourceKind, String),
    /// Takes the session's project's approval of each of these away, each
    /// only while it is still at the hash given (`TrustChange::Drop`).
    UnpinProjects(Vec<Definition>),
}

/// The store's own proposal of a change, which the person signs.
#[derive(Debug, Clone)]
enum Worked {
    /// Of the user's pins.
    User(Box<PinProposal>),
    /// Of the project's trust.
    Project(Box<TrustProposal>),
    /// The change changes nothing (a removal of what is not there):
    /// nothing is written, and nothing needs signing.
    Nothing,
}

/// A change proposed to a person: what it writes, and the same in words.
#[derive(Debug, Clone)]
pub(crate) struct Proposal {
    change: Change,
    /// The project whose trust a `PinProjects` writes to.
    project: Option<ProjectKey>,
    /// What it does, a sentence each, for the question that asks for it.
    pub(crate) summary: Vec<String>,
    /// The store's proposal, which a yes is signed over; or why there is
    /// none, and so no yes can be kept.
    worked: Result<Worked, String>,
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

    /// What the person signs, for the question to carry: the user's pins,
    /// or the project's entry, whole as a yes would leave them. `None` when
    /// nothing can be signed.
    pub(crate) fn view(&self) -> Option<ApprovalProposal> {
        match &self.worked {
            Ok(Worked::User(proposal)) => Some(proposal.view()),
            Ok(Worked::Project(proposal)) => Some(proposal.view()),
            Ok(Worked::Nothing) | Err(_) => None,
        }
    }

    /// The signature `key` makes over what the person is asked to sign:
    /// for a yes given with the person's password where no front end signs
    /// it (`cineris mcp approve` and `remove`). `None` when there is nothing
    /// to sign.
    pub(crate) fn signed_with(&self, key: &cineris_policy::signed::PersonKey) -> Option<Signature> {
        match &self.worked {
            Ok(Worked::User(proposal)) => Some(key.sign(proposal.statement())),
            Ok(Worked::Project(proposal)) => Some(key.sign(proposal.statement())),
            Ok(Worked::Nothing) | Err(_) => None,
        }
    }

    /// Why nothing can be signed, when the store could not work the change
    /// out: for a front end that builds the proposal on its own side.
    pub(crate) fn not_worked(&self) -> Option<&str> {
        self.worked.as_ref().err().map(String::as_str)
    }

    /// What a signed yes changes, a line each, as the store worked it out:
    /// for the person to read before they sign. Empty when nothing can be
    /// signed.
    pub(crate) fn signed_summary(&self) -> Vec<String> {
        match &self.worked {
            Ok(Worked::User(proposal)) => proposal.summary().to_vec(),
            Ok(Worked::Project(proposal)) => proposal.summary().to_vec(),
            Ok(Worked::Nothing) | Err(_) => Vec::new(),
        }
    }
}

/// Why a proposal was not committed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NotCommitted {
    /// What it would write changed since it was proposed: the person is to
    /// be asked again.
    Moved,
    /// The yes carried no signature, or one that is not the person's over
    /// the proposal: nothing is written.
    Unsigned,
    /// It could not be written, or not proposed, in a sentence.
    Failed(String),
}

impl Stores {
    /// The stores `user` and `project`, with the core's opened approvals,
    /// `person`.
    pub(crate) fn new(
        user: Option<PinStore>,
        project: Option<(TrustStore, ProjectKey)>,
        person: Arc<Opened>,
    ) -> Self {
        Self {
            user,
            project,
            person,
        }
    }

    /// The user's pins as the file holds them, read with no key: what it
    /// names, signed or not, for a removal to list before the person's
    /// password; never what approves. `None` with no file to read.
    pub(crate) fn user_pins_unchecked(&self) -> Option<UserPins> {
        self.user.as_ref().and_then(|store| user_pins(store, None))
    }

    /// The person's key, as their approvals are open now: read once at the
    /// start of each look, proposal and commit, never kept.
    pub(crate) fn verifier(&self) -> Option<Verifier> {
        self.person.verifier()
    }

    /// Proposes `change`, for a question to put to a person: in words, and
    /// as the store works it out with the session's key, for the person to
    /// sign. It reads a store: call it on the blocking pool.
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
            worked: self.worked(&change),
            change,
            summary,
        }
    }

    /// The store's proposal of `change`, worked out with the person's key
    /// as their approvals are open now.
    fn worked(&self, change: &Change) -> Result<Worked, String> {
        let Some(verifier) = self.verifier() else {
            return Err("your approvals are not open, so no approval can be signed".to_owned());
        };
        let verifier = &verifier;
        let nowhere = || "there is no state directory to keep it in".to_owned();
        let pins = |changes: Vec<PinChange>| {
            let store = self.user.as_ref().ok_or_else(nowhere)?;
            match store.propose(&changes, verifier) {
                Ok(Some(proposal)) => Ok(Worked::User(Box::new(proposal))),
                Ok(None) => Ok(Worked::Nothing),
                Err(failure) => Err(failure.to_string()),
            }
        };
        let trust = |change: TrustChange| {
            let (store, key) = self.project.as_ref().ok_or_else(nowhere)?;
            match store.propose(key, change, Some(verifier)) {
                Ok(Some(proposal)) => Ok(Worked::Project(Box::new(proposal))),
                Ok(None) => Ok(Worked::Nothing),
                Err(failure) => Err(failure.to_string()),
            }
        };
        match change {
            Change::PinUsers(definitions) => pins(
                definitions
                    .iter()
                    .map(|definition| PinChange::Pin(definition.clone().into()))
                    .collect(),
            ),
            Change::UnpinUsers(kind, name) => pins(vec![PinChange::Unpin {
                kind: kind.clone(),
                name: name.clone(),
            }]),
            Change::PinProjects(definitions) => trust(TrustChange::Approve {
                approved: definitions.iter().cloned().map(Into::into).collect(),
                git_shown: false,
                dropping: Vec::new(),
            }),
            Change::UnpinProjects(definitions) => trust(TrustChange::Drop {
                pins: definitions.clone(),
            }),
        }
    }

    /// Commits `proposal`, on the person's yes to it, signed with
    /// `signature`: only when it is theirs, checked with the person's key
    /// as their approvals are open now, over exactly what was proposed. It writes a store: call it on the
    /// blocking pool.
    pub(crate) fn commit(
        &self,
        proposal: &Proposal,
        signature: Option<&Signature>,
    ) -> Result<(), NotCommitted> {
        let worked = proposal
            .worked
            .as_ref()
            .map_err(|why| NotCommitted::Failed(why.clone()))?;
        let verifier = self.verifier();
        let (Some(signature), Some(verifier)) = (signature, verifier.as_ref()) else {
            return match worked {
                Worked::Nothing => Ok(()),
                Worked::User(_) | Worked::Project(_) => Err(NotCommitted::Unsigned),
            };
        };
        let nowhere =
            || NotCommitted::Failed("there is no state directory to keep it in".to_owned());
        match worked {
            Worked::Nothing => Ok(()),
            Worked::User(worked) => {
                let store = self.user.as_ref().ok_or_else(nowhere)?;
                match store.commit(worked, signature, verifier) {
                    Ok(_) => Ok(()),
                    Err(PinError::Moved { .. }) => Err(NotCommitted::Moved),
                    Err(PinError::NotSigned { .. }) => Err(NotCommitted::Unsigned),
                    Err(failure) => Err(NotCommitted::Failed(failure.to_string())),
                }
            }
            Worked::Project(worked) => {
                let (store, key) = self.project.as_ref().ok_or_else(nowhere)?;
                // Proposed for another project: never written to this one.
                if proposal.project.as_ref() != Some(key) {
                    return Err(NotCommitted::Failed(
                        "it was proposed for another project's trust".to_owned(),
                    ));
                }
                match store.commit(worked, signature, verifier) {
                    Ok(_) => Ok(()),
                    Err(TrustError::Moved { .. }) => Err(NotCommitted::Moved),
                    Err(TrustError::NotSigned { .. }) => Err(NotCommitted::Unsigned),
                    Err(failure) => Err(NotCommitted::Failed(failure.to_string())),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use cineris_base::{FakeClock, SharedClock};
    use cineris_policy::test_support::Person;

    use super::*;

    /// The person's signature over what `proposal` would write, as a front
    /// end makes it from the question.
    fn signed(person: &Person, proposal: &Proposal) -> Signature {
        let view = proposal.view().expect("something to sign");
        person.sign(&cineris_policy::signed::statement_of(&view).unwrap())
    }

    /// A proposal names what it writes, and the store of each; committed
    /// with the person's signature, it is read back through the adapter. A
    /// project's pins need its trust; a removal is a proposal too.
    #[test]
    fn a_proposal_writes_what_it_names_once_committed_signed() {
        let scratch = cineris_testkit::Scratch::outside("cineris-core-unit", "mcp_stores");
        let clock: SharedClock = Arc::new(FakeClock::starting_at("2026-11-27T10:00:00Z").unwrap());
        let pins = PinStore::new(scratch.path().join("pins.toml"), Arc::clone(&clock));
        let trust = TrustStore::new(scratch.path().join("trust.toml"), clock);
        let key = ProjectKey::new("k");
        let person = Person::new();
        let verifier = person.verifier();
        let stores = Stores::new(
            Some(pins.clone()),
            Some((trust.clone(), key.clone())),
            crate::person::Opened::with(verifier),
        );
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
        assert!(
            mine.signed_summary()
                .iter()
                .any(|line| line.contains("docs/search")),
            "{:?}",
            mine.signed_summary()
        );
        // Proposed, nothing is written; unsigned, or signed over something
        // else, nothing either.
        assert!(user_pins(&pins, Some(&verifier)).unwrap().is_empty());
        assert_eq!(stores.commit(&mine, None), Err(NotCommitted::Unsigned));
        let other = Definition::of(TrustResourceKind::McpTool, "docs/fetch", ["v1"]);
        let elsewhere = signed(&person, &stores.propose(Change::PinUsers(vec![other])));
        assert_eq!(
            stores.commit(&mine, Some(&elsewhere)),
            Err(NotCommitted::Unsigned)
        );
        assert!(user_pins(&pins, Some(&verifier)).unwrap().is_empty());
        stores.commit(&mine, Some(&signed(&person, &mine))).unwrap();
        assert!(
            user_pins(&pins, Some(&verifier))
                .unwrap()
                .get(&tool.kind, &tool.name)
                .is_some()
        );
        // Committed once, the same proposal is not committed again: the
        // pins moved.
        assert_eq!(
            stores.commit(&mine, Some(&signed(&person, &mine))),
            Err(NotCommitted::Moved)
        );

        let theirs = stores.propose(Change::PinProjects(vec![tool.clone()]));
        assert_eq!(theirs.writes()[0].project, Some(key.clone()));
        // Not trusted: nothing of the project's can be pinned, nor signed.
        assert!(theirs.view().is_none());
        assert!(matches!(
            stores.commit(&theirs, None),
            Err(NotCommitted::Failed(_))
        ));
        person.trust(&trust, &key, "~/w", &[], false);
        let theirs = stores.propose(Change::PinProjects(vec![tool.clone()]));
        stores
            .commit(&theirs, Some(&signed(&person, &theirs)))
            .unwrap();
        assert_eq!(
            project_trust(&trust, &key, Some(&verifier))
                .unwrap()
                .pinned_of(&TrustResourceKind::McpTool),
            [("docs/search".to_owned(), tool.hash)]
        );

        // A project's approval goes by the hash given, and only by it.
        let other = Definition::of(TrustResourceKind::McpTool, "docs/search", ["v2"]);
        let stale = stores.propose(Change::UnpinProjects(vec![other]));
        assert!(stale.writes().is_empty());
        assert!(stale.view().is_none(), "nothing to take away");
        stores.commit(&stale, None).unwrap();
        assert_eq!(
            project_trust(&trust, &key, Some(&verifier))
                .unwrap()
                .pinned_of(&TrustResourceKind::McpTool)
                .len(),
            1,
            "at another hash: kept"
        );
        let unpin = stores.propose(Change::UnpinProjects(vec![tool.clone()]));
        assert_eq!(stores.commit(&unpin, None), Err(NotCommitted::Unsigned));
        stores
            .commit(&unpin, Some(&signed(&person, &unpin)))
            .unwrap();
        assert!(
            project_trust(&trust, &key, Some(&verifier))
                .unwrap()
                .pinned_of(&TrustResourceKind::McpTool)
                .is_empty()
        );

        let removal = stores.propose(Change::UnpinUsers(tool.kind.clone(), tool.name.clone()));
        assert!(removal.writes().is_empty());
        stores
            .commit(&removal, Some(&signed(&person, &removal)))
            .unwrap();
        assert!(user_pins(&pins, Some(&verifier)).unwrap().is_empty());
        // With no state directory, nothing is kept, and it says so.
        let nowhere = Stores::new(None, None, crate::person::Opened::with(verifier));
        assert!(matches!(
            nowhere.commit(&nowhere.propose(Change::PinUsers(vec![tool.clone()])), None),
            Err(NotCommitted::Failed(_))
        ));
    }

    /// With the person's approvals not open, nothing is proposed for them
    /// to sign, and no yes writes anything: the store
    /// is not even read for it.
    #[test]
    fn without_the_approvals_open_nothing_is_proposed_or_kept() {
        let scratch = cineris_testkit::Scratch::outside("cineris-core-unit", "mcp_stores_shut");
        let clock: SharedClock = Arc::new(FakeClock::starting_at("2026-11-27T10:00:00Z").unwrap());
        let pins = PinStore::new(scratch.path().join("pins.toml"), clock);
        let stores = Stores::new(Some(pins.clone()), None, Arc::default());
        let tool = Definition::of(TrustResourceKind::McpTool, "docs/search", ["v1"]);
        let proposal = stores.propose(Change::PinUsers(vec![tool]));
        assert!(proposal.view().is_none());
        assert!(proposal.signed_summary().is_empty());
        let Err(NotCommitted::Failed(why)) = stores.commit(&proposal, None) else {
            panic!("kept with no approvals open");
        };
        assert!(why.contains("approvals are not open"), "{why}");
        assert!(pins.pins(None).unwrap().is_empty(), "nothing written");
    }
}
