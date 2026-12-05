//! The user's own configuration, pinned whole (the signed approvals' third
//! pull request; `docs/steps/signed-approvals/parts/user-config-pin.md`,
//! "The store and its signature").
//!
//! The user's own configuration file grants with no approval, and the
//! model's code can write it. What of it may widen what runs without asking
//! is pinned here, signed by the person, and the file is judged against the
//! pin: a widening past it waits for the person's yes. This module is the
//! store alone. What is pinned, and its canonical text, are
//! `cineris-config`'s (`UserPin::canonical`); here the content is opaque
//! text, stored, signed and given back as it was given.
//!
//! # The stored file
//!
//! `user-config.toml` in the state directory, beside `pins.toml`
//! (`StateDir::user_config_file` of `cineris-config`):
//!
//! ```toml
//! version = 1
//! revision = 3
//! content = "…"         # the pinned content's canonical text
//! signature = "…"       # 128 hexadecimal digits
//! ```
//!
//! - **Signed whole** ([`Unit::UserConfig`]): over the revision, then the
//!   content as it is. A signature over another unit's statement, by the
//!   same key, is never taken for this one.
//! - **It counts only when it checks** with the session's key
//!   ([`UserConfigStore::verified`]). Anything else is no pin, and says
//!   why ([`NoPin`]): no file, no key to check with, unsigned, signed by
//!   another key or changed since, a newer version, or a file that cannot
//!   be read in full. Nothing is read in part.
//! - **It is read again at every look.** The store keeps nothing of the
//!   file between calls, so a file changed mid-session is what the next look
//!   sees.
//! - **A change is the person's:** proposed from the verified pin at the
//!   next revision ([`UserConfigStore::propose`]), signed at their yes, and
//!   committed ([`UserConfigStore::commit`]) only when the signature checks
//!   over exactly the proposal and the file is still the one the proposal
//!   was made from: otherwise nothing is written.
//! - **Written owner-only, atomically, on every write,** under a lock held
//!   from the read to the write (`user-config.toml.lock`,
//!   `crate::store_lock`), and never through a link at its name.
//! - **It is read strictly.** A key this build does not know, a value of
//!   the wrong type, or a `version` other than 1 refuses the whole file.
//! - **A file that is not the person's never stops a yes.** One that does
//!   not verify, or is not understood, is overwritten by the person's next
//!   yes, at a fresh revision where its own is the last a file may hold or
//!   it does not read ([`UserConfigStore::propose`]). Only a file that
//!   cannot be opened (its permissions, a link or a device at its name)
//!   refuses, and the error names it.
//!
//! **What this leaves open:** an older signed file put back verifies, and
//! with a configuration file that matches it brings back what was approved
//! then. Both files are the user's, so the model's code can write both. It
//! is the rollback every store leaves (`docs/security.md`, section 3).
//!
//! [`Unit::UserConfig`]: crate::signed::Unit::UserConfig

#![allow(
    clippy::disallowed_methods,
    reason = "blocking file calls; the store is used at start-up and on the blocking pool"
)]

use std::io;
use std::path::{Path, PathBuf};

use cineris_base::{
    AtomicWriteError, AtomicWriteOptions, ContentHash, OpenError, SharedClock, write_atomic,
};
use cineris_protocol::methods::ApprovalProposal;
use serde::{Deserialize, Serialize};

use crate::signed::{Signature, Statement, Verifier, user_config_statement};
use crate::store_lock;

/// The version of the file's form this build writes and reads.
const VERSION: u32 = 1;

/// The largest file read. A user's configuration is a few kilobytes.
const MAX_BYTES: u64 = 4 * 1024 * 1024;

/// The largest revision a file may be written with: the largest integer
/// TOML holds, so that what is written is read back.
const MAX_REVISION: u64 = i64::MAX.unsigned_abs();

/// Why the store could not be read or written.
#[derive(Debug, thiserror::Error)]
pub enum UserConfigError {
    /// The file could not be read.
    #[error("the approval of your configuration in `{path}` could not be read: {source}")]
    Read {
        /// The file.
        path: String,
        /// Why.
        source: io::Error,
    },
    /// The file is not one this build understands in full. It pins
    /// nothing, and is left as it is.
    #[error(
        "the approval of your configuration in `{path}` is not understood: {problem}. The file \
         was left as it is"
    )]
    NotUnderstood {
        /// The file.
        path: String,
        /// What is wrong with it.
        problem: String,
    },
    /// The file changed between the question and the answer: nothing was
    /// written, and the person is asked again.
    #[error(
        "the approval of your configuration in `{path}` changed while you were asked, so nothing \
         was written"
    )]
    Moved {
        /// The file.
        path: String,
    },
    /// The signature given is not the session's key's over what would be
    /// written: nothing was written.
    #[error(
        "the approval of your configuration in `{path}` is not signed by your key over what it \
         would hold, so nothing was written"
    )]
    NotSigned {
        /// The file.
        path: String,
    },
    /// The revision is at the largest a file may hold: nothing was written.
    #[error(
        "the approval of your configuration in `{path}` cannot be written again: its revision is \
         the last a file may hold. Nothing was written"
    )]
    Full {
        /// The file.
        path: String,
    },
    /// The file could not be written.
    #[error(transparent)]
    Write(#[from] AtomicWriteError),
}

/// Why there is no pin: the file is judged against the built-in defaults
/// (the design note, "The narrower of the file and the pin"). Each says why
/// in words that follow a colon.
#[derive(Debug, thiserror::Error)]
pub enum NoPin {
    /// No store: nothing of the configuration was ever approved.
    #[error("nothing of your configuration has been approved yet")]
    Missing,
    /// No key to check with: the person's approvals are not open.
    #[error("your approvals are not open")]
    NoKey,
    /// The store carries no signature.
    #[error("the approval of your configuration is not signed")]
    Unsigned,
    /// Signed by another key, over another unit, or changed since it was
    /// signed: written by something other than the person's Cineris.
    #[error(
        "the approval of your configuration is not signed by your key: changed by something \
         other than Cineris"
    )]
    NotTheirs,
    /// The store cannot be read in full: unreadable, cut short, or a newer
    /// version.
    #[error("{0}")]
    NotRead(UserConfigError),
}

/// What the person approved of their configuration, as signed by the
/// session's key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovedConfig {
    revision: u64,
    content: String,
}

impl ApprovedConfig {
    /// The revision of the signed pin: 1 for the first.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The pinned content, in the canonical text it was signed in.
    #[must_use]
    pub fn content(&self) -> &str {
        &self.content
    }
}

/// What the store holds, read with no key: to show what was approved. It
/// approves nothing, signature or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UncheckedConfig {
    /// The revision the file says.
    pub revision: u64,
    /// The content the file holds.
    pub content: String,
    /// Whether it carries a signature, checked by nobody.
    pub signed: bool,
}

/// A change to the pin, worked out before the person is asked: the
/// content and revision the file would hold, and the statement the person
/// signs for it.
#[derive(Debug, Clone)]
pub struct UserConfigProposal {
    /// The hash of the file's bytes when the proposal was made, `None` for
    /// no file: committed only while it is still that.
    base: Option<ContentHash>,
    revision: u64,
    content: String,
    statement: Statement,
}

impl UserConfigProposal {
    /// The statement the person signs.
    #[must_use]
    pub fn statement(&self) -> &Statement {
        &self.statement
    }

    /// The revision a yes writes.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The content a yes pins.
    #[must_use]
    pub fn content(&self) -> &str {
        &self.content
    }

    /// What the person signs, as the protocol carries it to a front end:
    /// [`crate::signed::statement_of`] makes this proposal's statement from
    /// it.
    #[must_use]
    pub fn view(&self) -> ApprovalProposal {
        ApprovalProposal::UserConfig {
            revision: self.revision,
            content: self.content.clone(),
        }
    }
}

/// The file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u32,
    revision: u64,
    content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    signature: Option<Signature>,
}

impl File {
    fn statement(&self) -> Statement {
        user_config_statement(self.revision, &self.content)
    }
}

/// The store of the user's configuration's pin. It keeps nothing of the
/// file: every call reads it again.
#[derive(Debug, Clone)]
pub struct UserConfigStore {
    file: PathBuf,
    clock: SharedClock,
}

impl UserConfigStore {
    /// The store at `file`: `StateDir::user_config_file` of
    /// `cineris-config`.
    #[must_use]
    pub fn new(file: impl Into<PathBuf>, clock: SharedClock) -> Self {
        Self {
            file: file.into(),
            clock,
        }
    }

    /// The file.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.file
    }

    /// What the file holds, read with no key, to show what was approved.
    /// `None` for no file. Approves nothing.
    ///
    /// # Errors
    ///
    /// When the file cannot be read or is not understood in full.
    pub fn unchecked(&self) -> Result<Option<UncheckedConfig>, UserConfigError> {
        let (file, _) = self.read()?;
        Ok(file.map(|file| UncheckedConfig {
            revision: file.revision,
            content: file.content,
            signed: file.signature.is_some(),
        }))
    }

    /// The pin, as it stands with `verifier`, the session's key, read now:
    /// the revision and the content only when the signature is the key's
    /// over exactly them. Anything else is no pin, with why: fail closed.
    ///
    /// # Errors
    ///
    /// [`NoPin`], for every way the file is not a pin of the person's.
    pub fn verified(&self, verifier: Option<&Verifier>) -> Result<ApprovedConfig, NoPin> {
        let (file, _) = self.read().map_err(NoPin::NotRead)?;
        Self::check(file, verifier)
    }

    fn check(file: Option<File>, verifier: Option<&Verifier>) -> Result<ApprovedConfig, NoPin> {
        let file = file.ok_or(NoPin::Missing)?;
        let signature = file.signature.as_ref().ok_or(NoPin::Unsigned)?;
        let verifier = verifier.ok_or(NoPin::NoKey)?;
        if !verifier.verify(&file.statement(), signature) {
            return Err(NoPin::NotTheirs);
        }
        Ok(ApprovedConfig {
            revision: file.revision,
            content: file.content,
        })
    }

    /// Works out pinning `content` against the pin as it stands with
    /// `verifier`, the key the person's password just made: the next
    /// revision, and the statement the person signs. `None` when the
    /// verified pin is `content` already, so that nobody is asked.
    ///
    /// **A file that is not the person's pin is overwritten by the yes:**
    /// one that does not verify (unsigned, another key's, changed since) or
    /// is not understood (a version this build does not read, cut short,
    /// not TOML, too large). Over one that reads, the revision is the file's
    /// plus one, so that a yes is never the bytes of an earlier one; where
    /// that is past the last a file may hold, or the file does not read, it
    /// is a fresh one, 1. Such a file is not the person's, so a forged one
    /// never stops every approval.
    ///
    /// # Errors
    ///
    /// When the file cannot be opened or read (its permissions, a link or
    /// a device at its name), or the person's own pin is at the last
    /// revision a file may hold.
    pub fn propose(
        &self,
        content: &str,
        verifier: &Verifier,
    ) -> Result<Option<UserConfigProposal>, UserConfigError> {
        let full = || UserConfigError::Full {
            path: self.file.display().to_string(),
        };
        let next = |revision: u64| {
            revision
                .checked_add(1)
                .filter(|revision| *revision <= MAX_REVISION)
        };
        let (revision, base) = match self.read_raw()? {
            None => (1, None),
            // Not understood: not the person's, so a fresh revision.
            Some((Err(_), base)) => (1, Some(base)),
            Some((Ok(file), base)) => match Self::check(Some(file.clone()), Some(verifier)) {
                Ok(approved) if approved.content == content => return Ok(None),
                Ok(approved) => (next(approved.revision).ok_or_else(full)?, Some(base)),
                Err(_) => (next(file.revision).unwrap_or(1), Some(base)),
            },
        };
        Ok(Some(UserConfigProposal {
            base,
            revision,
            content: content.to_owned(),
            statement: user_config_statement(revision, content),
        }))
    }

    /// Writes what `proposal` worked out, signed with `signature`, when the
    /// signature is `verifier`'s over exactly that and the file is still
    /// what it was when the proposal was made. Gives the pin after.
    ///
    /// # Errors
    ///
    /// [`UserConfigError::NotSigned`] when the signature is not
    /// `verifier`'s over the proposal; [`UserConfigError::Moved`] when the
    /// file changed since (ask again); otherwise when the file cannot be
    /// opened or read, or cannot be written. Nothing is written in any of
    /// these. A file not understood that is still what it was is
    /// overwritten ([`propose`](Self::propose)).
    pub fn commit(
        &self,
        proposal: &UserConfigProposal,
        signature: &Signature,
        verifier: &Verifier,
    ) -> Result<ApprovedConfig, UserConfigError> {
        if !verifier.verify(&proposal.statement, signature) {
            return Err(UserConfigError::NotSigned {
                path: self.file.display().to_string(),
            });
        }
        let _lock = store_lock::hold(&self.file).map_err(|source| AtomicWriteError::Io {
            path: self.file.display().to_string(),
            step: "lock",
            source,
        })?;
        let base = self.read_raw()?.map(|(_, base)| base);
        if base != proposal.base {
            return Err(UserConfigError::Moved {
                path: self.file.display().to_string(),
            });
        }
        let next = File {
            version: VERSION,
            revision: proposal.revision,
            content: proposal.content.clone(),
            signature: Some(*signature),
        };
        self.write(&next)?;
        Ok(ApprovedConfig {
            revision: next.revision,
            content: next.content,
        })
    }

    /// Takes the signature off, at a reset of the person's approvals, as
    /// the other stores' are: the revision and the content stay, so that
    /// the next question says what was approved, and nothing counts as a
    /// pin until the person signs again. Gives whether a signature was
    /// taken off. Deletes nothing.
    ///
    /// # Errors
    ///
    /// When the file cannot be read, is not understood, or cannot be
    /// written.
    pub fn strip_signature(&self) -> Result<bool, UserConfigError> {
        let _lock = store_lock::hold(&self.file).map_err(|source| AtomicWriteError::Io {
            path: self.file.display().to_string(),
            step: "lock",
            source,
        })?;
        let (file, _) = self.read()?;
        let Some(mut file) = file.filter(|file| file.signature.is_some()) else {
            return Ok(false);
        };
        file.signature = None;
        self.write(&file)?;
        Ok(true)
    }

    fn not_understood(&self, problem: String) -> UserConfigError {
        UserConfigError::NotUnderstood {
            path: self.file.display().to_string(),
            problem,
        }
    }

    /// The file, `None` for none, and the hash of its bytes: what a
    /// proposal is committed against.
    fn read(&self) -> Result<(Option<File>, Option<ContentHash>), UserConfigError> {
        match self.read_raw()? {
            None => Ok((None, None)),
            Some((file, base)) => Ok((Some(file?), Some(base))),
        }
    }

    /// What is at the file's name: `None` for nothing; otherwise the file
    /// as read, or why it is not understood, and the hash of its bytes (of
    /// no more than the cap and one byte), so that a file not understood can
    /// still be committed over while it stays what it was. The error is one
    /// that read nothing: the file could not be opened or read.
    #[expect(
        clippy::type_complexity,
        reason = "one private reader's result, named where it is matched"
    )]
    fn read_raw(
        &self,
    ) -> Result<Option<(Result<File, UserConfigError>, ContentHash)>, UserConfigError> {
        let read_error = |source| UserConfigError::Read {
            path: self.file.display().to_string(),
            source,
        };
        // Opened as the pin store is: a link at its name is not followed, a
        // FIFO or a device there is refused without being waited on, and no
        // more than the cap is read whatever its size is said to be.
        let (opened, found) = match cineris_base::open_regular(&self.file) {
            Ok(opened) => opened,
            Err(OpenError::NotFound) => return Ok(None),
            Err(OpenError::Io(error)) => return Err(read_error(error)),
            Err(other) => return Err(read_error(io::Error::other(other.to_string()))),
        };
        let size = found.len();
        let mut bytes = Vec::new();
        io::Read::read_to_end(&mut io::Read::take(opened, MAX_BYTES + 1), &mut bytes)
            .map_err(read_error)?;
        let base = ContentHash::of(&bytes);
        Ok(Some((self.parse(size, &bytes), base)))
    }

    /// The file from its bytes, `size` the length it was said to have.
    fn parse(&self, size: u64, bytes: &[u8]) -> Result<File, UserConfigError> {
        if size > MAX_BYTES || bytes.len() as u64 > MAX_BYTES {
            return Err(self.not_understood(format!(
                "it is {} bytes, more than an approval of a configuration could be",
                size.max(bytes.len() as u64)
            )));
        }
        let text = std::str::from_utf8(bytes)
            .map_err(|_| self.not_understood("it is not UTF-8 text".to_owned()))?;
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let file: File = toml::from_str(text)
            .map_err(|error| self.not_understood(error.message().to_owned()))?;
        if file.version != VERSION {
            return Err(self.not_understood(format!(
                "its version is {}, and this version of Cineris reads version {VERSION}",
                file.version
            )));
        }
        Ok(file)
    }

    fn write(&self, file: &File) -> Result<(), UserConfigError> {
        // The directory was made when the lock was taken.
        let text = toml::to_string(file).map_err(|error| {
            self.not_understood(format!("it could not be written out: {error}"))
        })?;
        // A link at the store's name is not written through: the write is
        // refused, and what the link names is left as it is.
        let options = AtomicWriteOptions {
            owner_only: true,
            follow_links: false,
            ..AtomicWriteOptions::default()
        };
        write_atomic(&self.file, text.as_bytes(), &options, &*self.clock)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
