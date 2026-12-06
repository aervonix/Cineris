//! The person's approvals in a core (the signed approvals step;
//! `docs/architecture/06-permissions-and-sandbox.md`, "Signed approvals").
//!
//! Every approval a session uses is signed by the key the person's password
//! makes (`cineris_policy::signed`). A core holds only the **public** half
//! of that key, once the person has typed their password in a front end of
//! this process ([`Core::open_approvals`]): what every session of the core
//! checks the stores' signatures with. Until then nothing in the stores
//! counts, and what they pin still restricts.
//!
//! - **The key is made from a typed password, never read.** A
//!   [`Verifier`] can only come from a [`PersonKey`], and a front end makes
//!   one only from what the person typed ([`Core::person_key`]): no file,
//!   flag, setting or variable opens the approvals.
//! - **No signing key is kept.** A [`PersonKey`] is made at each yes and
//!   dropped once it has signed (the owner's answer to the design's call 2).
//! - **One person to a process.** Once open, the approvals stay open with
//!   that key for every session of the core; a key from another password is
//!   refused ([`KeyRefusal::NotTheOpenKey`]).
//! - **A reset deletes nothing.** It takes the signature off every
//!   approval and makes a new key: what was approved asks again, and what
//!   it pins still holds its gates; the person's next yes over it carries
//!   it as held, and only a yes that names it lets its gates go. A reset
//!   run by something other than the person (past guard B) can only make
//!   the person's password fail to open their approvals: it lifts no gate.
//! - **What another program can do to a reset** ([`Core::reset_approvals`]):
//!   a store it made unreadable, or whose lock it holds, is left as it is
//!   and said; a folder or link at a lock's or the key file's name, and the
//!   key file's lock still held after the wait, are moved aside; and the
//!   state directory is made owner-writable first (`0700` on Unix). So on
//!   Linux none of the ways the reviews found keeps the person from a reset
//!   (a full disk aside). **On Windows a program
//!   that holds the key file, or the key file's lock, open without sharing
//!   deletion (`FILE_SHARE_DELETE`) blocks the rename that moves it aside
//!   until it exits:** the reset then changes nothing, and says why.

use std::path::{Path, PathBuf};
use std::sync::{Arc, PoisonError, RwLock};
use std::time::Duration;

use cineris_base::private::{LOCK_WAIT, hold_lock_within, lock_path};
use cineris_base::{Clock, Rng, SystemRng};
use cineris_policy::signed::{
    Cost, KEY_FILE, KeyError, KeyFile, MIN_PASSWORD_CHARS, PersonKey, Verifier, fresh_salt,
    password_chars,
};
use cineris_policy::{Checked, PinStore, TrustStore};
use cineris_protocol::ids::{ProjectKey, Timestamp};
use cineris_protocol::methods::TrustResourceKind;

use crate::core::Core;
use crate::manage::Project;

/// The key a core's sessions check signatures with, once the person has
/// opened their approvals. And, of what was learned, the highest revision of
/// each project's ledger the key has found signed in this process
/// (`crate::knowledge::judged`): a ledger put back from before is refused.
#[derive(Debug, Default)]
pub(crate) struct Opened {
    key: RwLock<Option<Verifier>>,
    /// What a fold at the person's password took away for good from a
    /// project's stored approvals, kept for the project's next session to
    /// say when no session of it was open to be told ([`Core::fold_at_password`]).
    folded: std::sync::Mutex<Vec<(ProjectKey, String)>>,
    /// The highest revision of each project's ledger of what was learned
    /// that the key found signed in this process.
    ledgers: std::sync::Mutex<std::collections::BTreeMap<ProjectKey, u64>>,
    /// The same of each project's stored approvals: the floor every
    /// `ApprovalStore` the core makes of the project shares
    /// ([`Self::stored_floor`]), so that one made afresh, with no session
    /// open, refuses a set put back as a session's would.
    stored:
        std::sync::Mutex<std::collections::BTreeMap<ProjectKey, Arc<std::sync::atomic::AtomicU64>>>,
}

impl Opened {
    /// Open with `verifier` from the core's start, or not open: the
    /// administrator's anchor's key where it holds and every signed store
    /// checks with it (`crate::anchor`), and nothing otherwise.
    pub(crate) fn starting_with(verifier: Option<Verifier>) -> Self {
        Self {
            key: RwLock::new(verifier),
            ..Self::default()
        }
    }

    /// The key, when the approvals are open. **Never that the person is
    /// here:** with the administrator's anchor they are open from the
    /// core's start, a server's with no terminal included; whatever needs
    /// the person asks for them (a client that answers, a password).
    pub(crate) fn verifier(&self) -> Option<Verifier> {
        *self.key.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn open(&self, verifier: Verifier) {
        *self.key.write().unwrap_or_else(PoisonError::into_inner) = Some(verifier);
    }

    /// The lines of a fold of `project`'s stored approvals that no session
    /// has said yet, taken: a session opening in the project says them.
    pub(crate) fn take_folded(&self, project: &ProjectKey) -> Vec<String> {
        let mut folded = self.folded.lock().unwrap_or_else(PoisonError::into_inner);
        let mut taken = Vec::new();
        folded.retain(|(of, line)| {
            if of == project {
                taken.push(line.clone());
                false
            } else {
                true
            }
        });
        taken
    }

    fn keep_folded(&self, project: &ProjectKey, lines: &[String]) {
        let mut folded = self.folded.lock().unwrap_or_else(PoisonError::into_inner);
        folded.extend(lines.iter().map(|line| (project.clone(), line.clone())));
    }

    /// Notes that the key found `project`'s ledger signed at `revision`,
    /// counted or written: the floor ([`Self::ledger_floor`]) rises to it.
    pub(crate) fn saw_ledger(&self, project: &cineris_protocol::ids::ProjectKey, revision: u64) {
        let mut marks = self.ledgers.lock().unwrap_or_else(PoisonError::into_inner);
        let mark = marks.entry(project.clone()).or_insert(0);
        *mark = (*mark).max(revision);
    }

    /// The floor of `project`'s stored approvals in this process, for an
    /// `ApprovalStore` of it to share (`ApprovalStore::sharing_floor`).
    pub(crate) fn stored_floor(&self, project: &ProjectKey) -> Arc<std::sync::atomic::AtomicU64> {
        let mut floors = self.stored.lock().unwrap_or_else(PoisonError::into_inner);
        Arc::clone(floors.entry(project.clone()).or_default())
    }

    /// The highest revision of `project`'s ledger found signed in this
    /// process: a ledger below it is one put back from before a later
    /// signed write, and counts for nothing, read or written
    /// (`cineris_knowledge::Accepted::at_floor`); a new one is signed past it.
    pub(crate) fn ledger_floor(&self, project: &cineris_protocol::ids::ProjectKey) -> u64 {
        self.ledgers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(project)
            .copied()
            .unwrap_or(0)
    }
}

#[cfg(test)]
impl Opened {
    /// Opened with `verifier`, as the person's password opens them.
    pub(crate) fn with(verifier: Verifier) -> std::sync::Arc<Self> {
        let opened = Self::default();
        opened.open(verifier);
        std::sync::Arc::new(opened)
    }

    /// Opens them with `verifier` now, as the person's password does in
    /// the middle of a session.
    pub(crate) fn open_now(&self, verifier: Verifier) {
        self.open(verifier);
    }
}

/// Why the person's key could not be made, or was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyRefusal {
    /// No key has been set up: the first approval sets one up.
    NoKey,
    /// A key is set up already: set-up does not replace it (a reset does).
    KeyExists,
    /// The password typed does not make the key the approvals are signed
    /// with: mistyped, or the key was made again by something else.
    NotThePassword {
        /// The first bytes of the key the file is of, for the person to
        /// tell it apart.
        fingerprint: String,
        /// When the file says it was made.
        made_at: Timestamp,
    },
    /// The password typed makes another key than the one this core's
    /// sessions already check with.
    NotTheOpenKey,
    /// The password typed makes another key than the one the
    /// administrator's anchor names (the signed approvals' fourth pull
    /// request, C4): nothing it signed would check with the anchor, so the
    /// yes is refused. The approvals were reset since the anchor was
    /// installed, or their key file was changed.
    NotTheAnchors {
        /// The first bytes of the anchor's key.
        fingerprint: String,
    },
    /// A password chosen with too few characters.
    TooShort,
    /// The key file could not be read or written, or Argon2 refused: said
    /// in full.
    Failed(String),
}

impl std::fmt::Display for KeyRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoKey => f.write_str(
                "no password has been set for your approvals yet: the first approval sets one",
            ),
            Self::KeyExists => f.write_str(
                "a password is set for your approvals already: `cineris approvals reset` sets a \
                 new one, and every approval asks again",
            ),
            Self::NotThePassword {
                fingerprint,
                made_at,
            } => write!(
                f,
                "that is not the password of your approvals (key {fingerprint}, made {made_at}). \
                 If you did not set it then, something else did: `cineris approvals reset` sets a \
                 new one, and every approval asks again"
            ),
            Self::NotTheOpenKey => f.write_str(
                "that password makes another key than the one your approvals were opened with in \
                 this session",
            ),
            Self::NotTheAnchors { fingerprint } => write!(
                f,
                "the key your password makes is not the one the administrator's anchor names (key \
                 {fingerprint}): either your approvals were reset since the anchor was installed, \
                 or their key file was changed. An administrator must replace the anchor: `cineris \
                 approvals reset` makes a new key with a fresh salt and prints the commands that \
                 remove the anchor and install the new key's"
            ),
            Self::TooShort => write!(
                f,
                "a password for your approvals has at least {MIN_PASSWORD_CHARS} characters: a \
                 copy of the approvals lets anyone test guesses offline"
            ),
            Self::Failed(why) => f.write_str(why),
        }
    }
}

impl From<KeyError> for KeyRefusal {
    fn from(error: KeyError) -> Self {
        match error {
            KeyError::PasswordTooShort => Self::TooShort,
            other => Self::Failed(other.to_string()),
        }
    }
}

/// Why what a store holds approves nothing in this session, in words that
/// follow a colon (the session is told it): `NoKey`, `Unsigned` and
/// `NotTheirs`. Empty for the two that count.
pub(crate) fn uncounted(checked: Checked) -> &'static str {
    match checked {
        Checked::NoKey => "your approvals are not open in this session",
        Checked::Unsigned => {
            "written by an older version of Cineris, or before your password was reset: asked \
             again"
        }
        Checked::NotTheirs => "not signed by your key: changed by something other than Cineris",
        Checked::Signed | Checked::Empty => "",
    }
}

/// Why a pin held beside approvals that count approves nothing, in words
/// that follow a colon: what earlier pins named that nothing the person's
/// key signed approves, carried forward for its gates (the full review of
/// the signed approvals). Never said to have been approved: the store's
/// word for it is all that is known, and another program can plant it
/// (the second review, finding 1). The policy's one phrase.
pub(crate) const HELD_UNSIGNED: &str = cineris_policy::trust::HELD;

/// What a held entry is, in words that follow a colon, for a front end to
/// say wherever it shows one (`cineris approvals status`): the one phrase
/// the stores' summaries and the session's notices use.
pub const HELD: &str = cineris_policy::trust::HELD;

/// What the session is told, once, of a project whose entry in the trust
/// store does not count (`checked`): it is not trusted, and what its entry
/// pins holds its gates.
pub(crate) fn project_uncounted(checked: Checked) -> String {
    let out = match checked {
        Checked::NoKey => {
            "Open your approvals with your password when a session opens to use its trust"
        }
        _ => {
            "The project's trust question asks about it again when a session opens, and \
             `cineris permissions trust` trusts it"
        }
    };
    format!(
        "This project's trust does not count in this session ({}), so nothing of it that \
         needs trust is used: each hook and extension its trust approved holds its gates, \
         failing, refusing every call and prompt it gates. {out}.",
        uncounted(checked)
    )
}

/// What a reset took the signature off, and what it left as it was.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResetReport {
    /// How many of the user's own pins: each asks again.
    pub pins: usize,
    /// How many projects' trust: each is asked about again.
    pub projects: usize,
    /// How many projects' stored approvals ("always allow in this
    /// project"): each asks again (the signed approvals' second pull request).
    pub stored: usize,
    /// How many projects' ledgers of what was learned: each command they
    /// accepted asks again, and every entry is kept (the signed approvals'
    /// second pull request, call 3).
    pub learned: usize,
    /// Whether the approval of the user's own configuration file carried a
    /// signature, now taken off: what widens in the file waits for the
    /// person's yes again (the signed approvals' third pull request).
    pub user_config: bool,
    /// The approval of the user's own configuration file, when it could not
    /// be read and was moved aside: a sentence that names where it went
    /// (under `~`). It pinned nothing, so moving it lifts nothing; the next
    /// yes writes a new one.
    pub user_config_set_aside: Option<String>,
    /// Each store the reset left as it was, a sentence that names its file
    /// (under `~`) and why: it could not be read (another program wrote what
    /// this version does not understand, or put a folder or a link at its
    /// name), could not be written, or its lock was held past the wait. What
    /// it holds counts for nothing under the new key, and what it pins keeps
    /// its gates: it is never moved aside, which would lift them (the review
    /// of the permission path).
    pub left: Vec<String>,
}

/// What the key file and the stores hold of the person's approvals: what
/// **carries** a signature, never what counts ([`Core::approvals_held`]).
/// Nothing is checked to make it: the stores are read with no key, so that
/// an entry with a signature is told from one without, whosever the
/// signature is and whatever it is over. It holds no secret and no key a
/// session could check with: the key file's fingerprint and its time only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalsHeld {
    /// The key file: none, what it says, or why it could not be read.
    pub key: HeldKey,
    /// How many pins the user's `pins.toml` holds in its signed set
    /// (`[[pin]]`), whether or not the signature checks. Never its held
    /// list, which approves nothing (the second review of the signed
    /// approvals, finding 1).
    pub pins: usize,
    /// The user's `pins.toml`'s held list, apart: each entry's kind and
    /// name, named by the store and approved by nothing the person's key
    /// signed, holding its gates.
    pub pins_held: Vec<(String, String)>,
    /// Whether the user's pins carry a signature (one for the whole set).
    pub pins_carry_signature: bool,
    /// How many projects' entries in `trust.toml` carry a signature.
    pub projects_carrying: usize,
    /// How many carry none: written by an older version, or after a reset.
    pub projects_not_carrying: usize,
    /// Whether the entry of the project asked about carries a signature.
    pub project_carries: bool,
    /// How many projects' stores of what was learned carry a signed ledger,
    /// whether or not the signature checks (the signed approvals' second
    /// pull request).
    pub learned_carrying: usize,
    /// Whether the store of what was learned of the project asked about
    /// carries a signed ledger.
    pub learned_carries: bool,
    /// What the entry of the project asked about pins, signed or not: each
    /// extension and hook command by its kind (`extension`, `hook`), its
    /// name and the hash it was approved at. Not what counts: what a
    /// listing can say was approved before, for the password to confirm.
    /// Never what the entry holds unsigned beside its signed pins, which
    /// approves nothing (the full review of the signed approvals).
    pub project_pins: Vec<(String, String, cineris_base::ContentHash)>,
    /// How many projects' stored approvals ("always allow in this
    /// project", `approvals/<key>.toml`) carry a signature, whoever's (the
    /// signed approvals' second pull request).
    pub stored_carrying: usize,
    /// How many hold approvals and carry none: written by an older version,
    /// or after a reset. None of them counts.
    pub stored_not_carrying: usize,
    /// Whether the stored approvals of the project asked about carry a
    /// signature.
    pub project_stored_carries: bool,
    /// Whether the approval of the user's own configuration file carries
    /// a signature (the signed approvals' third pull request).
    pub user_config_carries: bool,
}

/// What each project's file of stored approvals in `folder` holds, read
/// with no key: for each file, its project's key (the file's own name),
/// how many approvals it holds, withdrawn ones left out, and whether it
/// carries a signature. A file that cannot be read is left out: it counts
/// for nothing.
pub(crate) fn stored_files(
    folder: &Path,
    clock: &cineris_base::SharedClock,
) -> Vec<(PathBuf, ProjectKey, usize, bool)> {
    #[allow(
        clippy::disallowed_methods,
        reason = "one listing of the folder, for a status or a reset the person asked for"
    )]
    let Ok(listing) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = listing
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().and_then(|extension| extension.to_str()) == Some("toml"))
        .collect();
    // In the paths' order, sorted as paths before any is read: a sort of
    // the four fields would be code of its own in the binary, about 7 KB.
    paths.sort();
    let mut found = Vec::new();
    for path in paths {
        let Some(key) = path.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        let key = ProjectKey::new(key);
        let store = cineris_policy::ApprovalStore::new(&path, key.clone(), Arc::clone(clock));
        if let Ok((count, signed)) = store.held() {
            found.push((path, key, count, signed));
        }
    }
    found
}

/// The key file, as [`ApprovalsHeld`] says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HeldKey {
    /// No key has been set up.
    None,
    /// A key is set up: its fingerprint and when it was made.
    Made {
        /// The first bytes of the public key the file is of, in
        /// hexadecimal (`KeyFile::fingerprint`).
        fingerprint: String,
        /// When the file says it was made.
        made_at: Timestamp,
    },
    /// The file could not be read or is not understood: why.
    Unreadable(String),
}

impl ApprovalsHeld {
    /// Whether a session opened in the project asked about has approvals to
    /// use: the user's pins, the project's entry, or the approval of the
    /// user's own configuration file carry a signature, and a
    /// key is set up, or its file cannot be read (the full review of the
    /// signed approvals: the person is then asked, and the unlock's refusal
    /// names the key file and the reset, rather than the session opening
    /// silently without what they approved). It decides only whether the
    /// person is asked for their password when the session opens: it opens
    /// nothing, and nothing it says counts until the typed password's key
    /// checks it.
    #[must_use]
    pub fn to_use(&self) -> bool {
        !matches!(self.key, HeldKey::None)
            && (self.pins_carry_signature
                || self.project_carries
                || self.project_stored_carries
                || self.learned_carries
                || self.user_config_carries)
    }
}

impl Core {
    /// What the key file and the stores hold of the person's approvals, and
    /// whether `project`'s entry carries a signature: one read of each of
    /// the three files, which checks nothing, opens nothing and writes
    /// nothing (`cineris approvals status`, and the application's question
    /// whether to ask for the password when a session opens). See
    /// [`ApprovalsHeld`]: a store's entry read with no key stands as
    /// `Checked::NoKey` when it carries a signature and `Checked::Unsigned`
    /// when it carries none.
    ///
    /// # Errors
    ///
    /// When there is no state directory, or a store cannot be read or is
    /// not understood. A key file that cannot be read is said in
    /// [`HeldKey::Unreadable`] instead.
    pub fn approvals_held(&self, project: Option<&Project>) -> Result<ApprovalsHeld, KeyRefusal> {
        let state = self
            .state_dir()
            .ok_or_else(|| KeyRefusal::Failed("no state directory is known".to_owned()))?;
        let key = match self.approval_key() {
            Ok(None) => HeldKey::None,
            Ok(Some(file)) => HeldKey::Made {
                fingerprint: file.fingerprint(),
                made_at: file.made_at().clone(),
            },
            Err(why) => HeldKey::Unreadable(why.to_string()),
        };
        let clock = Arc::clone(&self.inner.options.clock);
        let pins = PinStore::new(state.pins_file(), Arc::clone(&clock))
            .pins(None)
            .map_err(|failure| KeyRefusal::Failed(failure.to_string()))?;
        let projects = TrustStore::new(state.trust_file(), clock)
            .list(None)
            .map_err(|failure| KeyRefusal::Failed(failure.to_string()))?;
        // Read with no key: a signature is `NoKey`, none is `Unsigned`.
        let carries = |checked: Checked| checked == Checked::NoKey;
        let mut project_pins = Vec::new();
        if let Some(project) = project {
            let entry = TrustStore::new(state.trust_file(), Arc::clone(&self.inner.options.clock))
                .project(&project.key, None)
                .map_err(|failure| KeyRefusal::Failed(failure.to_string()))?;
            // The entry's own pins alone: its held list approves nothing,
            // and is never shown as approved before.
            for kind in [TrustResourceKind::Extension, TrustResourceKind::Hook] {
                for (name, hash) in entry.named(&kind) {
                    project_pins.push((kind.as_str().to_owned(), name, hash));
                }
            }
        }
        let projects_carrying = projects
            .iter()
            .filter(|(_, _, checked)| carries(*checked))
            .count();
        // Every project's stored approvals, read with no key.
        let stored = stored_files(&state.root().join("approvals"), &self.inner.options.clock);
        let stored_carrying = stored.iter().filter(|(_, _, _, signed)| *signed).count();
        let stored_not_carrying = stored
            .iter()
            .filter(|(_, _, count, signed)| !*signed && *count > 0)
            .count();
        let project_stored_carries = project
            .and_then(|project| {
                let file = state.approvals_file(&project.key)?;
                cineris_policy::ApprovalStore::new(
                    file,
                    project.key.clone(),
                    Arc::clone(&self.inner.options.clock),
                )
                .held()
                .ok()
            })
            .is_some_and(|(_, signed)| signed);
        let (learned_carrying, learned_carries) = crate::knowledge::ledgers_held(
            state.root(),
            project.map(|project| &project.key),
            &self.inner.options.clock,
        );
        let user_config_carries = cineris_policy::UserConfigStore::new(
            state.user_config_file(),
            Arc::clone(&self.inner.options.clock),
        )
        .unchecked()
        .ok()
        .flatten()
        .is_some_and(|unchecked| unchecked.signed);
        Ok(ApprovalsHeld {
            user_config_carries,
            stored_carrying,
            stored_not_carrying,
            project_stored_carries,
            learned_carrying,
            learned_carries,
            key,
            pins: pins.named().len(),
            pins_held: pins
                .held_list()
                .iter()
                .map(|pin| (pin.kind.as_str().to_owned(), pin.name.clone()))
                .collect(),
            pins_carry_signature: carries(pins.checked()),
            projects_carrying,
            projects_not_carrying: projects.len() - projects_carrying,
            project_carries: project.is_some_and(|project| {
                projects
                    .iter()
                    .any(|(key, _, checked)| *key == project.key && carries(*checked))
            }),
            project_pins,
        })
    }

    /// The key file's place in the state directory. `None` with no state
    /// directory.
    #[must_use]
    pub fn approval_key_file(&self) -> Option<PathBuf> {
        self.state_dir().map(|state| state.root().join(KEY_FILE))
    }

    /// What the key file holds: `None` when no key has been set up.
    ///
    /// # Errors
    ///
    /// When there is no state directory, or the file cannot be read or is
    /// not understood.
    pub fn approval_key(&self) -> Result<Option<KeyFile>, KeyRefusal> {
        let file = self
            .approval_key_file()
            .ok_or_else(|| KeyRefusal::Failed("no state directory is known".to_owned()))?;
        Ok(KeyFile::read(&file)?)
    }

    /// The person's key from the password they typed: refused when no key
    /// is set up, when the password does not make the key the file is of,
    /// or when this core's approvals are open with another key. A
    /// [`PersonKey`] signs; drop it as soon as it has.
    ///
    /// # Errors
    ///
    /// A [`KeyRefusal`] that says which.
    ///
    /// **Where the administrator's anchor holds, the key must be the
    /// anchor's** ([`KeyRefusal::NotTheAnchors`]; C4): every yes signs with
    /// this key, and what it signed would not check with the anchor.
    pub fn person_key(&self, password: &[u8]) -> Result<PersonKey, KeyRefusal> {
        let key = self.key_of_the_file(password)?;
        self.anchor_refuses(&key)?;
        self.not_open_with_another(&key)?;
        Ok(key)
    }

    /// The person's key from the password they typed **to open their
    /// approvals**, never to sign: as [`person_key`](Self::person_key), but
    /// not held to the administrator's anchor. A session whose stores do not
    /// check with the anchor's key asks for the password at its open (the
    /// fallback, C5) and checks every store with the key it makes alone,
    /// which after a reset is not the anchor's; each yes is still held to it.
    ///
    /// # Errors
    ///
    /// As [`person_key`](Self::person_key), but for the anchor.
    pub fn key_to_open(&self, password: &[u8]) -> Result<PersonKey, KeyRefusal> {
        let key = self.key_of_the_file(password)?;
        self.not_open_with_another(&key)?;
        Ok(key)
    }

    /// Whether a yes may sign with `key` where the administrator's anchor
    /// holds: only the anchor's key may (C4). Every yes asks it, through
    /// [`person_key`](Self::person_key), and so does a yes that set the key
    /// up just now.
    ///
    /// # Errors
    ///
    /// [`KeyRefusal::NotTheAnchors`].
    pub fn anchor_refuses(&self, key: &PersonKey) -> Result<(), KeyRefusal> {
        match self.inner.anchor.key {
            Some(anchor) if anchor != key.verifier() => Err(KeyRefusal::NotTheAnchors {
                fingerprint: anchor.fingerprint(),
            }),
            _ => Ok(()),
        }
    }

    /// Why the approvals did not open with the administrator's anchor at
    /// the core's start, and their password is asked: a store that carries
    /// a signature does not check with its key (the fallback, C5). What a
    /// front end says above the password. `None` where no anchor holds, or
    /// every store checked with it.
    #[must_use]
    pub fn anchor_fallback(&self) -> Option<&str> {
        self.inner.anchor.fallback.as_deref()
    }

    /// Why an anchor found at its place is not used, for a front end to say
    /// once: refused by the administrator's check, where it does not hold,
    /// or unreadable. The password is asked as it was before the anchor.
    #[must_use]
    pub fn anchor_warning(&self) -> Option<&str> {
        self.inner.anchor.warning.as_deref()
    }

    /// The key `password` makes with the key file's salt and cost, refused
    /// unless the file is of it.
    fn key_of_the_file(&self, password: &[u8]) -> Result<PersonKey, KeyRefusal> {
        let file = self.approval_key()?.ok_or(KeyRefusal::NoKey)?;
        let key = PersonKey::derive(password, &file)?;
        if !file.opens(&key) {
            return Err(KeyRefusal::NotThePassword {
                fingerprint: file.fingerprint(),
                made_at: file.made_at().clone(),
            });
        }
        Ok(key)
    }

    /// Refused when this core's approvals are open with another key.
    fn not_open_with_another(&self, key: &PersonKey) -> Result<(), KeyRefusal> {
        match self.inner.person.verifier() {
            Some(open) if open != key.verifier() => Err(KeyRefusal::NotTheOpenKey),
            _ => Ok(()),
        }
    }

    /// Opens the person's approvals for every session of this core, with
    /// the key their typed password made: from now on the stores' signatures
    /// are checked with it. A later call with the same key does nothing.
    ///
    /// # Errors
    ///
    /// [`KeyRefusal::NotTheOpenKey`] when the approvals are open with
    /// another key.
    pub fn open_approvals(&self, key: &PersonKey) -> Result<(), KeyRefusal> {
        match self.inner.person.verifier() {
            Some(open) if open != key.verifier() => Err(KeyRefusal::NotTheOpenKey),
            Some(_) => Ok(()),
            None => {
                self.inner.person.open(key.verifier());
                crate::user_config::approvals_opened(&self.inner);
                Ok(())
            }
        }
    }

    /// **The fold at the person's password** (call A of the signed
    /// approvals' second pull request): whenever the person has typed their
    /// password, to open their approvals or for any signed yes, what they
    /// withdrew in `project` since its last signed write is taken out for
    /// good, signed with `key`, and nothing else is signed: the approvals
    /// withdrawn from its stored set, and the acceptances withdrawn from
    /// its ledger of what was learned ([`Core::fold_knowledge`]). It only
    /// removes. A withdrawal another program deletes after that brings
    /// nothing back.
    ///
    /// Every place the person types the password for a project in this
    /// process calls this one function, with the project the password was
    /// typed in. Two do not: `serve --socket`'s password, typed before it
    /// serves any project, and a yes signed in `cineris attach`, which
    /// writes no file; there withdrawals fold only in the unit the yes
    /// signs (`docs/security.md`, section 3). `own` is the unit the
    /// yes signs itself, when it signs one of the two: that one folds in its
    /// own proposal, which a fold here first would move, and is left out,
    /// so that nothing is folded twice.
    ///
    /// Gives a line for each approval and acceptance taken away for good,
    /// which the project's open sessions are told, or, with none open, its
    /// next session in this core says. A fold of the stored approvals that
    /// cannot be written gives a line that says so: the withdrawals still
    /// count.
    pub fn fold_at_password(
        &self,
        key: &PersonKey,
        project: &Project,
        own: Option<crate::signed::Unit>,
    ) -> Vec<String> {
        use crate::signed::Unit;
        let sessions: Vec<Arc<crate::core::Live>> = self
            .live_sessions()
            .into_iter()
            .filter(|live| {
                live.policy
                    .engine()
                    .stored()
                    .is_some_and(|store| *store.key() == project.key)
            })
            .collect();
        let mut lines = Vec::new();
        if own != Some(Unit::StoredApprovals) {
            let folded = match sessions.first() {
                Some(live) => live.policy.engine().fold_stored(key),
                None => match self
                    .state_dir()
                    .and_then(|state| state.approvals_file(&project.key))
                {
                    Some(file) => cineris_policy::ApprovalStore::new(
                        file,
                        project.key.clone(),
                        Arc::clone(&self.inner.options.clock),
                    )
                    .sharing_floor(self.inner.person.stored_floor(&project.key))
                    .fold(key),
                    None => Ok(Vec::new()),
                },
            };
            match folded {
                Ok(folded) => lines.extend(folded),
                Err(failure) => lines.push(format!(
                    "The approvals you took back in this project could not be taken out of its \
                     signed approvals for good, so they stay withdrawn until your next password: \
                     {failure}"
                )),
            }
            // Each reads the folded set: nothing it holds widens.
            for live in &sessions {
                live.policy.engine().read_stored_again();
            }
        }
        if own != Some(Unit::Knowledge) {
            // Every session of the project takes the folded ledger.
            lines.extend(self.fold_knowledge(&project.root, key));
        }
        if lines.is_empty() {
            return lines;
        }
        if sessions.is_empty() {
            self.inner.person.keep_folded(&project.key, &lines);
        }
        for live in &sessions {
            for line in &lines {
                live.hooks.tell(format!(
                    "Your password folded this project's withdrawals: {line}"
                ));
            }
        }
        lines
    }

    /// At the person's password, in the project at `workspace` (opening the
    /// approvals, or any yes they sign): signs with `key` the fold of what
    /// was learned's withdrawals into the project's ledger (call A of the
    /// signed approvals' second pull request). It only takes away, and each
    /// line it gives says what it took away for good, for the front end to
    /// show. Nothing to fold, or a store that cannot be folded, gives no
    /// line: a withdrawal still narrows unfolded, and the next signed write
    /// folds it.
    #[must_use]
    pub fn fold_knowledge(&self, workspace: &Path, key: &PersonKey) -> Vec<String> {
        match crate::knowledge::fold(self, workspace, key) {
            Ok(lines) => lines,
            Err(failure) => {
                tracing::warn!(why = %failure.message, "the withdrawals of what was learned were not folded");
                Vec::new()
            }
        }
    }

    /// Whether the person's approvals are open in this core: what the
    /// stores are checked with. **Never that the person is here:** with the
    /// administrator's anchor they are open from the core's start, with no
    /// password and no person, a server's with no terminal included.
    /// Whatever needs the person asks for them: a client that answers, and
    /// the password at each yes.
    #[must_use]
    pub fn approvals_open(&self) -> bool {
        self.inner.person.verifier().is_some()
    }

    /// The key a session checks signatures with, when the approvals are
    /// open.
    pub(crate) fn verifier(&self) -> Option<Verifier> {
        self.inner.person.verifier()
    }

    /// Sets up the person's key from the password they chose, at the
    /// standard cost, and opens the approvals with it. Refused when a key
    /// is set up already.
    ///
    /// # Errors
    ///
    /// [`KeyRefusal::KeyExists`], [`KeyRefusal::TooShort`], or the file
    /// could not be written.
    pub fn set_up_approvals(&self, password: &[u8]) -> Result<PersonKey, KeyRefusal> {
        if self.approval_key()?.is_some() {
            return Err(KeyRefusal::KeyExists);
        }
        self.make_key(password, Cost::STANDARD)
    }

    /// Sets a new key from the password the person chose, after taking the
    /// signature off every approval made with the old one: see the [module
    /// documentation](self). Refusals of projects are kept.
    ///
    /// Another program cannot keep the person from it, but on Windows by
    /// holding the key file or its lock open without sharing deletion (the
    /// reviews of the permission path and of the system's layer, and the
    /// full review: a forgotten password's only way out is the reset), in
    /// this order:
    ///
    /// 1. The state directory is made owner-writable (`0700` on Unix). A
    ///    folder or a link at a lock's name is moved aside, and the key
    ///    file's lock is taken, [`LOCK_WAIT`] at most: held past it, the
    ///    lock file is moved aside too and a fresh one locked. Only when that
    ///    cannot be done (on Windows, a program holding it open without
    ///    sharing deletion) does nothing change.
    /// 2. The new key file is written under a new name beside the key
    ///    file's, which shows that it can be: if it cannot, nothing changes.
    /// 3. The signatures are taken off the stores. A store that cannot be
    ///    read or written, or whose lock is held past [`LOCK_WAIT`], is left
    ///    as it is and said in the report ([`ResetReport::left`]): what it
    ///    holds counts for nothing under the new key, and what it pins keeps
    ///    its gates. It is never moved aside, which would leave no store, and
    ///    lift them.
    /// 4. Whatever stands at the key file's name (a file, read-only or not,
    ///    a folder, a link) is moved aside, to a new name of its own, and
    ///    the new key file is put in its place.
    ///
    /// # Errors
    ///
    /// [`KeyRefusal::TooShort`], or a password that is not text (nothing
    /// changed); the key file's lock held past [`LOCK_WAIT`] and not moved
    /// aside, or the new key file not written (nothing changed); or what
    /// stands at the key file's name could not be moved
    /// aside, or the new one put in its place (the stores' signatures taken
    /// off: everything asks again, and the old key opens nothing that
    /// counts).
    pub fn reset_approvals(&self, password: &[u8]) -> Result<(PersonKey, ResetReport), KeyRefusal> {
        self.reset_approvals_at(password, Self::reset_cost())
    }

    /// The cost every reset a person makes writes: the standard one (the
    /// review of the design). Apart so that a test sees it without making a
    /// key at it, which takes seconds in an unoptimised build.
    #[doc(hidden)]
    #[must_use]
    pub fn reset_cost() -> Cost {
        Cost::STANDARD
    }

    /// [`reset_approvals`](Self::reset_approvals), the new key made at
    /// `cost`: for tests, whose unoptimised builds take seconds at the
    /// standard cost. Nothing of the product calls it, so that every reset a
    /// person makes writes the standard cost (the review of the design).
    ///
    /// # Errors
    ///
    /// As [`reset_approvals`](Self::reset_approvals).
    #[doc(hidden)]
    pub fn reset_approvals_at(
        &self,
        password: &[u8],
        cost: Cost,
    ) -> Result<(PersonKey, ResetReport), KeyRefusal> {
        self.reset_approvals_within(password, cost, LOCK_WAIT)
    }

    /// [`reset_approvals_at`](Self::reset_approvals_at), each lock waited
    /// for `wait` at most: for tests, which hold a lock and do not wait
    /// [`LOCK_WAIT`] for it.
    ///
    /// # Errors
    ///
    /// As [`reset_approvals`](Self::reset_approvals).
    #[doc(hidden)]
    pub fn reset_approvals_within(
        &self,
        password: &[u8],
        cost: Cost,
        wait: Duration,
    ) -> Result<(PersonKey, ResetReport), KeyRefusal> {
        let state = self
            .state_dir()
            .ok_or_else(|| KeyRefusal::Failed("no state directory is known".to_owned()))?;
        // Checked before anything changes, so that a password too short, or
        // not text, changes nothing; counted where it lies, with no copy
        // that would not be wiped (the full review, L10).
        if password_chars(password)? < MIN_PASSWORD_CHARS {
            return Err(KeyRefusal::TooShort);
        }
        let home = self.inner.options.env.home();
        let shown = |text: String, file: &Path| {
            crate::ext::found::with_paths_shown(&text, &[file], home.as_deref())
        };
        let key_file = state.root().join(KEY_FILE);
        // The state directory made owner-writable, as it is made: another
        // program that took its write away would keep the new key, and the
        // locks, from being written (the full review of the signed
        // approvals, M2).
        owner_writable(state.root());
        // What stands at a lock's name and is not a file (a folder, a link)
        // would keep the reset from taking it: moved aside. A lock file
        // holds nothing; one another process holds is waited for.
        for file in [
            state.pins_file(),
            state.trust_file(),
            state.user_config_file(),
            key_file.clone(),
        ] {
            let lock = lock_path(&file);
            if !is_file(&lock) {
                set_aside(&lock).map_err(|failure| KeyRefusal::Failed(shown(failure, &lock)))?;
            }
        }
        let not_set = |failure: String| {
            KeyRefusal::Failed(shown(
                format!(
                    "the key of your approvals could not be set, so nothing was changed: {failure}"
                ),
                &key_file,
            ))
        };
        // The key file's lock, held to the end: without it no new key can be
        // put in place, and a reset that cannot finish changes nothing. One
        // still held after the wait is treated as a folder at its name is:
        // moved aside, and a fresh one locked (the full review, M2: a program
        // left holding it blocked every reset). The reset is the person's
        // act, and the rename that puts the new key in place is atomic, so
        // a writer that still holds the old lock cannot interleave with it.
        let _key_lock = match hold_lock_within(&key_file, wait) {
            Ok(lock) => lock,
            Err(_) => {
                let lock = lock_path(&key_file);
                set_aside(&lock).map_err(|failure| not_set(shown(failure, &lock)))?;
                hold_lock_within(&key_file, wait).map_err(|failure| not_set(failure.to_string()))?
            }
        };
        let clock = Arc::clone(&self.inner.options.clock);
        // The new key, written under a new name first: a key that cannot be
        // written changes nothing (the review of the system's layer: a
        // read-only key file planted at its name stopped a reset after it
        // had taken every store's signatures off).
        let now = clock.now().to_timestamp();
        let (file, key) = KeyFile::make(password, fresh_salt()?, cost, now)?;
        let staged = stage(&file, &key_file, &*clock).map_err(|failure| {
            KeyRefusal::Failed(shown(
                format!(
                    "the new key of your approvals could not be written, so nothing was changed: \
                     {failure}"
                ),
                &key_file,
            ))
        })?;
        let mut report = ResetReport::default();
        // The stores first: a reset that stops half-way leaves approvals
        // unsigned under the old key, which ask again. A store left as it is
        // keeps what the old key signed, which counts for nothing under the
        // new one.
        let pins_file = state.pins_file();
        let pins = free_within(&pins_file, wait).and_then(|()| {
            PinStore::new(&pins_file, Arc::clone(&clock))
                .strip_signature()
                .map_err(|failure| failure.to_string())
        });
        match pins {
            Ok(count) => report.pins = count,
            Err(failure) => report.left.push(shown(
                format!(
                    "Your approvals of your own extensions were left as they were, and count for \
                     nothing under your new password: {failure}"
                ),
                &pins_file,
            )),
        }
        let trust_file = state.trust_file();
        let projects = free_within(&trust_file, wait).and_then(|()| {
            TrustStore::new(&trust_file, Arc::clone(&clock))
                .strip_signatures()
                .map_err(|failure| failure.to_string())
        });
        match projects {
            Ok(count) => report.projects = count,
            Err(failure) => report.left.push(shown(
                format!(
                    "The trust store was left as it was, and no project's trust in it counts \
                     under your new password: {failure}"
                ),
                &trust_file,
            )),
        }
        // Each project's stored approvals: their signature taken off, and
        // nothing else of the file changed (the signed approvals' second
        // pull request).
        for (file, key, _, signed) in stored_files(&state.root().join("approvals"), &clock) {
            if !signed {
                continue;
            }
            let stripped = free_within(&file, wait).and_then(|()| {
                cineris_policy::ApprovalStore::new(&file, key, Arc::clone(&clock))
                    .strip_signature()
                    .map_err(|failure| failure.to_string())
            });
            match stripped {
                Ok(true) => report.stored += 1,
                Ok(false) => {}
                Err(failure) => report.left.push(shown(
                    format!(
                        "A project's stored approvals were left as they were, and count for \
                         nothing under your new password: {failure}"
                    ),
                    &file,
                )),
            }
        }
        // The approval of the user's own configuration file: its signature
        // taken off as the other stores' are, the content kept to show what
        // was approved (the signed approvals' third pull request).
        // One that cannot be read pins nothing, and is moved aside, as a
        // lock is: nothing it held counted, so moving it lifts nothing, and
        // the next yes writes a new one (the review of the third pull
        // request, finding 3).
        let user_config_file = state.user_config_file();
        let user_store =
            cineris_policy::UserConfigStore::new(&user_config_file, Arc::clone(&clock));
        let user_config = free_within(&user_config_file, wait).and_then(|()| {
            if user_store.unchecked().is_err() {
                return set_aside(&user_config_file).map(|aside| {
                    report.user_config_set_aside = aside.map(|aside| {
                        shown(
                            format!(
                                "The approval of your own configuration could not be read, so it \
                                 counted for nothing, and it was moved aside to `{}`: your next \
                                 yes writes a new one.",
                                aside.display()
                            ),
                            &aside,
                        )
                    });
                    false
                });
            }
            user_store
                .strip_signature()
                .map_err(|failure| failure.to_string())
        });
        match user_config {
            Ok(stripped) => report.user_config = stripped,
            Err(failure) => report.left.push(shown(
                format!(
                    "The approval of your own configuration was left as it was, and counts for \
                     nothing under your new password: {failure}"
                ),
                &user_config_file,
            )),
        }
        let (learned, left) =
            crate::knowledge::strip_ledgers(state.root(), &self.inner.options.clock);
        report.learned = learned;
        report
            .left
            .extend(left.into_iter().map(|(text, file)| shown(text, &file)));
        // Whatever stands at the key file's name, a file the reset cannot
        // replace included, goes aside, and the new key takes its place.
        let in_place = set_aside(&key_file).and_then(|_| {
            #[allow(
                clippy::disallowed_methods,
                reason = "one rename, at a reset the person asked for"
            )]
            let renamed = std::fs::rename(&staged, &key_file);
            renamed.map_err(|failure| format!("it could not be put in place: {failure}"))
        });
        if let Err(failure) = in_place {
            let _ = remove(&staged);
            return Err(KeyRefusal::Failed(shown(
                format!(
                    "the signatures were taken off your approvals, and the new key could not be \
                     set, so everything asks again and nothing counts: {failure}. Run the reset \
                     again"
                ),
                &key_file,
            )));
        }
        // A reset's new key replaces an open one: the old one checks
        // nothing that is left signed.
        self.inner.person.open(key.verifier());
        crate::user_config::approvals_opened(&self.inner);
        Ok((key, report))
    }

    fn make_key(&self, password: &[u8], cost: Cost) -> Result<PersonKey, KeyRefusal> {
        let path = self
            .approval_key_file()
            .ok_or_else(|| KeyRefusal::Failed("no state directory is known".to_owned()))?;
        let now = self.inner.options.clock.now().to_timestamp();
        let (file, key) = KeyFile::make(password, fresh_salt()?, cost, now)?;
        file.write(&path, &*self.inner.options.clock)?;
        // A reset's new key replaces an open one: the old one checks
        // nothing that is left signed.
        self.inner.person.open(key.verifier());
        crate::user_config::approvals_opened(&self.inner);
        Ok(key)
    }
}

/// Whether the lock of the store at `file` can be had within `wait`: taken,
/// and let go at once, for the store's own change to take again. A lock
/// another program holds past `wait` is said, with its file, and the store
/// is left as it is (the review of the permission path: a lock held by a
/// process left running kept the reset waiting). One taken in between is
/// waited for [`LOCK_WAIT`] at most by the store's change, then said.
fn free_within(file: &Path, wait: Duration) -> Result<(), String> {
    hold_lock_within(file, wait)
        .map(drop)
        .map_err(|failure| failure.to_string())
}

/// Makes the state directory `dir` owner-writable, best effort, at a reset:
/// `0700` on Unix, as it is made. Elsewhere, and where it is not there, it
/// is left as it is; a directory that stays unwritable fails the reset's
/// next step, which says why.
fn owner_writable(dir: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        #[allow(
            clippy::disallowed_methods,
            reason = "one look and one change of mode, at a reset the person asked for"
        )]
        let found = std::fs::symlink_metadata(dir);
        // A link at its name is not followed: the directory is the user's.
        if found.is_ok_and(|found| found.is_dir() && found.permissions().mode() & 0o700 != 0o700) {
            #[allow(
                clippy::disallowed_methods,
                reason = "one change of mode, at a reset the person asked for"
            )]
            let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
        }
    }
    #[cfg(not(unix))]
    let _ = dir;
}

/// Whether `path` is a regular file, or nothing: a link is not followed.
fn is_file(path: &Path) -> bool {
    #[allow(
        clippy::disallowed_methods,
        reason = "one look, at a reset the person asked for"
    )]
    let found = std::fs::symlink_metadata(path);
    found.map_or(true, |found| found.is_file())
}

/// `path` with `.<what>-` and sixteen random hexadecimal digits added: a name
/// beside it that no other program can have made first.
fn beside(path: &Path, what: &str, rng: &mut SystemRng) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(format!(".{what}-{:016x}", rng.next_u64()));
    PathBuf::from(name)
}

/// Moves whatever stands at `path` aside (a file, read-only or not, a
/// folder, a link, which is not followed) to a new name beside it, and gives
/// that name; `None` when nothing stands there. Only the key file's name,
/// the locks' and an unreadable approval of the user's own file are moved
/// aside, never another store: one of those that cannot be read is left as
/// it is, since what it pins keeps its gates. The user's file's pins
/// nothing once unreadable, so moving it lifts nothing.
fn set_aside(path: &Path) -> Result<Option<PathBuf>, String> {
    #[allow(
        clippy::disallowed_methods,
        reason = "a look and a rename, at a reset the person asked for"
    )]
    let moved = |to: &Path| std::fs::rename(path, to);
    #[allow(
        clippy::disallowed_methods,
        reason = "a look, at a reset the person asked for"
    )]
    let there = |path: &Path| std::fs::symlink_metadata(path);
    if there(path).is_err() {
        return Ok(None);
    }
    let mut rng = SystemRng::new();
    let mut last = None;
    for _ in 0..16 {
        let aside = beside(path, "aside", &mut rng);
        // A random name is free unless something chose the same 64 bits.
        if there(&aside).is_ok() {
            continue;
        }
        match moved(&aside) {
            Ok(()) => return Ok(Some(aside)),
            Err(failure) => last = Some(failure),
        }
    }
    Err(match last {
        Some(failure) => format!("it could not be moved aside: {failure}"),
        None => "no name beside it was free to move it aside to".to_owned(),
    })
}

/// Writes `file` under a new name beside `key_file`, owner-only, and gives
/// that name: what a reset puts in the key file's place once the stores'
/// signatures are off. The lock file its write made beside it is removed.
fn stage(file: &KeyFile, key_file: &Path, clock: &dyn Clock) -> Result<PathBuf, String> {
    let mut rng = SystemRng::new();
    for _ in 0..16 {
        let staged = beside(key_file, "new", &mut rng);
        if exists(&staged) {
            continue;
        }
        let written = file.write(&staged, clock);
        let _ = remove(&lock_path(&staged));
        return match written {
            Ok(()) => Ok(staged),
            Err(failure) => {
                let _ = remove(&staged);
                Err(failure.to_string())
            }
        };
    }
    Err("no name beside the key file was free to write the new key under".to_owned())
}

/// Whether anything stands at `path`, a link included.
fn exists(path: &Path) -> bool {
    #[allow(
        clippy::disallowed_methods,
        reason = "one look, at a reset the person asked for"
    )]
    let found = std::fs::symlink_metadata(path);
    found.is_ok()
}

/// Removes the file at `path`, best effort: a reset's own leftovers.
fn remove(path: &Path) -> std::io::Result<()> {
    #[allow(
        clippy::disallowed_methods,
        reason = "one removal of the reset's own file"
    )]
    let removed = std::fs::remove_file(path);
    removed
}
