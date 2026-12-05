//! The review of a self-written extension in the application's state
//! (step 29; `docs/architecture/09-tui.md`, "Dialogs and menus").
//! See `app::reviews` for what the program gives.
//!
//! - **Asked:** with no [`Reviews`], a review is answered at once with a
//!   rejection and no note. With one, [`Reviews::shown`] is called on a
//!   thread of its own, which also makes the sections' rows for the width
//!   at the time; the dialog opens when it answers, in the viewer.
//!   A refusal to show it is said, and answered with a rejection and no
//!   note: it is not the person's words.
//! - **Laid out:** a review's rows for another width or look are made on
//!   a thread too, one call at a time, never at a frame: at a proposal's
//!   cap they take tens of milliseconds. Until they come, the dialog and
//!   the viewer say they are being made, approving is not offered, and
//!   nothing counts as read. A failure to make them ends the review as the
//!   program's failure.
//! - **Approved:** the password is asked for with the review's own lines
//!   ([`Purpose::Sign`], or [`Purpose::Choose`] when no key is set up),
//!   and [`Reviews::sign`] is called with it on a thread of its own. The
//!   dialog stays until the answer: a signature answers the yes; a password
//!   that is not the person's asks again; a failure is said and answers a
//!   rejection with no note; `Esc` at the password goes back to the review.
//! - **Withdrawn** by the core before it was shown: what the call shows is
//!   dropped. A dialog withdrawn while its yes is signed is not answered.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};

use cineris_base::Password;
use cineris_protocol::jsonrpc::RequestId;
use cineris_protocol::methods::{ExtensionReviewRequest, ExtensionReviewResponse, ServerResponse};
use cineris_term::Line;

use super::App;
use crate::app::approvals::{ApprovalsState, Refused, SETS_UP};
use crate::app::dialog::{Asks, Dialog, DialogId};
use crate::app::reviews::{Reviews, ShownReview};
use crate::secret::{PasswordAsk, Purpose};
use crate::view::{Look, dialog};

/// Why approving is not offered where the program gave no approvals.
pub(crate) const CANNOT_SIGN: &str = "Approving it is signed with your approvals password, which \
     this interface cannot ask for: here it can only be rejected.";

/// The program's reviews, and the calls made of them.
pub(super) struct Here {
    reviews: Arc<dyn Reviews>,
    sender: Sender<Answer>,
    answers: Receiver<Answer>,
    /// Calls made and not yet answered.
    owed: usize,
    /// The reviews being worded, not withdrawn.
    showing: Vec<RequestId>,
    /// The reviews put outside any turn (a hand edit's): a turn's end does
    /// not withdraw them, only the core does, by their id.
    untied: Vec<RequestId>,
    /// No thread may be made for a call: for the tests of what that does.
    #[cfg(test)]
    no_thread: bool,
    /// How many calls made a review's rows after it was shown.
    #[cfg(test)]
    laid_out: usize,
}

impl std::fmt::Debug for Here {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Here")
            .field("owed", &self.owed)
            .field("showing", &self.showing)
            .finish_non_exhaustive()
    }
}

impl Here {
    pub(super) fn new(reviews: Arc<dyn Reviews>) -> Self {
        let (sender, answers) = mpsc::channel();
        Self {
            reviews,
            sender,
            answers,
            owed: 0,
            showing: Vec::new(),
            untied: Vec::new(),
            #[cfg(test)]
            no_thread: false,
            #[cfg(test)]
            laid_out: 0,
        }
    }
}

/// What a review's rows are made for: the width, and the look, with how
/// many times the look had changed when it was taken.
struct For {
    width: usize,
    look: Box<Look>,
    looks: u64,
}

/// A review's sections' rows, made for the width and the look's count.
struct Made {
    width: usize,
    looks: u64,
    rows: Arc<Vec<Line>>,
}

/// A call to make on its thread.
enum Call {
    /// The review worded, and its rows made for the width at the time.
    Show {
        id: RequestId,
        request: Arc<ExtensionReviewRequest>,
        at: For,
    },
    /// A review's rows made for another width or look (step 29: never at
    /// a frame, which they would hold up by tens of milliseconds at a
    /// proposal's cap).
    Rows {
        id: RequestId,
        shown: Arc<ShownReview>,
        at: For,
    },
    Sign {
        id: RequestId,
        request: Arc<ExtensionReviewRequest>,
        password: Password,
        set_up: bool,
    },
}

/// What a call answered.
enum Answer {
    Shown {
        id: RequestId,
        request: Arc<ExtensionReviewRequest>,
        result: Result<(ShownReview, Made), String>,
    },
    Rows {
        id: RequestId,
        result: Result<Made, String>,
    },
    Signed {
        id: RequestId,
        result: Result<String, Refused>,
    },
}

/// Why a review is answered at once where the program gives no reviews.
pub(crate) const NO_REVIEWS: &str = "no review of an extension can be shown here";

/// What a review the person did not answer gets: not approved, and not
/// their no either, for `why`, in the program's words (`failed`).
fn failure(why: &str) -> ServerResponse {
    ServerResponse::ExtensionReview(ExtensionReviewResponse {
        approved: false,
        signature: None,
        note: None,
        failed: Some(why.to_owned()),
    })
}

impl App {
    /// The core asks for a review: worded off the interface's thread, or
    /// rejected at once where the program gives no reviews.
    pub(super) fn review_asked(&mut self, id: RequestId, request: ExtensionReviewRequest) {
        let Some(here) = self.reviews.as_mut() else {
            self.link.respond(id, failure(NO_REVIEWS));
            return;
        };
        here.showing.push(id.clone());
        if request.changed_outside {
            here.untied.push(id.clone());
        }
        let at = self.rows_for(self.width.max(1));
        self.review_call(Call::Show {
            id,
            request: Arc::new(request),
            at,
        });
    }

    /// What a review's rows made now would be made for, at `width`.
    fn rows_for(&self, width: usize) -> For {
        For {
            width,
            look: Box::new(self.look.clone()),
            looks: self.looks,
        }
    }

    /// The review in front has no rows for `width`, and no call is making
    /// them: a call makes them, on a thread (step 29). Before each frame.
    pub(super) fn ask_review_rows(&mut self, width: usize) {
        let Some(dialog) = self.dialogs.front_mut() else {
            return;
        };
        let DialogId::Request(id) = dialog.id.clone() else {
            return;
        };
        let Some(shown) = dialog.rows_wanted(width) else {
            return;
        };
        #[cfg(test)]
        if let Some(here) = self.reviews.as_mut() {
            here.laid_out += 1;
        }
        let at = self.rows_for(width);
        self.review_call(Call::Rows { id, shown, at });
    }

    /// Waits at most `limit` for each answer until no call is making the
    /// rows of the review in front: for tests, which have no loop to wake.
    /// Whether none is.
    #[cfg(test)]
    pub(super) fn wait_for_rows(&mut self, limit: std::time::Duration) -> bool {
        while self.dialogs.front().is_some_and(Dialog::laying_out) {
            let Some(here) = self.reviews.as_ref() else {
                return true;
            };
            let Ok(answer) = here.answers.recv_timeout(limit) else {
                return false;
            };
            self.review_answer(answer);
        }
        true
    }

    /// The core withdrew the request `id`, or every request (`None`): a
    /// review being worded for it is not shown, and the password asked for
    /// its yes is closed.
    pub(super) fn review_withdrawn(&mut self, id: Option<&RequestId>) {
        if let Some(here) = self.reviews.as_mut() {
            here.showing
                .retain(|showing| id.is_some_and(|id| id != showing));
            here.untied
                .retain(|untied| id.is_some_and(|id| id != untied));
        }
        self.close_review_passwords(id);
    }

    /// The turn ended, and with it every request of the turn: a review
    /// being worded for one is not shown, and the password asked for its
    /// yes is closed. A review put outside any turn (a hand edit's) stays:
    /// the core withdraws it by its id, or waits for its answer.
    pub(super) fn turn_reviews_withdrawn(&mut self) {
        let untied = self
            .reviews
            .as_ref()
            .map(|here| here.untied.clone())
            .unwrap_or_default();
        if let Some(here) = self.reviews.as_mut() {
            here.showing.retain(|showing| untied.contains(showing));
        }
        self.close_review_passwords_but(&untied);
    }

    /// The dialog in front is a review not yet opened: it opens in the
    /// viewer, unless the viewer shows something else or a password is
    /// asked for.
    pub(super) fn review_to_viewer(&mut self) {
        self.drop_stale_viewer();
        if self.viewer.is_some() || !self.passwords.is_empty() {
            return;
        }
        if self
            .dialogs
            .front_mut()
            .is_some_and(Dialog::opens_in_viewer)
        {
            self.open_whole();
        }
    }

    /// The review in front is approved: its password is asked for, with
    /// `warning` above the field when it is asked again.
    pub(super) fn review_yes(&mut self, warning: Option<String>) {
        let Some(dialog) = self.dialogs.front() else {
            return;
        };
        let (DialogId::Request(id), Asks::Review { request, shown, .. }) =
            (dialog.id.clone(), &dialog.asks)
        else {
            return;
        };
        let request = request.clone();
        let mut lines = shown.password_lines.clone();
        if let Some(why) = self.approvals_refused_here() {
            self.review_not_signed(&id, &why);
            return;
        }
        let Some(state) = self.approvals_state() else {
            return;
        };
        let set_up = state == ApprovalsState::NotSetUp;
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
        if let Some(dialog) = self.dialogs.front_mut() {
            dialog.signing(true);
        }
        self.ask_password_for_review(id.clone(), ask, move |app, password| match password {
            Some(password) => app.review_call(Call::Sign {
                id,
                request,
                password,
                set_up,
            }),
            None => app.review_back(&id),
        });
    }

    /// `Esc` at the password of the review `id`: back to the review, not a
    /// rejection.
    fn review_back(&mut self, id: &RequestId) {
        if let Some(dialog) = self.review_dialog(id) {
            dialog.signing(false);
        }
    }

    /// The review dialog of the request `id`, if it is still open.
    fn review_dialog(&mut self, id: &RequestId) -> Option<&mut Dialog> {
        self.dialogs
            .iter_mut()
            .find(|dialog| dialog.is_for(id) && matches!(dialog.asks, Asks::Review { .. }))
    }

    /// The review `id` leaves the queue, answered with `response`: unless
    /// it was withdrawn already.
    fn review_answered(&mut self, id: &RequestId, response: ServerResponse) {
        let Some(at) = self.dialogs.iter().position(|dialog| dialog.is_for(id)) else {
            return;
        };
        if let Some(dialog) = self.dialogs.remove(at) {
            self.dialog_gone(&dialog.id);
        }
        self.link.respond(id.clone(), response);
        self.review_to_viewer();
    }

    /// The yes to the review `id` was not signed, for `why`: said, and
    /// answered as a failure, which is not the person's no. Unless the
    /// person answered it already (a rejection pressed while it was
    /// signed), which stays their answer.
    fn review_not_signed(&mut self, id: &RequestId, why: &str) {
        if self.dialogs.iter().any(|dialog| dialog.is_for(id)) {
            self.say(&format!("Your yes was not signed: {why}"));
        }
        self.review_answered(id, failure(why));
    }

    /// Makes `call` on a thread of its own, which answers through the
    /// channel and wakes the loop. A signing for a review no longer open
    /// is not made, its password dropped.
    fn review_call(&mut self, call: Call) {
        if let Call::Sign { id, .. } = &call
            && self.review_dialog(id).is_none()
        {
            return;
        }
        let Some(here) = self.reviews.as_mut() else {
            return;
        };
        let reviews = Arc::clone(&here.reviews);
        let sender = here.sender.clone();
        let waker = self.waker.clone();
        here.owed += 1;
        // What is answered when no thread can be made for the call: a show
        // is rejected, saying why; a layout or a signing has failed.
        let unmade = failed(&call, String::new());
        let make = std::thread::Builder::new().name("cineris-review".to_owned());
        let run = move || {
            let answer = guarded(reviews.as_ref(), call);
            if sender.send(answer).is_ok()
                && let Some(waker) = waker
            {
                waker.wake();
            }
        };
        #[cfg(test)]
        let made = if here.no_thread {
            Err(std::io::Error::other("the test makes none"))
        } else {
            make.spawn(run)
        };
        #[cfg(not(test))]
        let made = make.spawn(run);
        if let Err(error) = made {
            self.review_answer(unmade.because(format!("no thread could be made for it ({error})")));
        }
    }

    /// What the calls answered, taken: when the loop is woken. Whether one
    /// came.
    pub(super) fn review_answers(&mut self) -> bool {
        let mut any = false;
        while let Some(answer) = self
            .reviews
            .as_ref()
            .and_then(|here| here.answers.try_recv().ok())
        {
            self.review_answer(answer);
            any = true;
        }
        any
    }

    /// Waits at most `limit` for each answer a call owes: for tests, which
    /// have no loop to wake. Whether every call has answered.
    #[cfg(any(test, feature = "test-kit"))]
    pub fn wait_for_reviews(&mut self, limit: std::time::Duration) -> bool {
        loop {
            let Some(here) = self.reviews.as_ref() else {
                return true;
            };
            if here.owed == 0 {
                return true;
            }
            let Ok(answer) = here.answers.recv_timeout(limit) else {
                return false;
            };
            self.review_answer(answer);
        }
    }

    fn review_answer(&mut self, answer: Answer) {
        let Some(here) = self.reviews.as_mut() else {
            return;
        };
        here.owed = here.owed.saturating_sub(1);
        match answer {
            Answer::Shown {
                id,
                request,
                result,
            } => {
                let Some(at) = here.showing.iter().position(|showing| *showing == id) else {
                    return;
                };
                here.showing.remove(at);
                match result {
                    Ok((shown, made)) => {
                        let cannot_sign = self.approvals.is_none().then(|| CANNOT_SIGN.to_owned());
                        // Rows made with a look since changed are not kept:
                        // the first frame asks for them again.
                        let rows = (made.looks == self.looks).then_some((made.width, made.rows));
                        self.show_dialog(Dialog::review(
                            id,
                            request,
                            Arc::new(shown),
                            rows,
                            cannot_sign,
                        ));
                        self.review_to_viewer();
                    }
                    Err(why) => {
                        self.say(&format!(
                            "The extension `{}` could not be shown for review, so it was not \
                             approved: {why}",
                            cineris_base::in_code(&request.name)
                        ));
                        self.link.respond(id, failure(&why));
                    }
                }
            }
            Answer::Rows {
                id,
                result: Ok(made),
            } => {
                let looks = self.looks;
                if let Some(dialog) = self.review_dialog(&id) {
                    dialog.rows_came(made.width, (made.looks == looks).then_some(made.rows));
                }
            }
            // A review that cannot be laid out cannot be read whole: it
            // ends as the program's failure, never the person's no.
            Answer::Rows {
                id,
                result: Err(why),
            } => {
                let Some(name) = self
                    .review_dialog(&id)
                    .and_then(|dialog| match &dialog.asks {
                        Asks::Review { request, .. } => Some(request.name.clone()),
                        _ => None,
                    })
                else {
                    return;
                };
                self.say(&format!(
                    "The extension `{}` could not be laid out for review, so it was not \
                     approved: {why}",
                    cineris_base::in_code(&name)
                ));
                self.review_answered(&id, failure(&why));
            }
            Answer::Signed {
                id,
                result: Ok(signature),
            } => self.review_answered(
                &id,
                ServerResponse::ExtensionReview(ExtensionReviewResponse {
                    approved: true,
                    signature: Some(signature),
                    note: None,
                    failed: None,
                }),
            ),
            Answer::Signed {
                id,
                result: Err(Refused::NotThePassword(said)),
            } => {
                if self.review_dialog(&id).is_some() {
                    self.review_yes(Some(said));
                }
            }
            Answer::Signed {
                id,
                result: Err(Refused::Failed(said)),
            } => self.review_not_signed(&id, &said),
        }
    }
}

/// [`run`], and a failure for its answer when the call panics.
fn guarded(reviews: &dyn Reviews, call: Call) -> Answer {
    let fallback = failed(
        &call,
        "it failed inside the program; the log says how".to_owned(),
    );
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(reviews, call)))
        .unwrap_or(fallback)
}

/// What `call` answers when it could not be made, for `why`: a show
/// refused, a layout or a signing failed.
fn failed(call: &Call, why: String) -> Answer {
    match call {
        Call::Show { id, request, .. } => Answer::Shown {
            id: id.clone(),
            request: request.clone(),
            result: Err(why),
        },
        Call::Rows { id, .. } => Answer::Rows {
            id: id.clone(),
            result: Err(why),
        },
        Call::Sign { id, .. } => Answer::Signed {
            id: id.clone(),
            result: Err(Refused::Failed(why)),
        },
    }
}

impl Answer {
    /// A failure's answer, saying `why` it failed.
    fn because(self, why: String) -> Self {
        match self {
            Self::Shown { id, request, .. } => Self::Shown {
                id,
                request,
                result: Err(why),
            },
            Self::Rows { id, .. } => Self::Rows {
                id,
                result: Err(why),
            },
            Self::Signed { id, .. } => Self::Signed {
                id,
                result: Err(Refused::Failed(why)),
            },
        }
    }
}

/// Makes `call` with `reviews`, on the call's own thread: the password is
/// dropped, wiped, when it returns.
fn run(reviews: &dyn Reviews, call: Call) -> Answer {
    match call {
        Call::Show { id, request, at } => {
            let result = reviews.shown(&request).map(|shown| {
                let made = lay_out(&shown, &at);
                (shown, made)
            });
            Answer::Shown {
                id,
                request,
                result,
            }
        }
        Call::Rows { id, shown, at } => Answer::Rows {
            id,
            result: Ok(lay_out(&shown, &at)),
        },
        Call::Sign {
            id,
            request,
            password,
            set_up,
        } => Answer::Signed {
            id,
            result: reviews.sign(&password, &request, set_up),
        },
    }
}

/// `shown`'s sections' rows, made for what `at` says.
fn lay_out(shown: &ShownReview, at: &For) -> Made {
    Made {
        width: at.width,
        looks: at.looks,
        rows: dialog::review_sections(shown, at.width, &at.look),
    }
}

#[cfg(test)]
mod tests;
