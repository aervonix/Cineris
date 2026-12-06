//! The administrator's anchor as the core finds it (the signed approvals'
//! fourth pull request; `docs/steps/signed-approvals/parts/admin-anchor.md`
//! and `admin-anchor-core.md`).
//!
//! The anchor is the person's public key in a file only an administrator
//! can change, one per user under the managed folder
//! (`cineris_policy::signed::anchor`, which reads it only through the
//! administrator's check). This module says where the core looks for it.
//!
//! **Nothing moves it in a shipped build.** The anchors' folder is the one
//! `cineris_policy::signed::anchor::anchor_path` gives, and only a build
//! with this crate's `test-hooks` feature, which only dev-dependencies turn
//! on, reads [`TEST_ANCHORS`]: for the binary's system test, which installs
//! a real anchor, owned by root, in a folder under `/tmp`.

use std::path::PathBuf;
use std::sync::Arc;

use cineris_base::SharedClock;
use cineris_config::{Env, StateDir};
use cineris_policy::signed::anchor::opening_verifier;
use cineris_policy::signed::{Anchor, Verifier};
use cineris_policy::{ApprovalStore, Checked, NoPin, PinStore, TrustStore, UserConfigStore};

use crate::core::CoreOptions;

/// The variable that names the folder a build with `test-hooks` looks for
/// the user's anchor in, in place of the managed folder's. Read only with
/// the feature, so that only such a build holds the name: a constant
/// reaches a binary only where code reads it.
pub const TEST_ANCHORS: &str = "CINERIS_TEST_ANCHORS";

/// The user's anchor's file: `/etc/cineris/anchors/<uid>.pub` on Linux,
/// `<program data>\cineris\anchors\<SID>.pub` on Windows; in a build with
/// `test-hooks`, the same name in the folder [`TEST_ANCHORS`] names, when
/// it names one.
///
/// # Errors
///
/// When the user, or on Windows the program data folder, cannot be told.
pub fn anchor_file(env: &Env) -> std::io::Result<PathBuf> {
    cineris_policy::signed::anchor::anchor_path().map(|path| moved(env, path))
}

/// `path`, or with `test-hooks` its name in the folder [`TEST_ANCHORS`]
/// names.
fn moved(env: &Env, path: PathBuf) -> PathBuf {
    #[cfg(feature = "test-hooks")]
    if let (Some(folder), Some(name)) = (env.get(TEST_ANCHORS), path.file_name()) {
        return PathBuf::from(folder).join(name);
    }
    let _ = env;
    path
}

// ------------------------------------------------- its effect (C4, the owner's)

/// What a front end says above the password when the approvals did not
/// open with the anchor: a store that carries a signature does not check
/// with its key (the fallback, C5). A prompt at the open, which the anchor
/// otherwise removes, is never shown without its reason (the review's
/// finding 12).
pub const FALLBACK: &str =
    "a store does not check with the administrator's key: type your approvals' password";

/// The administrator's anchor as a core holds it, read once at its start.
#[derive(Debug, Default)]
pub(crate) struct Held {
    /// The anchor's key, where one holds: what the approvals open with,
    /// and the key a yes's must be (`Core::anchor_refuses`).
    pub(crate) key: Option<Verifier>,
    /// Why an anchor at its place is not used, said once: refused by the
    /// administrator's check, where it does not hold, or unreadable.
    pub(crate) warning: Option<String>,
    /// Why the approvals did not open with the anchor's key: [`FALLBACK`],
    /// when a store that carries a signature does not check with it.
    pub(crate) fallback: Option<String>,
}

impl Held {
    /// What the approvals open with at the core's start: the anchor's key,
    /// unless a store does not check with it. **The anchor alone decides**:
    /// the key file takes no part, since it is the user's, and the model's
    /// code could rewrite its public key to an old anchor's.
    pub(crate) fn opens(&self) -> Option<Verifier> {
        if self.fallback.is_some() {
            return None;
        }
        self.key
    }
}

/// The anchor of the core `options` start, and whether every store in
/// `state` that carries a signature checks with its key.
pub(crate) fn at_start(options: &CoreOptions, state: Option<&StateDir>) -> Held {
    let (key, warning) = read(options);
    let fallback = match (key, state) {
        (Some(key), Some(state)) => {
            a_store_does_not_check(state, &options.clock, &key).then(|| FALLBACK.to_owned())
        }
        _ => None,
    };
    Held {
        key,
        warning,
        fallback,
    }
}

/// The anchor's key where one holds, or why one found is not used.
fn read(options: &CoreOptions) -> (Option<Verifier>, Option<String>) {
    #[cfg(any(test, feature = "test-hooks"))]
    if let Some(key) = options.anchor_opening {
        return (Some(key), None);
    }
    let Ok(file) = anchor_file(&options.env) else {
        return (None, None);
    };
    // No file, no anchor: what reading it would say too, since a place
    // that refuses one with none there has nothing to warn of. Looked for
    // first because the place's check costs about 2 ms at every start on
    // Windows (the token's privileges, each asked for by name), where
    // most people have no anchor; one that appears after this look is
    // read at the next start.
    #[allow(
        clippy::disallowed_methods,
        reason = "whether the anchor's file is there, once, as the core starts"
    )]
    let looked = std::fs::symlink_metadata(&file);
    if looked
        .as_ref()
        .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
    {
        return (None, None);
    }
    match Anchor::read(&file) {
        Ok(None) => (None, None),
        Ok(Some(anchor)) => (opening_verifier(Some(&anchor), None), None),
        // Said only where a file is there: a place that refuses an anchor
        // with none installed has nothing to warn of.
        Err(why) => (
            None,
            looked.is_ok().then(|| {
                format!(
                    "The administrator's anchor is not used, and your approvals' password is \
                     asked as before: {why}"
                )
            }),
        ),
    }
}

/// Whether a store in `state` carries a signature that `key` does not
/// check: the user's pins, any project's trust, any project's stored
/// approvals, any project's ledger of what was learned, and the approval of
/// the user's own file. A store that cannot be read is not one: it counts
/// for nothing whatever key checks it. Read as a status reads them, once,
/// at the core's start, and only where an anchor holds.
fn a_store_does_not_check(state: &StateDir, clock: &SharedClock, key: &Verifier) -> bool {
    let not_theirs = |checked: Checked| checked == Checked::NotTheirs;
    let pins = || {
        PinStore::new(state.pins_file(), Arc::clone(clock))
            .pins(Some(key))
            .is_ok_and(|pins| not_theirs(pins.checked()))
    };
    let trust = || {
        TrustStore::new(state.trust_file(), Arc::clone(clock))
            .list(Some(key))
            .is_ok_and(|projects| projects.iter().any(|(_, _, checked)| not_theirs(*checked)))
    };
    let stored = || {
        crate::person::stored_files(&state.root().join("approvals"), clock)
            .into_iter()
            .filter(|(_, _, _, signed)| *signed)
            .any(|(file, project, _, _)| {
                ApprovalStore::new(&file, project, Arc::clone(clock))
                    .read(Some(key))
                    .is_ok_and(|set| not_theirs(set.checked()))
            })
    };
    let learned = || crate::knowledge::a_ledger_does_not_check(state.root(), key);
    let user_config = || {
        matches!(
            UserConfigStore::new(state.user_config_file(), Arc::clone(clock)).verified(Some(key)),
            Err(NoPin::NotTheirs)
        )
    };
    pins() || trust() || stored() || learned() || user_config()
}

#[cfg(test)]
mod tests;
