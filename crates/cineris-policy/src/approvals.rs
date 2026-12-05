//! Approvals at three scopes
//! (`docs/architecture/06-permissions-and-sandbox.md`, "Approvals").
//!
//! When the engine's answer is "ask", a person chooses:
//!
//! | Choice | What it adds |
//! |---|---|
//! | Allow once | Nothing. This call only. |
//! | Allow for this session | Rules held in memory, gone when the session ends ([`SessionApprovals`]). |
//! | Always allow in this project | Rules in the user's per-project state, not in the repository, signed by the person ([`ApprovalStore`]). |
//! | Deny | Nothing. |
//!
//! **An approval never outlives its scope**, and never reaches further than
//! what was asked. What a choice would add is worked out before the
//! question is put ([`crate::engine::Question::lifts`]), so a front end
//! shows it in full: "always allow `cargo build *` in this project". Where
//! no rule could express the approval safely (a command the analysis does
//! not model, a question an `ask` rule raised), only "allow once" is on
//! offer.
//!
//! # The stored file
//!
//! `approvals/<project key>.toml` in the state directory, version 2 (the
//! signed approvals' second pull request):
//!
//! ```toml
//! version = 2
//! revision = 3
//! last_id = 4
//! signature = "…"     # 128 hexadecimal digits
//!
//! [[approval]]
//! id = "ap_1"
//! created_at = "2026-11-13T10:15:02Z"
//! rule = { effect = "exec", match = "cargo build *", action = "allow" }
//!
//! [[withdrawn]]
//! id = "ap_4"
//! rule = "…"          # the hash of the rule as it was signed
//! withdrawn_at = "2026-11-14T09:00:00Z"
//! ```
//!
//! - **The set is signed whole, with a revision** ([`Unit::StoredApprovals`]
//!   of [`crate::signed`]): over the project's key, the revision, and each
//!   approval's id and whole rule. `created_at` is not signed. The key
//!   signed is **the one the session computes for its own project**, which
//!   the store is made with ([`ApprovalStore::new`]), never one the file
//!   names: a file, or an entry, copied from another project's place checks
//!   against nothing here. Nothing counts without the session's key
//!   ([`ApprovalStore::read`]): with none, and for a set another key signed,
//!   one changed since it was signed, or one older than a set this store
//!   has read signed in this session (a file put back), none of it counts.
//! - **Taking one away needs no password.** A withdrawal (`[[withdrawn]]`)
//!   names an approval's id and the hash of its rule as it was signed, and
//!   is not signed: it only narrows, so it counts at once, whoever wrote it
//!   ([`ApprovalStore::withdraw`]). The signed set stays as it was signed.
//! - **The fold.** A signed write is made only from the set that checks
//!   with the session's key, minus its withdrawals, then the change: never
//!   from what the file holds unsigned, which is dropped, and never signed
//!   again in bulk. The withdrawals are applied first, so that one planted
//!   for an approval about to be made cannot take back the person's yes; a
//!   commit clears the withdrawals it accounts for, which, since a change
//!   to the file between the proposal and the commit refuses the commit
//!   ([`ApprovalError::Moved`]), is all of them. What the fold takes away
//!   for good is said in the proposal's lines. [`ApprovalStore::fold`] signs
//!   the fold alone, at the person's password: it only removes.
//! - **Ids are never given twice:** the next is one more than every id the
//!   file has held, `last_id` included.
//! - **Version 1 is read as unsigned:** nothing in it counts, it is listed
//!   as not counting, and the next signed write drops it.
//! - **It is written owner-only, on every write**, and atomically
//!   (`cineris_base::write_atomic` with `owner_only`). Its directory is
//!   created private if it is missing.
//! - **A change holds a lock from the read to the write**
//!   (`crate::store_lock`), so two sessions of one project that store an
//!   approval at the same moment are told the second moved, and asked
//!   again.
//! - **It is read strictly.** A rule goes through the protocol's own strict
//!   reader; a key this build does not know, a newer `version`, a rule that
//!   does anything but allow, or one id twice, refuses the whole file
//!   (`docs/decisions/0028-enforced-values-fail-closed.md`). A file that is
//!   refused grants nothing: stored approvals only ever allow, so reading
//!   none of them is the safe side.
//! - **It belongs to the user.** It is keyed by the project and kept
//!   outside the repository, so trusting the project is not needed for it
//!   to apply, and nothing in a repository can write it: the state
//!   directory is closed to every tool
//!   ([`Protected`](crate::rules::Protected)).
//!
//! **What this leaves open** (stated beside the rollback of the stores,
//! `docs/security.md`, section 3): a program that deletes a withdrawal
//! brings the signed approval it named back, until the person's next
//! password folds it ([`ApprovalStore::fold`]); and a whole earlier signed
//! file put back counts in a session that has not read a later one.
//!
//! [`Unit::StoredApprovals`]: crate::signed::Unit::StoredApprovals

#![allow(
    clippy::disallowed_methods,
    reason = "blocking file calls; the store is used at start-up and on the blocking pool"
)]

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use cineris_base::{AtomicWriteError, AtomicWriteOptions, ContentHash, SharedClock, write_atomic};
use cineris_protocol::ids::{ApprovalId, ProjectKey, Timestamp};
use cineris_protocol::lease::{Rule, RuleAction};
use cineris_protocol::methods::{
    ApprovalProposal, ApprovalScope, ProposedApproval, StoredApproval,
};
use serde::{Deserialize, Serialize};

use crate::signed::{
    PersonKey, Signature, SignedApproval, Statement, Verifier, rule_hash,
    stored_approvals_statement,
};
use crate::store_lock;
use crate::trust::Checked;

/// A point of the store's (`cineris_base::hook`): a change has read the
/// file and changed it, under the lock, and is about to write it. A test
/// holds it to bring a second writer in between a read and its write.
pub const BEFORE_THE_APPROVALS_ARE_WRITTEN: &str =
    "approvals: the file is read and changed, and is about to be written";

/// The version of the file's format this build writes.
const VERSION: u32 = 2;

/// The oldest version this build reads: version 1, which signed nothing.
const OLDEST: u32 = 1;

/// The largest file read. A file of approvals is a few kilobytes.
const MAX_BYTES: u64 = 1024 * 1024;

/// The largest revision, and number of an id, a file may be written with:
/// the largest integer TOML holds, so that what is written is read back.
const MAX_NUMBER: u64 = i64::MAX.unsigned_abs();

/// Why stored approvals could not be read or written.
#[derive(Debug, thiserror::Error)]
pub enum ApprovalError {
    /// The file could not be read.
    #[error("the stored approvals in `{path}` could not be read: {source}")]
    Read {
        /// The file.
        path: String,
        /// Why.
        source: io::Error,
    },
    /// The file is not one this build understands in full. It grants
    /// nothing, and is left as it is.
    #[error(
        "the stored approvals in `{path}` are not understood, so none of them applies: {problem}. \
         The file was left as it is"
    )]
    NotUnderstood {
        /// The file.
        path: String,
        /// What is wrong with it.
        problem: String,
    },
    /// The file changed between the question and the answer (an approval
    /// withdrawn, another session's yes): nothing was written.
    #[error(
        "the stored approvals in `{path}` changed while you were asked, so nothing was written"
    )]
    Moved {
        /// The file.
        path: String,
    },
    /// The signature given is not the session's key's over what would be
    /// written: nothing was written.
    #[error(
        "the approval for `{path}` is not signed by your key over what it would hold, so nothing \
         was written"
    )]
    NotSigned {
        /// The file.
        path: String,
    },
    /// The file could not be written.
    #[error(transparent)]
    Write(#[from] AtomicWriteError),
    /// A counter of the file, its revision or the number of its ids, is at
    /// the largest a file may hold: nothing was written.
    #[error(
        "the stored approvals in `{path}` cannot be written again: {what}. Nothing was written"
    )]
    Full {
        /// The file.
        path: String,
        /// Which counter.
        what: String,
    },
}

/// One approval of the file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    id: ApprovalId,
    created_at: Timestamp,
    rule: Rule,
}

impl Entry {
    fn stored(&self) -> StoredApproval {
        StoredApproval {
            id: self.id.clone(),
            rule: self.rule.clone(),
            scope: ApprovalScope::Project,
            created_at: self.created_at.clone(),
        }
    }
}

/// An approval taken back: its id, and the hash of its rule as it was
/// signed. Not signed: it only narrows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Withdrawn {
    id: ApprovalId,
    rule: ContentHash,
    withdrawn_at: Timestamp,
}

impl Withdrawn {
    fn names(&self, entry: &Entry) -> bool {
        self.id == entry.id && self.rule == rule_hash(&entry.rule)
    }
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's `skip_serializing_if` passes a reference"
)]
fn is_zero(value: &u64) -> bool {
    *value == 0
}

/// The file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    version: u32,
    /// The number of signed writes of the set (version 2).
    #[serde(default, skip_serializing_if = "is_zero")]
    revision: u64,
    /// The largest number an id of the file has had (version 2): ids are
    /// never given twice.
    #[serde(default, skip_serializing_if = "is_zero")]
    last_id: u64,
    /// The person's signature over the set (version 2).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    signature: Option<Signature>,
    #[serde(default, rename = "approval", skip_serializing_if = "Vec::is_empty")]
    approvals: Vec<Entry>,
    /// The approvals taken back since the last signed write (version 2).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    withdrawn: Vec<Withdrawn>,
}

impl File {
    fn empty() -> Self {
        Self {
            version: VERSION,
            revision: 0,
            last_id: 0,
            signature: None,
            approvals: Vec::new(),
            withdrawn: Vec::new(),
        }
    }

    /// Whether `entry` is withdrawn.
    fn is_withdrawn(&self, entry: &Entry) -> bool {
        self.withdrawn
            .iter()
            .any(|withdrawn| withdrawn.names(entry))
    }

    /// The largest number of an id the file names, `last_id` included.
    fn largest_id(&self) -> u64 {
        self.approvals
            .iter()
            .map(|entry| &entry.id)
            .chain(self.withdrawn.iter().map(|withdrawn| &withdrawn.id))
            .filter_map(id_number)
            .chain([self.last_id])
            .max()
            .unwrap_or(0)
    }
}

/// The number of an id `ap_<n>`.
fn id_number(id: &ApprovalId) -> Option<u64> {
    id.as_str().strip_prefix("ap_")?.parse().ok()
}

/// The statement of `approvals` at `revision`, for the project `key`.
fn statement(key: &ProjectKey, revision: u64, approvals: &[Entry]) -> Statement {
    let mut signed: Vec<SignedApproval<'_>> = approvals
        .iter()
        .map(|entry| SignedApproval {
            id: entry.id.as_str(),
            rule: &entry.rule,
        })
        .collect();
    stored_approvals_statement(key.as_str(), revision, &mut signed)
}

/// A rule in words, for a line a person reads.
fn rule_line(rule: &Rule) -> String {
    format!(
        "{} {} `{}`",
        rule.action.as_str(),
        rule.effect.as_str(),
        cineris_base::in_code(&rule.pattern)
    )
}

/// What a project's file holds, as it stands with the session's key: what
/// counts, and what does not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredSet {
    counting: Vec<StoredApproval>,
    not_counting: Vec<StoredApproval>,
    checked: Checked,
    replayed: bool,
    revision: u64,
    pending: usize,
}

impl StoredSet {
    /// Nothing: what a file that cannot be read holds for a session.
    #[must_use]
    pub fn nothing() -> Self {
        Self {
            counting: Vec::new(),
            not_counting: Vec::new(),
            checked: Checked::Empty,
            replayed: false,
            revision: 0,
            pending: 0,
        }
    }

    /// The approvals in force: the set signed by the session's key at the
    /// session's own project, minus what was withdrawn.
    #[must_use]
    pub fn counting(&self) -> &[StoredApproval] {
        &self.counting
    }

    /// The approvals the file holds that do not count: not signed, not by
    /// the session's key, at another project's key, held while the
    /// approvals are not open, or put back from before a later signed set.
    /// What was withdrawn is in neither list.
    #[must_use]
    pub fn not_counting(&self) -> &[StoredApproval] {
        &self.not_counting
    }

    /// How the file's signature stands with the session's key: `Empty`
    /// with nothing in it, `NoKey` with a signature and no key to check it.
    #[must_use]
    pub fn checked(&self) -> Checked {
        self.checked
    }

    /// Whether the file is signed by the session's key, and older than a
    /// set this store read signed in this session: put back. It counts for
    /// nothing.
    #[must_use]
    pub fn replayed(&self) -> bool {
        self.replayed
    }

    /// The revision of the signed set: 0 for none.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// How many approvals of the signed set are withdrawn, waiting for the
    /// person's next password to fold them.
    #[must_use]
    pub fn withdrawn_pending(&self) -> usize {
        self.pending
    }

    /// Whether the set carries a signature nobody checked: read with no key
    /// (a listing that types no password).
    #[must_use]
    pub fn unchecked(&self) -> bool {
        self.checked == Checked::NoKey
    }

    /// What a listing says beside an approval that does not count: "not
    /// signed: not counting", and the like; empty for one read with no key,
    /// which is said apart ([`unchecked`](Self::unchecked)).
    #[must_use]
    pub fn not_counting_note(&self) -> &'static str {
        if self.replayed {
            return "put back from before a later signed write: not counting";
        }
        match self.checked {
            Checked::NotTheirs => "not signed by your key: not counting",
            Checked::NoKey | Checked::Signed | Checked::Empty => "",
            Checked::Unsigned => "not signed: not counting",
        }
    }

    /// Why what the file holds does not count, in words that follow a
    /// colon; empty when it counts or holds nothing.
    #[must_use]
    pub fn why_not_counting(&self) -> &'static str {
        if self.replayed {
            return "older than the approvals this session read signed: put back by something \
                    other than Cineris";
        }
        match self.checked {
            Checked::NoKey => "your approvals are not open",
            Checked::Unsigned => "not signed",
            Checked::NotTheirs => {
                "not signed by your key for this project: changed or copied by something other \
                 than Cineris"
            }
            Checked::Signed | Checked::Empty => "",
        }
    }
}

/// A change to a project's stored approvals, as the person is asked to
/// sign it ([`ApprovalStore::propose`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApprovalChange {
    /// "Always allow in this project": these allow rules, after the fold.
    Allow(Vec<Rule>),
    /// The fold alone: what was withdrawn taken out of the signed set, for
    /// good, and nothing added.
    Fold,
}

/// A change to the stored approvals, worked out before the person is
/// asked: the set the file would then hold, the statement the person signs,
/// and what changes, for them to read.
#[derive(Debug, Clone)]
pub struct StoredProposal {
    key: ProjectKey,
    /// The file when the change was worked out: committed only while it is
    /// still exactly that.
    base: File,
    next: Vec<Entry>,
    revision: u64,
    last_id: u64,
    statement: Statement,
    summary: Vec<String>,
    /// The approval the change gives for each rule asked about, new or
    /// kept.
    given: Vec<StoredApproval>,
    /// How many approvals the fold takes away for good.
    folded: usize,
}

impl StoredProposal {
    /// The statement the person signs.
    #[must_use]
    pub fn statement(&self) -> &Statement {
        &self.statement
    }

    /// What changes, one line each, for the person to read before they
    /// sign: what is added, and what is taken away for good.
    #[must_use]
    pub fn summary(&self) -> &[String] {
        &self.summary
    }

    /// The approvals the change gives for the rules asked about, as they
    /// will be stored.
    #[must_use]
    pub fn given(&self) -> &[StoredApproval] {
        &self.given
    }

    /// How many withdrawn approvals the change takes out of the signed set
    /// for good.
    #[must_use]
    pub fn folded(&self) -> usize {
        self.folded
    }

    /// What the person signs, as the protocol carries it to a front end:
    /// [`crate::signed::statement_of`] makes this proposal's statement from
    /// it.
    #[must_use]
    pub fn view(&self) -> ApprovalProposal {
        ApprovalProposal::StoredApprovals {
            key: self.key.clone(),
            revision: self.revision,
            approvals: self
                .next
                .iter()
                .map(|entry| ProposedApproval {
                    id: entry.id.clone(),
                    rule: entry.rule.clone(),
                })
                .collect(),
        }
    }
}

/// Where a store reads the session's key from at each look: the key a
/// session checks with, read live, never kept.
pub type LiveKey = Arc<dyn Fn() -> Option<Verifier> + Send + Sync>;

/// The "always allow in this project" rules of one project, in the user's
/// state directory.
#[derive(Clone)]
pub struct ApprovalStore {
    file: PathBuf,
    key: ProjectKey,
    clock: SharedClock,
    /// The highest revision this store has read or written signed by the
    /// session's key: a lower one is a file put back, and counts for
    /// nothing. Shared by the store's copies, so a session's engines agree.
    floor: Arc<AtomicU64>,
    /// Where the session's key is read from at each look; `None` for a
    /// store read only by its caller's key (a command, a test).
    live: Option<LiveKey>,
}

impl std::fmt::Debug for ApprovalStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApprovalStore")
            .field("file", &self.file)
            .field("key", &self.key)
            .field("floor", &self.floor.load(Ordering::Acquire))
            .field("live", &self.live.as_ref().map(|_| "read at each look"))
            .finish_non_exhaustive()
    }
}

impl ApprovalStore {
    /// The store at `file` (`StateDir::approvals_file` of `cineris-config`)
    /// for the project `key`, **the key the caller computed for its own
    /// project**: what every signature of the file is checked against.
    #[must_use]
    pub fn new(file: impl Into<PathBuf>, key: ProjectKey, clock: SharedClock) -> Self {
        Self {
            file: file.into(),
            key,
            clock,
            floor: Arc::new(AtomicU64::new(0)),
            live: None,
        }
    }

    /// The store, with `floor`, the highest revision of the project's set
    /// found signed in the process, shared with every store made of the
    /// project: a set put back from before a later signed write is refused
    /// by them all, and none signs on top of it, though the store that read
    /// the later one is gone (the review of the second pull request's first
    /// part: a fold at the password from a store made afresh had a floor of
    /// 0, and signed again what was taken away).
    #[must_use]
    pub fn sharing_floor(mut self, floor: Arc<AtomicU64>) -> Self {
        self.floor = floor;
        self
    }

    /// The store, reading the session's key from `live` at each look of an
    /// engine ([`crate::Engine`]).
    #[must_use]
    pub fn reading_key_from(mut self, live: LiveKey) -> Self {
        self.live = Some(live);
        self
    }

    /// The session's key, read now, when the store was given where to read
    /// it from. `None` inside: the approvals are not open.
    #[must_use]
    pub fn live_key(&self) -> Option<Option<Verifier>> {
        self.live.as_ref().map(|live| live())
    }

    /// The file.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.file
    }

    /// The project the store is of.
    #[must_use]
    pub fn key(&self) -> &ProjectKey {
        &self.key
    }

    /// What the file holds, as it stands with `verifier`, the session's
    /// key: see [`StoredSet`]. A file that is not there holds none.
    ///
    /// # Errors
    ///
    /// When the file cannot be read, or is not understood in full. In both
    /// cases no stored approval applies.
    pub fn read(&self, verifier: Option<&Verifier>) -> Result<StoredSet, ApprovalError> {
        let file = self.read_file()?;
        Ok(self.set_of(&file, verifier))
    }

    /// How `file` stands with `verifier`, raising the floor when it is
    /// signed by it.
    fn set_of(&self, file: &File, verifier: Option<&Verifier>) -> StoredSet {
        let checked = if file.signature.is_none() && file.approvals.is_empty() {
            Checked::Empty
        } else {
            Checked::of(
                file.signature.as_ref(),
                &statement(&self.key, file.revision, &file.approvals),
                verifier,
            )
        };
        let mut replayed = false;
        if checked == Checked::Signed {
            let floor = self.floor.fetch_max(file.revision, Ordering::AcqRel);
            replayed = file.revision < floor;
        }
        let counts = checked == Checked::Signed && !replayed;
        let kept: Vec<StoredApproval> = file
            .approvals
            .iter()
            .filter(|entry| !file.is_withdrawn(entry))
            .map(Entry::stored)
            .collect();
        let pending = if counts {
            file.approvals
                .iter()
                .filter(|entry| file.is_withdrawn(entry))
                .count()
        } else {
            0
        };
        let (counting, not_counting) = if counts {
            (kept, Vec::new())
        } else {
            (Vec::new(), kept)
        };
        StoredSet {
            counting,
            not_counting,
            checked,
            replayed,
            revision: if counts { file.revision } else { 0 },
            pending,
        }
    }

    /// Works out `change` against the file as it stands with `verifier`,
    /// the session's key: the set it would hold, and the statement the
    /// person signs for it. Built from the signed set alone, minus its
    /// withdrawals (the fold), then the change. `None` when it changes
    /// nothing, so that nobody is asked.
    ///
    /// # Errors
    ///
    /// When the file cannot be read or is not understood; or when a rule
    /// does anything but allow.
    pub fn propose(
        &self,
        change: ApprovalChange,
        verifier: &Verifier,
    ) -> Result<Option<StoredProposal>, ApprovalError> {
        if let ApprovalChange::Allow(rules) = &change
            && let Some(rule) = rules.iter().find(|rule| rule.action != RuleAction::Allow)
        {
            return Err(self.not_understood(format!(
                "an approval can only allow, and `{}` does not",
                rule_line(rule)
            )));
        }
        let base = self.read_file()?;
        let set = self.set_of(&base, Some(verifier));
        let signed = set.checked == Checked::Signed && !set.replayed;
        let mut summary = Vec::new();
        // The fold: what counts, never what the file holds unsigned.
        let mut next: Vec<Entry> = Vec::new();
        let mut folded = 0;
        if signed {
            for entry in &base.approvals {
                if base.is_withdrawn(entry) {
                    folded += 1;
                    summary.push(format!(
                        "take away for good `{}`: {}, which was withdrawn",
                        entry.id,
                        rule_line(&entry.rule)
                    ));
                } else {
                    next.push(entry.clone());
                }
            }
        }
        let dropped = if signed { 0 } else { base.approvals.len() };
        let mut last_id = base.largest_id();
        let mut given = Vec::new();
        match change {
            ApprovalChange::Fold => {
                // It only removes, and signs nothing else: over a set that
                // does not count, there is nothing of the person's to fold.
                if !signed || folded == 0 {
                    return Ok(None);
                }
            }
            ApprovalChange::Allow(rules) => {
                if dropped > 0 {
                    summary.push(format!(
                        "drop {dropped} stored approval{} that {}, for good: {}",
                        if dropped == 1 { "" } else { "s" },
                        if dropped == 1 { "does" } else { "do" },
                        "not count (not signed by your key for this project)"
                    ));
                }
                let now = self.clock.now().to_timestamp();
                let mut added = false;
                for rule in rules {
                    if let Some(entry) = next.iter().find(|entry| entry.rule == rule) {
                        given.push(entry.stored());
                        continue;
                    }
                    last_id = last_id
                        .checked_add(1)
                        .filter(|number| *number <= MAX_NUMBER)
                        .ok_or_else(|| self.full("no number is left for a new approval's id"))?;
                    let entry = Entry {
                        id: ApprovalId::new(format!("ap_{last_id}")),
                        created_at: now.clone(),
                        rule,
                    };
                    summary.push(format!(
                        "always {} in this project ({})",
                        rule_line(&entry.rule),
                        entry.id
                    ));
                    given.push(entry.stored());
                    next.push(entry);
                    added = true;
                }
                if !added && folded == 0 && dropped == 0 {
                    return Ok(None);
                }
            }
        }
        // Past every set found signed in the process, so that what is
        // signed over a set put back counts once written.
        let revision = base
            .revision
            .max(self.floor.load(Ordering::Acquire))
            .checked_add(1)
            .filter(|revision| *revision <= MAX_NUMBER)
            .ok_or_else(|| self.full("its revision is the last a file may hold"))?;
        Ok(Some(StoredProposal {
            key: self.key.clone(),
            statement: statement(&self.key, revision, &next),
            base,
            next,
            revision,
            last_id,
            summary,
            given,
            folded,
        }))
    }

    /// Writes what `proposal` worked out, signed with `signature`, when the
    /// signature is `verifier`'s over exactly that and the file is still
    /// what it was when the proposal was made. Every withdrawal the file
    /// held is accounted for by the new set, and cleared. Gives the set
    /// after.
    ///
    /// # Errors
    ///
    /// [`ApprovalError::NotSigned`] when the signature is not `verifier`'s
    /// over the proposal; [`ApprovalError::Moved`] when the file changed
    /// since (a withdrawal, another session's yes: ask again); otherwise
    /// when the file cannot be read, is not understood, or cannot be
    /// written. Nothing is written in any of these.
    pub fn commit(
        &self,
        proposal: &StoredProposal,
        signature: &Signature,
        verifier: &Verifier,
    ) -> Result<StoredSet, ApprovalError> {
        if proposal.key != self.key || !verifier.verify(&proposal.statement, signature) {
            return Err(ApprovalError::NotSigned {
                path: self.file.display().to_string(),
            });
        }
        let written = self.update(|file| {
            if *file != proposal.base {
                return Err(ApprovalError::Moved {
                    path: self.file.display().to_string(),
                });
            }
            *file = File {
                version: VERSION,
                revision: proposal.revision,
                last_id: proposal.last_id,
                signature: Some(*signature),
                approvals: proposal.next.clone(),
                withdrawn: Vec::new(),
            };
            Ok((file.clone(), true))
        })?;
        Ok(self.set_of(&written, Some(verifier)))
    }

    /// **The fold at the person's password**: signs, with `key`, the signed
    /// set minus what was withdrawn from it, and nothing else, so that a
    /// withdrawal deleted later brings nothing back. Called whenever the
    /// person types their password (the approvals opened, any signed yes).
    /// Gives a line for each approval taken away for good; none when there
    /// was nothing to fold.
    ///
    /// # Errors
    ///
    /// When the file cannot be read, is not understood, changed in between
    /// ([`ApprovalError::Moved`]), or cannot be written. Nothing is written
    /// in any of these, and the withdrawals still count.
    pub fn fold(&self, key: &PersonKey) -> Result<Vec<String>, ApprovalError> {
        let verifier = key.verifier();
        let Some(proposal) = self.propose(ApprovalChange::Fold, &verifier)? else {
            return Ok(Vec::new());
        };
        let signature = key.sign(&proposal.statement);
        self.commit(&proposal, &signature, &verifier)?;
        Ok(proposal.summary)
    }

    /// Takes approvals back by id, with no password: each is withdrawn at
    /// the hash of its rule, in the file, and counts no more from now on.
    /// Says how many of `ids` the file held and were not withdrawn already.
    ///
    /// # Errors
    ///
    /// When the file cannot be read, is not understood, or cannot be
    /// written.
    pub fn withdraw(&self, ids: &[ApprovalId]) -> Result<usize, ApprovalError> {
        let now = self.clock.now().to_timestamp();
        self.update(|file| {
            let named: Vec<Withdrawn> = file
                .approvals
                .iter()
                .filter(|entry| ids.contains(&entry.id) && !file.is_withdrawn(entry))
                .map(|entry| Withdrawn {
                    id: entry.id.clone(),
                    rule: rule_hash(&entry.rule),
                    withdrawn_at: now.clone(),
                })
                .collect();
            let count = named.len();
            file.last_id = file.largest_id();
            file.withdrawn.extend(named);
            Ok((count, count > 0))
        })
    }

    /// Takes the signature off the set, at a reset of the person's key:
    /// the approvals stay, unsigned, and count for nothing, and the next
    /// signed write drops them. Nothing else of the file changes. Says
    /// whether there was one.
    ///
    /// # Errors
    ///
    /// When the file cannot be read, is not understood, or cannot be
    /// written.
    pub fn strip_signature(&self) -> Result<bool, ApprovalError> {
        self.update(|file| {
            let signed = file.signature.take().is_some();
            Ok((signed, signed))
        })
    }

    /// Whether the file carries a signature, checked by nobody: for
    /// `cineris approvals status`, and the question whether to ask for the
    /// password when a session opens. Gives how many approvals it holds,
    /// withdrawn ones left out, and whether they carry a signature.
    ///
    /// # Errors
    ///
    /// When the file cannot be read or is not understood.
    pub fn held(&self) -> Result<(usize, bool), ApprovalError> {
        let file = self.read_file()?;
        let count = file
            .approvals
            .iter()
            .filter(|entry| !file.is_withdrawn(entry))
            .count();
        Ok((count, file.signature.is_some()))
    }

    /// Reads the file, changes it and writes it if `change` says it changed
    /// (the second of what it returns), with the lock held throughout. Every
    /// change to the file goes through here.
    fn update<T>(
        &self,
        change: impl FnOnce(&mut File) -> Result<(T, bool), ApprovalError>,
    ) -> Result<T, ApprovalError> {
        let _lock = store_lock::hold(&self.file).map_err(|source| AtomicWriteError::Io {
            path: self.file.display().to_string(),
            step: "lock",
            source,
        })?;
        let mut file = self.read_file()?;
        let (answer, changed) = change(&mut file)?;
        if changed {
            cineris_base::hook::point(BEFORE_THE_APPROVALS_ARE_WRITTEN);
            self.write(&file)?;
        }
        Ok(answer)
    }

    fn full(&self, what: &str) -> ApprovalError {
        ApprovalError::Full {
            path: self.file.display().to_string(),
            what: what.to_owned(),
        }
    }

    fn not_understood(&self, problem: String) -> ApprovalError {
        ApprovalError::NotUnderstood {
            path: self.file.display().to_string(),
            problem,
        }
    }

    fn read_file(&self) -> Result<File, ApprovalError> {
        let read_error = |source| ApprovalError::Read {
            path: self.file.display().to_string(),
            source,
        };
        // Opened as the pin store is (the OS layer's review of the signed
        // approvals step, F2): a link at its name is not followed, a FIFO or
        // a device there is refused without being waited on, and no more
        // than the cap is read whatever the file system says its size is.
        let (opened, found) = match cineris_base::open_regular(&self.file) {
            Ok(opened) => opened,
            Err(cineris_base::OpenError::NotFound) => return Ok(File::empty()),
            Err(cineris_base::OpenError::Io(error)) => return Err(read_error(error)),
            Err(other) => return Err(read_error(io::Error::other(other.to_string()))),
        };
        let size = found.len();
        if size > MAX_BYTES {
            return Err(self.not_understood(format!(
                "it is {size} bytes, more than a file of approvals could be"
            )));
        }
        let mut text = String::new();
        io::Read::read_to_string(&mut io::Read::take(opened, MAX_BYTES + 1), &mut text)
            .map_err(read_error)?;
        if text.len() as u64 > MAX_BYTES {
            return Err(
                self.not_understood("it is more than a file of approvals could be".to_owned())
            );
        }
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
        let file: File = toml::from_str(text)
            .map_err(|error| self.not_understood(error.message().to_owned()))?;
        if !(OLDEST..=VERSION).contains(&file.version) {
            return Err(self.not_understood(format!(
                "its version is {}, and this version of Cineris reads versions {OLDEST} to \
                 {VERSION}",
                file.version
            )));
        }
        // Version 1 signed nothing, and took nothing back.
        if file.version < 2
            && (file.revision != 0
                || file.last_id != 0
                || file.signature.is_some()
                || !file.withdrawn.is_empty())
        {
            return Err(self.not_understood(
                "it is version 1, which has no `revision`, `last_id`, `signature` or \
                 `[[withdrawn]]`"
                    .to_owned(),
            ));
        }
        if let Some(entry) = file
            .approvals
            .iter()
            .find(|entry| entry.rule.action != RuleAction::Allow)
        {
            return Err(self.not_understood(format!(
                "the approval `{}` does not allow: a stored approval can do nothing else",
                entry.id
            )));
        }
        // One id is one approval: with two, which one a withdrawal or a
        // revoke named would be the order's.
        for (index, entry) in file.approvals.iter().enumerate() {
            if file.approvals[..index]
                .iter()
                .any(|earlier| earlier.id == entry.id)
            {
                return Err(self.not_understood(format!(
                    "it holds the approval `{}` twice",
                    entry.id.as_str().escape_debug()
                )));
            }
        }
        Ok(file)
    }

    fn write(&self, file: &File) -> Result<(), ApprovalError> {
        // Whatever version was read, what is written is this build's.
        let file = File {
            version: VERSION,
            ..file.clone()
        };
        // The directory was made when the lock was taken.
        let text = toml::to_string(&file).map_err(|error| {
            self.not_understood(format!("it could not be written out: {error}"))
        })?;
        // A link at the store's name is not written through, as the pin
        // store's is not (the full review of the signed approvals, L8): the
        // write is refused, and what the link names is left as it is.
        let options = AtomicWriteOptions {
            owner_only: true,
            follow_links: false,
            ..AtomicWriteOptions::default()
        };
        write_atomic(&self.file, text.as_bytes(), &options, &*self.clock)?;
        Ok(())
    }
}

/// The "allow for this session" rules: held in memory, and gone with the
/// session.
#[derive(Debug, Clone, Default)]
pub struct SessionApprovals {
    approvals: Vec<StoredApproval>,
    made: u64,
}

impl SessionApprovals {
    /// No approvals.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds allow rules, as given at `now`. A rule already held is not held
    /// twice. Rules that do anything but allow are left out: an approval
    /// can only allow.
    pub fn add(&mut self, rules: &[Rule], now: &Timestamp) -> Vec<StoredApproval> {
        let mut added = Vec::new();
        for rule in rules.iter().filter(|rule| rule.action == RuleAction::Allow) {
            if let Some(held) = self.approvals.iter().find(|held| held.rule == *rule) {
                added.push(held.clone());
                continue;
            }
            self.made += 1;
            let approval = StoredApproval {
                id: ApprovalId::new(format!("ap_s{}", self.made)),
                rule: rule.clone(),
                scope: ApprovalScope::Session,
                created_at: now.clone(),
            };
            self.approvals.push(approval.clone());
            added.push(approval);
        }
        added
    }

    /// Removes approvals by id, and says how many were there.
    pub fn remove(&mut self, ids: &[ApprovalId]) -> usize {
        let before = self.approvals.len();
        self.approvals
            .retain(|approval| !ids.contains(&approval.id));
        before - self.approvals.len()
    }

    /// The approvals held.
    #[must_use]
    pub fn list(&self) -> &[StoredApproval] {
        &self.approvals
    }
}

#[cfg(test)]
mod tests {
    use cineris_protocol::lease::Effect;

    use super::*;

    fn allow(pattern: &str) -> Rule {
        Rule {
            effect: Effect::Exec,
            pattern: pattern.to_owned(),
            action: RuleAction::Allow,
        }
    }

    #[test]
    fn session_approvals_are_held_once_and_removed_by_id() {
        let mut session = SessionApprovals::new();
        let now = Timestamp::new("2026-11-13T10:00:00Z");
        let first = session.add(&[allow("cargo build *"), allow("cargo test *")], &now);
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].id, ApprovalId::new("ap_s1"));
        assert_eq!(first[0].scope, ApprovalScope::Session);
        // The same rule again is the approval already held.
        let again = session.add(&[allow("cargo build *")], &now);
        assert_eq!(again, [first[0].clone()]);
        assert_eq!(session.list().len(), 2);
        // An approval can only allow.
        let deny = Rule {
            action: RuleAction::Deny,
            ..allow("rm *")
        };
        assert!(session.add(&[deny], &now).is_empty());
        assert_eq!(session.list().len(), 2);

        assert_eq!(
            session.remove(&[ApprovalId::new("ap_s1"), ApprovalId::new("ap_x")]),
            1
        );
        assert_eq!(session.list().len(), 1);
        // A removed approval's id is not given to the next one.
        let next = session.add(&[allow("make *")], &now);
        assert_eq!(next[0].id, ApprovalId::new("ap_s3"));
    }

    fn store_at(file: &Path) -> ApprovalStore {
        let clock: SharedClock = Arc::new(
            cineris_base::FakeClock::starting_at("2026-11-13T10:00:00Z").unwrap_or_default(),
        );
        ApprovalStore::new(file, ProjectKey::new("pk_k"), clock)
    }

    #[test]
    fn every_change_to_the_store_is_made_under_its_lock() {
        use crate::store_lock::tests::{Scratch, is_held};

        let scratch = Scratch::new();
        let file = scratch.0.join("approvals").join("k.toml");
        let store = store_at(&file);
        let person = crate::test_support::Person::new();
        let held = store.update(|_| Ok((is_held(&file), false))).unwrap();
        assert!(held, "the lock is held while the file is changed");
        assert!(!is_held(&file), "and let go after");
        let commit = |store: &ApprovalStore, pattern: &str| {
            let proposal = store
                .propose(
                    ApprovalChange::Allow(vec![allow(pattern)]),
                    &person.verifier(),
                )
                .unwrap()
                .unwrap();
            store.commit(
                &proposal,
                &person.sign(proposal.statement()),
                &person.verifier(),
            )
        };
        commit(&store, "make *").unwrap();
        assert_eq!(store.withdraw(&[ApprovalId::new("ap_1")]).unwrap(), 1);

        // A lock that cannot be taken stops every change, and no read: so
        // each change takes it. (A directory stands where the lock goes.)
        let lock = crate::store_lock::lock_path(&file);
        std::fs::remove_file(&lock).unwrap();
        std::fs::create_dir(&lock).unwrap();
        let refused = |result: Result<(), ApprovalError>| {
            assert!(
                matches!(
                    &result,
                    Err(ApprovalError::Write(AtomicWriteError::Io {
                        step: "lock",
                        ..
                    }))
                ),
                "{result:?}"
            );
        };
        refused(commit(&store, "ls *").map(drop));
        refused(store.withdraw(&[ApprovalId::new("ap_1")]).map(drop));
        refused(store.strip_signature().map(drop));
        refused(store.fold(person.key()).map(drop));
        assert_eq!(store.held().unwrap(), (0, true));
    }

    /// Two sessions that change the store at once never lose each other's
    /// change: the lock is held from the read to the write, as the pins'
    /// store holds its own. The test chooses the order. Two approvals are
    /// stored; the first writer, withdrawing one, has read the file under
    /// the lock and is stopped before its write
    /// (`BEFORE_THE_APPROVALS_ARE_WRITTEN`), and a second, withdrawing the
    /// other, comes then. The lock is held, so the second waits for it, and
    /// reads the file only once the first has written it: both withdrawals
    /// are kept. Where nothing held the lock, the second would read the
    /// file the first read: the test waits until it too is stopped before
    /// its write, and whichever then writes last writes back a file without
    /// the other's withdrawal, every time. No wait is on a clock, and none
    /// is for a thread in the system's lock, where a test cannot see it.
    #[test]
    fn a_writer_between_anothers_read_and_write_waits_and_both_changes_are_kept() {
        use crate::store_lock::tests::{Scratch, is_held};

        let scratch = Scratch::new();
        let file = scratch.0.join("approvals").join("k.toml");
        let person = crate::test_support::Person::new();
        for pattern in ["make *", "ls *"] {
            let store = store_at(&file);
            let proposal = store
                .propose(
                    ApprovalChange::Allow(vec![allow(pattern)]),
                    &person.verifier(),
                )
                .unwrap()
                .unwrap();
            store
                .commit(
                    &proposal,
                    &person.sign(proposal.statement()),
                    &person.verifier(),
                )
                .unwrap();
        }
        assert_eq!(store_at(&file).held().unwrap(), (2, true));
        let hold = cineris_testkit::Hold::new(BEFORE_THE_APPROVALS_ARE_WRITTEN);
        // A store of its own for each, as each session has.
        let writer = |id: &'static str| {
            let store = store_at(&file);
            std::thread::spawn(move || store.withdraw(&[ApprovalId::new(id)]))
        };
        let first = writer("ap_1");
        hold.reach();
        // The first has read the file, and has not written it.
        let kept_out = is_held(&file);
        let second = writer("ap_2");
        if !kept_out {
            // Nothing keeps the second out: it reads what the first read.
            hold.reach_times(2);
        }
        hold.release();
        assert_eq!(first.join().unwrap().unwrap(), 1);
        assert_eq!(second.join().unwrap().unwrap(), 1);
        assert_eq!(hold.timed_out(), 0, "a writer was let go by the bound");
        assert_eq!(
            store_at(&file).held().unwrap().0,
            0,
            "a withdrawal was lost"
        );
    }

    /// The review of the second pull request's first part: a counter at
    /// the largest a file may hold, an id's number or the revision, refuses
    /// the next signed write with a reason, and writes nothing, where it
    /// would have wrapped round (an id given twice) or written a file that
    /// could not be read back.
    #[test]
    fn a_counter_at_its_end_refuses_the_next_write_cleanly() {
        use crate::store_lock::tests::Scratch;

        let scratch = Scratch::new();
        let person = crate::test_support::Person::new();
        let plant = |name: &str, id: String, revision: u64| {
            let store = store_at(&scratch.0.join("approvals").join(name));
            store
                .update(|file| {
                    file.revision = revision;
                    file.approvals.push(Entry {
                        id: ApprovalId::new(id),
                        created_at: Timestamp::new("2026-11-13T10:00:00Z"),
                        rule: allow("make *"),
                    });
                    Ok(((), true))
                })
                .unwrap();
            store
        };
        let refused = |store: &ApprovalStore, what: &str| {
            let before = std::fs::read(store.path()).unwrap();
            let result = store.propose(
                ApprovalChange::Allow(vec![allow("ls *")]),
                &person.verifier(),
            );
            match result {
                Err(ApprovalError::Full { what: said, .. }) => {
                    assert!(said.contains(what), "{said}")
                }
                other => panic!("{other:?}"),
            }
            assert_eq!(std::fs::read(store.path()).unwrap(), before);
        };
        refused(&plant("ids.toml", format!("ap_{}", u64::MAX), 0), "id");
        refused(&plant("toml-ids.toml", format!("ap_{MAX_NUMBER}"), 0), "id");
        refused(
            &plant("revision.toml", "ap_1".to_owned(), MAX_NUMBER),
            "revision",
        );
    }

    /// The full review of the signed approvals, L8: a link put at the
    /// store's name after it was read, before it is written, is not written
    /// through, as at the pin store's.
    #[test]
    fn a_link_put_at_the_stores_name_after_its_read_is_not_written_through() {
        use crate::store_lock::tests::Scratch;

        let scratch = Scratch::new();
        let file = scratch.0.join("approvals").join("k.toml");
        let store = store_at(&file);
        store
            .update(|file| {
                file.approvals.push(Entry {
                    id: ApprovalId::new("ap_1"),
                    created_at: Timestamp::new("2026-11-13T10:00:00Z"),
                    rule: allow("make *"),
                });
                Ok(((), true))
            })
            .unwrap();
        let named = scratch.0.join("elsewhere.toml");
        std::fs::write(&named, "the user's own file").unwrap();
        let mut skipped = None;
        let written = store.update(|file_read| {
            std::fs::remove_file(&file).unwrap();
            match crate::store_lock::tests::link(&named, &file) {
                Ok(()) => {}
                Err(why) => skipped = Some(why),
            }
            file_read.approvals.clear();
            Ok(((), true))
        });
        if let Some(why) = skipped {
            return cineris_testkit::skip(format_args!("skipped: {why}"));
        }
        assert!(
            matches!(
                written,
                Err(ApprovalError::Write(AtomicWriteError::IsALink { .. }))
            ),
            "{written:?}"
        );
        assert_eq!(
            std::fs::read_to_string(&named).unwrap(),
            "the user's own file"
        );
    }
}
