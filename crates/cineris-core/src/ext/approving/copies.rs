//! The approved copies: one file for each version of an extension the
//! person approved, `<state dir>/extensions/approved/<hash>`, holding
//! [`ApprovedCopy::encode`]'s bytes (step 29's design, section 5, "An
//! approved copy of each approved version").
//!
//! - **Written on every approval,** a proposal's and `cineris ext add`'s:
//!   owner-only and atomically, never through a link at its name (one there
//!   is taken away, not followed), and never into a folder of copies that is
//!   itself a link.
//! - **Pruned with the registration cache,** of the hashes no pin names
//!   (`found::pipeline`'s `Kept::keep`, which reads every pin: the user's,
//!   held ones included, and every project's). Nothing is pruned while a
//!   store cannot be read, and nothing but a file or a link whose name is a
//!   hash is ever removed.
//! - **Never loaded as the extension.** It is a file, not a folder, and no
//!   root of extensions is in the state directory; it is read only into
//!   [`ApprovedCopy`], which has no way to become a snapshot or a runtime's
//!   source.
//!
//! Each of these blocks on the file system: an approval's write runs on the
//! blocking pool, as the cache's keep does, or on a subcommand's main
//! thread (`cineris ext add`).

#![allow(
    clippy::disallowed_methods,
    reason = "these block, and run on the blocking pool or a subcommand's main thread, never on               the core's thread"
)]

use std::io::Read as _;
use std::path::{Path, PathBuf};

use cineris_base::{AtomicWriteOptions, Clock, ContentHash, open_regular, private, write_atomic};
use cineris_config::StateDir;
use cineris_ext::approved::{ApprovedCopy, max_bytes};
use cineris_ext::folder::Snapshot;

/// Where the copy of the version of `hash` is kept.
pub(crate) fn path_of(state: &StateDir, hash: &ContentHash) -> PathBuf {
    state.approved_copies_dir().join(hash.to_hex())
}

/// Whether what is at `path` is a link (on Windows, a junction or another
/// link-like reparse point too), looked at without following it.
fn is_link(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|found| found.file_type().is_symlink())
}

/// Takes the link at `path` away, itself: a link to a folder is a folder's
/// entry on Windows, a file's on Linux.
fn unlink(path: &Path) -> std::io::Result<()> {
    std::fs::remove_file(path).or_else(|_| std::fs::remove_dir(path))
}

/// Writes the approved copy of `snapshot`, under its hash: owner-only and
/// atomically, never through a link at its name. Keyed by the hash, it
/// loads nothing.
///
/// # Errors
///
/// Why it was not written, in words that follow a colon.
pub(crate) fn write(
    state: &StateDir,
    snapshot: &Snapshot,
    clock: &dyn Clock,
) -> Result<(), String> {
    let folder = state.approved_copies_dir();
    private::create_dir_all(&folder).map_err(|error| {
        format!(
            "the folder of approved copies `{}` could not be made: {error}",
            folder.display()
        )
    })?;
    if is_link(&folder) {
        return Err(format!(
            "the folder of approved copies `{}` is a link, which is not written through",
            folder.display()
        ));
    }
    let at = path_of(state, &snapshot.hash());
    // A link at its name is taken away, never written through; one put
    // there between this and the write is refused by the write.
    if is_link(&at) {
        unlink(&at).map_err(|error| {
            format!(
                "the link at the approved copy's name `{}` could not be taken away: {error}",
                at.display()
            )
        })?;
    }
    let options = AtomicWriteOptions {
        sync: true,
        owner_only: true,
        follow_links: false,
        ..AtomicWriteOptions::default()
    };
    write_atomic(&at, &ApprovedCopy::encode(snapshot), &options, clock)
        .map_err(|error| format!("the approved copy could not be written: {error}"))
}

/// Reads the approved copy of `hash`, never through a link at its name,
/// within the folder's caps, checked by its hash: only ever into an
/// [`ApprovedCopy`].
///
/// # Errors
///
/// Why there is no copy of `hash` to read, in words that follow a colon.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "read by the diff of a change and `propose_extension`'s `source`, which come \
                  with step 29's later pull requests"
    )
)]
pub(crate) fn read(state: &StateDir, hash: &ContentHash) -> Result<ApprovedCopy, String> {
    let at = path_of(state, hash);
    let (file, _) = open_regular(&at).map_err(|error| format!("`{}`: {error}", at.display()))?;
    let limit = u64::try_from(max_bytes()).unwrap_or(u64::MAX);
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| format!("`{}` could not be read: {error}", at.display()))?;
    ApprovedCopy::read(&bytes, hash)
}

/// Removes the copy of each hash `keep` does not keep: a file or a link
/// whose name is a hash, never a folder, never through a link. A folder of
/// copies that is a link, or not a folder, is not pruned. Gives how many
/// were removed.
///
/// # Errors
///
/// Why the folder could not be pruned, in words that follow a colon.
pub(crate) fn prune(
    state: &StateDir,
    keep: impl Fn(&ContentHash) -> bool,
) -> Result<usize, String> {
    let folder = state.approved_copies_dir();
    match std::fs::symlink_metadata(&folder) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(format!("`{}`: {error}", folder.display())),
        Ok(found) if !found.is_dir() || found.file_type().is_symlink() => {
            return Err(format!(
                "`{}` is not a folder, and is not pruned",
                folder.display()
            ));
        }
        Ok(_) => {}
    }
    let entries =
        std::fs::read_dir(&folder).map_err(|error| format!("`{}`: {error}", folder.display()))?;
    let mut removed = 0;
    for entry in entries.flatten() {
        let Some(hash) = entry.file_name().to_str().and_then(ContentHash::from_hex) else {
            continue;
        };
        if keep(&hash) {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let gone = if kind.is_symlink() {
            unlink(&entry.path())
        } else if kind.is_file() {
            std::fs::remove_file(entry.path())
        } else {
            continue;
        };
        if gone.is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

#[cfg(test)]
mod tests;
