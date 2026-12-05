//! One project's knowledge: its private store and the repository's shared
//! profile, put together (`docs/architecture/14-adaptation.md`, "Project
//! knowledge").
//!
//! A [`Project`] names the two files and touches neither until it is
//! asked. [`Project::load`] reads both into a [`Snapshot`]: every entry
//! with the standing it has for this user. Everything that uses the
//! profile (the prompt, the safe list, a listing) reads a snapshot, and
//! every change goes through [`Project::update`], [`Project::propose`] or
//! [`Project::lapse`], which change the private store under its lock and
//! give back the snapshot that follows.
//!
//! # What a shared entry is, to this user
//!
//! A proposal, until this user accepts it. The repository's file is text a
//! stranger may have written, and the model can write it too, so nothing
//! of it reaches the prompt or the safe list for having been written. The
//! user's decision is kept in the private store against the entry's
//! [content hash](Entry::content_hash): an entry that changes is another
//! entry, and a proposal again.
//!
//! # Where the shared file is read
//!
//! `<workspace>/.cineris/profile.toml`, as a regular file in a directory of
//! the workspace itself. A `.cineris` that is a link, or a `profile.toml`
//! that is one, is not followed: the file is then reported and not used.
//! It is written only by `promote`, which adds one entry to its end.
//!
//! # An invalid file
//!
//! Is reported ([`Snapshot::problems`]) and never changed. What is used in
//! its place is the state from before: the snapshot a session already
//! holds, or, for a process that starts on an invalid private store, the
//! good copy beside it (`crate::store`).

#![allow(
    clippy::disallowed_methods,
    reason = "blocking file calls; a project's files are read and changed on the blocking pool"
)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use cineris_base::{
    AtomicWriteOptions, ContentHash, FileStamp, SharedClock, UtcTime, write_atomic,
};
use cineris_protocol::ids::{EntryId, ProjectKey, SessionId};
use cineris_protocol::methods::ApprovalProposal;
use cineris_protocol::project as wire;

use crate::entry::{
    Basis, Check, Entry, Kind, Learned, MAX_TEXT, Scope, Status, command_from_wire, one_spaced,
};
use crate::file::{
    AppendError, MAX_FILE_BYTES, MAX_PRIVATE_ENTRIES, PrivateState, Problem, SharedFile,
    append_shared, parse_shared, shared_id, write_private,
};
use crate::ledger::{Accepted, Ledger, Withdrawal, view_of};
use crate::store::{Source, Store, StoreError, Unwritable, read_bounded};

/// The shared file as a person names it: relative to the workspace root.
pub const SHARED_NAME: &str = ".cineris/profile.toml";

/// The most proposals of a model's that wait for the user's review. Past
/// it `remember` is told the store takes no more.
pub const MAX_PENDING_PROPOSALS: usize = 50;

/// Why a change to a project's knowledge was refused. Nothing was changed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ChangeError {
    /// No entry has this id.
    #[error("there is no entry `{0}` in this project's profile")]
    UnknownEntry(EntryId),
    /// An action this build does not know.
    #[error("`{0}` is not something this version of Cineris can do to an entry")]
    UnknownAction(String),
    /// The entry, or its new text, is not well formed.
    #[error("{0}")]
    Invalid(String),
    /// The entry is the repository's: its text is changed in the shared
    /// file itself.
    #[error(
        "`{0}` is an entry of the project's shared file, `.cineris/profile.toml`: edit or remove \
         it there. It can be accepted or disabled for you here"
    )]
    SharedReadOnly(EntryId),
    /// The entry cannot be moved to the shared file.
    #[error("`{id}` cannot be promoted to the shared file: {why}")]
    NotPromotable {
        /// The entry.
        id: EntryId,
        /// Why not.
        why: String,
    },
    /// The store holds as much as it may.
    #[error("{0}")]
    Full(String),
    /// The shared file cannot be read as it is, or could not be written.
    #[error("{0}")]
    Shared(String),
    /// The shared file holds as much as it may.
    #[error("{0}")]
    SharedFull(String),
    /// The change grants, and was not signed with the person's key, or the
    /// signature does not hold.
    #[error("{0}")]
    NotSigned(String),
    /// The ledger, its withdrawals or the entries changed between the
    /// proposal and its commit: ask again.
    #[error(
        "the project's profile changed while you were asked: nothing was changed; ask again to \
         see it as it is now"
    )]
    Moved,
}

impl ChangeError {
    /// The error's code in the protocol.
    #[must_use]
    pub fn code(&self) -> &'static str {
        match self {
            Self::UnknownEntry(_) => "unknown_entry",
            Self::UnknownAction(_) => "unknown_action",
            Self::Invalid(_) => "invalid_entry",
            Self::SharedReadOnly(_) => "shared_entry_read_only",
            Self::NotPromotable { .. } => "not_promotable",
            Self::Full(_) => "project_store_full",
            Self::Shared(_) => "shared_profile_invalid",
            Self::SharedFull(_) => "shared_profile_full",
            Self::NotSigned(_) => "not_signed",
            Self::Moved => "store_moved",
        }
    }
}

/// Why a project's knowledge could not be changed.
pub type UpdateError = StoreError<ChangeError>;

/// The code of an [`UpdateError`] in the protocol.
#[must_use]
pub fn error_code(error: &UpdateError) -> &'static str {
    match error {
        StoreError::Invalid(_) => "project_store_invalid",
        StoreError::Full(_) => "project_store_full",
        StoreError::Io { .. } | StoreError::Write(_) | StoreError::Unreadable(_) => {
            "project_store_unwritable"
        }
        StoreError::Refused(refused) => refused.code(),
    }
}

/// What a model proposes for the project's memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposed {
    /// A fact or a convention.
    pub kind: Kind,
    /// The entry, in a sentence or two.
    pub text: String,
    /// Where it was learned.
    pub evidence: String,
    /// A test that shows it still holds. Stored and shown, never run here.
    pub check: Option<Check>,
    /// The session it was made in.
    pub session: Option<SessionId>,
}

/// What became of a proposal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProposalOutcome {
    /// It is stored as proposed, waiting for the user's review.
    Stored,
    /// The same entry is already known, in whatever standing: accepted,
    /// waiting, or turned down. Nothing was added.
    AlreadyKnown,
}

/// Every entry of a project, with the standing each has for this user, as
/// the two files were at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    private: PrivateState,
    shared: Vec<Entry>,
    entries: Vec<Entry>,
    problems: Vec<String>,
    /// The private store could not be read as it is: what stands in its
    /// place feeds the prompt and never the safe list.
    degraded: bool,
    /// The shared file could not be read as it is, and what an earlier
    /// reading held of it stands in its place: that feeds the prompt, and
    /// none of it the safe list.
    shared_stands_in: bool,
    private_stamp: FileStamp,
    shared_stamp: FileStamp,
    /// When the stamps were taken, by the project's clock: a file modified
    /// within two seconds of it is unsettled, and its stamp proves nothing
    /// ([`Project::is_current`]).
    taken: UtcTime,
}

impl Snapshot {
    /// Whether either file was modified within two seconds of when the
    /// snapshot was taken: its stamp then proves nothing.
    fn unsettled(&self) -> bool {
        self.private_stamp.is_unsettled_at(self.taken)
            || self.shared_stamp.is_unsettled_at(self.taken)
    }

    /// Every entry: the private store's in its order, then the shared
    /// file's in its order.
    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The entry with this id.
    #[must_use]
    pub fn find(&self, id: &EntryId) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.id == *id)
    }

    /// What is wrong with the project's files, each in a sentence, with
    /// what is used in the file's place.
    #[must_use]
    pub fn problems(&self) -> &[String] {
        &self.problems
    }

    /// Every entry as the protocol shows it.
    #[must_use]
    pub fn listing(&self) -> Vec<wire::ProjectEntry> {
        self.entries.iter().map(Entry::to_wire).collect()
    }

    /// The entries in use at `now`: what the prompt holds.
    pub fn in_use(&self, now: UtcTime) -> impl Iterator<Item = &Entry> {
        self.entries.iter().filter(move |entry| entry.in_use(now))
    }

    /// What the person's key finds this snapshot's ledger to accept, at
    /// the project's key `key`, less the withdrawals: `check` is the core's
    /// check of the signature (`cineris_policy::signed`, with the person's
    /// verifier, over `statement_of` of the view it is given). The only way
    /// to an [`Accepted`] that grants.
    ///
    /// A ledger copied from another project is checked at this project's
    /// key and fails; one signed by another key fails; a store of version
    /// 1 has none, and a store that could not be read as it is grants
    /// nothing whatever its ledger says.
    #[must_use]
    pub fn judge(
        &self,
        key: &ProjectKey,
        check: impl FnOnce(&ApprovalProposal, &str) -> bool,
    ) -> Accepted {
        judge(&self.private, key, check)
    }

    /// The ledger as the file holds it, checked by no one.
    #[must_use]
    pub fn ledger(&self) -> Option<&Ledger> {
        self.private.ledger.as_ref()
    }

    /// The acceptances taken away since the ledger was signed.
    #[must_use]
    pub fn withdrawals(&self) -> &[Withdrawal] {
        &self.private.withdrawals
    }

    /// Whether the private store was written by a version of Cineris that
    /// signed nothing (version 1): nothing of it counts as accepted.
    #[must_use]
    pub fn is_older(&self) -> bool {
        self.private.older
    }

    /// The entries the file says are accepted commands and that `accepted`
    /// does not name as they are now: shown as "not signed: not counting".
    /// They ask, and are run as no check, until the person accepts them
    /// again with their password.
    pub fn not_counting<'a>(
        &'a self,
        now: UtcTime,
        accepted: &'a Accepted,
    ) -> impl Iterator<Item = &'a Entry> {
        let counting: Vec<EntryId> = self
            .runs_unasked(now, accepted)
            .map(|entry| entry.id.clone())
            .collect();
        self.entries
            .iter()
            .filter(move |entry| entry.would_run_unasked(now) && !counting.contains(&entry.id))
    }

    /// The command entries that run without asking at `now`: in use,
    /// accepted by this user as the file says, **and named at their content
    /// hash by the ledger the person's key signed** (`accepted`, from
    /// [`judge`](Self::judge) of this snapshot). With an [`Accepted`] of
    /// another reading, or [`Accepted::nothing`], none (finding H6 of the
    /// signed approvals' second pull request: what the model can write is
    /// no one's word).
    ///
    /// **None while the private store cannot be read as it is**
    /// ([`is_degraded`](Self::is_degraded)): the state that stands in its
    /// place is an older one, and the file that cannot be read may hold the
    /// edit that turned a command off.
    ///
    /// **And none of the shared file's while that cannot be read as it
    /// is,** for the same reason: what stands in its place is what an
    /// earlier reading held, and the file as it is now may be the one an
    /// entry was taken out of. An older reading handed on from one load to
    /// the next would otherwise keep a removed command on the safe list
    /// for as long as the file stayed unreadable (found by the focused
    /// read of the rules' hand-over, step 17).
    pub fn runs_unasked<'a>(
        &'a self,
        now: UtcTime,
        accepted: &'a Accepted,
    ) -> impl Iterator<Item = &'a Entry> {
        let degraded = self.degraded;
        let shared_stands_in = self.shared_stands_in;
        let judged = accepted.is_signed()
            && accepted.is_of(self.private.ledger.as_ref(), &self.private.withdrawals);
        self.entries.iter().filter(move |entry| {
            judged
                && !degraded
                && !(shared_stands_in && entry.scope == Scope::Shared)
                && entry.would_run_unasked(now)
                && match entry.scope {
                    Scope::Private => accepted.names(&entry.id, &entry.content_hash()),
                    Scope::Shared => accepted.names_shared(&entry.content_hash()),
                }
        })
    }

    /// Whether the private store could not be read as it is when this was
    /// loaded, so that an older state stands in its place.
    #[must_use]
    pub fn is_degraded(&self) -> bool {
        self.degraded
    }

    /// Whether an entry of the private store is past its expiry at `now`
    /// and still marked active: [`Project::lapse`] then has work to do.
    #[must_use]
    pub fn has_lapsed(&self, now: UtcTime) -> bool {
        self.private
            .entries
            .iter()
            .any(|entry| entry.status == Status::Active && entry.is_expired(now))
    }
}

/// What a change left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Updated {
    /// The project's knowledge after the change.
    pub snapshot: Snapshot,
    /// The entries that are new or changed, as they now are.
    pub changed: Vec<Entry>,
    /// The ids of the entries that are gone. An entry moved to the shared
    /// file is gone under its old id and new under its shared one.
    pub removed: Vec<EntryId>,
}

/// One project's knowledge.
#[derive(Debug, Clone)]
pub struct Project {
    store: Store,
    root: PathBuf,
    clock: SharedClock,
}

/// What reading the shared file gave.
enum SharedRead {
    Absent,
    Entries(SharedFile, String),
    Problem(Problem),
}

impl Project {
    /// The knowledge of the project whose private store is `store_file`
    /// (`StateDir::knowledge_file` for the project's key) and whose
    /// workspace root is `root`. Touches nothing.
    #[must_use]
    pub fn new(
        store_file: impl Into<PathBuf>,
        root: impl Into<PathBuf>,
        clock: SharedClock,
    ) -> Self {
        Self {
            store: Store::new(store_file, SharedClock::clone(&clock)),
            root: root.into(),
            clock,
        }
    }

    /// The private store.
    #[must_use]
    pub fn store(&self) -> &Store {
        &self.store
    }

    /// The shared file: `<workspace>/.cineris/profile.toml`.
    #[must_use]
    pub fn shared_file(&self) -> PathBuf {
        self.root.join(".cineris").join("profile.toml")
    }

    /// The time now, by the project's clock.
    #[must_use]
    pub fn now(&self) -> UtcTime {
        self.clock.now()
    }

    fn read_shared(&self) -> SharedRead {
        let problem = |message: String| SharedRead::Problem(Problem::new(SHARED_NAME, message));
        let directory = self.root.join(".cineris");
        match std::fs::symlink_metadata(&directory) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return SharedRead::Absent;
            }
            Err(error) => return problem(error.to_string()),
            Ok(found) if found.file_type().is_symlink() => {
                return problem(
                    "`.cineris` is a link, and the shared profile is read only from a directory \
                     of the workspace itself"
                        .to_owned(),
                );
            }
            Ok(found) if !found.is_dir() => return SharedRead::Absent,
            Ok(_) => {}
        }
        match read_bounded(&self.shared_file()) {
            Ok(None) => SharedRead::Absent,
            Ok(Some(Ok(text))) => match parse_shared(&text, SHARED_NAME) {
                Ok(entries) => SharedRead::Entries(entries, text),
                Err(problem) => SharedRead::Problem(problem),
            },
            Ok(Some(Err(message))) => problem(message),
            Err(error) => problem(error.to_string()),
        }
    }

    /// Reads both files. It never fails: a file that cannot be read as it
    /// is, is reported in [`Snapshot::problems`], and what `previous` held
    /// of it is used in its place (for the private store, the good copy
    /// when there is no `previous`).
    #[must_use]
    pub fn load(&self, previous: Option<&Snapshot>) -> Snapshot {
        // Before either stamp, so that no stamp is of a moment after it.
        let taken = self.now();
        let loaded = self.store.load();
        let mut problems = Vec::new();
        let degraded = loaded.problem.is_some();
        let private = match (&loaded.problem, previous) {
            (None, _) => loaded.state,
            (Some(problem), Some(previous)) => {
                problems.push(format!(
                    "{problem}. What was read of it before is still used, and nothing is written \
                     to it until it is put right."
                ));
                previous.private.clone()
            }
            (Some(problem), None) => {
                problems.push(match loaded.source {
                    Source::GoodCopy => format!(
                        "{problem}. The copy of Cineris's last write, `{}`, is used in its \
                         place, and nothing is written until the file is put right.",
                        display_name(&self.store.good_copy())
                    ),
                    Source::File | Source::Nothing => format!(
                        "{problem}. Nothing of it is used, and nothing is written to it until it \
                         is put right."
                    ),
                });
                loaded.state
            }
        };
        // The stamp before the read, so that a change between the two is
        // seen at the next look.
        let shared_stamp = FileStamp::of(&self.shared_file());
        let (shared, shared_stands_in) = self.shared_or(previous, &mut problems);
        snapshot(
            private,
            shared,
            problems,
            (degraded, shared_stands_in),
            loaded.stamp,
            shared_stamp,
            taken,
        )
    }

    /// The shared file's entries, or what `previous` held of it when it
    /// cannot be read as it is, with what is wrong added to `problems`.
    /// And whether it is the earlier reading that stands in.
    fn shared_or(
        &self,
        previous: Option<&Snapshot>,
        problems: &mut Vec<String>,
    ) -> (Vec<Entry>, bool) {
        match self.read_shared() {
            SharedRead::Absent => (Vec::new(), false),
            SharedRead::Entries(shared, _) => {
                problems.extend(shared.left_out);
                (shared.entries, false)
            }
            SharedRead::Problem(problem) => match previous {
                Some(previous) => {
                    problems.push(format!(
                        "{problem}. What was read of it before is still used, and none of its \
                         commands runs without asking until it is put right."
                    ));
                    (previous.shared.clone(), true)
                }
                None => {
                    problems.push(format!("{problem}. Nothing of it is used."));
                    (Vec::new(), false)
                }
            },
        }
    }

    /// Whether `snapshot` is still the files': both look as they did when
    /// it was read, and neither had been modified within two seconds of
    /// that (`cineris_base::UNSETTLED_WINDOW`). Two `stat` calls. `false`
    /// means [`load`](Self::load) should be called again.
    ///
    /// A stamp is the modification time and the size (on Unix the file
    /// and its change time too), and a second write of the same size in
    /// the same step of the file system's clock leaves it as it was. So a
    /// file written just before the snapshot is read again at every look
    /// until two seconds have passed since, as the configuration's reload
    /// does (`cineris_base::WatchList`): a rewrite of the same size within
    /// one clock step is not missed, and only how often the files are read
    /// changes.
    #[must_use]
    pub fn is_current(&self, snapshot: &Snapshot) -> bool {
        self.looks_as_read(snapshot) && !snapshot.unsettled()
    }

    /// Whether both files look as they did when `snapshot` was read, by
    /// their stamps alone: two `stat` calls. A snapshot just read looks as
    /// read even when a file in it is unsettled: this is the question
    /// whether another change came after it, and
    /// [`is_current`](Self::is_current) the question whether to read the
    /// files again.
    #[must_use]
    pub fn looks_as_read(&self, snapshot: &Snapshot) -> bool {
        self.store.stamp() == snapshot.private_stamp
            && FileStamp::of(&self.shared_file()) == snapshot.shared_stamp
    }

    /// The snapshot after a change to the private store whose state is
    /// `private`, and which looked like `private_stamp` while the change
    /// still held the lock. Taken any later, the stamp could be of another
    /// process's change beside this one's state, and that change (a command
    /// turned off) would never be seen.
    pub(crate) fn after(
        &self,
        private: PrivateState,
        private_stamp: FileStamp,
        previous: Option<&Snapshot>,
    ) -> Snapshot {
        cineris_base::hook::point(BEFORE_THE_SNAPSHOT);
        let taken = self.now();
        let shared_stamp = FileStamp::of(&self.shared_file());
        let mut problems = Vec::new();
        let (shared, shared_stands_in) = self.shared_or(previous, &mut problems);
        // A change was just written, so the store is one this build reads.
        snapshot(
            private,
            shared,
            problems,
            (false, shared_stands_in),
            private_stamp,
            shared_stamp,
            taken,
        )
    }

    /// Applies a user's changes that grant nothing, then adds the entries
    /// the user wrote, all or nothing, under the store's lock: a fact, a
    /// convention or a flaky test accepted, edited, added or promoted, and
    /// any entry disabled or deleted. A command disabled or deleted is
    /// withdrawn from the ledger at once, unsigned (`crate::ledger`).
    /// `previous` is the snapshot the caller holds, for what it kept of a
    /// shared file that is invalid now.
    ///
    /// A change that grants (a command accepted, added, edited or
    /// promoted) is refused here: it is signed, through
    /// [`prepare`](Self::prepare) and [`commit`](Self::commit).
    ///
    /// # Errors
    ///
    /// When any change is refused, or the store cannot be read as it is or
    /// written. Nothing is changed then.
    pub fn update(
        &self,
        changes: &[wire::EntryChange],
        add: &[wire::NewEntry],
        previous: Option<&Snapshot>,
    ) -> Result<Updated, UpdateError> {
        let (touched, private, stamp) = self.store.change(|state, now| {
            let before = state.withdrawals.len();
            let outcome = self.run(state, (changes, add), now, None, true, |_, outcome| {
                if outcome.effects.is_empty() {
                    Ok(())
                } else {
                    Err(ChangeError::NotSigned(SIGNED_GRANT.to_owned()))
                }
            })?;
            let touched = !outcome.changed.is_empty()
                || !outcome.removed.is_empty()
                || state.withdrawals.len() != before;
            Ok::<_, ChangeError>(((outcome.changed, outcome.removed), touched))
        })?;
        Ok(self.updated(touched, private, stamp, previous))
    }

    /// Stores a model's proposal as proposed: it waits for the user, and
    /// nothing here can make it active.
    ///
    /// # Errors
    ///
    /// When the store is full of proposals, cannot be read as it is, or
    /// cannot be written.
    pub fn propose(
        &self,
        proposal: Proposed,
        previous: Option<&Snapshot>,
    ) -> Result<(ProposalOutcome, Updated), UpdateError> {
        if !matches!(proposal.kind, Kind::Fact | Kind::Convention) {
            return Err(StoreError::Refused(ChangeError::Invalid(
                "a proposal is a fact or a convention".to_owned(),
            )));
        }
        let shared = match self.read_shared() {
            SharedRead::Entries(shared, _) => shared.entries,
            SharedRead::Absent => Vec::new(),
            SharedRead::Problem(_) => previous
                .map(|previous| previous.shared.clone())
                .unwrap_or_default(),
        };
        let ((outcome, id), private, stamp) = self.store.change(|state, now| {
            let text = one_spaced(&proposal.text);
            let known = state
                .entries
                .iter()
                .chain(&shared)
                .any(|entry| entry.kind == proposal.kind && one_spaced(&entry.text) == text);
            if known {
                return Ok(((ProposalOutcome::AlreadyKnown, None), false));
            }
            let waiting = state
                .entries
                .iter()
                .filter(|entry| {
                    entry.status == Status::Proposed && entry.basis == Some(Basis::Proposed)
                })
                .count();
            if waiting >= MAX_PENDING_PROPOSALS {
                return Err(ChangeError::Full(format!(
                    "{waiting} proposals for this project's memory wait for the user's review, \
                     and no more are taken until some are reviewed"
                )));
            }
            room(state)?;
            let mut entry = Entry::written(state.take_id(), Scope::Private, proposal.kind, text);
            entry.status = Status::Proposed;
            entry.basis = Some(Basis::Proposed);
            entry.learned = Some(Learned {
                session: proposal.session.clone(),
                item: None,
                at: now,
            });
            entry.evidence = Some(proposal.evidence.trim().to_owned());
            entry.check.clone_from(&proposal.check);
            entry.validate().map_err(ChangeError::Invalid)?;
            let id = entry.id.clone();
            state.entries.push(entry);
            Ok(((ProposalOutcome::Stored, Some(id)), true))
        })?;
        let snapshot = self.after(private, stamp, previous);
        let changed = id
            .and_then(|id| snapshot.find(&id).cloned())
            .into_iter()
            .collect();
        Ok((
            outcome,
            Updated {
                snapshot,
                changed,
                removed: Vec::new(),
            },
        ))
    }

    /// Takes every learned entry that is past its expiry out of use: it is
    /// disabled and marked as lapsed, and no longer accepted. A new
    /// observation or the user's `accept` brings it back.
    ///
    /// # Errors
    ///
    /// When the store cannot be read as it is or written.
    pub fn lapse(&self, previous: Option<&Snapshot>) -> Result<Updated, UpdateError> {
        let (ids, private, stamp) = self.store.change(|state, now| {
            let mut ids = Vec::new();
            for entry in &mut state.entries {
                if entry.status == Status::Active && entry.is_expired(now) {
                    entry.status = Status::Disabled;
                    entry.lapsed = Some(now);
                    entry.accepted = None;
                    ids.push(entry.id.clone());
                }
            }
            // A lapsed command is withdrawn: an accept brings it back, with
            // the person's password.
            for id in &ids {
                state.withdraw(id);
            }
            let changed = !ids.is_empty();
            Ok::<_, ChangeError>((ids, changed))
        })?;
        let snapshot = self.after(private, stamp, previous);
        let changed = ids
            .iter()
            .filter_map(|id| snapshot.find(id).cloned())
            .collect();
        Ok(Updated {
            snapshot,
            changed,
            removed: Vec::new(),
        })
    }

    /// Writes the shared file, in a `.cineris` that is a directory of the
    /// workspace itself, made if it is missing.
    fn write_shared(&self, text: &str) -> Result<(), ChangeError> {
        let refused = |message: String| ChangeError::Shared(format!("`{SHARED_NAME}`: {message}"));
        let directory = self.root.join(".cineris");
        match std::fs::symlink_metadata(&directory) {
            Ok(found) if found.file_type().is_symlink() || !found.is_dir() => {
                return Err(refused(
                    "`.cineris` is not a directory of the workspace itself, so nothing is written \
                     there"
                        .to_owned(),
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                std::fs::create_dir(&directory).map_err(|error| refused(error.to_string()))?;
            }
            Err(error) => return Err(refused(error.to_string())),
        }
        let options = AtomicWriteOptions {
            follow_links: false,
            ..AtomicWriteOptions::default()
        };
        write_atomic(&self.shared_file(), text.as_bytes(), &options, &*self.clock)
            .map_err(|error| refused(error.to_string()))
    }
}

/// The point of a change where the store is written and its lock let go,
/// before the snapshot that follows is put together: a test holds it
/// (`cineris_base::hook`) to let another process change the store there.
pub const BEFORE_THE_SNAPSHOT: &str =
    "cineris-knowledge: a change is written, before the snapshot that follows it";

/// The point of a `promote` where the shared file has been read and
/// checked and is about to be written: a test holds it to plant a link
/// there.
pub const BEFORE_THE_SHARED_WRITE: &str =
    "cineris-knowledge: the shared file is read, before it is written";

/// A path as a message names it: its last name.
fn display_name(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.display().to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// How much of the store's size is kept for the changes that only narrow
/// or decide: turning an entry off, marking one lapsed, a decision about a
/// shared entry. A new entry is refused once the store is within this of
/// its cap, so that a full store can still be told to use less.
pub const RESERVED_BYTES: u64 = 32 * 1024;

/// Whether the store has room for one more entry: under its cap on
/// entries, and with [`RESERVED_BYTES`] of its size left.
pub(crate) fn room(state: &PrivateState) -> Result<(), ChangeError> {
    if state.entries.len() >= MAX_PRIVATE_ENTRIES {
        return Err(ChangeError::Full(format!(
            "this project's store holds {MAX_PRIVATE_ENTRIES} entries, the most it may: delete \
             some with `cineris project delete`"
        )));
    }
    let bytes = write_private(state).len() as u64;
    if bytes + RESERVED_BYTES > MAX_FILE_BYTES {
        return Err(ChangeError::Full(format!(
            "this project's store is {bytes} bytes, and takes no new entry within \
             {RESERVED_BYTES} bytes of the {MAX_FILE_BYTES} it may be: delete some entries with \
             `cineris project delete`"
        )));
    }
    Ok(())
}

/// Puts the two files together: each shared entry with what this user
/// decided about it.
fn snapshot(
    private: PrivateState,
    shared: Vec<Entry>,
    problems: Vec<String>,
    (degraded, shared_stands_in): (bool, bool),
    private_stamp: FileStamp,
    shared_stamp: FileStamp,
    taken: UtcTime,
) -> Snapshot {
    let mut entries = private.entries.clone();
    let own: BTreeSet<[u8; 32]> = private
        .entries
        .iter()
        .map(|entry| *entry.content_hash().as_bytes())
        .collect();
    for entry in &shared {
        let hash = entry.content_hash();
        // The user's own copy of the same entry stands for it: a promote
        // that stopped between its two writes leaves one in each file.
        if own.contains(hash.as_bytes()) {
            continue;
        }
        entries.push(standing(entry, &private, &hash));
    }
    Snapshot {
        private,
        shared,
        entries,
        problems,
        degraded,
        shared_stands_in,
        private_stamp,
        shared_stamp,
        taken,
    }
}

/// A shared entry with the standing this user gave it: a proposal until
/// they decide.
fn standing(entry: &Entry, private: &PrivateState, hash: &ContentHash) -> Entry {
    let mut entry = entry.clone();
    entry.accepted = None;
    match private.decision(hash) {
        Some(decision) if decision.status == Status::Active => {
            entry.status = Status::Active;
            entry.accepted = Some(decision.at);
            entry.confirmed = Some(decision.at);
        }
        Some(_) => entry.status = Status::Disabled,
        None => entry.status = Status::Proposed,
    }
    entry
}

/// What a change does to the ledger, as [`Work`] found it: a change of a
/// command entry that grants. Nothing else of a change is signed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Effect {
    /// The private entry `id` is accepted at `hash`: an accept, an add, or
    /// an edit of the entry that had `edit_of`.
    Accept {
        id: EntryId,
        hash: ContentHash,
        edit_of: Option<ContentHash>,
    },
    /// The shared entry with `hash` is accepted: an accept, or a promote.
    AcceptShared { hash: ContentHash },
    /// The private entry `id` leaves the store for the shared file, where
    /// its content hash is `to`.
    Leaves { id: EntryId, to: ContentHash },
}

/// One `update`, in progress.
struct Work<'a> {
    state: &'a mut PrivateState,
    /// The shared file's entries, or why it cannot be read.
    shared: Result<Vec<Entry>, Problem>,
    /// The shared file's text, with what this update adds to it.
    shared_text: Option<String>,
    appended: bool,
    changed: Vec<EntryId>,
    removed: Vec<EntryId>,
    now: UtcTime,
    /// What the person's key found accepted, for a change that is signed:
    /// `None` for one that is not, which grants nothing.
    verified: Option<&'a Accepted>,
    /// What the changes do to the ledger.
    effects: Vec<Effect>,
    /// The entries an edit accepts afresh: they did not count, and the
    /// person is shown the whole entry as a new acceptance (finding H1).
    fresh: Vec<EntryId>,
    /// Each entry the changes grant, with the hash it had when it was
    /// shown.
    shown: Vec<(EntryId, ContentHash)>,
}

impl<'a> Work<'a> {
    fn new(
        state: &'a mut PrivateState,
        shared: (Result<Vec<Entry>, Problem>, Option<String>),
        now: UtcTime,
        verified: Option<&'a Accepted>,
    ) -> Self {
        Self {
            state,
            shared: shared.0,
            shared_text: shared.1,
            appended: false,
            changed: Vec::new(),
            removed: Vec::new(),
            now,
            verified,
            effects: Vec::new(),
            fresh: Vec::new(),
            shown: Vec::new(),
        }
    }

    fn touched(&mut self, id: &EntryId) {
        if !self.changed.contains(id) {
            self.changed.push(id.clone());
        }
    }

    fn private(&mut self, id: &EntryId) -> Option<&mut Entry> {
        self.state.entries.iter_mut().find(|entry| entry.id == *id)
    }

    /// The shared entry with this id.
    fn shared(&self, id: &EntryId) -> Result<Option<Entry>, ChangeError> {
        match &self.shared {
            Ok(entries) => Ok(entries.iter().find(|entry| entry.id == *id).cloned()),
            // An id of the shared file cannot be told from an unknown one
            // while the file cannot be read: say why.
            Err(problem) if id.as_str().starts_with("s_") => {
                Err(ChangeError::Shared(problem.to_string()))
            }
            Err(_) => Ok(None),
        }
    }

    /// Marks `entry` accepted now, as an accept does.
    fn accept_fields(entry: &mut Entry, now: UtcTime) {
        entry.status = Status::Active;
        entry.accepted = Some(now);
        entry.confirmed = Some(now);
        entry.lapsed = None;
        if entry.learned.is_some() {
            entry.expires = now.checked_add(entry.kind.lifetime());
        }
    }

    fn apply(&mut self, change: &wire::EntryChange) -> Result<(), ChangeError> {
        let id = &change.id;
        let now = self.now;
        match &change.action {
            wire::EntryAction::Accept => {
                if let Some(entry) = self.private(id) {
                    Self::accept_fields(entry, now);
                    if entry.grants() {
                        let hash = entry.content_hash();
                        self.effects.push(Effect::Accept {
                            id: id.clone(),
                            hash,
                            edit_of: None,
                        });
                        self.shown.push((id.clone(), hash));
                    }
                } else {
                    let entry = self
                        .shared(id)?
                        .ok_or_else(|| ChangeError::UnknownEntry(id.clone()))?;
                    let hash = entry.content_hash();
                    self.state.decide(hash, Status::Active, now);
                    if entry.grants() {
                        self.effects.push(Effect::AcceptShared { hash });
                        self.shown.push((id.clone(), hash));
                    }
                }
            }
            wire::EntryAction::Disable => {
                if let Some(entry) = self.private(id) {
                    entry.status = Status::Disabled;
                    entry.accepted = None;
                    // The user's own word: it is not learned again.
                    entry.lapsed = None;
                    // Narrowed at once, unsigned.
                    self.state.withdraw(id);
                } else {
                    let entry = self
                        .shared(id)?
                        .ok_or_else(|| ChangeError::UnknownEntry(id.clone()))?;
                    let hash = entry.content_hash();
                    self.state.decide(hash, Status::Disabled, now);
                    self.state.withdraw_shared(&hash);
                }
            }
            wire::EntryAction::Edit => {
                let text = one_spaced(change.text.as_deref().unwrap_or(""));
                if text.is_empty() {
                    return Err(ChangeError::Invalid(
                        "an edit needs the entry's new `text`".to_owned(),
                    ));
                }
                if text.chars().count() > MAX_TEXT {
                    return Err(ChangeError::Invalid(format!(
                        "the new text is {} characters long, and may be up to {MAX_TEXT}",
                        text.chars().count()
                    )));
                }
                let verified = self.verified;
                let Some(entry) = self.private(id) else {
                    return Err(self.not_private(id));
                };
                let old = entry.content_hash();
                entry.text = text;
                if entry.grants() {
                    // The membership is carried to the new text only while
                    // the entry counts now: its hash is the ledger's for it.
                    // Otherwise the edit is a fresh acceptance of what the
                    // entry now says, shown as one (finding H1: the model
                    // swapped the command of an entry that did not count,
                    // and the person fixing its text would sign that).
                    let carried = verified.is_some_and(|verified| verified.names(id, &old));
                    if !carried {
                        Self::accept_fields(entry, now);
                    }
                    let hash = entry.content_hash();
                    self.effects.push(Effect::Accept {
                        id: id.clone(),
                        hash,
                        edit_of: Some(old),
                    });
                    self.shown.push((id.clone(), old));
                    if !carried {
                        self.fresh.push(id.clone());
                    }
                }
            }
            wire::EntryAction::Delete => {
                if self.private(id).is_none() {
                    return Err(self.not_private(id));
                }
                self.state.withdraw(id);
                self.state.entries.retain(|entry| entry.id != *id);
                self.changed.retain(|changed| changed != id);
                self.removed.push(id.clone());
                return Ok(());
            }
            wire::EntryAction::Promote => return self.promote(id),
            other => return Err(ChangeError::UnknownAction(other.as_str().to_owned())),
        }
        self.touched(id);
        Ok(())
    }

    /// Why a change that is for a private entry cannot be made to `id`.
    fn not_private(&self, id: &EntryId) -> ChangeError {
        match self.shared(id) {
            Ok(Some(_)) => ChangeError::SharedReadOnly(id.clone()),
            Ok(None) => ChangeError::UnknownEntry(id.clone()),
            Err(error) => error,
        }
    }

    fn promote(&mut self, id: &EntryId) -> Result<(), ChangeError> {
        let now = self.now;
        let refused = |why: &str| ChangeError::NotPromotable {
            id: id.clone(),
            why: why.to_owned(),
        };
        let Some(entry) = self.private(id).map(|entry| entry.clone()) else {
            return Err(match self.shared(id)? {
                Some(_) => refused("it is in the shared file already"),
                None => ChangeError::UnknownEntry(id.clone()),
            });
        };
        if !entry.in_use(now) {
            return Err(refused("only an entry in use is shared; accept it first"));
        }
        if entry.grants() {
            // A command is promoted with its acceptance only where the
            // person's key accepted it, at what it says now: never on the
            // file's unsigned `accepted` (finding H1).
            match self.verified {
                None => return Err(ChangeError::NotSigned(SIGNED_GRANT.to_owned())),
                Some(verified) if !verified.names(id, &entry.content_hash()) => {
                    return Err(refused(
                        "your password has not accepted it as it is now; accept it first",
                    ));
                }
                Some(_) => {}
            }
        } else if !entry.is_accepted() {
            return Err(refused(
                "it became active by itself and you have not accepted it; accept it first",
            ));
        }
        if let Err(problem) = &self.shared {
            return Err(ChangeError::Shared(problem.to_string()));
        }
        // The entry as the shared file holds it, and this user's
        // acceptance of exactly that.
        let hash = {
            let mut shared = entry.clone();
            if let Some(command) = &mut shared.command {
                command.usual_ms = None;
            }
            shared.content_hash()
        };
        // A promote that stopped between its two writes left the entry in
        // the shared file already: this one finishes it, and adds nothing.
        let there = self
            .shared
            .as_ref()
            .is_ok_and(|entries| entries.iter().any(|held| held.content_hash() == hash));
        if !there {
            let text = append_shared(self.shared_text.as_deref(), &entry, SHARED_NAME).map_err(
                |error| match error {
                    AppendError::Full(problem) => ChangeError::SharedFull(problem.to_string()),
                    AppendError::Invalid(problem) => ChangeError::Shared(problem.to_string()),
                },
            )?;
            self.shared_text = Some(text);
            self.appended = true;
        }
        self.state.entries.retain(|held| held.id != *id);
        self.state.decide(hash, Status::Active, now);
        if entry.grants() {
            self.effects.push(Effect::Leaves {
                id: id.clone(),
                to: hash,
            });
            self.effects.push(Effect::AcceptShared { hash });
            self.shown.push((id.clone(), entry.content_hash()));
        }
        self.changed.retain(|changed| changed != id);
        self.removed.push(id.clone());
        self.changed.push(shared_id(&hash));
        Ok(())
    }

    fn add(&mut self, new: &wire::NewEntry) -> Result<(), ChangeError> {
        let kind = Kind::from_wire(&new.kind).ok_or_else(|| {
            ChangeError::Invalid(format!(
                "`{}` is not a kind of entry: command, convention, flaky or fact",
                new.kind.as_str()
            ))
        })?;
        room(self.state)?;
        let mut entry = Entry::written(
            self.state.take_id(),
            Scope::Private,
            kind,
            one_spaced(&new.text),
        );
        entry.command = new
            .command
            .as_ref()
            .map(command_from_wire)
            .transpose()
            .map_err(ChangeError::Invalid)?;
        entry.check = new
            .check
            .as_ref()
            .map(Check::from_wire)
            .transpose()
            .map_err(ChangeError::Invalid)?;
        entry.validate().map_err(ChangeError::Invalid)?;
        let hash = entry.content_hash();
        if let Some(known) = self
            .state
            .entries
            .iter()
            .find(|known| known.content_hash() == hash)
        {
            return Err(ChangeError::Invalid(format!(
                "this entry is already in the project's store, as `{}`",
                known.id
            )));
        }
        let id = entry.id.clone();
        if entry.grants() {
            self.effects.push(Effect::Accept {
                id: id.clone(),
                hash,
                edit_of: None,
            });
            self.shown.push((id.clone(), hash));
        }
        self.state.entries.push(entry);
        self.touched(&id);
        Ok(())
    }
}

/// Why a change that grants was refused unsigned.
pub(crate) const SIGNED_GRANT: &str = "accepting a command, adding one, editing one or promoting \
     one lets it run without asking, and is signed with your approvals password: nothing was \
     changed";

/// What a change came to, before it is written.
struct Outcome {
    changed: Vec<EntryId>,
    removed: Vec<EntryId>,
    effects: Vec<Effect>,
    fresh: Vec<EntryId>,
    shown: Vec<(EntryId, ContentHash)>,
}

impl Project {
    /// The shared file's entries and text for a change, or why it cannot be
    /// read.
    fn shared_for_change(&self) -> (Result<Vec<Entry>, Problem>, Option<String>) {
        match self.read_shared() {
            SharedRead::Absent => (Ok(Vec::new()), None),
            SharedRead::Entries(shared, text) => (Ok(shared.entries), Some(text)),
            SharedRead::Problem(problem) => (Err(problem), None),
        }
    }

    /// Applies `changes` and then `add` to `state`, with `verified` for a
    /// change that is signed; `finish` then has the last word on the state
    /// before anything is written, and with `write` the shared file is
    /// written last, once the store is known to take the change.
    fn run(
        &self,
        state: &mut PrivateState,
        (changes, add): (&[wire::EntryChange], &[wire::NewEntry]),
        now: UtcTime,
        verified: Option<&Accepted>,
        write: bool,
        finish: impl FnOnce(&mut PrivateState, &Outcome) -> Result<(), ChangeError>,
    ) -> Result<Outcome, ChangeError> {
        let shared = self.shared_for_change();
        let mut work = Work::new(state, shared, now, verified);
        for change in changes {
            work.apply(change)?;
        }
        for new in add {
            work.add(new)?;
        }
        let appended = work.appended;
        let shared_text = work.shared_text.take();
        let outcome = Outcome {
            changed: std::mem::take(&mut work.changed),
            removed: std::mem::take(&mut work.removed),
            effects: std::mem::take(&mut work.effects),
            fresh: std::mem::take(&mut work.fresh),
            shown: std::mem::take(&mut work.shown),
        };
        finish(work.state, &outcome)?;
        // The shared file last, once every change is known to be good: a
        // failure here leaves both files as they were.
        if write
            && appended
            && let Some(text) = &shared_text
        {
            // And only once the store is known to take the change: a store
            // that would refuse it must refuse before the repository's file
            // is written.
            match crate::store::writable(work.state) {
                Ok(_) => {}
                Err(Unwritable::Full(message)) => return Err(ChangeError::Full(message)),
                Err(Unwritable::Unreadable(problem)) => {
                    return Err(ChangeError::Invalid(format!(
                        "the change would leave a store that could not be read again \
                         ({problem}), so it was not made"
                    )));
                }
            }
            cineris_base::hook::point(BEFORE_THE_SHARED_WRITE);
            self.write_shared(text)?;
        }
        Ok(outcome)
    }

    /// The snapshot and what changed, after a change was written.
    fn updated(
        &self,
        (changed, removed): (Vec<EntryId>, Vec<EntryId>),
        private: PrivateState,
        stamp: FileStamp,
        previous: Option<&Snapshot>,
    ) -> Updated {
        let snapshot = self.after(private, stamp, previous);
        let changed = changed
            .into_iter()
            .filter_map(|id| snapshot.find(&id).cloned())
            .collect();
        Updated {
            snapshot,
            changed,
            removed,
        }
    }

    /// Works out a change that grants, against the ledger as `check`, the
    /// core's check of the person's signature, finds it, at the project's
    /// key `key` the session computes: what the ledger would then hold, and
    /// what the person reads before they sign ([`Prepared`]). Writes
    /// nothing. `floor` is the lowest revision a signed ledger of this
    /// project may have in the process (the core's mark against a ledger
    /// put back): the next revision is past it.
    ///
    /// The ledger after the change is made only from what `check` found,
    /// less the withdrawals, with the change: never from the file's
    /// unsigned entries, their `accepted` fields, or hashes made again from
    /// what an entry now says (the review of the calls of the second pull
    /// request). A ledger that does not check is dropped, and the summary
    /// says so.
    ///
    /// # Errors
    ///
    /// When a change is refused, or the store cannot be read as it is.
    pub fn prepare(
        &self,
        changes: &[wire::EntryChange],
        add: &[wire::NewEntry],
        key: &ProjectKey,
        check: impl FnOnce(&ApprovalProposal, &str) -> bool,
        floor: u64,
    ) -> Result<Prepared, UpdateError> {
        let (prepared, _, _) = self.store.change(|state, now| {
            let verified = judge(state, key, check).at_floor(floor);
            let base = (state.ledger.clone(), state.withdrawals.clone());
            let base_next = (!add.is_empty()).then(|| state.next_number());
            let mut after = state.clone();
            let outcome = self.run(
                &mut after,
                (changes, add),
                now,
                Some(&verified),
                false,
                |_, _| Ok(()),
            )?;
            let shared = match self.read_shared() {
                SharedRead::Entries(shared, _) => shared.entries,
                _ => Vec::new(),
            };
            let prepared = prepare_ledger(
                key,
                (base, base_next),
                &verified,
                (state, &after),
                &shared,
                outcome,
                (changes, add),
                floor,
            )?;
            Ok::<_, ChangeError>((prepared, false))
        })?;
        Ok(prepared)
    }

    /// The fold of the withdrawals into the ledger, to sign at the person's
    /// password (call A of the second pull request): the ledger as `check`
    /// finds it, less what was withdrawn since, at the next revision. It
    /// only removes, and its summary names each acceptance it takes away
    /// for good. `None` when nothing is withdrawn, or the ledger does not
    /// check (it counts for nothing already).
    ///
    /// # Errors
    ///
    /// When the store cannot be read as it is.
    pub fn prepare_fold(
        &self,
        key: &ProjectKey,
        check: impl FnOnce(&ApprovalProposal, &str) -> bool,
        floor: u64,
    ) -> Result<Option<Prepared>, UpdateError> {
        let (prepared, _, _) = self.store.change(|state, _| {
            if state.withdrawals.is_empty() {
                return Ok::<_, ChangeError>((None, false));
            }
            // A ledger put back from before a later signed write is no
            // base: folding it would sign again what was taken away.
            let verified = judge(state, key, check).at_floor(floor);
            if !verified.is_signed() {
                return Ok((None, false));
            }
            let base = (state.ledger.clone(), state.withdrawals.clone());
            let outcome = Outcome {
                changed: Vec::new(),
                removed: Vec::new(),
                effects: Vec::new(),
                fresh: Vec::new(),
                shown: Vec::new(),
            };
            let shared = match self.read_shared() {
                SharedRead::Entries(shared, _) => shared.entries,
                _ => Vec::new(),
            };
            Ok((
                Some(prepare_ledger(
                    key,
                    (base, None),
                    &verified,
                    (state, state),
                    &shared,
                    outcome,
                    (&[], &[]),
                    floor,
                )?),
                false,
            ))
        })?;
        Ok(prepared)
    }

    /// Writes what `prepared` worked out, with `signature`, the person's
    /// over [`Prepared::view`], which the core has checked: the changes
    /// again, on the file as it is under the lock, and the ledger the
    /// person signed. The withdrawals the new ledger accounts for are
    /// cleared: those of the base, which the commit is refused without.
    ///
    /// # Errors
    ///
    /// [`ChangeError::Moved`] when the ledger, the withdrawals, the counter
    /// of a change that adds, or what the change grants differ from what
    /// `prepared` was worked out against (ask again); otherwise as
    /// [`update`](Self::update). Nothing is written in any of them.
    pub fn commit(
        &self,
        prepared: &Prepared,
        signature: &str,
        previous: Option<&Snapshot>,
    ) -> Result<Updated, UpdateError> {
        if !crate::ledger::is_signature(signature) {
            return Err(StoreError::Refused(ChangeError::NotSigned(
                "the signature is not 128 lowercase hexadecimal digits: nothing was changed"
                    .to_owned(),
            )));
        }
        let (touched, private, stamp) = self.store.change(|state, now| {
            if state.ledger != prepared.base.0
                || state.withdrawals != prepared.base.1
                || prepared
                    .base_next
                    .is_some_and(|next| next != state.next_number())
            {
                return Err(ChangeError::Moved);
            }
            let outcome = self.run(
                state,
                (&prepared.changes, &prepared.add),
                now,
                Some(&prepared.verified),
                true,
                |state, outcome| {
                    if outcome.effects != prepared.effects {
                        return Err(ChangeError::Moved);
                    }
                    state.ledger = Some(Ledger {
                        key: prepared.key.as_str().to_owned(),
                        revision: prepared.revision,
                        accepted: prepared.accepted.clone(),
                        decisions: prepared.decisions.clone(),
                        signature: Some(signature.to_owned()),
                    });
                    // Each of the base's withdrawals is in the ledger
                    // signed, or out of it: what the change itself withdrew
                    // was worked out with it.
                    state.withdrawals.clear();
                    Ok(())
                },
            )?;
            Ok::<_, ChangeError>(((outcome.changed, outcome.removed), true))
        })?;
        Ok(self.updated(touched, private, stamp, previous))
    }

    /// Takes the acceptance off the ledger at a reset of the person's key
    /// (`cineris approvals reset`; call 3 of the second pull request): the
    /// ledger keeps its revision and names nothing, unsigned, and the
    /// withdrawals go with what they withdrew. Every entry stays as it is:
    /// each command accepted asks again until it is accepted again with the
    /// new password. Says whether the ledger named anything or carried a
    /// signature.
    ///
    /// # Errors
    ///
    /// When the store cannot be read as it is or written.
    pub fn strip_ledger(&self) -> Result<bool, UpdateError> {
        let (had, _, _) = self.store.change(|state, _| {
            let Some(ledger) = &mut state.ledger else {
                let had = !state.withdrawals.is_empty();
                state.withdrawals.clear();
                return Ok::<_, ChangeError>((false, had));
            };
            let had = ledger.signature.is_some()
                || !ledger.accepted.is_empty()
                || !ledger.decisions.is_empty();
            ledger.signature = None;
            ledger.accepted.clear();
            ledger.decisions.clear();
            let withdrawn = !state.withdrawals.is_empty();
            state.withdrawals.clear();
            Ok((had, had || withdrawn))
        })?;
        Ok(had)
    }
}

/// What `prepared`'s ledger holds, and the lines the person reads, from
/// what the key found (`verified`), the state after the change (`after`),
/// the shared file's entries, and what the change does.
#[allow(
    clippy::too_many_arguments,
    reason = "one place that puts a proposal together, from what prepare and the fold read"
)]
fn prepare_ledger(
    key: &ProjectKey,
    (base, base_next): ((Option<Ledger>, Vec<Withdrawal>), Option<u64>),
    verified: &Accepted,
    (before, after): (&PrivateState, &PrivateState),
    shared: &[Entry],
    outcome: Outcome,
    (changes, add): (&[wire::EntryChange], &[wire::NewEntry]),
    floor: u64,
) -> Result<Prepared, ChangeError> {
    // What the key found, less every withdrawal, those the change makes
    // among them: the fold comes first, so that a withdrawal planted by
    // another program cannot cancel the person's yes.
    let mut private: BTreeSet<(EntryId, ContentHash)> = verified.private().cloned().collect();
    let mut decisions: BTreeSet<ContentHash> = verified.shared().copied().collect();
    for withdrawal in &after.withdrawals {
        match withdrawal {
            Withdrawal::Private { id, hash } => {
                private.remove(&(id.clone(), *hash));
            }
            Withdrawal::Shared { hash } => {
                decisions.remove(hash);
            }
        }
    }
    for effect in &outcome.effects {
        match effect {
            Effect::Accept { id, hash, .. } => {
                private.retain(|(named, _)| named != id);
                private.insert((id.clone(), *hash));
            }
            Effect::AcceptShared { hash } => {
                decisions.insert(*hash);
            }
            Effect::Leaves { id, .. } => private.retain(|(named, _)| named != id),
        }
    }
    let revision = base
        .0
        .as_ref()
        .map_or(0, |ledger| ledger.revision)
        .max(verified.revision())
        .max(floor)
        .checked_add(1)
        .filter(|revision| *revision <= crate::file::MAX_NUMBER)
        .ok_or_else(|| {
            ChangeError::Full(format!(
                "this project's ledger of what you accepted is at the last revision a store may \
                 hold ({}), so that the next could not be read back: nothing was signed",
                crate::file::MAX_NUMBER
            ))
        })?;
    let (summary, preview) = summary_of(
        (&base.0, verified),
        (before, after),
        shared,
        &outcome,
        (&private, &decisions),
    );
    let mut places = Places::default();
    for entry in after.entries.iter().chain(&before.entries) {
        let place = (entry.id.clone(), entry.content_hash().to_hex());
        if !places.private.iter().any(|(named, _)| *named == place) {
            places.private.push((place, described(entry)));
        }
    }
    for entry in shared {
        let hash = entry.content_hash();
        places.shared.push((
            hash.to_hex(),
            format!(
                "the repository's entry {} still runs without asking: {}",
                shared_id(&hash),
                described(entry)
            ),
        ));
    }
    Ok(Prepared {
        key: key.clone(),
        changes: changes.to_vec(),
        add: add.to_vec(),
        base,
        base_next,
        verified: verified.clone(),
        effects: outcome.effects,
        revision,
        accepted: private.into_iter().collect(),
        decisions: decisions.into_iter().collect(),
        summary,
        preview,
        shown: outcome.shown,
        places,
    })
}

/// How a line of a proposal's summary that takes an acceptance away for
/// good begins.
const TAKEN_AWAY: &str = "take away for good";

/// An entry's command as the person reads it before they sign: the command
/// line, its folder and its purpose (finding H1).
fn described(entry: &Entry) -> String {
    match &entry.command {
        Some(command) => format!(
            "`{}`, run in {}, as the project's {} command",
            cineris_base::in_code(&command.run),
            command.cwd.as_deref().map_or_else(
                || "the workspace's root".to_owned(),
                |cwd| format!("`{}`", cineris_base::in_code(cwd))
            ),
            command.purpose.as_str()
        ),
        None => format!("\"{}\"", cineris_base::visible(&entry.text)),
    }
}

/// The lines a change's proposal says: what it accepts, every entry that
/// will run without asking after it, and what it takes away for good.
fn summary_of(
    (file, verified): (&Option<Ledger>, &Accepted),
    (before, after): (&PrivateState, &PrivateState),
    shared: &[Entry],
    outcome: &Outcome,
    (private, decisions): (&BTreeSet<(EntryId, ContentHash)>, &BTreeSet<ContentHash>),
) -> (Vec<String>, Vec<String>) {
    let mut lines = Vec::new();
    // As the change leaves it, or as it was before the change took it out
    // (a promote, a delete).
    let entry_of = |id: &EntryId| {
        after
            .entries
            .iter()
            .chain(&before.entries)
            .find(|entry| entry.id == *id)
    };
    let shared_of = |hash: &ContentHash| shared.iter().find(|entry| entry.content_hash() == *hash);
    if verified.is_put_back() {
        lines.push(
            "what this project's store says was accepted is an older copy than one already \
             signed in this process (put back from before a later signed write), and counts for \
             nothing: it is dropped, and only what this yes accepts is signed"
                .to_owned(),
        );
    } else if file.as_ref().is_some_and(Ledger::is_signed) && !verified.is_signed() {
        lines.push(
            "what this project's store says was accepted is not signed by your key, and counts \
             for nothing: it is dropped, and only what this yes accepts is signed"
                .to_owned(),
        );
    }
    if after.older {
        lines.push(
            "this project's store was written by an older version of Cineris, which signed \
             nothing: what it accepted is not counted, and only what this yes accepts is signed"
                .to_owned(),
        );
    }
    let mut named: BTreeSet<EntryId> = BTreeSet::new();
    let mut named_shared: BTreeSet<ContentHash> = BTreeSet::new();
    let mut preview = Vec::new();
    for effect in &outcome.effects {
        match effect {
            Effect::Accept { id, edit_of, .. } => {
                named.insert(id.clone());
                let Some(entry) = entry_of(id) else { continue };
                preview.push(match edit_of {
                    Some(_) => format!(
                        "edit {id}, which then runs without asking: {}",
                        described(entry)
                    ),
                    None => format!(
                        "accept {id}, so that it runs without asking: {}",
                        described(entry)
                    ),
                });
                lines.push(match edit_of {
                    Some(_) if outcome.fresh.contains(id) => format!(
                        "accept {id} as you edited it, which did not run without asking before, \
                         so that it runs without asking: {}",
                        described(entry)
                    ),
                    Some(_) => format!(
                        "keep {id} running without asking with its new text: {}",
                        described(entry)
                    ),
                    None => format!(
                        "accept {id}, so that it runs without asking: {}",
                        described(entry)
                    ),
                });
            }
            Effect::AcceptShared { hash } => {
                named_shared.insert(*hash);
                if let Some(entry) = shared_of(hash).or_else(|| {
                    // A promote's entry is in the shared file only once it
                    // is written: it is the private entry that leaves.
                    outcome
                        .effects
                        .iter()
                        .find_map(|effect| match effect {
                            Effect::Leaves { id, to } if to == hash => Some(id),
                            _ => None,
                        })
                        .and_then(entry_of)
                }) {
                    lines.push(format!(
                        "accept the repository's entry {}, so that it runs without asking: {}",
                        shared_id(hash),
                        described(entry)
                    ));
                } else {
                    lines.push(format!(
                        "accept the repository's entry {}, so that it runs without asking",
                        shared_id(hash)
                    ));
                }
                preview.push(lines.last().cloned().unwrap_or_default());
            }
            Effect::Leaves { id, .. } => {
                named.insert(id.clone());
                lines.push(format!(
                    "move {id} to the repository's shared file, accepted there by you"
                ));
                preview.push(lines.last().cloned().unwrap_or_default());
            }
        }
    }
    // Every entry that will run without asking after the change, not named
    // above: its command whole, as the person signs it.
    for (id, hash) in private {
        if named.contains(id) {
            continue;
        }
        if let Some(entry) = entry_of(id).filter(|entry| entry.content_hash() == *hash) {
            lines.push(format!(
                "{id} still runs without asking: {}",
                described(entry)
            ));
        }
    }
    for hash in decisions {
        if named_shared.contains(hash) {
            continue;
        }
        if let Some(entry) = shared_of(hash) {
            lines.push(format!(
                "the repository's entry {} still runs without asking: {}",
                shared_id(hash),
                described(entry)
            ));
        }
    }
    // What the key signed and the change leaves out: withdrawn since the
    // last signed write, and gone for good once this is signed.
    let Some(signed) = file.as_ref().filter(|_| verified.is_signed()) else {
        return (lines, preview);
    };
    for (id, _) in &signed.accepted {
        if named.contains(id) || private.iter().any(|(kept, _)| kept == id) {
            continue;
        }
        lines.push(match entry_of(id) {
            Some(entry) => format!(
                "take away for good the acceptance of {id}, withdrawn since: {}",
                described(entry)
            ),
            None => format!(
                "take away for good the acceptance of {id}, withdrawn since: it is no longer kept"
            ),
        });
    }
    for hash in &signed.decisions {
        if decisions.contains(hash) {
            continue;
        }
        lines.push(format!(
            "take away for good the acceptance of the repository's entry {}, withdrawn since",
            shared_id(hash)
        ));
    }
    (lines, preview)
}

/// What the person's key finds `state`'s ledger to accept at `key`, less
/// the withdrawals, by `check`, the core's.
pub(crate) fn judge(
    state: &PrivateState,
    key: &ProjectKey,
    check: impl FnOnce(&ApprovalProposal, &str) -> bool,
) -> Accepted {
    match &state.ledger {
        Some(ledger) => match &ledger.signature {
            // An older store's acceptances count for nothing, whatever it
            // holds: it has no ledger, and one that said so was refused.
            Some(signature) if check(&ledger.view(key), signature) => {
                Accepted::verified(ledger, &state.withdrawals)
            }
            _ => Accepted::none_of(Some(ledger), &state.withdrawals),
        },
        None => Accepted::none_of(None, &state.withdrawals),
    }
}

/// A change that grants, worked out before the person is asked
/// ([`Project::prepare`]), or the fold of the withdrawals
/// ([`Project::prepare_fold`]): the ledger it would write, the statement's
/// form the person signs ([`view`](Self::view)), and the lines they read
/// first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prepared {
    key: ProjectKey,
    changes: Vec<wire::EntryChange>,
    add: Vec<wire::NewEntry>,
    /// The ledger and the withdrawals it was worked out against: it is
    /// committed only while the file holds them still.
    base: (Option<Ledger>, Vec<Withdrawal>),
    /// The counter, for a change that adds: the new entries' ids are the
    /// ones shown only while it is this.
    base_next: Option<u64>,
    verified: Accepted,
    effects: Vec<Effect>,
    revision: u64,
    accepted: Vec<(EntryId, ContentHash)>,
    decisions: Vec<ContentHash>,
    summary: Vec<String>,
    preview: Vec<String>,
    shown: Vec<(EntryId, ContentHash)>,
    /// Every entry this reading can name, with its content hash in
    /// hexadecimal and its line: the private store's, before the change
    /// and after it, and the shared file's ([`kept`](Self::kept)).
    places: Places,
}

/// How [`Prepared::kept`] names, after the entry's id, an acceptance the
/// ledger keeps of an entry whose text is no longer the one accepted.
pub(crate) const STALE: &str = ": accepted at a text no longer in your files. It runs without asking \
     only if the entry reads that text again.";

/// Every entry a reading of the store can name, for [`Prepared::kept`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Places {
    /// A private entry's id and hash, and how it reads.
    private: Vec<((EntryId, String), String)>,
    /// A shared entry's hash, and how it reads.
    shared: Vec<(String, String)>,
}

impl Prepared {
    /// What the person signs, as the protocol carries it:
    /// `cineris_policy::signed::statement_of` makes the bytes from it.
    #[must_use]
    pub fn view(&self) -> ApprovalProposal {
        view_of(&self.key, self.revision, &self.accepted, &self.decisions)
    }

    /// The lines the person reads before they sign: what it accepts, each
    /// entry that will run without asking after it (its command line, its
    /// folder, its purpose), and what it takes away for good.
    #[must_use]
    pub fn summary(&self) -> &[String] {
        &self.summary
    }

    /// What the change itself grants, a line each, in words that hold
    /// whatever the ledger turns out to accept: what a front end shows
    /// before the password, when the ledger cannot be checked until the
    /// password opens the approvals (`cineris project accept`). Each line
    /// names the entry's command line, its folder and its purpose.
    #[must_use]
    pub fn preview(&self) -> &[String] {
        &self.preview
    }

    /// The lines of [`summary`](Self::summary) that say what it takes away
    /// for good: the acceptances withdrawn since the last signed write.
    pub fn taken_away(&self) -> impl Iterator<Item = &String> {
        self.summary
            .iter()
            .filter(|line| line.starts_with(TAKEN_AWAY))
    }

    /// Each entry the change grants, with the hash it had when it was
    /// shown.
    #[must_use]
    pub fn shown(&self) -> &[(EntryId, ContentHash)] {
        &self.shown
    }

    /// Whether the change grants: a command accepted, added, edited or
    /// promoted. One that does not needs no signature, unless it is a fold.
    #[must_use]
    pub fn grants(&self) -> bool {
        !self.effects.is_empty()
    }

    /// The revision the ledger is signed at.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// What the key found accepted when this was worked out.
    #[must_use]
    pub fn verified(&self) -> &Accepted {
        &self.verified
    }

    /// What `proposal`, a ledger another program proposes for this
    /// change, keeps beyond what the change itself grants, a line each, as
    /// this reading of the person's files names it: each kept entry's
    /// command line, its folder and its purpose, and each of the shared
    /// file's; one whose text is no longer in the files (edited, deleted,
    /// or a shared entry a pull took away) as accepted at a text no longer
    /// there, which grants nothing until the entry reads that text again. A
    /// front end that builds the proposal only after the password (`cineris
    /// attach`, whose key is made only by it) shows these beside
    /// [`preview`](Self::preview), so that a ledger put back from before a
    /// withdrawal is seen before it is signed again (the review of
    /// `attach`'s grants, F1). Read with no key: what decides is the ledger
    /// in the person's files as it stands ([`holds`](Self::holds)), checked
    /// with the key after the password ([`unverified`](Self::unverified)).
    ///
    /// # Errors
    ///
    /// When `proposal` is not a ledger of this project, keeps what the
    /// ledger in the person's files does not hold and the change does not
    /// grant, or takes an entry the change grants at another hash than the
    /// change grants it at. A line that cannot be named is not shown as
    /// nothing.
    pub fn kept(&self, proposal: &ApprovalProposal) -> Result<Vec<String>, String> {
        let (accepted, decisions) = self.of_this_project(proposal)?;
        let mut lines = Vec::new();
        for entry in accepted {
            let granted = self.effects.iter().find_map(|effect| match effect {
                Effect::Accept { id, hash, .. } if *id == entry.id => Some(hash.to_hex()),
                _ => None,
            });
            match granted {
                Some(hash) if hash == entry.hash => continue,
                Some(_) => {
                    return Err(format!(
                        "it accepts {} at another text than this change grants it at",
                        entry.id
                    ));
                }
                None => {}
            }
            if !self.holds(Kept::Private(&entry.id, &entry.hash)) {
                return Err(format!(
                    "it keeps {}, which the ledger in your files does not hold, or which you withdrew since",
                    entry.id
                ));
            }
            let place = self
                .places
                .private
                .iter()
                .find(|((id, hash), _)| *id == entry.id && *hash == entry.hash);
            match place {
                Some((_, line)) => {
                    lines.push(format!("{} still runs without asking: {line}", entry.id));
                }
                None => lines.push(format!("{}{STALE}", entry.id)),
            }
        }
        for decision in decisions {
            let granted = self.effects.iter().any(|effect| match effect {
                Effect::AcceptShared { hash } | Effect::Leaves { to: hash, .. } => {
                    hash.to_hex() == decision.hash
                }
                Effect::Accept { .. } => false,
            });
            if granted {
                continue;
            }
            if !self.holds(Kept::Shared(&decision.hash)) {
                return Err(
                    "it keeps an entry of the repository's shared file that the ledger in your \
                     files does not hold, or that you withdrew since"
                        .to_owned(),
                );
            }
            let place = self
                .places
                .shared
                .iter()
                .find(|(hash, _)| *hash == decision.hash);
            match place {
                Some((_, line)) => lines.push(line.clone()),
                None => lines.push(shared_stale(&decision.hash)),
            }
        }
        Ok(lines)
    }

    /// What `proposal` keeps beyond what the change grants that the key did
    /// not find accepted when this was worked out, said in a sentence, or
    /// `None`: for a front end that showed [`kept`](Self::kept) before the
    /// password, read with no key, to refuse after it, signing nothing, an
    /// item the ledger in the files holds that the person's key never
    /// signed (planted unsigned, signed by another key, or withdrawn since),
    /// or one at another hash than was shown. This must be worked out with
    /// the person's key.
    #[must_use]
    pub fn unverified(&self, proposal: &ApprovalProposal) -> Option<String> {
        let Ok((accepted, decisions)) = self.of_this_project(proposal) else {
            return Some("it is not this project's ledger".to_owned());
        };
        let granted_private = |id: &EntryId| {
            self.effects
                .iter()
                .any(|effect| matches!(effect, Effect::Accept { id: named, .. } if named == id))
        };
        let granted_shared = |hex: &str| {
            self.effects.iter().any(|effect| match effect {
                Effect::AcceptShared { hash } | Effect::Leaves { to: hash, .. } => {
                    hash.to_hex() == hex
                }
                Effect::Accept { .. } => false,
            })
        };
        for entry in accepted {
            let signed = self
                .verified
                .private()
                .any(|(id, hash)| *id == entry.id && hash.to_hex() == entry.hash);
            if !granted_private(&entry.id) && !signed {
                return Some(format!(
                    "it keeps {}, which your key did not sign as it was shown",
                    entry.id
                ));
            }
        }
        for decision in decisions {
            let signed = self
                .verified
                .shared()
                .any(|hash| hash.to_hex() == decision.hash);
            if !granted_shared(&decision.hash) && !signed {
                return Some(
                    "it keeps an entry of the repository's shared file that your key did not \
                     sign"
                        .to_owned(),
                );
            }
        }
        None
    }

    /// The accepted entries and decisions of `proposal`, when it is this
    /// project's ledger.
    fn of_this_project<'p>(
        &self,
        proposal: &'p ApprovalProposal,
    ) -> Result<
        (
            &'p [cineris_protocol::methods::ProposedEntry],
            &'p [cineris_protocol::methods::ProposedDecision],
        ),
        String,
    > {
        let ApprovalProposal::Knowledge {
            key,
            accepted,
            decisions,
            ..
        } = proposal
        else {
            return Err("it is not a ledger of what was learned".to_owned());
        };
        if *key != self.key {
            return Err(format!("it is the ledger of another project ({key})"));
        }
        Ok((accepted, decisions))
    }

    /// **The one criterion** of [`kept`](Self::kept), read with no key:
    /// whether the ledger in the person's files holds `item`, so that it
    /// may be shown, with a line saying so when its text is no longer in
    /// the files; an item it does not hold, which a server added, is
    /// refused. The person's own signed ledger decides (the maintainers'
    /// rule of 2026-12-04, refining the owner's answer, option B): what
    /// their key signed is never refused, and after the password
    /// [`unverified`](Self::unverified) holds the item to the ledger as
    /// the key finds it. What the person withdrew since (`[[withdrawn]]`,
    /// read with no key as well) is taken out first, so that an item they
    /// withdrew is refused before the password, never shown as running
    /// (the third review of the settled rule, L-a).
    fn holds(&self, item: Kept<'_>) -> bool {
        let (Some(ledger), withdrawals) = (&self.base.0, &self.base.1) else {
            return false;
        };
        let withdrawn = |taken: &Withdrawal| withdrawals.contains(taken);
        match item {
            Kept::Private(id, hex) => ledger.accepted.iter().any(|(named, hash)| {
                named == id
                    && hash.to_hex() == hex
                    && !withdrawn(&Withdrawal::Private {
                        id: id.clone(),
                        hash: *hash,
                    })
            }),
            Kept::Shared(hex) => ledger.decisions.iter().any(|hash| {
                hash.to_hex() == hex && !withdrawn(&Withdrawal::Shared { hash: *hash })
            }),
        }
    }
}

/// The line of a decision the ledger keeps of a shared entry whose text is
/// no longer in the shared file (`hex`, its hash): named as the shared
/// file's entries are named.
fn shared_stale(hex: &str) -> String {
    format!(
        "the repository's entry s_{}{STALE}",
        hex.get(..32).unwrap_or(hex)
    )
}

/// An acceptance a proposed ledger keeps, for [`Prepared::holds`].
#[derive(Debug, Clone, Copy)]
enum Kept<'a> {
    /// A private entry's, by its id and its content hash in hexadecimal.
    Private(&'a EntryId, &'a str),
    /// A shared entry's decision, by its content hash in hexadecimal.
    Shared(&'a str),
}
