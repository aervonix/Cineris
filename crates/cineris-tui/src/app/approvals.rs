//! The person's approvals in the application (the signed approvals step;
//! `docs/architecture/09-tui.md`, "The approvals password"): what the
//! program gives the application so that it can open the approvals when a
//! session opens, and sign at the trust question's yes.
//!
//! This crate sees neither the policy nor the core, so the program gives an
//! [`Approvals`], as it gives a [`Setup`](super::Setup): the key is made,
//! the statement rebuilt and the signature made there, from the password
//! the application's dialog read. `cineris attach` gives one that builds
//! what a yes signs on its own side ([`Approvals::builds_its_own`]): the
//! server's question is only what it is compared with.
//!
//! - **The password goes to the [`Approvals`] call and nowhere else:** the
//!   dialog hands it to the handler (`App::ask_password`), the handler
//!   moves it into the call, and the call drops it, wiped. It is never in
//!   the input box, its history, a draft, the scrollback, the log or an
//!   event.
//! - **None of it runs on the interface's thread.** Each call is made on a
//!   thread of its own, which wakes the loop when it answers: Argon2 at the
//!   standard cost takes a sixth of a second, which a frame does not wait
//!   for.
//! - **When a session opens with approvals to use** ([`Approvals::to_use`],
//!   asked once, after the first frame), the password is asked for, and
//!   the session opens once it is answered: with the approvals, or, after
//!   `Esc`, without them.
//! - **At a change of what was learned that grants** (since the signed
//!   approvals' second pull request): the project panel's accept, edit or
//!   promote, and the commands the first run keeps, are proposed first
//!   (`project/propose`). A change that grants nothing is made as it is; one
//!   that grants is signed at the password, with the core's summary (each
//!   command that will run without asking: its line, its folder, what it is
//!   for) above the field, and made with the signature. `Esc` changes
//!   nothing. Where the approvals are set up and not open, the password
//!   opens them first and the change is proposed again. With no
//!   [`Approvals`], nothing that grants is made, and the person is told
//!   where it can be.
//! - **At the trust question's yes,** for a question that proposes what a
//!   yes writes, the password is asked for with the question's summary,
//!   and the answer is the signature. A password that is not the person's
//!   asks again; `Esc` is not now.
//! - **At "always allow here",** offered only with the approvals open and a
//!   proposal of the project's stored approvals in the question, the
//!   password is asked for with what the yes keeps and drops, and the
//!   answer carries the signature. `Esc` goes back to the question; with no
//!   [`Approvals`] the choice is not offered. With no key set up, the yes
//!   sets one up first: a password chosen, typed twice.
//! - **A program that builds what it signs on its own side** (`cineris
//!   attach`, which answers a server's questions over a socket) is asked,
//!   at a yes and before the password, what to show above it
//!   ([`Approvals::review`], on a thread of its own): the lines it built
//!   itself, in place of the question's summary, or why the yes cannot be
//!   signed there, which is said, and the yes is not signed. It signs with
//!   [`Approvals::sign_yes`], given the whole question. So are "always
//!   allow here" ([`Yes::Stored`]) and a change of what was learned that
//!   grants, once `project/propose` has answered ([`Yes::Knowledge`]): the
//!   lines it built are shown above the password in place of the core's
//!   summary.

use cineris_base::Password;
use cineris_protocol::methods::{
    ApprovalProposal, ApprovalRequest, ProjectProposeResult, ProjectUpdateParams, ShownEntry,
    ToolDefinitionDetail, TrustRequest,
};

use super::Restyled;

/// A yes the person is asked to sign, as the question put it: what a
/// program that builds the proposal on its own side
/// ([`Approvals::builds_its_own`]) builds it from.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub enum Yes<'a> {
    /// A yes to the trust question.
    Trust(&'a TrustRequest),
    /// An allow of a held MCP tool's definition.
    HeldTool(&'a ToolDefinitionDetail),
    /// "Always allow here" on an approval question, which proposes the
    /// project's stored approvals as the yes would leave them.
    Stored(&'a ApprovalRequest),
    /// A change of what was learned that grants: the change asked for, and
    /// what `project/propose` answered of it, which proposes the project's
    /// ledger as the change would leave it.
    Knowledge {
        /// The change asked for.
        change: &'a ProjectUpdateParams,
        /// What the core proposed it writes, with the entries it grants
        /// as it showed them.
        proposed: &'a ProjectProposeResult,
    },
}

impl<'a> Yes<'a> {
    /// What the question proposed a yes writes.
    #[must_use]
    pub fn proposal(self) -> Option<&'a ApprovalProposal> {
        match self {
            Self::Trust(request) => request.proposal.as_ref(),
            Self::HeldTool(detail) => detail.proposal.as_ref(),
            Self::Stored(request) => request.proposal.as_ref(),
            Self::Knowledge { proposed, .. } => proposed.proposal.as_ref(),
        }
    }
}

/// How the person's approvals stand in the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalsState {
    /// No key has been set up: the first yes sets one up.
    NotSetUp,
    /// A key is set up, and this program's approvals are not open with it.
    Locked,
    /// This program's approvals are open.
    Open,
}

/// Why a call of [`Approvals`] did nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// The password typed does not make the person's key: it is asked
    /// again, with this sentence.
    NotThePassword(String),
    /// Anything else (the key file unreadable, a debugger attached, a
    /// proposal that does not read): said, and the question goes on
    /// without the approvals.
    Failed(String),
}

impl Refused {
    /// The sentence it says.
    #[must_use]
    pub fn said(&self) -> &str {
        match self {
            Self::NotThePassword(said) | Self::Failed(said) => said,
        }
    }
}

/// What the program gives the application for the person's approvals.
/// Every call but [`to_use`](Self::to_use) and [`state`](Self::state)
/// makes a key from a password, which takes time: they run on a thread of
/// their own.
pub trait Approvals: Send + Sync {
    /// Whether the session about to open has approvals to use: a key is
    /// set up, the approvals are not open, and the user's own pins or the
    /// project's entry carry a signature. One cheap read, which opens
    /// nothing: it decides only whether the password is asked for.
    fn to_use(&self) -> bool;

    /// How the approvals stand now.
    fn state(&self) -> ApprovalsState;

    /// Why no password may be asked in this program now, if none may: a
    /// debugger attached, which could read it as it is typed, or, on
    /// Windows, the program not closed to the user's other programs. Asked
    /// before the password's dialog opens (the full review of the signed
    /// approvals: the program's check came only after the dialog had read
    /// the password); each call below asks again, for what changed while
    /// the dialog was open. One cheap check.
    fn why_not_asked(&self) -> Option<String>;

    /// Why the password is asked as the session opens, when there is a
    /// reason to say above it: the administrator's anchor holds and a store
    /// did not check with its key (the signed approvals' fourth pull
    /// request). `None` by default.
    fn why_asked(&self) -> Option<String> {
        None
    }

    /// What the program says once, before anything is asked: an
    /// administrator's anchor found and not used, and why. `None` by
    /// default.
    fn notice(&self) -> Option<String> {
        None
    }

    /// Opens the approvals with the key `password` makes, for every session
    /// opened from now on.
    ///
    /// # Errors
    ///
    /// [`Refused::NotThePassword`] when it is not the person's password;
    /// [`Refused::Failed`] otherwise.
    fn unlock(&self, password: &Password) -> Result<(), Refused>;

    /// The look and the key map as a session opened now would have them,
    /// read on the call's own thread just after [`unlock`](Self::unlock)
    /// opened the approvals. The application puts them in force before the
    /// session opens, so that the bindings the person approved in their own
    /// file (`keys.*`, which are pinned, and which the program's start read
    /// with no pin) apply from the first key typed after the password.
    /// `None` when the program cannot read them: the session's open asks
    /// for them then (`config/get`), as it does by default.
    fn opened_look(&self) -> Option<Restyled> {
        None
    }

    /// Sets up the person's key from the password they chose, and opens
    /// the approvals with it.
    ///
    /// # Errors
    ///
    /// [`Refused::Failed`], with why: a key is set up already, or the file
    /// could not be written.
    fn set_up(&self, password: &Password) -> Result<(), Refused>;

    /// Signs `proposal` with the key `password` makes: the statement is
    /// rebuilt from the proposal as the store makes it, the approvals are
    /// opened with the key if they are not, and the key is dropped once it
    /// has signed. The signature, as 128 lowercase hexadecimal digits.
    ///
    /// # Errors
    ///
    /// [`Refused::NotThePassword`] when it is not the person's password;
    /// [`Refused::Failed`] otherwise.
    fn sign(&self, password: &Password, proposal: &ApprovalProposal) -> Result<String, Refused>;

    /// Whether the program builds what a yes signs on its own side, from
    /// what it reads itself, rather than sign the question's proposal as it
    /// came (`cineris attach`; the signed approvals' call B). When it does,
    /// [`review`](Self::review) is asked at each yes before the password,
    /// and the yes is signed with [`sign_yes`](Self::sign_yes). No by
    /// default.
    fn builds_its_own(&self) -> bool {
        false
    }

    /// What to show above the password for `yes`, built by the program on
    /// its own side: its own summary of what it would sign. Asked on a
    /// thread of its own, before the password, only of a program that
    /// [builds its own](Self::builds_its_own). Reads files, and asks for
    /// no password.
    ///
    /// # Errors
    ///
    /// [`Refused::Failed`], with why the yes cannot be signed here: said,
    /// and the yes is not signed.
    fn review(&self, yes: Yes<'_>) -> Result<Vec<String>, Refused> {
        let _ = yes;
        Err(Refused::Failed(
            "this interface does not build what it signs".to_owned(),
        ))
    }

    /// What the trust question `request` lists, as the program reads the
    /// workspace on its own side, each resource with its own detail and
    /// hash: shown in the question's place, never the question's words of
    /// them. Asked on a thread of its own when the question comes, before
    /// it is shown, only of a program that [builds its
    /// own](Self::builds_its_own) (the security review of the serve and
    /// attach part, M1). Reads files, and asks for no password.
    ///
    /// # Errors
    ///
    /// [`Refused::Failed`], with why the question cannot be answered here
    /// (what the question lists is not what the program reads): said, and
    /// the question is answered not now, before anything is asked.
    fn list(
        &self,
        request: &TrustRequest,
    ) -> Result<Vec<cineris_protocol::methods::TrustResource>, Refused> {
        let _ = request;
        Err(Refused::Failed(
            "this interface does not list what it signs".to_owned(),
        ))
    }

    /// Signs `yes` with the key `password` makes. By default the question's
    /// proposal, as [`sign`](Self::sign) signs it; a program that [builds
    /// its own](Self::builds_its_own) signs only what it built, and only
    /// when it is the question's.
    ///
    /// # Errors
    ///
    /// As [`sign`](Self::sign); and [`Refused::Failed`] when the question
    /// proposes nothing.
    fn sign_yes(&self, password: &Password, yes: Yes<'_>) -> Result<String, Refused> {
        match yes.proposal() {
            Some(proposal) => self.sign(password, proposal),
            None => Err(Refused::Failed(
                "the question proposes nothing to sign".to_owned(),
            )),
        }
    }

    /// What the change of what was learned `params` would grant, worked out
    /// with no key, while the approvals are not open (`project/propose`
    /// refuses then): the lines of each command that will run without
    /// asking, for the person to read above the one password that opens
    /// the approvals and signs it ([`unlock_and_sign_knowledge`](Self::unlock_and_sign_knowledge)),
    /// and each entry it grants as shown. `None` when it grants nothing.
    /// A program that cannot work it out says so, and nothing is asked.
    ///
    /// # Errors
    ///
    /// [`Refused::Failed`], with why.
    fn preview_knowledge(
        &self,
        params: &ProjectUpdateParams,
    ) -> Result<Option<ProjectProposeResult>, Refused> {
        let _ = params;
        Err(Refused::Failed(
            "this program cannot show the change before your approvals are open".to_owned(),
        ))
    }

    /// Opens the approvals with the key `password` makes, and with the same
    /// key signs the change `params` as the core proposes it once they are
    /// open: one password for both, as the trust question's yes opens and
    /// signs. Refused when an entry the change grants is not at its hash in
    /// `shown`, what the person read above the password. The proposal and
    /// its signature, `None` when it grants nothing once judged with the
    /// key; the key is dropped when it returns.
    ///
    /// # Errors
    ///
    /// [`Refused::NotThePassword`] when it is not the person's password;
    /// [`Refused::Failed`] otherwise.
    fn unlock_and_sign_knowledge(
        &self,
        password: &Password,
        params: &ProjectUpdateParams,
        shown: &[ShownEntry],
    ) -> Result<Option<(ProjectProposeResult, String)>, Refused> {
        let _ = (password, params, shown);
        Err(Refused::Failed(
            "this program cannot open your approvals and sign the change at once".to_owned(),
        ))
    }
}

/// What a call made on its thread answered.
#[derive(Debug)]
pub(crate) enum Answer {
    /// The approvals were opened, or not; once opened, the look and the
    /// key map the program read then ([`Approvals::opened_look`]).
    Unlocked(Result<(), Refused>, Option<Box<Restyled>>),
    /// What the program built of the question `id` on its own side, to
    /// show above the password, or why it cannot be signed
    /// ([`Approvals::review`]).
    Reviewed {
        id: cineris_protocol::jsonrpc::RequestId,
        signing: Signing,
        result: Result<Vec<String>, Refused>,
    },
    /// What the program listed of the trust question `id` on its own side,
    /// to show in its place, or why it cannot be answered
    /// ([`Approvals::list`]).
    Listed {
        id: cineris_protocol::jsonrpc::RequestId,
        request: Box<TrustRequest>,
        result: Result<Vec<cineris_protocol::methods::TrustResource>, Refused>,
    },
    /// The question `id` was signed, or not: what was signed, for asking
    /// again.
    Signed {
        id: cineris_protocol::jsonrpc::RequestId,
        signing: Signing,
        result: Result<String, Refused>,
    },
    /// What a program that builds its own showed of a change of what was
    /// learned, read on its own side, or why it cannot be signed
    /// ([`Approvals::review`]).
    ReviewedKnowledge {
        proposing: Box<Proposing>,
        result: Result<Vec<String>, Refused>,
    },
    /// A change of what was learned was signed, or not.
    SignedKnowledge {
        proposing: Box<Proposing>,
        result: Result<String, Refused>,
    },
    /// What a change of what was learned grants, worked out while the
    /// approvals are not open, or why it was not.
    Previewed {
        proposing: Box<Proposing>,
        result: Result<Option<cineris_protocol::methods::ProjectProposeResult>, Refused>,
    },
    /// The approvals were opened and the change signed with one password,
    /// or not.
    UnlockedAndSigned {
        proposing: Box<Proposing>,
        result: Result<Option<(cineris_protocol::methods::ProjectProposeResult, String)>, Refused>,
    },
}

/// Where a change of what was learned that was proposed came from: where
/// its result goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ProposedBy {
    /// The panel with this id (the project panel).
    Panel(u64),
    /// The first run's commands kept.
    FirstRun,
}

/// A change of what was learned on its way (since the signed approvals'
/// second pull request): proposed, then, when it grants, signed and made.
#[derive(Debug, Clone)]
pub(crate) struct Proposing {
    /// The session it is made in.
    pub(crate) session: cineris_protocol::SessionId,
    /// Where it came from.
    pub(crate) by: ProposedBy,
    /// The change.
    pub(crate) params: cineris_protocol::methods::ProjectUpdateParams,
    /// What the core proposed it writes: empty until it has.
    pub(crate) proposed: cineris_protocol::methods::ProjectProposeResult,
    /// What a program that [builds its own](Approvals::builds_its_own)
    /// showed of it, in place of the core's summary: `None` until it has.
    pub(crate) reviewed: Option<Vec<String>>,
}

impl Proposing {
    /// What the change grants, a line each, for the person to read above
    /// the password: the core's summary, or a line saying what was asked
    /// when it gave none.
    pub(crate) fn lines(&self) -> Vec<String> {
        if let Some(reviewed) = &self.reviewed {
            return reviewed.clone();
        }
        if self.proposed.summary.is_empty() {
            vec!["This project's accepted commands, as the change leaves them.".to_owned()]
        } else {
            self.proposed.summary.clone()
        }
    }
}

/// Why a change of what was learned that grants was not made, when this
/// program cannot ask for the password.
pub(crate) const KNOWLEDGE_CANNOT_SIGN: &str = "Nothing was changed: a command this project \
     runs without asking is accepted with your approvals password, which this interface cannot \
     ask for. `cineris project accept`, in your own terminal, accepts it.";

/// Why the project panel offers no `y` for a command, when the approvals
/// cannot be opened in this program: none to sign with, or no password
/// may be asked for here. The hint row's words, and the
/// sentence `y` says.
pub(crate) const KNOWLEDGE_NOT_HERE: (&str, &str) = (
    "no accept: your approvals cannot be opened here",
    "a command is accepted with your approvals password, which cannot be asked for here: \
     `cineris project accept` in your own terminal accepts it",
);

/// Why the project panel offers no `y` for a command, when no approvals
/// password is set up: the hint row's words, and the sentence `y` says.
pub(crate) const KNOWLEDGE_NOT_SET_UP: (&str, &str) = (
    "no accept: no approvals password is set up",
    "a command is accepted with your approvals password, and none is set up: `cineris \
     approvals setup` sets one",
);

/// Why a change of what was learned that grants was not made, when the
/// password was not given.
pub(crate) const KNOWLEDGE_SKIPPED: &str = "Nothing was changed: a command this project runs \
     without asking is accepted with your approvals password, and none was given.";

/// The line under the password when it opens the approvals for a change of
/// what was learned.
pub(crate) const UNLOCKS_TO_CHANGE: &str = "Your approvals are not open in this session: this \
     password opens them, and signs the change.";

/// What a yes the person signs answers: the trust question, or an allow of
/// a held MCP tool's definition (since step 30's tools; the signed
/// approvals step). Each carries what the core proposed, which is what is
/// signed.
#[derive(Debug, Clone)]
pub(crate) enum Signing {
    /// A yes to the trust question.
    Trust(Box<cineris_protocol::methods::TrustRequest>),
    /// An allow, `choice`, of a held tool's question.
    Held {
        /// The question.
        request: Box<cineris_protocol::methods::ApprovalRequest>,
        /// The allow chosen.
        choice: cineris_protocol::methods::ApprovalChoice,
    },
    /// "Always allow here": the question proposes the project's stored
    /// approvals as the yes would leave them (the signed approvals' second
    /// pull request). `Esc` at its password goes back to the question.
    Stored(Box<cineris_protocol::methods::ApprovalRequest>),
}

impl Signing {
    /// The yes as the question put it, for the program's own build of it:
    /// `None` for a held tool's question that has no detail of one.
    pub(crate) fn yes(&self) -> Option<Yes<'_>> {
        match self {
            Self::Trust(request) => Some(Yes::Trust(request)),
            Self::Held { request, .. } => held_detail(request).map(Yes::HeldTool),
            Self::Stored(request) => Some(Yes::Stored(request)),
        }
    }

    /// What the core proposed a yes writes, which is signed.
    pub(crate) fn proposal(&self) -> Option<&cineris_protocol::methods::ApprovalProposal> {
        match self {
            Self::Trust(request) => request.proposal.as_ref(),
            Self::Held { request, .. } => held_detail(request)?.proposal.as_ref(),
            Self::Stored(request) => request.proposal.as_ref(),
        }
    }

    /// What a yes changes, a line each, for the person to read above the
    /// password: the core's summary, or a line saying what was asked when
    /// it gave none.
    pub(crate) fn lines(&self) -> Vec<String> {
        let (summary, fallback) = match self {
            Self::Trust(request) => (
                request.summary.clone(),
                if crate::view::dialog::of_user_config(request) {
                    "Your configuration file, as the question showed it.".to_owned()
                } else {
                    "This project's trust, as the question showed it.".to_owned()
                },
            ),
            Self::Held { request, .. } => (
                held_detail(request)
                    .map(|detail| detail.summary.clone())
                    .unwrap_or_default(),
                format!(
                    "The definition of the tool `{}`, as the question showed it.",
                    self.held_tool()
                ),
            ),
            Self::Stored(request) => (
                request.signs.clone(),
                "This project's stored approvals, with this call always allowed.".to_owned(),
            ),
        };
        if summary.is_empty() {
            vec![fallback]
        } else {
            summary
        }
    }

    /// The held tool's name, `server/tool`, shown as code is: empty for the
    /// trust question.
    pub(crate) fn held_tool(&self) -> String {
        match self {
            Self::Trust(_) | Self::Stored(_) => String::new(),
            Self::Held { request, .. } => held_detail(request)
                .map(|detail| cineris_base::in_code(&detail.tool).into_owned())
                .unwrap_or_default(),
        }
    }
}

/// The detail of a held tool's question, if `request` is one.
pub(crate) fn held_detail(
    request: &cineris_protocol::methods::ApprovalRequest,
) -> Option<&cineris_protocol::methods::ToolDefinitionDetail> {
    match &request.detail {
        cineris_protocol::methods::ApprovalDetail::ToolDefinition(detail) => Some(detail),
        _ => None,
    }
}

/// What is said when an allow of a held tool was not signed: why, and what
/// comes of it (the maintainers' answer on the held tools' approvals).
pub(crate) fn held_not_signed(tool: &str, why: &str) -> String {
    format!(
        "The tool `{tool}` was not approved: {why} Nothing was kept and the call was not run; \
         the tool stays held, and is asked about again at its next call."
    )
}

/// What is said when "always allow here" was not signed: why, and what
/// comes of it.
pub(crate) fn stored_not_signed(why: &str) -> String {
    format!(
        "Nothing was kept as always allowed here: {why} The call was not run, and is asked \
         about again at its next call."
    )
}

/// Why "always allow here" was not signed, when this program cannot ask
/// for the password.
pub(crate) const STORED_CANNOT_SIGN: &str = "an approval kept for this project is signed with \
     your approvals password, which this interface cannot ask for.";

/// The line a password chosen at a yes adds to what it approves.
pub const SETS_UP: &str = "No password is set for your approvals yet: the one you choose now \
     signs this, and every approval you give after it.";

/// The line under the question when a session opens with approvals to use.
pub const UNLOCKS: &str = "Your trust in this project, and your approvals of your own \
     extensions, count only with it: without it they hold back what they approved, and no \
     question about this project's trust is asked.";

/// What is said when the session opened without the approvals.
pub(crate) const WITHOUT: &str = "This session opened without your approvals: what you approved \
     holds back what it approved, and this project's trust is not asked about. They are asked \
     for again at the next start.";

/// Why a held tool's allow was not signed, when the password was not
/// given.
pub(crate) const HELD_SKIPPED: &str =
    "approving a tool's definition is signed with your approvals password, and none was given.";

/// Why a held tool's allow was not signed, when this program cannot ask
/// for the password.
pub(crate) const HELD_CANNOT_SIGN: &str = "approving a tool's definition is signed with your \
     approvals password, which this interface cannot ask for.";

/// What is said when the program gave nothing to sign with.
pub(crate) const CANNOT_SIGN: &str = "This project's trust is signed with your approvals password, \
     which this interface cannot ask for: `cineris permissions trust`, in your own terminal, \
     trusts it. It was not trusted.";
