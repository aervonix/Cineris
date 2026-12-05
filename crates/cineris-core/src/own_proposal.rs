//! A yes built again on the signer's own side (the signed approvals step,
//! call B of its second pull request's calls;
//! `docs/steps/signed-approvals/parts/second-pr-calls.md`).
//!
//! A front end that answers a server's question over a socket
//! (`cineris attach`) does not sign what the server proposes. It starts a
//! core of its own, reads the workspace and the stores itself with the key
//! the person's typed password made, and builds the same proposal here: a
//! server answering at a taken-over socket could otherwise show harmless
//! text and have other bytes signed, or another project's key under this
//! one's root (the review of the calls, findings H2 and H3). The front end
//! signs only when the bytes of the two statements are the same, and shows
//! the summary built here, never the server's.
//!
//! - **The trust question** ([`Core::own_trust_question`]): the question a
//!   session opening in the workspace would put, worked out as a session
//!   works it out (`assemble::look`), with what this core reads: the
//!   project's rules, settings, extensions, hooks and servers, git, and the
//!   trust store's entry checked with the key.
//! - **A held MCP tool** ([`Core::own_held_tool`]): the definition's hash
//!   computed again from the definition the question shows, the way the
//!   core hashes it, and the pin by that hash proposed against the stores
//!   as this core reads them.
//!
//! - **"Always allow in this project"** ([`Core::own_stored_approvals`]):
//!   the project's stored approvals as the yes would leave them, the rules
//!   the question adds proposed against the project's file as this core
//!   reads it with the key, as a session's engine proposes them.
//! - **A change of what was learned that grants**
//!   ([`Core::own_knowledge_change`]): the project's ledger as the change
//!   would leave it, worked out as `project/propose` works it out, refused
//!   when an entry it grants is not at the hash the person was shown. What
//!   is shown before the password is this core's reading of the entries
//!   with no key ([`Core::preview_project_entries`]).
//!
//! Nothing here writes anything: what a yes commits is the server's, once
//! its own check of the signature passes.

use std::path::Path;

use cineris_policy::signed::PersonKey;
use cineris_protocol::ErrorKind;
use cineris_protocol::methods::ApprovalProposal;

use crate::assemble::{Wanted, Which};
use crate::core::{Core, OpError, error};

/// A new session's opening in `workspace`, as the front end's own
/// question is worked out: an ephemeral session with the default settings.
pub(crate) fn own_wanted(workspace: &Path) -> Wanted {
    Wanted {
        which: Which::New {
            id: cineris_protocol::SessionId::from("own-proposal"),
            title: None,
            ephemeral: true,
            cwd: None,
        },
        fork: None,
        workspace: workspace.to_path_buf(),
        settings: cineris_protocol::session::SessionSettings::default(),
        overrides: Vec::new(),
        no_raise: false,
    }
}

/// A proposal built on the signer's own side: what a yes writes, and the
/// same in words, as this core works them out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnProposal {
    /// What a yes would write, which the person signs.
    pub proposal: ApprovalProposal,
    /// What it changes, a line each, for the person to read before they
    /// sign: this core's words, never the server's.
    pub summary: Vec<String>,
    /// What the trust question lists, as this core reads the workspace with
    /// the key, each with its detail and hash: what a front end checks,
    /// after the password, is exactly what it showed (the security review
    /// of the serve and attach part, M1). None for a held tool's pin.
    pub resources: Vec<cineris_protocol::methods::TrustResource>,
}

impl Core {
    /// Opens this core's approvals with `key`, once it may sign
    /// (`Core::signing_key_refusal`): what the stores are read with here.
    pub(crate) fn own_key(&self, key: &PersonKey) -> Result<(), OpError> {
        let refused = |refusal: &dyn std::fmt::Display| {
            error(ErrorKind::Usage, "key_refused", refusal.to_string())
        };
        if let Some(refusal) = self.signing_key_refusal(key) {
            return Err(refused(&refusal));
        }
        self.open_approvals(key)
            .map_err(|refusal| refused(&refusal))
    }

    /// What the trust question a session opening in `workspace` would put
    /// lists, each resource with its detail and hash as this core reads the
    /// workspace's files: for a front end to show before the person's
    /// password, in place of a server's words (`cineris attach`; the
    /// security review of the serve and attach part, M1). Read with no key:
    /// the project's entry is taken as if its signature were checked
    /// (`ProjectTrust::listing_unchecked`), so a trusted project lists
    /// only what is new in it, as a core with the key lists it. `None` when
    /// it would put no question. It approves nothing. Blocks.
    ///
    /// # Errors
    ///
    /// When the workspace cannot be one, or its configuration does not
    /// load.
    pub fn own_trust_resources(
        &self,
        workspace: &Path,
    ) -> Result<Option<Vec<cineris_protocol::methods::TrustResource>>, OpError> {
        let question = crate::assemble::listed(&self.inner, &own_wanted(workspace))?;
        Ok(question.map(|question| question.resources))
    }

    /// The trust question a session opening in `workspace` would put, with
    /// the stores read with `key`: its proposal and its summary, as this
    /// core works them out. `None` when it would put none (nothing to
    /// trust, the project refused for good, or nothing a yes could keep).
    /// Blocks.
    ///
    /// # Errors
    ///
    /// When `key` may not sign, the workspace cannot be one, or its
    /// configuration does not load.
    pub fn own_trust_question(
        &self,
        workspace: &Path,
        key: &PersonKey,
    ) -> Result<Option<OwnProposal>, OpError> {
        self.own_key(key)?;
        let (_, question) = crate::assemble::look(&self.inner, &own_wanted(workspace), false)?;
        Ok(question.and_then(|question| {
            let resources = question.resources;
            question.proposal.map(|proposal| OwnProposal {
                proposal: proposal.view(),
                summary: proposal.summary().to_vec(),
                resources,
            })
        }))
    }

    /// What "always allow in this project" would write for a question
    /// that adds `rules` in a session in `workspace`: the project's stored
    /// approvals as the yes would leave them, against the project's file as
    /// this core reads it with `key`, as a session's engine proposes them
    /// (`Engine::propose_stored`). `None` when nothing would change. Blocks.
    ///
    /// # Errors
    ///
    /// When `key` may not sign, the workspace cannot be one, there is no
    /// state directory, or the project's file cannot be read or a rule is
    /// not an allow.
    pub fn own_stored_approvals(
        &self,
        workspace: &Path,
        rules: &[cineris_protocol::lease::Rule],
        key: &PersonKey,
    ) -> Result<Option<OwnProposal>, OpError> {
        self.own_key(key)?;
        if rules.is_empty() {
            return Ok(None);
        }
        let project = self.project(workspace)?;
        let proposal = self
            .approval_store(&project)?
            .propose(
                cineris_policy::ApprovalChange::Allow(rules.to_vec()),
                &key.verifier(),
            )
            .map_err(|failure| error(ErrorKind::Usage, "not_proposed", failure.to_string()))?;
        Ok(proposal.map(|proposal| OwnProposal {
            proposal: proposal.view(),
            summary: proposal.summary().to_vec(),
            resources: Vec::new(),
        }))
    }

    /// What the change `changes` and `add` of the entries of the project at
    /// `workspace` would sign: the project's ledger as it would leave it,
    /// worked out with `key` as `project/propose` works it out. Refused
    /// (`entry_changed`) when an entry it grants is not at its hash in
    /// `shown`, what the person was shown before the password. `None` when,
    /// judged with the key, it grants nothing. Writes nothing. Blocks.
    ///
    /// # Errors
    ///
    /// When `key` may not sign, the workspace cannot be one, the change is
    /// refused, or an entry is not as it was shown.
    pub fn own_knowledge_change(
        &self,
        workspace: &Path,
        changes: &[cineris_protocol::project::EntryChange],
        add: &[cineris_protocol::project::NewEntry],
        shown: &[cineris_protocol::methods::ShownEntry],
        key: &PersonKey,
    ) -> Result<Option<OwnProposal>, OpError> {
        self.own_key(key)?;
        let own =
            crate::knowledge::own_change(self, workspace, (changes, add), shown, key.verifier())?;
        Ok(own.map(|(proposal, summary)| OwnProposal {
            proposal,
            summary,
            resources: Vec::new(),
        }))
    }

    /// Whether everything `proposal`, a ledger proposed for changing the
    /// entries of `workspace`'s project with `changes` and `add`, keeps
    /// beyond what the change grants is in the ledger as the person's key
    /// `key` finds it, at the hash shown: for a front end that showed what
    /// it keeps read with no key before the password
    /// ([`Core::kept_by_project_proposal`]; `cineris attach`), to refuse
    /// after it, signing nothing, an item their key never signed.
    ///
    /// # Errors
    ///
    /// Of kind `usage`: the key may not sign here (`key_refused`), the
    /// change is refused, or an item is not signed by the key
    /// (`not_verified`).
    pub fn own_knowledge_keeps(
        &self,
        workspace: &Path,
        (changes, add): (
            &[cineris_protocol::project::EntryChange],
            &[cineris_protocol::project::NewEntry],
        ),
        proposal: &ApprovalProposal,
        key: &PersonKey,
    ) -> Result<(), OpError> {
        self.own_key(key)?;
        crate::knowledge::kept_verified(self, workspace, (changes, add), proposal, key.verifier())
    }

    /// What a yes to the held MCP tool `tool` (`server/tool`) would write,
    /// its definition as `shown`: pinned by the hash this core computes
    /// from `shown`, in the project's trust (`in_project`) or the user's
    /// pins, against the stores as this core reads them with `key`. The
    /// hash computed, in lowercase hexadecimal, beside the proposal; `None`
    /// in place of the proposal when the pin is there already. Blocks.
    ///
    /// # Errors
    ///
    /// When `key` may not sign, the workspace cannot be one, there is no
    /// state directory, or the stores cannot work the pin out (a project
    /// not trusted, among them). A build without MCP refuses.
    pub fn own_held_tool(
        &self,
        workspace: &Path,
        tool: &str,
        shown: &serde_json::Value,
        in_project: bool,
        key: &PersonKey,
    ) -> Result<(String, Option<OwnProposal>), OpError> {
        #[cfg(feature = "mcp")]
        {
            self.own_key(key)?;
            let project = self.project(workspace)?;
            let definition =
                crate::mcp::standing::shown_definition(tool, shown).ok_or_else(|| {
                    error(
                        ErrorKind::Usage,
                        "not_a_definition",
                        "the definition shown holds more than a tool's pinned definition",
                    )
                })?;
            let hash = definition.hash.to_string();
            let state = self.state()?;
            let clock = &self.inner.options.clock;
            let stores = crate::mcp::stores::Stores::new(
                Some(cineris_policy::PinStore::new(
                    state.pins_file(),
                    std::sync::Arc::clone(clock),
                )),
                Some((
                    cineris_policy::TrustStore::new(
                        state.trust_file(),
                        std::sync::Arc::clone(clock),
                    ),
                    project.key,
                )),
                std::sync::Arc::clone(&self.inner.person),
            );
            let pin = vec![definition];
            let proposal = stores.propose(if in_project {
                crate::mcp::stores::Change::PinProjects(pin)
            } else {
                crate::mcp::stores::Change::PinUsers(pin)
            });
            if let Some(why) = proposal.not_worked() {
                return Err(error(ErrorKind::Usage, "not_proposed", why.to_owned()));
            }
            let own = proposal.view().map(|view| OwnProposal {
                proposal: view,
                summary: proposal.signed_summary(),
                resources: Vec::new(),
            });
            Ok((hash, own))
        }
        #[cfg(not(feature = "mcp"))]
        {
            let _ = (workspace, tool, shown, in_project, key);
            Err(error(
                ErrorKind::Usage,
                "no_mcp",
                "this build of Cineris has no MCP client, so it cannot check a tool's definition",
            ))
        }
    }
}
