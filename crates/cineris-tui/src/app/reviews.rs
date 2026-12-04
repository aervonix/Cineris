//! The review of a self-written extension in the application (step 29):
//! what the program gives the application so that it can show a proposal
//! the model made, in the program's own words, and sign the person's yes.
//!
//! This crate sees neither the core nor the policy, so the program gives a
//! [`Reviews`], as it gives an [`Approvals`](super::Approvals): the words,
//! the flags, the hash and the diff are worked out there, from the
//! request's files alone, and the signature is made there, from the
//! password the application's dialog read.
//!
//! - **What the dialog draws is [`ShownReview`] and nothing else:** the
//!   request's own words (its summary, its registration's descriptions
//!   as it words them) are never drawn as they are.
//! - **None of it runs on the interface's thread.** Each call is made on a
//!   thread of its own, which wakes the loop when it answers: a diff of a
//!   proposal at its cap, and the key a password makes, are not a frame's
//!   work.
//! - **The password goes to [`Reviews::sign`] and nowhere else,** as it
//!   goes to the [`Approvals`](super::Approvals) calls.

use cineris_base::Password;
use cineris_protocol::methods::ExtensionReviewRequest;

use super::approvals::Refused;

/// What the review dialog shows of a proposal, worked out by the program
/// from the request's files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShownReview {
    /// The extension's name, as code is shown.
    pub name: String,
    /// Whether it is a change to a version the person's pins approve, not
    /// a new extension.
    pub change: bool,
    /// What a yes replaces at the destination, and where it is written, as
    /// one sentence.
    pub replaces: String,
    /// The broad capabilities, one sentence each: first in the dialog, and
    /// repeated above the password.
    pub flags: Vec<String>,
    /// The rest of the review, in the order it is read: the manifest in
    /// words, what it registered, its text in the system prompt, its tests,
    /// for a change each file's diff, then every file whole.
    pub sections: Vec<ShownSection>,
    /// What the password row says above the password: what is approved,
    /// and the flags again.
    pub password_lines: Vec<String>,
}

/// One section of a [`ShownReview`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShownSection {
    /// Its heading.
    pub title: String,
    /// How its lines are drawn.
    pub kind: ShownKind,
    /// Its lines, each one row of text: every character that would act
    /// unseen on a terminal is written as its escape already.
    pub lines: Vec<String>,
    /// For a file or a diff, how many such characters its lines write as
    /// escapes: a file with any is flagged with the count, since they can
    /// make code read as something it is not.
    pub unseen: usize,
}

/// How a [`ShownSection`]'s lines are drawn.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ShownKind {
    /// Sentences, wrapped to the width.
    #[default]
    Words,
    /// A file's lines, as they are, never wrapped into another line's
    /// place.
    File,
    /// A unified diff's lines: each begins with `+`, `-` or a space, or
    /// `@@` for a hunk's head.
    Diff,
}

/// What the program gives the application to review a self-written
/// extension. Every call runs on a thread of its own.
pub trait Reviews: Send + Sync {
    /// What the dialog shows of `request`, worked out from its files.
    ///
    /// # Errors
    ///
    /// Why it cannot be shown, said to the person, and the review answered
    /// with a rejection: its files do not hash to its hash, its proposal
    /// does not pin exactly that hash and registration, or it does not
    /// read.
    fn shown(&self, request: &ExtensionReviewRequest) -> Result<ShownReview, String>;

    /// Signs the yes to `request` with the key `password` makes, setting
    /// the key up first when `set_up` says none is: over the proposal the
    /// request carries, or, when it carries none (put while the approvals
    /// were locked), over the one the core makes once the key has opened
    /// them, refused when that does not pin exactly the files shown. The
    /// signature, as 128 lowercase hexadecimal digits.
    ///
    /// # Errors
    ///
    /// [`Refused::NotThePassword`] when it is not the person's password,
    /// which asks again; [`Refused::Failed`] otherwise.
    fn sign(
        &self,
        password: &Password,
        request: &ExtensionReviewRequest,
        set_up: bool,
    ) -> Result<String, Refused>;
}
