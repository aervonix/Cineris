//! The person's approvals in the application's state (the signed approvals
//! step): the password asked for when a session opens with approvals to
//! use, and at the trust question's yes. See `app::approvals`.
//!
//! - **At the first open:** after the first frame, [`Approvals::to_use`]
//!   is asked once. When it says so, the password is asked for with
//!   [`Purpose::Unlock`] and the open waits for the answer: the approvals
//!   opened, or `Esc`, after which it opens without them and says so. A
//!   password that is not the person's asks again.
//! - **At the trust question's yes:** a question that proposes what a yes
//!   writes is not answered yet. The password is asked for with
//!   [`Purpose::Sign`] and the question's summary (or [`Purpose::Choose`]
//!   with no key set up), the proposal is signed, and the answer is the
//!   yes with its signature. `Esc` is not now; a password that is not the
//!   person's asks again; a failure is said, and is not now.
//! - **At an allow of a held MCP tool:** the same, for the question's
//!   proposal of the tool's pin, and the answer is the allow with its
//!   signature. `Esc`, or a failure, answers the allow unsigned, which the
//!   core keeps nothing of and runs nothing for: the application says that
//!   the tool stays held, and is asked about again at its next call.
//! - **A program that builds what it signs on its own side**
//!   ([`Approvals::builds_its_own`], `cineris attach`): at a yes, before
//!   the password, the program is asked on a thread of its own what to show
//!   ([`Approvals::review`]); the password is then asked with its lines in
//!   place of the question's summary, and a refusal is said and the yes not
//!   signed: the trust question, a held tool's allow, "always allow here",
//!   and a change of what was learned that grants, once proposed. It never
//!   sets a key up.
//! - **At a change of what was learned that grants:** proposed first; a
//!   change that grants nothing is sent as it is. One that grants asks for
//!   the password with [`Purpose::Sign`] (or [`Purpose::Choose`]) and the
//!   core's summary, and is sent with the signature and what was shown.
//!   `Esc` changes nothing, and says so; with no [`Approvals`] nothing that
//!   grants is sent. A proposal refused because the approvals are not open
//!   asks for the password with [`Purpose::Unlock`], and proposes again.
//! - **Each call runs on a thread of its own,** which moves the password
//!   in and drops it there, and wakes the loop with its answer.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Instant;

use cineris_base::Password;
use cineris_protocol::ErrorData;
use cineris_protocol::jsonrpc::RequestId;
use cineris_protocol::methods::{
    ApprovalChoice, ApprovalRequest, ApprovalResponse, Op, OpResult, ProjectUpdateParams,
    ServerResponse, TrustRequest, TrustResponse,
};

use super::App;
use super::Pending;
use crate::app::Open;
use crate::app::approvals::{
    Answer, Approvals, ApprovalsState, CANNOT_SIGN, HELD_CANNOT_SIGN, HELD_SKIPPED,
    KNOWLEDGE_CANNOT_SIGN, KNOWLEDGE_NOT_HERE, KNOWLEDGE_NOT_SET_UP, KNOWLEDGE_SKIPPED, ProposedBy,
    Proposing, Refused, SETS_UP, STORED_CANNOT_SIGN, Signing, UNLOCKS, UNLOCKS_TO_CHANGE, WITHOUT,
    Yes, held_not_signed, stored_not_signed,
};
use crate::secret::{PasswordAsk, Purpose};

/// The program's approvals, and where the application is with them.
pub(super) struct Here {
    approvals: Arc<dyn Approvals>,
    /// Whether the first open has been looked at: asked once.
    looked: bool,
    /// The open waits for the password's answer.
    holding: bool,
    /// The open that waits.
    held: Option<Open>,
    sender: Sender<Answer>,
    answers: Receiver<Answer>,
    /// Calls made and not yet answered.
    owed: usize,
    /// What was typed before the first open's approvals were decided is to
    /// be thrown away, no dialog taking it (the second review of the signed
    /// approvals, finding 5): asked once by the loop.
    drop_typed: bool,
    /// What a program that builds its own showed above the password, by the
    /// question: shown again when the password is asked again.
    reviewed: Vec<(RequestId, Vec<String>)>,
    /// What is still thrown away after the first frame, once that was
    /// decided: see [`App::typed_ahead_drops`].
    ahead: Option<Ahead>,
}

/// Typing still thrown away after the first frame ([`App::typed_ahead_drops`]).
#[derive(Debug, Clone, Copy)]
struct Ahead {
    /// Input whose first byte came by this time had arrived before the
    /// first frame was written.
    fence: Instant,
    /// When typing thrown away last came (before the frame) or was read
    /// (after it): typing that comes before the dialogs' quiet has passed
    /// since runs on from it.
    last: Option<Instant>,
}

/// Whether `key` is a way out, `Ctrl+C` or `Ctrl+D`: never held back by
/// typing that runs on, and no part of a password, which holds no control
/// character.
fn is_way_out(key: cineris_term::Key) -> bool {
    use cineris_term::{KeyCode, Mods};
    key.mods == Mods::CTRL && matches!(key.code, KeyCode::Char('c' | 'd'))
}

impl std::fmt::Debug for Here {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Here")
            .field("looked", &self.looked)
            .field("holding", &self.holding)
            .field("owed", &self.owed)
            .finish_non_exhaustive()
    }
}

impl Here {
    pub(super) fn new(approvals: Arc<dyn Approvals>) -> Self {
        let (sender, answers) = mpsc::channel();
        Self {
            approvals,
            looked: false,
            holding: false,
            held: None,
            sender,
            answers,
            owed: 0,
            drop_typed: false,
            reviewed: Vec::new(),
            ahead: None,
        }
    }
}

/// A call to make on its thread.
enum Call {
    Unlock(Password),
    List {
        id: RequestId,
        request: Box<TrustRequest>,
    },
    Review {
        id: RequestId,
        signing: Signing,
    },
    Sign {
        id: RequestId,
        signing: Signing,
        password: Password,
        set_up: bool,
    },
    SignKnowledge {
        proposing: Box<Proposing>,
        password: Password,
        set_up: bool,
    },
    /// What a program that builds its own shows of a change of what was
    /// learned that grants, before the password.
    ReviewKnowledge(Box<Proposing>),
    /// What a change of what was learned grants, worked out with the
    /// approvals not open.
    Preview(Box<Proposing>),
    /// One password that opens the approvals and signs the change.
    UnlockAndSign {
        proposing: Box<Proposing>,
        password: Password,
    },
}

impl App {
    /// After a frame: on the first, whether the session about to open has
    /// approvals to use. If it has, the open is held until the password is
    /// answered, and `true`: the caller asks for it
    /// ([`ask_unlock`](Self::ask_unlock)) once the frame is done with.
    pub(super) fn approvals_look(&mut self) -> bool {
        let Some(here) = self.approvals.as_mut() else {
            return false;
        };
        if here.looked {
            return false;
        }
        here.looked = true;
        here.holding = here.approvals.to_use();
        let notice = here.approvals.notice();
        // No password is asked, while one is set up: what was typed while
        // the program started (a password typed early) goes nowhere, as a
        // dialog's type-ahead goes nowhere, and never into the input box,
        // where `Enter` would send it to the model. So too where the
        // administrator's anchor opened the approvals as the program
        // started: a password typed out of habit goes nowhere.
        if !here.holding
            && matches!(
                here.approvals.state(),
                ApprovalsState::Locked | ApprovalsState::Open
            )
        {
            here.drop_typed = true;
        }
        let holding = here.holding;
        if let Some(notice) = notice {
            self.say(&notice);
        }
        holding
    }

    /// Why the password is asked as the session opens, for the first ask.
    pub(super) fn why_asked(&self) -> Option<String> {
        self.approvals
            .as_ref()
            .and_then(|here| here.approvals.why_asked())
    }

    /// Whether the next frame's [`drawn`](Self::drawn) decides the first
    /// open's approvals, and with them whether what was typed before that
    /// frame is thrown away ([`take_typed_ahead`](Self::take_typed_ahead)).
    pub fn decides_typed_ahead(&self) -> bool {
        self.approvals.as_ref().is_some_and(|here| !here.looked)
    }

    /// Whether what has been typed and not read is to be thrown away now:
    /// once, after the first open's approvals were decided and no dialog
    /// asks for the password (none to use, or none may be asked). The loop
    /// reads it and throws it away.
    pub fn take_typed_ahead(&mut self) -> bool {
        self.approvals
            .as_mut()
            .is_some_and(|here| std::mem::take(&mut here.drop_typed))
    }

    /// What was typed before the first frame was thrown away: from now on,
    /// input whose first byte came by `fence` is thrown away too (a paste
    /// still open, an ESC held for what might follow it), and, when typing
    /// came before the frame (the last of it at `typed`), so is typing that
    /// runs on from it, until the dialogs' quiet (`app::ready::QUIET`)
    /// passes with none. The quiet counts from when the last key came, not
    /// from the frame: a person who stopped typing a quiet before the frame
    /// has the next key taken. Time the loop was not reading is never
    /// quiet: when typing ran up to the fence (its last key within the
    /// quiet of it), the quiet starts no sooner than `decided`, when the
    /// decision returned, for keys typed through a long frame and call are
    /// read only after it.
    pub fn typed_ahead_from(&mut self, fence: Instant, typed: Option<Instant>, decided: Instant) {
        let quiet = crate::app::ready::scaled(crate::app::ready::QUIET);
        let last = typed.map(|typed| {
            if fence.saturating_duration_since(typed) < quiet {
                typed.max(decided)
            } else {
                typed
            }
        });
        if let Some(here) = self.approvals.as_mut() {
            here.ahead = Some(Ahead { fence, last });
        }
    }

    /// Whether `event`, whose first byte came at `came` and which was read
    /// at `at`, is typing thrown away after the first frame
    /// ([`typed_ahead_from`](Self::typed_ahead_from)): what came by the
    /// fence, and a run of typing that began before the frame, until a quiet
    /// gap. The first typing after the gap, or with no run to go on, ends
    /// it: nothing after is thrown away. `Ctrl+C` and `Ctrl+D` after the
    /// fence are never thrown away, and neither go on with the run nor end
    /// it.
    pub fn typed_ahead_drops(
        &mut self,
        event: &cineris_term::Event,
        came: Instant,
        at: Instant,
    ) -> bool {
        use cineris_term::Event;
        if !matches!(event, Event::Key(_) | Event::Repeat(_) | Event::Paste(_)) {
            return false;
        }
        let Some(here) = self.approvals.as_mut() else {
            return false;
        };
        let Some(ahead) = here.ahead.as_mut() else {
            return false;
        };
        if came <= ahead.fence {
            ahead.last = Some(at.max(ahead.last.unwrap_or(at)));
            return true;
        }
        // A way out is never held back, and is no part of a password: it
        // passes, and the run goes on for the keys after it.
        if matches!(event, Event::Key(key) if is_way_out(*key)) {
            return false;
        }
        let quiet = crate::app::ready::scaled(crate::app::ready::QUIET);
        let runs_on = ahead.last.is_some_and(|last| came < last + quiet);
        if runs_on {
            ahead.last = Some(at.max(ahead.last.unwrap_or(at)));
            return true;
        }
        here.ahead = None;
        false
    }

    /// `open`, unless the approvals hold it: then it waits for the
    /// password's answer, and `None`.
    pub(super) fn approvals_hold(&mut self, open: Open) -> Option<Open> {
        match self.approvals.as_mut() {
            Some(here) if here.holding => {
                here.held = Some(open);
                None
            }
            _ => Some(open),
        }
    }

    /// Asks for the password to open the approvals, with `warning` above
    /// the field: the open waits for the answer. Where no password may be
    /// asked ([`Approvals::why_not_asked`]), nothing is: the session opens
    /// without the approvals, and says why.
    pub(super) fn ask_unlock(&mut self, warning: Option<String>) {
        if let Some(why) = self.approvals_refused_here() {
            self.say(&format!("Your approvals were not opened: {why}"));
            self.say(WITHOUT);
            // No dialog takes what was typed before: it goes nowhere.
            if let Some(here) = self.approvals.as_mut() {
                here.drop_typed = true;
            }
            self.approvals_release();
            return;
        }
        let mut ask = PasswordAsk::new(Purpose::Unlock, vec![UNLOCKS.to_owned()]);
        if let Some(warning) = warning {
            ask = ask.warning(warning);
        }
        self.ask_password(ask, |app, password| match password {
            Some(password) => app.approvals_call(Call::Unlock(password)),
            None => {
                app.say(WITHOUT);
                app.approvals_release();
            }
        });
    }

    /// Tells the panels whether the approvals can sign here now, while a
    /// panel has the focus (the only time a panel's key acts): none to sign
    /// with, no password set up, or none may be asked for in this program.
    pub(super) fn panels_signing(&mut self) {
        if !matches!(self.input.focus().focused(), crate::focus::Target::Panel(_)) {
            return;
        }
        let cannot = match self.approvals.as_ref() {
            None => Some((KNOWLEDGE_NOT_HERE.0, KNOWLEDGE_NOT_HERE.1.to_owned())),
            Some(here) if here.approvals.state() == ApprovalsState::NotSetUp => {
                Some((KNOWLEDGE_NOT_SET_UP.0, KNOWLEDGE_NOT_SET_UP.1.to_owned()))
            }
            Some(here) => here.approvals.why_not_asked().map(|why| {
                (
                    KNOWLEDGE_NOT_HERE.0,
                    format!("{} ({why})", KNOWLEDGE_NOT_HERE.1),
                )
            }),
        };
        self.panels
            .signing(cannot.as_ref().map(|(hint, said)| (*hint, said.as_str())));
    }

    /// Why no password may be asked now, if none may: the program's word.
    pub(super) fn approvals_refused_here(&self) -> Option<String> {
        self.approvals
            .as_ref()
            .and_then(|here| here.approvals.why_not_asked())
    }

    /// How the program's approvals stand, if it gave any.
    pub(super) fn approvals_state(&self) -> Option<ApprovalsState> {
        self.approvals.as_ref().map(|here| here.approvals.state())
    }

    /// The open waits no more: it is sent, if it waited.
    fn approvals_release(&mut self) {
        let Some(here) = self.approvals.as_mut() else {
            return;
        };
        here.holding = false;
        if let Some(open) = here.held.take() {
            self.send_open(open);
        }
    }

    /// Whether a trust question that comes is listed by the program on its
    /// own side before it is shown ([`Approvals::list`]).
    pub(super) fn approvals_list_trust(&self) -> bool {
        self.approvals
            .as_ref()
            .is_some_and(|here| here.approvals.builds_its_own())
    }

    /// Asks the program what the trust question `id` lists, on a thread
    /// of its own; the question is shown once it has answered.
    pub(super) fn approvals_list(&mut self, id: RequestId, request: TrustRequest) {
        self.approvals_call(Call::List {
            id,
            request: Box::new(request),
        });
    }

    /// The person said yes to the trust question `id`, which proposes what
    /// a yes writes: it is answered once the proposal is signed.
    pub(super) fn trust_yes(&mut self, id: RequestId, request: TrustRequest) {
        let Some(here) = self.approvals.as_ref() else {
            self.say(CANNOT_SIGN);
            self.trust_not_now(id);
            return;
        };
        if here.approvals.builds_its_own() {
            self.approvals_review(id, Signing::Trust(Box::new(request)));
            return;
        }
        let set_up = here.approvals.state() == ApprovalsState::NotSetUp;
        self.ask_to_sign(id, Signing::Trust(Box::new(request)), set_up, None);
    }

    /// The person allowed, with `choice`, the held tool of the question
    /// `id`, which proposes the tool's pin: it is answered once the
    /// proposal is signed, and otherwise unsigned, which keeps nothing.
    pub(super) fn held_yes(
        &mut self,
        id: RequestId,
        request: ApprovalRequest,
        choice: ApprovalChoice,
    ) {
        let signing = Signing::Held {
            request: Box::new(request),
            choice,
        };
        let Some(here) = self.approvals.as_ref() else {
            self.not_signed(id, &signing, HELD_CANNOT_SIGN);
            return;
        };
        if here.approvals.builds_its_own() {
            self.approvals_review(id, signing);
            return;
        }
        let set_up = here.approvals.state() == ApprovalsState::NotSetUp;
        self.ask_to_sign(id, signing, set_up, None);
    }

    /// Asks a program that builds its own what to show of the yes to `id`,
    /// before the password: on a thread of its own, where no password may
    /// be asked not at all.
    fn approvals_review(&mut self, id: RequestId, signing: Signing) {
        if let Some(why) = self.approvals_refused_here() {
            self.not_signed(id, &signing, &why);
            return;
        }
        self.approvals_call(Call::Review { id, signing });
    }

    /// What is shown above the password for the yes to `id`: what the
    /// program built, when it builds its own, else the question's lines.
    fn lines_to_sign(&self, id: &RequestId, signing: &Signing) -> Vec<String> {
        self.approvals
            .as_ref()
            .and_then(|here| here.reviewed.iter().find(|(asked, _)| asked == id))
            .map_or_else(|| signing.lines(), |(_, lines)| lines.clone())
    }

    /// The yes to `id` is settled: what was shown of it is forgotten.
    fn forget_reviewed(&mut self, id: &RequestId) {
        if let Some(here) = self.approvals.as_mut() {
            here.reviewed.retain(|(asked, _)| asked != id);
        }
    }

    /// The person chose "always allow here" on the question `id`, which
    /// proposes the project's stored approvals: it is answered once the
    /// proposal is signed; `Esc` at the password goes back to the question.
    pub(super) fn stored_yes(&mut self, id: RequestId, request: ApprovalRequest) {
        let signing = Signing::Stored(Box::new(request));
        let Some(here) = self.approvals.as_ref() else {
            self.not_signed(id, &signing, STORED_CANNOT_SIGN);
            return;
        };
        if here.approvals.builds_its_own() {
            self.approvals_review(id, signing);
            return;
        }
        let set_up = here.approvals.state() == ApprovalsState::NotSetUp;
        self.ask_to_sign(id, signing, set_up, None);
    }

    fn ask_to_sign(
        &mut self,
        id: RequestId,
        signing: Signing,
        set_up: bool,
        warning: Option<String>,
    ) {
        // Where no password may be asked, nothing is: not signed, said.
        if let Some(why) = self.approvals_refused_here() {
            self.not_signed(id, &signing, &why);
            return;
        }
        let mut lines = self.lines_to_sign(&id, &signing);
        let purpose = if set_up {
            lines.push(SETS_UP.to_owned());
            Purpose::Choose
        } else {
            Purpose::Sign
        };
        let mut ask = PasswordAsk::new(purpose, lines);
        if let Some(warning) = warning {
            ask = ask.warning(warning);
        }
        self.ask_password(ask, move |app, password| match password {
            Some(password) => app.approvals_call(Call::Sign {
                id,
                signing,
                password,
                set_up,
            }),
            None => {
                app.forget_reviewed(&id);
                match &signing {
                    Signing::Trust(_) => app.trust_not_now(id),
                    Signing::Held { .. } => app.not_signed(id, &signing, HELD_SKIPPED),
                    Signing::Stored(request) => app.back_to_question(id, (**request).clone()),
                }
            }
        });
    }

    /// Sends the change of what was learned `params` for `by` in `session`:
    /// proposed first, its result taken by [`proposed`](Self::proposed).
    pub(super) fn propose(
        &mut self,
        session: cineris_protocol::SessionId,
        by: ProposedBy,
        params: ProjectUpdateParams,
    ) {
        let ticket = self.link.send(Op::ProjectPropose(params.clone()));
        self.pending.insert(
            ticket,
            Pending::Propose(Box::new(Proposing {
                session,
                by,
                params,
                proposed: cineris_protocol::methods::ProjectProposeResult::default(),
                reviewed: None,
            })),
        );
    }

    /// What `project/propose` answered for `proposing`: a change that
    /// grants nothing is sent as it is, one that grants is signed first.
    pub(super) fn proposed(
        &mut self,
        mut proposing: Proposing,
        result: Result<OpResult, ErrorData>,
    ) {
        // A panel's change, for a session left meanwhile, is dropped.
        if matches!(proposing.by, ProposedBy::Panel(_)) && !self.is_open(&proposing.session) {
            return;
        }
        match result {
            Ok(OpResult::ProjectPropose(proposed)) => {
                if proposed.proposal.is_none() {
                    self.knowledge_send(proposing, None);
                    return;
                }
                proposing.proposed = proposed;
                let Some(here) = self.approvals.as_ref() else {
                    self.knowledge_not_changed(&proposing, KNOWLEDGE_CANNOT_SIGN);
                    return;
                };
                // A program that builds its own says first what it shows of
                // the change, read on its own side.
                if here.approvals.builds_its_own() {
                    if let Some(why) = self.approvals_refused_here() {
                        let said = format!("Nothing was changed: {why}");
                        self.knowledge_not_changed(&proposing, &said);
                        return;
                    }
                    self.approvals_call(Call::ReviewKnowledge(Box::new(proposing)));
                    return;
                }
                let set_up = here.approvals.state() == ApprovalsState::NotSetUp;
                self.ask_to_sign_knowledge(Box::new(proposing), set_up, None);
            }
            // Set up and not open: what the change grants is worked out
            // with no key, and one password opens the approvals and signs
            // it (the maintainers' answer: no second password).
            Err(error) if error.code == "approvals_not_open" && self.approvals.is_some() => {
                self.approvals_call(Call::Preview(Box::new(proposing)));
            }
            Err(error) => self.knowledge_failed(&proposing, &error),
            Ok(_) => self.knowledge_failed(&proposing, &super::unexpected()),
        }
    }

    /// Sends `proposing`'s change, with `signature` and what was shown when
    /// it was signed; its result goes where it came from.
    fn knowledge_send(&mut self, proposing: Proposing, signature: Option<String>) {
        let Proposing {
            session,
            by,
            params,
            proposed,
            ..
        } = proposing;
        let signed = signature.is_some();
        let ticket = self.link.send(Op::ProjectUpdate(ProjectUpdateParams {
            signature,
            shown: if signed { proposed.shown } else { Vec::new() },
            ..params
        }));
        let pending = match by {
            ProposedBy::Panel(panel) => Pending::Panel { session, panel },
            ProposedBy::FirstRun => Pending::FirstRun(super::first_run::Sent::Add),
        };
        self.pending.insert(ticket, pending);
    }

    /// `proposing`'s change was not made, for `why`, said.
    fn knowledge_not_changed(&mut self, proposing: &Proposing, why: &str) {
        self.say(why);
        if proposing.by == ProposedBy::FirstRun {
            self.first_run_end();
        }
    }

    /// `proposing`'s change was refused with `error`, said.
    fn knowledge_failed(&mut self, proposing: &Proposing, error: &ErrorData) {
        match proposing.by {
            ProposedBy::Panel(panel) => {
                if self.panels.failed(panel, error) {
                    self.panel_closed(panel);
                }
                self.error(error);
            }
            ProposedBy::FirstRun => {
                self.first_run_done(super::first_run::Sent::Add, Err(error.clone()))
            }
        }
    }

    /// Asks for the password to sign `proposing`'s change, with the core's
    /// summary above the field, and `warning` above that.
    fn ask_to_sign_knowledge(
        &mut self,
        proposing: Box<Proposing>,
        set_up: bool,
        warning: Option<String>,
    ) {
        if let Some(why) = self.approvals_refused_here() {
            self.knowledge_not_changed(&proposing, &format!("Nothing was changed: {why}"));
            return;
        }
        let mut lines = proposing.lines();
        let purpose = if set_up {
            lines.push(SETS_UP.to_owned());
            Purpose::Choose
        } else {
            Purpose::Sign
        };
        let mut ask = PasswordAsk::new(purpose, lines);
        if let Some(warning) = warning {
            ask = ask.warning(warning);
        }
        self.ask_password(ask, move |app, password| match password {
            Some(password) => app.approvals_call(Call::SignKnowledge {
                proposing,
                password,
                set_up,
            }),
            None => app.knowledge_not_changed(&proposing, KNOWLEDGE_SKIPPED),
        });
    }

    /// Asks for the one password that opens the approvals and signs
    /// `proposing`'s change, what it grants (worked out with no key) above
    /// the field, and `warning` above that.
    fn ask_to_unlock_and_sign(&mut self, proposing: Box<Proposing>, warning: Option<String>) {
        if let Some(why) = self.approvals_refused_here() {
            self.knowledge_not_changed(&proposing, &format!("Nothing was changed: {why}"));
            return;
        }
        let mut lines = proposing.lines();
        lines.push(UNLOCKS_TO_CHANGE.to_owned());
        let mut ask = PasswordAsk::new(Purpose::Sign, lines);
        if let Some(warning) = warning {
            ask = ask.warning(warning);
        }
        self.ask_password(ask, move |app, password| match password {
            Some(password) => app.approvals_call(Call::UnlockAndSign {
                proposing,
                password,
            }),
            None => app.knowledge_not_changed(&proposing, KNOWLEDGE_SKIPPED),
        });
    }

    /// Not now, to the trust question `id`.
    fn trust_not_now(&mut self, id: RequestId) {
        self.link
            .respond(id, ServerResponse::Trust(TrustResponse::default()));
    }

    /// The question `id` answered with no signature, for `why`, said: not
    /// now to the trust question; the allow unsigned to a held tool's,
    /// which the core keeps nothing of, the tool staying held.
    fn not_signed(&mut self, id: RequestId, signing: &Signing, why: &str) {
        self.forget_reviewed(&id);
        match signing {
            Signing::Trust(request) => {
                // The question about the user's own file is no project's
                // (the signed approvals' third pull request).
                if crate::view::dialog::of_user_config(request) {
                    self.say(&format!("Your configuration file was not approved: {why}"));
                } else {
                    self.say(&format!("The project was not trusted: {why}"));
                }
                self.trust_not_now(id);
            }
            Signing::Held { choice, .. } => {
                self.say(&held_not_signed(&signing.held_tool(), why));
                self.link.respond(
                    id,
                    ServerResponse::Approval(ApprovalResponse {
                        choice: choice.clone(),
                        note: None,
                        signature: None,
                    }),
                );
            }
            Signing::Stored(_) => {
                self.say(&stored_not_signed(why));
                self.link.respond(
                    id,
                    ServerResponse::Approval(ApprovalResponse {
                        choice: ApprovalChoice::AllowProject,
                        note: None,
                        signature: None,
                    }),
                );
            }
        }
    }

    /// Makes `call` on a thread of its own, which answers through the
    /// channel and wakes the loop.
    fn approvals_call(&mut self, call: Call) {
        let Some(here) = self.approvals.as_mut() else {
            return;
        };
        let approvals = Arc::clone(&here.approvals);
        let sender = here.sender.clone();
        let waker = self.waker.clone();
        here.owed += 1;
        let made = std::thread::Builder::new()
            .name("cineris-approvals".to_owned())
            .spawn(move || {
                let answer = guarded(approvals.as_ref(), call);
                if sender.send(answer).is_ok()
                    && let Some(waker) = waker
                {
                    waker.wake();
                }
            });
        if let Err(error) = made {
            // The call went with the thread that was not made; what it was
            // is said, and nothing waits for it.
            here.owed -= 1;
            let said =
                format!("Your approvals could not be used: no thread could be made ({error}).");
            self.say(&said);
            self.approvals_release();
        }
    }

    /// What the calls answered, taken: when the loop is woken. Says whether
    /// one came, which is a change to draw.
    pub(super) fn approvals_answers(&mut self) -> bool {
        let mut any = false;
        while let Some(answer) = self
            .approvals
            .as_ref()
            .and_then(|here| here.answers.try_recv().ok())
        {
            self.approvals_answer(answer);
            any = true;
        }
        any
    }

    /// Waits at most `limit` for each answer a call owes, taking each as
    /// the loop would: for tests, which have no loop to wake. Whether every
    /// call has answered.
    #[cfg(any(test, feature = "test-kit"))]
    pub fn wait_for_approvals(&mut self, limit: std::time::Duration) -> bool {
        loop {
            let Some(here) = self.approvals.as_ref() else {
                return true;
            };
            if here.owed == 0 {
                return true;
            }
            let Ok(answer) = here.answers.recv_timeout(limit) else {
                return false;
            };
            self.approvals_answer(answer);
        }
    }

    fn approvals_answer(&mut self, answer: Answer) {
        if let Some(here) = self.approvals.as_mut() {
            here.owed = here.owed.saturating_sub(1);
        }
        match answer {
            Answer::Unlocked(Ok(()), look) => {
                // In force before the session opens, and so before its
                // prompt takes a key.
                if let Some(look) = look {
                    self.restyled_at_unlock(*look);
                }
                self.approvals_release();
            }
            Answer::Unlocked(Err(Refused::NotThePassword(said)), _) => self.ask_unlock(Some(said)),
            Answer::Unlocked(Err(Refused::Failed(said)), _) => {
                self.say(&format!("Your approvals were not opened: {said}"));
                self.say(WITHOUT);
                self.approvals_release();
            }
            Answer::Listed {
                id,
                mut request,
                result: Ok(resources),
            } => {
                request.resources = resources;
                self.show_trust(id, *request);
            }
            Answer::Listed {
                id,
                request,
                result: Err(refused),
            } => self.not_signed(id, &Signing::Trust(request), refused.said()),
            Answer::Reviewed {
                id,
                signing,
                result: Ok(lines),
            } => {
                if let Some(here) = self.approvals.as_mut() {
                    here.reviewed.push((id.clone(), lines));
                }
                self.ask_to_sign(id, signing, false, None);
            }
            Answer::Reviewed {
                id,
                signing,
                result: Err(refused),
            } => self.not_signed(id, &signing, refused.said()),
            Answer::Signed {
                id,
                signing: Signing::Trust(_),
                result: Ok(signature),
            } => self.link.respond(
                id,
                ServerResponse::Trust(TrustResponse {
                    trusted: true,
                    signature: Some(signature),
                    ..TrustResponse::default()
                }),
            ),
            Answer::Signed {
                id,
                signing: Signing::Held { choice, .. },
                result: Ok(signature),
            } => self.link.respond(
                id,
                ServerResponse::Approval(ApprovalResponse {
                    choice,
                    note: None,
                    signature: Some(signature),
                }),
            ),
            Answer::Signed {
                id,
                signing: Signing::Stored(_),
                result: Ok(signature),
            } => self.link.respond(
                id,
                ServerResponse::Approval(ApprovalResponse {
                    choice: ApprovalChoice::AllowProject,
                    note: None,
                    signature: Some(signature),
                }),
            ),
            Answer::Signed {
                id,
                signing,
                result: Err(Refused::NotThePassword(said)),
            } => self.ask_to_sign(id, signing, false, Some(said)),
            Answer::Signed {
                id,
                signing,
                result: Err(Refused::Failed(said)),
            } => self.not_signed(id, &signing, &said),
            Answer::SignedKnowledge {
                proposing,
                result: Ok(signature),
            } => self.knowledge_send(*proposing, Some(signature)),
            Answer::SignedKnowledge {
                proposing,
                result: Err(Refused::NotThePassword(said)),
            } => self.ask_to_sign_knowledge(proposing, false, Some(said)),
            Answer::SignedKnowledge {
                proposing,
                result: Err(Refused::Failed(said)),
            } => self.knowledge_not_changed(&proposing, &format!("Nothing was changed: {said}")),
            Answer::ReviewedKnowledge {
                mut proposing,
                result: Ok(lines),
            } => {
                proposing.reviewed = Some(lines);
                self.ask_to_sign_knowledge(proposing, false, None);
            }
            Answer::ReviewedKnowledge {
                proposing,
                result: Err(refused),
            } => self.knowledge_not_changed(
                &proposing,
                &format!("Nothing was changed: {}", refused.said()),
            ),
            Answer::Previewed {
                proposing,
                result: Ok(None),
            } => self.knowledge_send(*proposing, None),
            Answer::Previewed {
                mut proposing,
                result: Ok(Some(preview)),
            } => {
                proposing.proposed = preview;
                self.ask_to_unlock_and_sign(proposing, None);
            }
            Answer::Previewed {
                proposing,
                result: Err(Refused::Failed(said) | Refused::NotThePassword(said)),
            } => self.knowledge_not_changed(&proposing, &format!("Nothing was changed: {said}")),
            Answer::UnlockedAndSigned {
                mut proposing,
                result: Ok(Some((proposed, signature))),
            } => {
                proposing.proposed = proposed;
                self.knowledge_send(*proposing, Some(signature));
            }
            Answer::UnlockedAndSigned {
                proposing,
                result: Ok(None),
            } => self.knowledge_send(*proposing, None),
            Answer::UnlockedAndSigned {
                proposing,
                result: Err(Refused::NotThePassword(said)),
            } => self.ask_to_unlock_and_sign(proposing, Some(said)),
            Answer::UnlockedAndSigned {
                proposing,
                result: Err(Refused::Failed(said)),
            } => self.knowledge_not_changed(&proposing, &format!("Nothing was changed: {said}")),
        }
    }
}

/// [`run`], and a failure for its answer when the call panics: a panic on
/// the call's thread is the program's to report (its hook logs it), not a
/// reason for the open or the question to wait for good.
fn guarded(approvals: &dyn Approvals, call: Call) -> Answer {
    let failed = || Refused::Failed("it failed inside the program; the log says how".to_owned());
    let fallback = match &call {
        Call::Unlock(_) => Answer::Unlocked(Err(failed()), None),
        Call::List { id, request } => Answer::Listed {
            id: id.clone(),
            request: request.clone(),
            result: Err(failed()),
        },
        Call::Review { id, signing } => Answer::Reviewed {
            id: id.clone(),
            signing: signing.clone(),
            result: Err(failed()),
        },
        Call::Sign { id, signing, .. } => Answer::Signed {
            id: id.clone(),
            signing: signing.clone(),
            result: Err(failed()),
        },
        Call::SignKnowledge { proposing, .. } => Answer::SignedKnowledge {
            proposing: proposing.clone(),
            result: Err(failed()),
        },
        Call::ReviewKnowledge(proposing) => Answer::ReviewedKnowledge {
            proposing: proposing.clone(),
            result: Err(failed()),
        },
        Call::Preview(proposing) => Answer::Previewed {
            proposing: proposing.clone(),
            result: Err(failed()),
        },
        Call::UnlockAndSign { proposing, .. } => Answer::UnlockedAndSigned {
            proposing: proposing.clone(),
            result: Err(failed()),
        },
    };
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(approvals, call)))
        .unwrap_or(fallback)
}

/// Makes `call` with `approvals`, on the call's own thread: the password is
/// dropped, wiped, when it returns.
fn run(approvals: &dyn Approvals, call: Call) -> Answer {
    match call {
        Call::Unlock(password) => {
            let result = approvals.unlock(&password);
            drop(password);
            let look = result
                .is_ok()
                .then(|| approvals.opened_look())
                .flatten()
                .map(Box::new);
            Answer::Unlocked(result, look)
        }
        Call::List { id, request } => {
            let result = approvals.list(&request);
            Answer::Listed {
                id,
                request,
                result,
            }
        }
        Call::Review { id, signing } => {
            let result = match signing.yes() {
                Some(yes) => approvals.review(yes),
                None => Err(Refused::Failed(
                    "the question proposes nothing to sign".to_owned(),
                )),
            };
            Answer::Reviewed {
                id,
                signing,
                result,
            }
        }
        Call::Sign {
            id,
            signing,
            password,
            set_up,
        } => {
            let result = match signing.yes().filter(|_| signing.proposal().is_some()) {
                None => Err(Refused::Failed(
                    "the question proposes nothing to sign".to_owned(),
                )),
                Some(yes) => (if set_up {
                    approvals.set_up(&password)
                } else {
                    Ok(())
                })
                .and_then(|()| approvals.sign_yes(&password, yes)),
            };
            Answer::Signed {
                id,
                signing,
                result,
            }
        }
        Call::SignKnowledge {
            proposing,
            password,
            set_up,
        } => {
            let yes = Yes::Knowledge {
                change: &proposing.params,
                proposed: &proposing.proposed,
            };
            let result = match yes.proposal() {
                None => Err(Refused::Failed(
                    "the change proposes nothing to sign".to_owned(),
                )),
                Some(_) => (if set_up {
                    approvals.set_up(&password)
                } else {
                    Ok(())
                })
                .and_then(|()| approvals.sign_yes(&password, yes)),
            };
            Answer::SignedKnowledge { proposing, result }
        }
        Call::ReviewKnowledge(proposing) => Answer::ReviewedKnowledge {
            result: approvals.review(Yes::Knowledge {
                change: &proposing.params,
                proposed: &proposing.proposed,
            }),
            proposing,
        },
        Call::Preview(proposing) => Answer::Previewed {
            result: approvals.preview_knowledge(&proposing.params),
            proposing,
        },
        Call::UnlockAndSign {
            proposing,
            password,
        } => Answer::UnlockedAndSigned {
            // Signed only at the entries as they were shown above the
            // password.
            result: approvals.unlock_and_sign_knowledge(
                &password,
                &proposing.params,
                &proposing.proposed.shown,
            ),
            proposing,
        },
    }
}

#[cfg(test)]
mod tests;
