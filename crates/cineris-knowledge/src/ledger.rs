//! What the person accepted, signed (the signed approvals' second pull
//! request; `docs/architecture/14-adaptation.md`, "Accepted, signed").
//!
//! An accepted command runs without asking once the project is trusted, and
//! is run as a check at every turn's end. Where nothing confines the model's
//! commands, it can write the private store, so the `accepted` field and the
//! `status` of an entry are no one's word. From the private store's version
//! 2 an entry counts as accepted only when a **ledger** in the same file,
//! signed whole with the person's key, names it at its content hash:
//!
//! | The ledger holds | Of |
//! |---|---|
//! | The project's key and a revision | The unit as a whole |
//! | Each accepted command entry of the private store, by its id and content hash | What runs unasked of the person's own |
//! | Each accepted command entry of the shared file, by its content hash | What runs unasked of the repository's |
//!
//! Nothing else of an entry is signed: its status, its expiry, when it was
//! confirmed, what it is seen to take. The observer keeps those, and writes
//! the ledger back as it read it, never adding to it.
//!
//! # Withdrawals
//!
//! Taking an acceptance away needs no password: a disable, a delete, a lapse
//! and the observer's revive put the entry on an unsigned **withdrawal**
//! list in the same file, which narrows at once ([`Withdrawal`]). The next
//! signed write folds them out of the ledger. A withdrawal deleted by
//! another program brings the acceptance back until that write: the
//! person's next password signs the fold (call A of the second pull
//! request).
//!
//! # Only the core judges
//!
//! This crate cannot check a signature: the key is the policy's, which it
//! does not see (`docs/architecture/01-workspace.md`). The core checks the
//! ledger with the person's key, at the project's key it computes itself,
//! through [`Snapshot::judge`](crate::Snapshot::judge), and hands what it
//! found in as an [`Accepted`]. Every grant asks for one
//! ([`Snapshot::runs_unasked`](crate::Snapshot::runs_unasked)), and one made
//! without a check grants nothing.

use std::collections::BTreeSet;

use cineris_base::ContentHash;
use cineris_protocol::ids::{EntryId, ProjectKey};
use cineris_protocol::methods::{ApprovalProposal, ProposedDecision, ProposedEntry};

/// The ledger as the file holds it: signed, or not, by whoever wrote it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ledger {
    /// The project's key, as the file names it. Never what a signature is
    /// checked against: the session computes its own.
    pub key: String,
    /// The number of signed writes of the ledger. It only grows, an
    /// unsigned one included, so that a signature after a reset is over a
    /// revision none before it had.
    pub revision: u64,
    /// The accepted entries of the private store: their id and content
    /// hash, in the order of id.
    pub accepted: Vec<(EntryId, ContentHash)>,
    /// The accepted entries of the shared file: their content hash, in
    /// order.
    pub decisions: Vec<ContentHash>,
    /// The signature over it, as 128 lowercase hexadecimal digits. `None`
    /// when the acceptance was taken off (a reset) and only the revision is
    /// kept.
    pub signature: Option<String>,
}

impl Ledger {
    /// What the ledger signs, at the key `key`: the protocol's form, from
    /// which `cineris_policy::signed::statement_of` makes the bytes.
    #[must_use]
    pub fn view(&self, key: &ProjectKey) -> ApprovalProposal {
        view_of(key, self.revision, &self.accepted, &self.decisions)
    }

    /// Whether it carries a signature, whoever's.
    #[must_use]
    pub fn is_signed(&self) -> bool {
        self.signature.is_some()
    }
}

/// The protocol's form of a ledger.
pub(crate) fn view_of(
    key: &ProjectKey,
    revision: u64,
    accepted: &[(EntryId, ContentHash)],
    decisions: &[ContentHash],
) -> ApprovalProposal {
    ApprovalProposal::Knowledge {
        key: key.clone(),
        revision,
        accepted: accepted
            .iter()
            .map(|(id, hash)| ProposedEntry {
                id: id.clone(),
                hash: hash.to_hex(),
            })
            .collect(),
        decisions: decisions
            .iter()
            .map(|hash| ProposedDecision {
                hash: hash.to_hex(),
            })
            .collect(),
    }
}

/// An acceptance taken away, unsigned: the entry no longer counts, whatever
/// the ledger says, until the next signed write folds it out.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Withdrawal {
    /// An entry of the private store, by its id and the hash it had.
    Private {
        /// The entry.
        id: EntryId,
        /// Its content hash when it was withdrawn.
        hash: ContentHash,
    },
    /// An entry of the shared file, by its content hash.
    Shared {
        /// Its content hash.
        hash: ContentHash,
    },
}

/// What the person's key found the ledger to accept, less the withdrawals:
/// the input of every grant. Made only by
/// [`Snapshot::judge`](crate::Snapshot::judge), with the core's check of the
/// signature, or [`Accepted::nothing`]. It is of one reading of the files:
/// handed to a snapshot of another ledger or other withdrawals, it grants
/// nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Accepted {
    /// The ledger and withdrawals it was judged from.
    of: Option<(Option<Ledger>, Vec<Withdrawal>)>,
    /// Whether a key checked it and the signature held.
    signed: bool,
    /// Whether the key checked it, and it was dropped as put back from
    /// before a later signed write ([`Accepted::at_floor`]).
    put_back: bool,
    revision: u64,
    private: BTreeSet<(EntryId, ContentHash)>,
    shared: BTreeSet<ContentHash>,
}

impl Accepted {
    /// Nothing accepted: no key to check with, or nothing that checked.
    #[must_use]
    pub fn nothing() -> Self {
        Self {
            of: None,
            signed: false,
            put_back: false,
            revision: 0,
            private: BTreeSet::new(),
            shared: BTreeSet::new(),
        }
    }

    /// From a ledger the core's check found to be the person's, less the
    /// withdrawals.
    pub(crate) fn verified(ledger: &Ledger, withdrawals: &[Withdrawal]) -> Self {
        let mut private: BTreeSet<(EntryId, ContentHash)> =
            ledger.accepted.iter().cloned().collect();
        let mut shared: BTreeSet<ContentHash> = ledger.decisions.iter().copied().collect();
        for withdrawal in withdrawals {
            match withdrawal {
                Withdrawal::Private { id, hash } => {
                    private.remove(&(id.clone(), *hash));
                }
                Withdrawal::Shared { hash } => {
                    shared.remove(hash);
                }
            }
        }
        Self {
            of: Some((Some(ledger.clone()), withdrawals.to_vec())),
            signed: true,
            put_back: false,
            revision: ledger.revision,
            private,
            shared,
        }
    }

    /// Nothing accepted, of the reading `ledger` and `withdrawals`: a ledger
    /// that is missing or did not check.
    pub(crate) fn none_of(ledger: Option<&Ledger>, withdrawals: &[Withdrawal]) -> Self {
        Self {
            of: Some((ledger.cloned(), withdrawals.to_vec())),
            ..Self::nothing()
        }
    }

    /// Whether this is of the reading `ledger` and `withdrawals`.
    pub(crate) fn is_of(&self, ledger: Option<&Ledger>, withdrawals: &[Withdrawal]) -> bool {
        self.of.as_ref().is_some_and(|(of, of_withdrawals)| {
            of.as_ref() == ledger && of_withdrawals == withdrawals
        })
    }

    /// Whether a key checked the ledger and its signature held.
    #[must_use]
    pub fn is_signed(&self) -> bool {
        self.signed
    }

    /// This, unless the ledger that checked is below `floor`, the highest
    /// revision of the project's ledger found signed in this process: then
    /// nothing, of the same reading, and [`is_put_back`](Self::is_put_back).
    ///
    /// **The one rule of the read and of every signed write** (the review
    /// of the second pull request's first part): a ledger put back from
    /// before a later signed write grants nothing, is carried into no
    /// ledger a change signs, and a fold at the password builds nothing on
    /// it, so that the password never signs again what was taken away.
    #[must_use]
    pub fn at_floor(self, floor: u64) -> Self {
        if self.signed && self.revision < floor {
            return Self {
                of: self.of,
                put_back: true,
                ..Self::nothing()
            };
        }
        self
    }

    /// Whether the ledger checked and was dropped as one put back from
    /// before a later signed write in this process ([`Self::at_floor`]).
    #[must_use]
    pub fn is_put_back(&self) -> bool {
        self.put_back
    }

    /// The revision of the ledger that checked: 0 for none.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether the private entry `id` is accepted at `hash`.
    #[must_use]
    pub fn names(&self, id: &EntryId, hash: &ContentHash) -> bool {
        self.private.contains(&(id.clone(), *hash))
    }

    /// Whether the shared entry with `hash` is accepted.
    #[must_use]
    pub fn names_shared(&self, hash: &ContentHash) -> bool {
        self.shared.contains(hash)
    }

    /// The private entries, by id and hash.
    pub(crate) fn private(&self) -> impl Iterator<Item = &(EntryId, ContentHash)> {
        self.private.iter()
    }

    /// The shared entries, by hash.
    pub(crate) fn shared(&self) -> impl Iterator<Item = &ContentHash> {
        self.shared.iter()
    }

    /// The hash the ledger names the private entry `id` at, if it does.
    #[must_use]
    pub fn hash_of(&self, id: &EntryId) -> Option<ContentHash> {
        self.private
            .iter()
            .find(|(named, _)| named == id)
            .map(|(_, hash)| *hash)
    }
}

/// The most entries a ledger names, of each list: as many as the store
/// holds, and as many decisions as it keeps.
pub const MAX_LEDGER: usize = crate::file::MAX_DECISIONS;

/// Whether `text` is a signature as the file writes it: 128 lowercase
/// hexadecimal digits.
pub(crate) fn is_signature(text: &str) -> bool {
    text.len() == 128
        && text
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}
