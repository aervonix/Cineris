//! The person's approvals in `cineris attach` (the signed approvals step's
//! second pull request, call B; `docs/architecture/09-tui.md`, "The
//! approvals password").
//!
//! `attach` answers a server's questions over a socket, and a server
//! answering at a taken-over socket could show harmless text and have other
//! bytes signed, or another project's key under this one's root (the review
//! of the calls, findings H2 and H3). So `attach` never signs a proposal it
//! did not build:
//!
//! - **Before the password** it shows lines its own code derives from the
//!   proposal's content ([`summary_of`]): the root and the key, the
//!   revision, git, each pin by its kind, name and hash, and the held list;
//!   for "always allow here", each approval's effect, match and action; for
//!   a change of what was learned, the ledger's key and revision, then each
//!   command it grants, its line, folder and purpose, as `attach` reads the
//!   project's entries itself (`Core::preview_project_entries`), refused at
//!   once when the entries it grants, or their hashes, are not the ones the
//!   server says it showed. Never the server's summary or its words of a
//!   resource. It cannot build its own proposal yet: the stores are read
//!   with the key only a typed password makes (the review of the design,
//!   finding 10).
//! - **After the password** it makes the key against the key file
//!   (`Core::person_key`, which refuses a password that does not open it),
//!   starts a core of its own on the user's configuration, as the approving
//!   commands start one, and builds the same proposal there with that key
//!   (`Core::own_trust_question`, `Core::own_held_tool`: for a held tool,
//!   the definition's hash computed again from the definition shown, and
//!   required to be the hash the question names; `Core::own_stored_approvals`
//!   for "always allow here", from the rules the question adds;
//!   `Core::own_knowledge_change` for a change of what was learned, refused
//!   when an entry it grants changed since it was shown). It signs only when the
//!   statement of its own proposal is the statement of the server's, byte
//!   for byte ([`same_statement`]): what was shown is then exactly what is
//!   signed. Any difference refuses, and nothing is signed.
//! - **What a trust question lists** is `attach`'s own ([`same_listing`];
//!   the security review of the part, M1): when it comes, its own core
//!   lists it over the workspace (`Core::own_trust_resources`), each
//!   resource's detail and hash as the files say them, and only that is
//!   shown. A server's list that differs by kind, name or hash is refused
//!   before anything is asked. That listing reads the project's entry with
//!   no key, as if its signature were checked, and approves nothing: after
//!   the password the question is listed again with the key, and the yes
//!   is signed only when that listing is the one shown.
//! - **A registration on the pin the yes adds** is refused before the
//!   password: the trust question's pins and a held tool's own carry none
//!   (the calls' call 7). The rest of a held tool's proposal, an extension
//!   `cineris ext add` approved among them, is held to the signed store by
//!   byte equality (the security review, L1).
//! - **A server whose approvals are not open** (`approvals_open` false at
//!   `initialize`) is said to be so, and no password is asked.
//! - **Only what it knows:** the trust question, a held MCP tool's
//!   definition, "always allow here" and a change of what was learned that
//!   grants, each with a proposal of its own unit. Any other kind, or a
//!   proposal of another unit, is refused before the password, with the
//!   person's own terminal named. It never sets a key up and opens nothing
//!   at the start.

use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use cineris_base::Password;
use cineris_core::signed::{PersonKey, Statement, statement_of};
use cineris_core::{Core, KeyRefusal, OwnProposal};
use cineris_protocol::lease::{Rule, RuleAction};
use cineris_protocol::methods::{
    ApprovalProposal, ApprovalRequest, ProjectProposeResult, ProjectUpdateParams, ProposedPin,
    ShownEntry, TrustRequest, TrustResource, TrustResourceKind,
};
use cineris_tui::app::approvals::Refused;
use cineris_tui::app::{self, Yes};

/// What `attach` says of a yes when the server's approvals are not open.
pub(crate) const CLOSED: &str = "this server's approvals are not open, so it cannot keep a signed \
     yes, and no password was asked. Answer in your own terminal (`cineris permissions trust` \
     trusts the project, `cineris mcp approve` approves a server's tools), or start `cineris serve \
     --socket` in your own terminal, where it asks for your password.";

/// What `attach` says of a kind of yes it does not build.
pub(crate) const UNKNOWN_KIND: &str = "`cineris attach` signs only the trust question, a held \
     tool's definition, \"always allow here\" and a change of what was learned, which it builds \
     again itself: answer this one in your own terminal.";

/// What `attach` says when the password was typed for a grant of what was
/// learned, but what it keeps is not what the person's key signed: nothing
/// is signed.
pub(crate) const NOT_SIGNED_AFTER: &str = "Your password was typed, but nothing was signed: what \
     this change keeps, as your files showed it, is not all signed by your key.";

/// What `attach` says when a yes proposes a unit other than its own: a
/// trust question that proposes stored approvals, say.
pub(crate) const OTHER_UNIT: &str = "what the server asks you to sign is not what this question \
     writes: nothing was asked. Answer in your own terminal.";

/// What `attach` says when the entries a change of what was learned grants,
/// as it reads them, are not the ones the server says it showed.
pub(crate) const SHOWN_OTHERWISE: &str = "the entries this change grants, as this terminal reads \
     them, are not the ones the server shows: nothing was asked. Look at them again, or answer in \
     your own terminal.";

/// What `attach` says when the server's proposal carries a registration.
pub(crate) const REGISTRATION: &str = "what the server asks you to sign names what an extension \
     registered, which neither the trust question nor a tool's pin does: nothing was signed. \
     Answer in your own terminal.";

/// What `attach` says when the key the password makes is not the one it
/// read the person's files with earlier: the password was reset since.
pub(crate) const KEY_CHANGED: &str = "your approvals' key has changed since this terminal first \
     read your files with it (the password was reset in another terminal): nothing was signed. \
     Start `cineris attach` again to sign with the new one.";

/// What `attach` says of the question about the user's own configuration
/// file, which it does not sign (the signed approvals' third pull request):
/// where the person can approve it instead.
pub(crate) const USER_CONFIG_ELSEWHERE: &str = "`cineris attach` does not approve your own \
     configuration file: approve it in the application (`cineris`) or with `cineris config \
     approve` in your own terminal. Until then, what you approved before applies.";

/// What `attach` says when its own files ask no trust question.
pub(crate) const NOT_ASKED_HERE: &str = "your own files, as this terminal reads them, ask no \
     trust for this project: nothing was asked. Answer in your own terminal.";

/// What `attach` says when what it listed before the password is not what
/// the files say read with the key.
pub(crate) const LISTED_OTHERWISE: &str = "what your files ask trust for, read here with your \
     key, is not what was shown before your password (the project's entry here does not count \
     with your key): nothing was signed. Answer in your own terminal.";

/// What `attach` says when it has no key to sign with.
pub(crate) const NO_KEY: &str = "no password is set for your approvals here: `cineris approvals \
     setup`, in your own terminal, sets one. `cineris attach` never sets one up.";

/// The line above what `attach` shows of a proposal.
pub(crate) const SHOWN: &str = "What your password signs, read by this terminal from what the \
     server asks: it is signed only if your own files, read here with your key, make exactly \
     the same.";

/// The person's approvals as `cineris attach` uses them: see the [module
/// documentation](self).
pub(crate) struct AttachApprovals {
    /// Whether the server said at `initialize` that its approvals are open.
    server_open: bool,
    /// The workspace `attach` opened its session for: what its own build
    /// reads.
    workspace: PathBuf,
    /// Makes the core of `attach`'s own, at the first yes that needs it.
    start: Box<dyn Fn() -> Result<Core, String> + Send + Sync>,
    core: Mutex<Option<Core>>,
    /// Whether the password may be asked now.
    may_ask: crate::approvals::MayAsk,
}

impl AttachApprovals {
    /// For a server that said `server_open`, a session in `workspace`, a
    /// core made by `start` when one is first needed.
    pub(crate) fn new(
        server_open: bool,
        workspace: PathBuf,
        start: Box<dyn Fn() -> Result<Core, String> + Send + Sync>,
        may_ask: crate::approvals::MayAsk,
    ) -> Self {
        Self {
            server_open,
            workspace,
            start,
            core: Mutex::new(None),
            may_ask,
        }
    }

    /// The core of its own, started once.
    fn core(&self) -> Result<Core, Refused> {
        let mut core = self.core.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(core) = core.as_ref() {
            return Ok(core.clone());
        }
        let started = (self.start)().map_err(|why| {
            Refused::Failed(format!(
                "your own approvals could not be read here: {why}. Nothing was signed."
            ))
        })?;
        *core = Some(started.clone());
        Ok(started)
    }

    /// What it builds of `yes` itself, with `key`.
    fn own(&self, core: &Core, key: &PersonKey, yes: Yes<'_>) -> Result<OwnProposal, Refused> {
        let failed = |why: String| {
            Refused::Failed(format!(
                "this terminal could not build what the yes signs from your own files: {why}. \
                 Nothing was signed."
            ))
        };
        let own = match yes {
            Yes::Trust(_) => core
                .own_trust_question(&self.workspace, key)
                .map_err(|error| failed(error.message.clone()))?,
            Yes::HeldTool(detail) => {
                let in_project = matches!(detail.proposal, Some(ApprovalProposal::Project { .. }));
                let (hash, own) = core
                    .own_held_tool(
                        &self.workspace,
                        &detail.tool,
                        &detail.definition,
                        in_project,
                        key,
                    )
                    .map_err(|error| failed(error.message.clone()))?;
                rehashed(&hash, &detail.hash)?;
                own
            }
            Yes::Stored(request) => core
                .own_stored_approvals(&self.workspace, &added_rules(request), key)
                .map_err(|error| failed(error.message.clone()))?,
            // The entries as they were shown before the password, which the
            // review held to this terminal's own reading.
            Yes::Knowledge { change, proposed } => core
                .own_knowledge_change(
                    &self.workspace,
                    &change.changes,
                    &change.add,
                    &proposed.shown,
                    key,
                )
                .map_err(|error| failed(error.message.clone()))?,
            _ => return Err(Refused::Failed(UNKNOWN_KIND.to_owned())),
        };
        own.ok_or_else(|| {
            failed("your own files ask no such question, as this terminal reads them".to_owned())
        })
    }

    /// What the change of what was learned `change` grants, and what the
    /// ledger the server proposes (`theirs`) keeps running without asking
    /// beside it, as this terminal reads the project's entries with no key:
    /// each command's line, folder and purpose, the change's grants first.
    /// Refused when the entries it grants are not the ones the server says
    /// it showed (`proposed.shown`), when it grants nothing here, or when
    /// the ledger names an entry this reading cannot place: a ledger put
    /// back from before a withdrawal is shown, never signed unseen (the
    /// review of `attach`'s grants, F1).
    fn knowledge_read_here(
        &self,
        core: &Core,
        (change, proposed): (&ProjectUpdateParams, &ProjectProposeResult),
        theirs: &ApprovalProposal,
    ) -> Result<Vec<String>, Refused> {
        let unread = |why: String| {
            Refused::Failed(format!(
                "this terminal could not read what the change grants from your own files: \
                 {why}. Nothing was asked."
            ))
        };
        let project = core
            .project(&self.workspace)
            .map_err(|error| unread(error.message.clone()))?;
        let preview = core
            .preview_project_entries(&project, &change.changes, &change.add)
            .map_err(|error| unread(error.message.clone()))?;
        if !preview.grants {
            return Err(Refused::Failed(SHOWN_OTHERWISE.to_owned()));
        }
        same_shown(&proposed.shown, &preview.shown)?;
        let kept = core
            .kept_by_project_proposal(&project, (&change.changes, &change.add), theirs)
            .map_err(|error| {
                Refused::Failed(format!(
                    "{} Nothing was asked: answer in your own terminal.",
                    error.message
                ))
            })?;
        let mut lines = preview.lines;
        lines.extend(kept);
        Ok(lines)
    }
}

impl app::Approvals for AttachApprovals {
    // Nothing is opened at the start: the server's approvals are its own.
    fn to_use(&self) -> bool {
        false
    }

    // `Open`, so that the application asks nothing at the start and offers
    // no set-up at a yes: `attach` opens nothing and sets nothing up.
    fn state(&self) -> app::ApprovalsState {
        app::ApprovalsState::Open
    }

    fn why_not_asked(&self) -> Option<String> {
        (self.may_ask)().err()
    }

    fn unlock(&self, _password: &Password) -> Result<(), Refused> {
        Err(Refused::Failed(
            "`cineris attach` opens no approvals: the server asks for them at its own terminal"
                .to_owned(),
        ))
    }

    fn set_up(&self, _password: &Password) -> Result<(), Refused> {
        Err(Refused::Failed(NO_KEY.to_owned()))
    }

    fn sign(&self, _password: &Password, _proposal: &ApprovalProposal) -> Result<String, Refused> {
        Err(Refused::Failed(UNKNOWN_KIND.to_owned()))
    }

    fn builds_its_own(&self) -> bool {
        true
    }

    fn list(&self, request: &TrustRequest) -> Result<Vec<TrustResource>, Refused> {
        // The user's own file is not signed here: said, with where it is,
        // before anything is read or asked.
        if matches!(request.proposal, Some(ApprovalProposal::UserConfig { .. })) {
            return Err(Refused::Failed(USER_CONFIG_ELSEWHERE.to_owned()));
        }
        let core = self.core()?;
        let own = core
            .own_trust_resources(&self.workspace)
            .map_err(|error| {
                Refused::Failed(format!(
                    "this terminal could not read what your own files ask trust for: {}. \
                     Nothing was asked.",
                    error.message
                ))
            })?
            .ok_or_else(|| Refused::Failed(NOT_ASKED_HERE.to_owned()))?;
        same_listing(&request.resources, &own)?;
        Ok(own)
    }

    fn review(&self, yes: Yes<'_>) -> Result<Vec<String>, Refused> {
        if !self.server_open {
            return Err(Refused::Failed(CLOSED.to_owned()));
        }
        let proposal = known(yes)?;
        let core = self.core()?;
        match core.approval_key() {
            Ok(Some(_)) => {}
            Ok(None) => return Err(Refused::Failed(NO_KEY.to_owned())),
            Err(why) => return Err(Refused::Failed(format!("{why}. Nothing was signed."))),
        }
        let mut lines = vec![SHOWN.to_owned()];
        let added = match yes {
            Yes::Stored(request) => added_rules(request),
            _ => Vec::new(),
        };
        lines.extend(summary_of(proposal, &added));
        if let Yes::Knowledge { change, proposed } = yes {
            lines.extend(self.knowledge_read_here(&core, (change, proposed), proposal)?);
        }
        Ok(lines)
    }

    // A change that grants is proposed by the server only with its
    // approvals open: one that is not is said to be so.
    fn preview_knowledge(
        &self,
        _params: &ProjectUpdateParams,
    ) -> Result<Option<ProjectProposeResult>, Refused> {
        Err(Refused::Failed(CLOSED.to_owned()))
    }

    fn sign_yes(&self, password: &Password, yes: Yes<'_>) -> Result<String, Refused> {
        (self.may_ask)().map_err(Refused::Failed)?;
        if !self.server_open {
            return Err(Refused::Failed(CLOSED.to_owned()));
        }
        let theirs = known(yes)?;
        let core = self.core()?;
        // A grant is held to this terminal's own reading here too, whether
        // or not the review ran first: the entries shown, and every entry
        // the ledger keeps (the review of `attach`'s grants, L2).
        if let Yes::Knowledge { change, proposed } = yes {
            self.knowledge_read_here(&core, (change, proposed), theirs)?;
        }
        // The key may sign: the password opens the key file, and this
        // core's approvals are not open with another key.
        let key = core.person_key(password.expose_bytes()).map_err(refused)?;
        // What a grant keeps was shown as the ledger in the files holds it,
        // read with no key: the key checks it now, and an item it never
        // signed signs nothing.
        if let (Yes::Knowledge { change, .. }, ApprovalProposal::Knowledge { .. }) = (yes, theirs) {
            core.own_knowledge_keeps(
                &self.workspace,
                (&change.changes, &change.add),
                theirs,
                &key,
            )
            .map_err(|error| Refused::Failed(format!("{NOT_SIGNED_AFTER} {}", error.message)))?;
        }
        let own = self.own(&core, &key, yes)?;
        // What was shown is what the files say, read now with the key: the
        // listing before the password read the project's entry unchecked,
        // and one whose signature is not the person's would have hidden
        // what a yes pins (the security review of the part, M1).
        if let Yes::Trust(shown) = yes
            && shown.resources != own.resources
        {
            return Err(Refused::Failed(LISTED_OTHERWISE.to_owned()));
        }
        let statement = same_statement(theirs, &own.proposal)?;
        Ok(key.sign(&statement).to_string())
    }
}

/// The proposal of a yes `attach` knows how to build, whose pins the yes
/// adds carry no registration.
///
/// A trust question's proposal is a project's entry, whose pins carry none
/// (the trust question evaluates nothing). A held tool's is the user's
/// whole pins, or the project's entry, where an extension `cineris ext add`
/// approved carries what it registered: only the tool's own pin, the one
/// the yes adds, must carry none. The rest are the store's as it is, and
/// [`same_statement`] holds them, registrations included, to what this
/// terminal reads with the key (the security review of the part, L1).
fn known<'a>(yes: Yes<'a>) -> Result<&'a ApprovalProposal, Refused> {
    let added = |pin: &ProposedPin| match yes {
        Yes::HeldTool(detail) => pin.kind == TrustResourceKind::McpTool && pin.name == detail.tool,
        _ => true,
    };
    match yes {
        Yes::Trust(_) | Yes::HeldTool(_) | Yes::Stored(_) | Yes::Knowledge { .. } => {}
        _ => return Err(Refused::Failed(UNKNOWN_KIND.to_owned())),
    }
    let proposal = yes
        .proposal()
        .ok_or_else(|| Refused::Failed("the question proposes nothing to sign.".to_owned()))?;
    let its_own = matches!(
        (yes, proposal),
        (Yes::Trust(_), ApprovalProposal::Project { .. })
            | (
                Yes::HeldTool(_),
                ApprovalProposal::Project { .. } | ApprovalProposal::UserPins { .. },
            )
            | (Yes::Stored(_), ApprovalProposal::StoredApprovals { .. })
            | (Yes::Knowledge { .. }, ApprovalProposal::Knowledge { .. })
    );
    if !its_own {
        return Err(Refused::Failed(OTHER_UNIT.to_owned()));
    }
    let (pins, held) = parts(proposal);
    if pins
        .iter()
        .chain(held)
        .any(|pin| added(pin) && pin.registration.is_some())
    {
        return Err(Refused::Failed(REGISTRATION.to_owned()));
    }
    Ok(proposal)
}

/// A refusal of the key, as the application takes it: a password that is
/// not the person's asks again. A key that is not the one this terminal's
/// core opened its approvals with (the password reset in another terminal
/// since) is no password to try again: it is said, with what to do (the
/// security review of the part, L3).
fn refused(refusal: KeyRefusal) -> Refused {
    match refusal {
        KeyRefusal::NotThePassword { .. } => Refused::NotThePassword(refusal.to_string()),
        KeyRefusal::NotTheOpenKey => Refused::Failed(KEY_CHANGED.to_owned()),
        other => Refused::Failed(format!("{other}. Nothing was signed.")),
    }
}

/// The rules "always allow here" adds, as the question names them: each
/// an allow, as a session's engine proposes them.
fn added_rules(request: &ApprovalRequest) -> Vec<Rule> {
    request
        .adds
        .iter()
        .map(|added| Rule {
            effect: added.effect.clone(),
            pattern: added.pattern.clone(),
            action: RuleAction::Allow,
        })
        .collect()
}

/// The entries a change grants, as this terminal read them before the
/// password, are the ones the server says it showed: the same ids at the
/// same hashes, in any order.
pub(crate) fn same_shown(theirs: &[ShownEntry], own: &[ShownEntry]) -> Result<(), Refused> {
    let key = |entry: &ShownEntry| (entry.id.to_string(), entry.hash.clone());
    let mut their_keys: Vec<_> = theirs.iter().map(key).collect();
    let mut own_keys: Vec<_> = own.iter().map(key).collect();
    their_keys.sort();
    own_keys.sort();
    if their_keys == own_keys {
        Ok(())
    } else {
        Err(Refused::Failed(SHOWN_OTHERWISE.to_owned()))
    }
}

/// The held tool's hash computed here from the definition shown is the
/// hash the question names.
fn rehashed(computed: &str, named: &str) -> Result<(), Refused> {
    if computed == named {
        Ok(())
    } else {
        Err(Refused::Failed(format!(
            "the tool's definition shown hashes to {computed}, and the question names {named}: \
             nothing was signed. Answer in your own terminal."
        )))
    }
}

/// The statement of `own`, when it is the statement of `theirs`, byte for
/// byte; otherwise what differs, refused.
pub(crate) fn same_statement(
    theirs: &ApprovalProposal,
    own: &ApprovalProposal,
) -> Result<Statement, Refused> {
    let unreadable = |why: String| {
        Refused::Failed(format!(
            "what the server asks you to sign does not read: {why}. Nothing was signed."
        ))
    };
    let their_statement = statement_of(theirs).map_err(unreadable)?;
    let own_statement = statement_of(own).map_err(|why| {
        Refused::Failed(format!("what this terminal built does not read: {why}."))
    })?;
    if their_statement.bytes() == own_statement.bytes() {
        return Ok(own_statement);
    }
    Err(Refused::Failed(format!(
        "what the server asks you to sign is not what your own files make, read here with your \
         key ({}): nothing was signed. Answer in your own terminal.",
        difference(theirs, own)
    )))
}

/// The server's list of what the trust question asks trust for is the
/// list read here: the same resources, each of a kind and name at the same
/// hash, in any order. What is shown is read here, never the server's
/// words; a resource the server added, left out, or names at another hash
/// is refused before the password.
pub(crate) fn same_listing(theirs: &[TrustResource], own: &[TrustResource]) -> Result<(), Refused> {
    let key = |resource: &TrustResource| {
        (
            resource.kind.to_string(),
            resource.name.clone(),
            resource.hash.clone(),
        )
    };
    let mut their_keys: Vec<_> = theirs.iter().map(key).collect();
    let mut own_keys: Vec<_> = own.iter().map(key).collect();
    their_keys.sort();
    own_keys.sort();
    if their_keys == own_keys {
        return Ok(());
    }
    let named = |(kind, name, hash): &(String, String, Option<String>)| match hash {
        Some(hash) => format!(
            "the {kind} `{}` at {}",
            cineris_base::in_code(name),
            cineris_base::visible(hash)
        ),
        None => format!("the {kind} `{}`", cineris_base::in_code(name)),
    };
    let difference = their_keys
        .iter()
        .find(|one| !own_keys.contains(one))
        .map(|one| format!("the server lists {}, which your files do not", named(one)))
        .or_else(|| {
            own_keys
                .iter()
                .find(|one| !their_keys.contains(one))
                .map(|one| format!("the server leaves out {}", named(one)))
        })
        .unwrap_or_else(|| "the server lists one twice".to_owned());
    Err(Refused::Failed(format!(
        "what the server asks trust for is not what your own files ask, read here \
         ({difference}): nothing was asked. Answer in your own terminal."
    )))
}

/// The pins and the held list of a proposal.
fn parts(proposal: &ApprovalProposal) -> (&[ProposedPin], &[ProposedPin]) {
    match proposal {
        ApprovalProposal::Project { pins, held, .. }
        | ApprovalProposal::UserPins { pins, held, .. } => (pins, held),
        ApprovalProposal::StoredApprovals { .. }
        | ApprovalProposal::Knowledge { .. }
        | ApprovalProposal::UserConfig { .. } => (&[], &[]),
    }
}

/// What differs between two proposals, in words: the first difference.
fn difference(theirs: &ApprovalProposal, own: &ApprovalProposal) -> String {
    use ApprovalProposal::{Knowledge, Project, StoredApprovals, UserPins};
    let pins_differ = |theirs: &[ProposedPin], own: &[ProposedPin], what: &str| {
        for pin in theirs {
            match own
                .iter()
                .find(|other| other.kind == pin.kind && other.name == pin.name)
            {
                None => {
                    return Some(format!(
                        "the server's {what} has the {} `{}`, which yours does not",
                        pin.kind,
                        cineris_base::in_code(&pin.name)
                    ));
                }
                Some(other) if other != pin => {
                    return Some(format!(
                        "the {} `{}` is at another hash in the server's {what}",
                        pin.kind,
                        cineris_base::in_code(&pin.name)
                    ));
                }
                Some(_) => {}
            }
        }
        own.iter()
            .find(|pin| {
                !theirs
                    .iter()
                    .any(|other| other.kind == pin.kind && other.name == pin.name)
            })
            .map(|pin| {
                format!(
                    "the server's {what} leaves out the {} `{}`",
                    pin.kind,
                    cineris_base::in_code(&pin.name)
                )
            })
    };
    match (theirs, own) {
        (
            Project {
                key,
                revision,
                root,
                git_trusted,
                pins,
                held,
            },
            Project {
                key: own_key,
                revision: own_revision,
                root: own_root,
                git_trusted: own_git,
                pins: own_pins,
                held: own_held,
            },
        ) => {
            if key != own_key {
                "another project's key".to_owned()
            } else if root != own_root {
                "another root".to_owned()
            } else if revision != own_revision {
                "another revision".to_owned()
            } else if git_trusted != own_git {
                "git trusted otherwise".to_owned()
            } else {
                pins_differ(pins, own_pins, "pins")
                    .or_else(|| pins_differ(held, own_held, "held list"))
                    .unwrap_or_else(|| "the order of its pins".to_owned())
            }
        }
        (
            UserPins {
                revision,
                pins,
                held,
            },
            UserPins {
                revision: own_revision,
                pins: own_pins,
                held: own_held,
            },
        ) => {
            if revision != own_revision {
                "another revision".to_owned()
            } else {
                pins_differ(pins, own_pins, "pins")
                    .or_else(|| pins_differ(held, own_held, "held list"))
                    .unwrap_or_else(|| "the order of its pins".to_owned())
            }
        }
        (
            StoredApprovals {
                key,
                revision,
                approvals,
            },
            StoredApprovals {
                key: own_key,
                revision: own_revision,
                approvals: own_approvals,
            },
        ) => {
            if key != own_key {
                "another project's key".to_owned()
            } else if revision != own_revision {
                "another revision".to_owned()
            } else if let Some(approval) = approvals.iter().find(|one| !own_approvals.contains(one))
            {
                format!(
                    "the approval `{}` is not one yours would keep",
                    cineris_base::visible(approval.id.as_str())
                )
            } else if let Some(approval) = own_approvals.iter().find(|one| !approvals.contains(one))
            {
                format!(
                    "the server's leaves out the approval `{}`",
                    cineris_base::visible(approval.id.as_str())
                )
            } else {
                "the order of its approvals".to_owned()
            }
        }
        (
            Knowledge {
                key,
                revision,
                accepted,
                decisions,
            },
            Knowledge {
                key: own_key,
                revision: own_revision,
                accepted: own_accepted,
                decisions: own_decisions,
            },
        ) => {
            if key != own_key {
                "another project's key".to_owned()
            } else if revision != own_revision {
                "another revision".to_owned()
            } else if let Some(entry) = accepted.iter().find(|one| !own_accepted.contains(one)) {
                format!(
                    "the entry `{}` is not one yours would accept, or not at that hash",
                    cineris_base::visible(entry.id.as_str())
                )
            } else if let Some(entry) = own_accepted.iter().find(|one| !accepted.contains(one)) {
                format!(
                    "the server's leaves out the entry `{}`",
                    cineris_base::visible(entry.id.as_str())
                )
            } else if decisions != own_decisions {
                "another set of the shared file's entries".to_owned()
            } else {
                "the order of its entries".to_owned()
            }
        }
        _ => "another store".to_owned(),
    }
}

/// What `attach` shows of `proposal` before the password, a line each,
/// derived from its content alone: never the server's words. `added` are
/// the rules "always allow here" adds, as its question names them: the
/// approvals of the proposal with one of them are said to be added, the
/// rest kept.
pub(crate) fn summary_of(proposal: &ApprovalProposal, added: &[Rule]) -> Vec<String> {
    let pin_line = |verb: &str, pin: &ProposedPin| {
        format!(
            "{verb} the {} `{}`, by the hash {}.",
            pin.kind,
            cineris_base::in_code(&pin.name),
            cineris_base::visible(&pin.hash)
        )
    };
    let mut lines = Vec::new();
    let (pins, held) = match proposal {
        ApprovalProposal::Project {
            key,
            revision,
            root,
            git_trusted,
            pins,
            held,
        } => {
            lines.push(format!(
                "Trust the project at {} (its key {}), as revision {revision} of its entry.",
                cineris_base::visible(root),
                cineris_base::visible(key.as_str())
            ));
            lines.push(if *git_trusted {
                "Git may read the repository's own configuration.".to_owned()
            } else {
                "Git does not read the repository's own configuration.".to_owned()
            });
            (pins, held)
        }
        ApprovalProposal::UserPins {
            revision,
            pins,
            held,
        } => {
            lines.push(format!("Your own pins, as revision {revision} of them."));
            (pins, held)
        }
        ApprovalProposal::StoredApprovals {
            key,
            revision,
            approvals,
        } => {
            lines.push(format!(
                "Always allow, in the project of the key {}, as revision {revision} of its \
                 stored approvals, these and no others:",
                cineris_base::visible(key.as_str())
            ));
            for approval in approvals {
                let how = if added.contains(&approval.rule) {
                    "added by this yes"
                } else {
                    "kept as it was"
                };
                lines.push(format!(
                    "{} {} `{}` ({}), {how}.",
                    cineris_base::visible(approval.rule.action.as_str()),
                    cineris_base::visible(approval.rule.effect.as_str()),
                    cineris_base::in_code(&approval.rule.pattern),
                    cineris_base::visible(approval.id.as_str())
                ));
            }
            return lines;
        }
        ApprovalProposal::Knowledge {
            key,
            revision,
            accepted,
            decisions,
        } => {
            lines.push(format!(
                "Accept what was learned in the project of the key {}, as revision {revision} \
                 of its ledger: {} of its entries and {} of the shared file's, and no others. \
                 What runs without asking after it, as this terminal reads your files, what \
                 this change grants first and then every other entry it keeps:",
                cineris_base::visible(key.as_str()),
                accepted.len(),
                decisions.len()
            ));
            return lines;
        }
        // `attach` does not sign the user's configuration (its yes is
        // refused before anything is shown, `known`): said, not listed.
        ApprovalProposal::UserConfig { revision, .. } => {
            lines.push(format!(
                "Your own configuration, as revision {revision} of its approval. \
                 {USER_CONFIG_ELSEWHERE}"
            ));
            return lines;
        }
    };
    if pins.is_empty() {
        lines.push("Nothing pinned.".to_owned());
    }
    for pin in pins {
        lines.push(pin_line("Approve", pin));
    }
    for pin in held {
        lines.push(format!(
            "Keep the {} `{}` held: {}.",
            pin.kind,
            cineris_base::in_code(&pin.name),
            cineris_core::HELD
        ));
    }
    lines
}

#[cfg(test)]
mod tests;
