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
//!
//! **A yes is kept only signed** (the signed approvals step): the question
//! carries the store's proposal, and the pin is written only with the
//! person's signature over it, checked with the session's key. An allow
//! with none, or with one that is not theirs, pins nothing and does not run
//! the call: the tool stays held, and is asked about again at its next call
//! ([`Approval::Unsigned`]).
//!
//! **The registry's own hold counts too** (the full review of step 30's
//! third part): a tool the registry holds and this table has no definition
//! of (its server stopped and its tools stay registered for its restart,
//! or it was registered by another way in) is refused, needing approval,
//! never run: [`HeldTools::held_call`]. No path runs a tool the registry
//! holds without a person's yes to the definition shown.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use cineris_mcp::Hold;
use cineris_mcp::Origin;
use cineris_policy::Definition;
use cineris_tools::Json;

use cineris_policy::signed::Signature;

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
    /// The yes carried no signature, or one that is not the person's over
    /// what the question proposed: nothing is pinned, the call does not
    /// run, and the tool stays held, to be asked about again.
    Unsigned,
    /// The pin could not be written, or no yes could be signed (the
    /// person's approvals are not open): nothing is
    /// pinned, the call does not run, and the tool stays held, to be asked
    /// about again. Why, in a sentence.
    NotKept(String),
}

/// How a call of a dynamic tool stands against what is held.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum HeldCall {
    /// Held, and its definition is here: the question is put about it.
    Asked(HeldTool),
    /// The call's plan or the registry holds it, and this table has no
    /// definition of it to show: refused, needing approval by the person's
    /// own command, as `tool_call`'s run refuses it ([`Hold::refusal`]).
    Refused {
        /// Why, with how the person approves it.
        reason: String,
    },
}

/// The held tools of a session's running servers, by full name.
#[derive(Debug)]
pub(crate) struct HeldTools {
    state: Mutex<State>,
    stores: Stores,
    /// The session's registry: its own hold of a tool counts too. Held
    /// weakly: the registry holds the extensions' tools, which hold the
    /// session's policy, which holds this table, and a strong hold here
    /// would keep a closed session's parts, its log open among them.
    registry: Weak<cineris_tools::ToolRegistry>,
}

#[derive(Debug, Default)]
struct State {
    held: BTreeMap<String, HeldTool>,
    /// What a person's yes pinned in this session, by the store it went to
    /// (a project's, or the user's) and the full name: a listing judged
    /// against a reading of the stores from before it does not hold it
    /// again at that very hash.
    approved: BTreeMap<(bool, String), cineris_base::ContentHash>,
}

impl HeldTools {
    /// Held tools pinned, on a person's yes, in `stores`; `registry` is the
    /// session's, whose own hold of a tool counts too.
    pub(crate) fn new(registry: &Arc<cineris_tools::ToolRegistry>, stores: Stores) -> Self {
        Self {
            state: Mutex::default(),
            stores,
            registry: Arc::downgrade(registry),
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Puts the tools `server` listed, judged: its held ones in place of
    /// what was held of it before. A tool a person approved in this session
    /// at that very hash is not held again. Says how each stands as this
    /// table took it, in the order given: what the registry registers it
    /// with, so that a tool approved since the stores were read is not held
    /// there either (the second round of the review of step 30's third
    /// part).
    pub(crate) fn judged(
        &self,
        server: &str,
        origin: Origin,
        tools: &[JudgedTool],
    ) -> Vec<ToolStanding> {
        let mut state = self.state();
        let prefix = format!("{server}/");
        state.held.retain(|name, _| !name.starts_with(&prefix));
        let mut standings = Vec::with_capacity(tools.len());
        for tool in tools {
            let ToolStanding::Held(hold) = tool.standing else {
                standings.push(tool.standing);
                continue;
            };
            let name = &tool.definition.name;
            let key = (origin.is_project(), name.clone());
            if state.approved.get(&key) == Some(&tool.definition.hash) {
                standings.push(ToolStanding::Approved);
                continue;
            }
            standings.push(tool.standing);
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
        standings
    }

    /// What a yes to `held` writes, proposed for its question: its pin by
    /// the hash shown, in the user's pins for the user's server, with the
    /// project's trust for a project's. It reads a store: call it on the
    /// blocking pool.
    pub(crate) fn propose(&self, held: &HeldTool) -> Proposal {
        let pin = vec![held.definition.clone()];
        self.stores.propose(if held.origin.is_project() {
            Change::PinProjects(pin)
        } else {
            Change::PinUsers(pin)
        })
    }

    /// Forgets what is held of `server`: its source left the registry. A
    /// server that stops and whose tools stay registered, for its restart
    /// at their next use, keeps what is held of it.
    pub(crate) fn unregistered(&self, server: &str) {
        let prefix = format!("{server}/");
        self.state()
            .held
            .retain(|name, _| !name.starts_with(&prefix));
    }

    /// The key the session's yeses are checked with, and its stores read
    /// with: the person's, as their approvals are open now. A look reads
    /// it once, at its start, so that approvals opened since the last look
    /// count in it.
    pub(crate) fn verifier(&self) -> Option<cineris_policy::signed::Verifier> {
        self.stores.verifier()
    }

    /// The held tool of this full name (`server/tool`), if it is held.
    pub(crate) fn held(&self, name: &str) -> Option<HeldTool> {
        self.state().held.get(name).cloned()
    }

    /// How a call of the dynamic tool `name`, planned with `planned` (its
    /// plan's hold, `cineris_tools::Plan::hold`), stands: asked about, when
    /// this table holds its definition; refused, when the registry holds it
    /// now and this table has nothing of it to show; `None` when nothing
    /// holds it. The registry's hold is read as it is now, never the plan's:
    /// a second call of a tool a person approved since it was planned is
    /// not held any more (the second round of the review of step 30's third
    /// part). The plan's counts only once the registry is gone.
    pub(crate) fn held_call(&self, name: &str, planned: Option<Hold>) -> Option<HeldCall> {
        if let Some(held) = self.held(name) {
            return Some(HeldCall::Asked(held));
        }
        let hold = match self.registry.upgrade() {
            Some(registry) => registry.held(name),
            None => planned,
        }?;
        Some(HeldCall::Refused {
            reason: hold.refusal(name),
        })
    }

    /// Commits `proposal`, what the question about `shown` proposed, the
    /// held tool as a person was shown it and said yes to, signed with
    /// `signature`, if it is still what is held of that name: by the hash
    /// shown, and only with the person's signature over the proposal. It
    /// writes a store: call it on the blocking pool.
    pub(crate) fn approve(
        &self,
        shown: &HeldTool,
        proposal: &Proposal,
        signature: Option<&Signature>,
    ) -> Approval {
        let name = &shown.definition.name;
        let key = (shown.origin.is_project(), name.clone());
        {
            let state = self.state();
            match state.held.get(name) {
                Some(now) if now.definition == shown.definition => {}
                None if state.approved.get(&key) == Some(&shown.definition.hash) => {
                    return Approval::Already;
                }
                _ => return Approval::ChangedMeanwhile,
            }
        }
        // Written with no lock of this table held: a store's lock can be
        // waited for (`cineris_base::private::LOCK_WAIT`).
        match self.stores.commit(proposal, signature) {
            Ok(()) => {}
            // The stores changed under the proposal: asked again.
            Err(NotCommitted::Moved) => return Approval::ChangedMeanwhile,
            // Not the person's signature: nothing is pinned, and the call
            // is not run.
            Err(NotCommitted::Unsigned) => return Approval::Unsigned,
            // Not pinned, so still held here and in the registry, which
            // lifts a hold only for a pin: the call is not run.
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
            // The tool registered beside it is the one shown, listed with
            // it: its hold in the registry goes too.
            if let Some(registry) = self.registry.upgrade() {
                registry.lift_hold(name);
            }
        }
        state.approved.insert(key, shown.definition.hash);
        Approval::Pinned
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use cineris_base::{FakeClock, SharedClock};
    use cineris_policy::test_support::Person;
    use cineris_policy::{PinStore, TrustStore};
    use cineris_protocol::ids::ProjectKey;
    use cineris_protocol::methods::TrustResourceKind;
    use serde_json::json;

    use super::*;

    fn registry() -> Arc<cineris_tools::ToolRegistry> {
        Arc::new(cineris_tools::ToolRegistry::new())
    }

    /// The person's yes to `shown`: its question's proposal, signed as a
    /// front end signs it, and committed.
    fn yes(held: &HeldTools, shown: &HeldTool, person: &Person) -> Approval {
        let proposal = held.propose(shown);
        let view = proposal.view().expect("something to sign");
        let signature = person.sign(&cineris_policy::signed::statement_of(&view).unwrap());
        held.approve(shown, &proposal, Some(&signature))
    }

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
        let person = Person::new();
        let pins = PinStore::new(scratch.path().join("pins.toml"), clock);
        let held = HeldTools::new(
            &registry(),
            Stores::new(
                Some(pins.clone()),
                None,
                crate::person::Opened::with(person.verifier()),
            ),
        );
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
        assert_eq!(yes(&held, &shown, &person), Approval::ChangedMeanwhile);
        assert!(
            pins.pins(Some(&person.verifier())).unwrap().is_empty(),
            "nothing pinned"
        );

        // As shown: pinned by that hash.
        let shown = held.held("docs/search").unwrap();
        assert_eq!(yes(&held, &shown, &person), Approval::Pinned);
        let pinned = pins.pins(Some(&person.verifier())).unwrap();
        assert_eq!(
            pinned
                .get(&TrustResourceKind::McpTool, "docs/search")
                .unwrap()
                .hash,
            shown.definition.hash
        );
        assert!(held.held("docs/search").is_none());
        // A second question's yes about the same definition runs too.
        assert_eq!(yes(&held, &shown, &person), Approval::Already);
        // A listing judged before the pin does not hold it again.
        held.judged(
            "docs",
            Origin::User,
            &[judged("docs/search", "v2", ToolStanding::Held(Hold::New))],
        );
        assert!(held.held("docs/search").is_none());
        // Listed again at another hash after its yes: held again, as
        // changed (the full review of the third part).
        held.judged(
            "docs",
            Origin::User,
            &[judged(
                "docs/search",
                "v3",
                ToolStanding::Held(Hold::Changed),
            )],
        );
        let again = held
            .held("docs/search")
            .expect("held again at another hash");
        assert_eq!(again.hold, Hold::Changed);
        // Its server stops while that is asked about, and its source leaves
        // the registry: the yes to it is no yes to the earlier pin.
        held.unregistered("docs");
        assert!(held.held("docs/search").is_none());
        assert_eq!(yes(&held, &again, &person), Approval::ChangedMeanwhile);
        assert_eq!(
            pins.pins(Some(&person.verifier()))
                .unwrap()
                .get(&TrustResourceKind::McpTool, "docs/search")
                .unwrap()
                .hash,
            shown.definition.hash,
            "the earlier pin stands"
        );
    }

    /// What a yes pinned is kept by the store it went to: a project's tool
    /// of the same name and hash as one of the user's approved is still
    /// held (the full review of the third part).
    #[test]
    fn what_a_yes_pinned_is_kept_by_its_store() {
        let scratch = cineris_testkit::Scratch::outside("cineris-core-unit", "mcp_held_stores");
        let clock: SharedClock = Arc::new(FakeClock::starting_at("2026-11-27T10:00:00Z").unwrap());
        let person = Person::new();
        let pins = PinStore::new(scratch.path().join("pins.toml"), clock);
        let held = HeldTools::new(
            &registry(),
            Stores::new(
                Some(pins),
                None,
                crate::person::Opened::with(person.verifier()),
            ),
        );
        let tool = judged("docs/search", "v1", ToolStanding::Held(Hold::New));
        held.judged("docs", Origin::User, std::slice::from_ref(&tool));
        let shown = held.held("docs/search").unwrap();
        assert_eq!(yes(&held, &shown, &person), Approval::Pinned);
        held.judged("docs", Origin::ProjectConfig, std::slice::from_ref(&tool));
        assert!(
            held.held("docs/search").is_some(),
            "a project's is another pin"
        );
        // The user's own, listed again at that hash, stays approved.
        held.judged("docs", Origin::User, std::slice::from_ref(&tool));
        assert!(held.held("docs/search").is_none());
    }

    /// A call is asked about when this table holds the tool's definition,
    /// and is nothing of the table's when neither it nor the registry holds
    /// it (a tool the registry holds with nothing here is refused: the
    /// core's rig shows it).
    #[test]
    fn a_call_is_asked_about_only_with_its_definition_here() {
        let held = HeldTools::new(&registry(), Stores::default());
        assert_eq!(held.held_call("docs/search", None), None);
        // Planned held, with nothing here to show: refused, saying how.
        let Some(HeldCall::Refused { reason }) = held.held_call("docs/search", Some(Hold::New))
        else {
            panic!("not refused");
        };
        assert!(reason.contains("`cineris mcp approve docs`"), "{reason}");
        held.judged(
            "docs",
            Origin::User,
            &[judged("docs/search", "v1", ToolStanding::Held(Hold::New))],
        );
        assert!(matches!(
            held.held_call("docs/search", Some(Hold::New)),
            Some(HeldCall::Asked(_))
        ));
    }

    /// With the registry there, its hold as it is now decides, never the
    /// plan's: a call planned held whose tool a person approved since is
    /// not held, and one the registry holds is refused whatever its plan
    /// said (the second round of the review of step 30's third part).
    #[test]
    fn the_registrys_hold_now_decides_never_the_plans() {
        let registry = registry();
        let dummy: Arc<dyn cineris_tools::Tool> = Arc::new(cineris_tools::ToolSearch::new(
            Arc::new(cineris_tools::ToolRegistry::new()),
        ));
        registry
            .set_source_with_holds(
                "docs",
                cineris_tools::SourceKind::Mcp,
                "",
                vec![cineris_tools::DynamicTool {
                    tool: dummy,
                    hold: Some(Hold::New),
                }],
            )
            .unwrap();
        let held = HeldTools::new(&registry, Stores::default());
        let Some(HeldCall::Refused { reason }) = held.held_call("docs/tool_search", None) else {
            panic!("the registry holds it");
        };
        assert!(reason.contains("`cineris mcp approve docs`"), "{reason}");
        assert!(registry.lift_hold("docs/tool_search"));
        assert_eq!(
            held.held_call("docs/tool_search", Some(Hold::New)),
            None,
            "approved since it was planned"
        );
    }

    /// A project's tool is pinned with the project's trust, never in the
    /// user's pins; with nowhere to keep it, the yes is not kept and says
    /// why.
    #[test]
    fn a_projects_tool_is_pinned_with_its_trust() {
        let scratch = cineris_testkit::Scratch::outside("cineris-core-unit", "mcp_held_project");
        let clock: SharedClock = Arc::new(FakeClock::starting_at("2026-11-27T10:00:00Z").unwrap());
        let person = Person::new();
        let pins = PinStore::new(scratch.path().join("pins.toml"), Arc::clone(&clock));
        let trust = TrustStore::new(scratch.path().join("trust.toml"), clock);
        let key = ProjectKey::new("k");
        person.trust(&trust, &key, "~/w", &[], false);
        let held = HeldTools::new(
            &registry(),
            Stores::new(
                Some(pins.clone()),
                Some((trust.clone(), key.clone())),
                crate::person::Opened::with(person.verifier()),
            ),
        );
        let tool = judged("docs/search", "v1", ToolStanding::Held(Hold::New));
        held.judged("docs", Origin::ProjectMcpJson, std::slice::from_ref(&tool));
        let shown = held.held("docs/search").unwrap();
        assert_eq!(yes(&held, &shown, &person), Approval::Pinned);
        assert!(
            pins.pins(Some(&person.verifier())).unwrap().is_empty(),
            "not the user's"
        );
        assert_eq!(
            trust
                .project(&key, Some(&person.verifier()))
                .unwrap()
                .pinned_of(&TrustResourceKind::McpTool),
            [("docs/search".to_owned(), tool.definition.hash)]
        );

        let nowhere = HeldTools::new(
            &registry(),
            Stores::new(None, None, crate::person::Opened::with(person.verifier())),
        );
        nowhere.judged("docs", Origin::User, &[tool]);
        let shown = nowhere.held("docs/search").unwrap();
        assert!(matches!(
            nowhere.approve(&shown, &nowhere.propose(&shown), None),
            Approval::NotKept(_)
        ));
        assert!(nowhere.held("docs/search").is_some(), "still held");
    }

    /// An allow with no signature, or with one that is not the person's
    /// over what was proposed, pins nothing, and the tool stays held; with
    /// the approvals not open, nothing can be signed,
    /// and no allow is kept either. Then the person's own signed yes pins it
    /// (the signed approvals step).
    #[test]
    fn an_unsigned_allow_pins_nothing_and_the_tool_stays_held() {
        let scratch = cineris_testkit::Scratch::outside("cineris-core-unit", "mcp_held_unsigned");
        let clock: SharedClock = Arc::new(FakeClock::starting_at("2026-11-27T10:00:00Z").unwrap());
        let person = Person::new();
        let pins = PinStore::new(scratch.path().join("pins.toml"), clock);
        let held = HeldTools::new(
            &registry(),
            Stores::new(
                Some(pins.clone()),
                None,
                crate::person::Opened::with(person.verifier()),
            ),
        );
        let tool = judged("docs/search", "v1", ToolStanding::Held(Hold::New));
        held.judged("docs", Origin::User, std::slice::from_ref(&tool));
        let shown = held.held("docs/search").unwrap();
        let proposal = held.propose(&shown);
        assert_eq!(held.approve(&shown, &proposal, None), Approval::Unsigned);
        // Another key's signature over the very proposal.
        let model = Person::with_password("not the person's");
        let view = proposal.view().unwrap();
        let theirs = model.sign(&cineris_policy::signed::statement_of(&view).unwrap());
        assert_eq!(
            held.approve(&shown, &proposal, Some(&theirs)),
            Approval::Unsigned
        );
        assert!(held.held("docs/search").is_some(), "still held");
        assert!(
            pins.pins(Some(&person.verifier())).unwrap().is_empty(),
            "nothing written"
        );

        let shut = HeldTools::new(
            &registry(),
            Stores::new(Some(pins.clone()), None, Arc::default()),
        );
        shut.judged("docs", Origin::User, std::slice::from_ref(&tool));
        let asked = shut.held("docs/search").unwrap();
        let proposal = shut.propose(&asked);
        assert!(proposal.view().is_none(), "nothing to sign");
        let Approval::NotKept(why) = shut.approve(&asked, &proposal, None) else {
            panic!("kept with no approvals open");
        };
        assert!(why.contains("approvals are not open"), "{why}");
        assert!(
            pins.pins(Some(&person.verifier())).unwrap().is_empty(),
            "nothing written"
        );

        assert_eq!(yes(&held, &shown, &person), Approval::Pinned);
        assert!(held.held("docs/search").is_none());
        assert_eq!(
            pins.pins(Some(&person.verifier()))
                .unwrap()
                .get(&TrustResourceKind::McpTool, "docs/search")
                .unwrap()
                .hash,
            shown.definition.hash
        );
    }

    /// A session that began with the person's approvals shut, which they
    /// open in the middle of it: the same table's next proposal is worked
    /// out with the key they opened, and their signed yes is kept and
    /// counts, read with it. The stores read the key at each proposal,
    /// commit and look, and never keep it.
    #[test]
    fn approvals_opened_in_the_middle_of_a_session_count_from_then_on() {
        let scratch = cineris_testkit::Scratch::outside("cineris-core-unit", "mcp_held_opened");
        let clock: SharedClock = Arc::new(FakeClock::starting_at("2026-11-27T10:00:00Z").unwrap());
        let person = Person::new();
        let pins = PinStore::new(scratch.path().join("pins.toml"), clock);
        let opened = Arc::new(crate::person::Opened::default());
        let held = HeldTools::new(
            &registry(),
            Stores::new(Some(pins.clone()), None, Arc::clone(&opened)),
        );
        let tool = judged("docs/search", "v1", ToolStanding::Held(Hold::New));
        held.judged("docs", Origin::User, std::slice::from_ref(&tool));
        let asked = held.held("docs/search").unwrap();

        // Shut: nothing to sign, and no allow is kept.
        assert_eq!(held.verifier(), None);
        let shut = held.propose(&asked);
        assert!(shut.view().is_none(), "nothing to sign");
        assert!(matches!(
            held.approve(&asked, &shut, None),
            Approval::NotKept(_)
        ));
        assert!(held.held("docs/search").is_some(), "still held");

        // Opened: the same table proposes with the key, and the person's
        // signed yes is kept and counts.
        opened.open_now(person.verifier());
        assert_eq!(held.verifier(), Some(person.verifier()));
        assert_eq!(yes(&held, &asked, &person), Approval::Pinned);
        assert!(held.held("docs/search").is_none());
        assert_eq!(
            pins.pins(Some(&person.verifier()))
                .unwrap()
                .get(&TrustResourceKind::McpTool, "docs/search")
                .unwrap()
                .hash,
            asked.definition.hash
        );
    }
}
