//! The session's [`Approve`]: what a signed yes does, in the order of step
//! 29's design, section 3, "What happens on the signature, in this order".
//!
//! 1. **The approved copy and the registration cache's entry are written**
//!    ([`super::copies`], `cineris_ext::cache`): both keyed by the hash, and
//!    neither loads anything.
//! 2. **The pin is committed** (`PinStore::commit`) with the proposal and
//!    the signature, checked with the core's key. A refusal (`NotSigned`,
//!    `Moved`, or the store failing) writes no folder: a version approved
//!    before stays on disk as it was.
//! 3. **The folder is written** from the snapshot in memory, the one the
//!    front end hashed, through `cineris ext add`'s writer
//!    (`ext::manage::write_folder`), to `<config dir>/extensions/<name>`,
//!    unless the folder there holds the snapshot already (a hand edit's,
//!    approved as it was read), which is left as it is. If this fails after the pin, the extension stands approved with its
//!    folder not as pinned: the session's finding holds it, failing closed,
//!    and [`Approved::loaded`] says why.
//! 4. **The session settles at once,** inside the call: the same `settle` a
//!    turn's start runs after a change, under the same lock
//!    (`found::pipeline`'s `Shared::approve`), so that what is loaded is
//!    exactly what the next turn's start would load.

use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, Weak};

use cineris_base::{SharedClock, in_code, private};
use cineris_config::StateDir;
use cineris_ext::cache::RegistrationCache;
use cineris_ext::folder::Snapshot;
use cineris_policy::signed::Verifier;
use cineris_policy::{PinError, PinStore};
use cineris_tools::BoxFuture;

use super::{Approval, Approve, Approved, NotApproved, copies};
use crate::ext::found::{Extensions, shown_path, with_paths_shown};
use crate::ext::manage::{folder_name_refused, write_folder};

/// Where an approval is written, as the session's finding knows it.
pub(crate) struct Places<'a> {
    /// The state directory: the approved copies, the cache and the pins.
    pub(crate) state: Option<&'a StateDir>,
    /// The user's folder of extensions, resolved: `<config dir>/extensions`.
    pub(crate) users: Option<PathBuf>,
    /// The home directory, which a path the person is shown is under.
    pub(crate) home: Option<&'a Path>,
    /// The session's clock.
    pub(crate) clock: &'a SharedClock,
}

/// What steps 1 to 3 did, for the session to settle after.
#[derive(Debug)]
pub(crate) struct Written {
    /// Where the folder is, as the person is shown paths.
    pub(crate) destination: String,
    /// The folder's write, after the pin: what it set aside and could not
    /// remove, or why it was not written.
    pub(crate) folder: Result<Option<String>, String>,
}

/// Steps 1 to 3 of an approval, in their order. Blocks.
///
/// # Errors
///
/// What refused it before the pin was committed, or the commit itself: no
/// folder is written then.
pub(crate) fn write(
    places: &Places<'_>,
    approval: Approval,
    verifier: &Verifier,
) -> Result<Written, NotApproved> {
    let Approval {
        settle: _,
        name,
        snapshot,
        entry,
        proposal,
        signature,
    } = approval;
    let code = in_code(&name).into_owned();
    let not = |why: String| {
        NotApproved::Failed(format!(
            "The extension `{code}` was not approved: {why}. Nothing was pinned, and nothing was \
             written to your folder of extensions."
        ))
    };
    if let Some(why) = folder_name_refused(&name) {
        return Err(not(why.to_owned()));
    }
    let state = places
        .state
        .ok_or_else(|| not("no state directory could be worked out to pin it in".to_owned()))?;
    let root = places.users.clone().ok_or_else(|| {
        not("no configuration directory could be worked out to write it in".to_owned())
    })?;
    let shown = |path: &Path| in_code(&shown_path(path, places.home)).into_owned();
    let target = root.join(&name);
    let destination = shown(&target);
    let hash = snapshot.hash();
    // 1. Keyed by the hash, loading nothing: pruned if no pin comes to
    // name them.
    copies::write(state, &snapshot, &**places.clock)
        .map_err(|why| not(with_paths_shown(&why, &[state.root()], places.home)))?;
    RegistrationCache::new(state.registration_cache_file())
        .with_clock(Arc::clone(places.clock))
        .put(&hash, entry)
        .map_err(|why| {
            not(with_paths_shown(
                &why.to_string(),
                &[&state.registration_cache_file()],
                places.home,
            ))
        })?;
    // 2. The store checks the signature and that the pins did not move,
    // under its lock. Refused, nothing below is done.
    cineris_base::hook::point(BEFORE_THE_PIN_IS_COMMITTED);
    let pins = state.pins_file();
    PinStore::new(&pins, Arc::clone(places.clock))
        .commit(&proposal, &signature, verifier)
        .map_err(|failure| {
            let said = with_paths_shown(&failure.to_string(), &[&pins], places.home);
            match failure {
                PinError::NotSigned { .. } => NotApproved::NotSigned(said),
                PinError::Moved { .. } => NotApproved::Moved(said),
                _ => not(said),
            }
        })?;
    // Another session's prune between 1 and 2, when no pin named the hash
    // yet, may have taken the copy: the pin names it now, so it is written
    // again and no prune takes it after. At best effort: without it, a
    // later change's review says the approved files are not kept. (A cache
    // entry taken so is written again by the settle that follows this
    // write, which registers the extension from its code and keeps that
    // only as signed.)
    if copies::read(state, &hash).is_err() {
        let _ = copies::write(state, &snapshot, &**places.clock);
    }
    // A process that left a thread of this hash running refuses to start
    // it again until it is approved anew: this is that approval.
    cineris_ext::engine::forget_abandoned(&hash);
    // 3. From the snapshot in memory, never a second read of anything. A
    // folder that holds it already (a hand edit approved as it is, unchanged
    // since its review read it) is left as it is, as `cineris ext add`
    // leaves one it approves in place; anything else is put back as shown.
    cineris_base::hook::point(BEFORE_THE_FOLDER_IS_WRITTEN);
    if Snapshot::read_unfollowed(&target)
        .0
        .is_ok_and(|there| there.hash() == hash)
    {
        return Ok(Written {
            destination,
            folder: Ok(None),
        });
    }
    let folder = private::create_dir_all(&root)
        .map_err(|failure| format!("`{}` could not be made: {failure}", shown(&root)))
        .and_then(|()| {
            write_folder(&target, &snapshot)
                .map_err(|failure| format!("`{destination}` could not be written: {failure}"))
        })
        .map(|aside| {
            aside.map(|(path, why)| {
                format!(
                    "what was there before was set aside at `{}` and could not be removed: {why}",
                    shown(&path)
                )
            })
        });
    Ok(Written {
        destination,
        folder,
    })
}

/// A point the approval reaches once the approved copy and the cache's
/// entry are written, before the pin is committed.
pub const BEFORE_THE_PIN_IS_COMMITTED: &str =
    "an approval: its copy and its registration are written, its pin is not committed yet";

/// A point the approval reaches once its pin is committed, before its
/// folder is written.
pub const BEFORE_THE_FOLDER_IS_WRITTEN: &str =
    "an approval: its pin is committed, its folder is not written yet";

/// The session's [`Approve`]: made as the session is put together, beside
/// its extensions, and bound to them once its finding starts.
pub(crate) struct SessionApprove {
    /// The core's key, once the person opened their approvals: what the
    /// pin's signature is checked with.
    person: Arc<crate::person::Opened>,
    /// The session's extensions, once the session is open: weak, since the
    /// tool that holds this is in their registry.
    extensions: OnceLock<Weak<Extensions>>,
}

impl std::fmt::Debug for SessionApprove {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionApprove").finish_non_exhaustive()
    }
}

impl SessionApprove {
    /// The approval of a session whose core opens the person's approvals in
    /// `person`.
    pub(crate) fn new(person: Arc<crate::person::Opened>) -> Arc<Self> {
        Arc::new(Self {
            person,
            extensions: OnceLock::new(),
        })
    }

    /// Binds it to the session's extensions, once their finding started.
    pub(crate) fn bind(&self, extensions: &Arc<Extensions>) {
        let _ = self.extensions.set(Arc::downgrade(extensions));
    }
}

impl Approve for SessionApprove {
    fn approve(&self, approval: Approval) -> BoxFuture<'_, Result<Approved, NotApproved>> {
        Box::pin(async move {
            let code = in_code(&approval.name).into_owned();
            let Some(extensions) = self.extensions.get().and_then(Weak::upgrade) else {
                return Err(NotApproved::Failed(format!(
                    "The extension `{code}` was not approved: the session is not open. Nothing \
                     was pinned or written."
                )));
            };
            let Some(verifier) = self.person.verifier() else {
                return Err(NotApproved::Failed(format!(
                    "The extension `{code}` was not approved: your approvals are not open in \
                     this session, so nothing could be pinned. Nothing was written."
                )));
            };
            extensions.approve(approval, verifier).await
        })
    }
}
