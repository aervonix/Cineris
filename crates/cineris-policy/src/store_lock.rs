//! The lock that keeps two writers of a stored file apart: the trust store,
//! the user's pins and a project's stored approvals.
//!
//! Each change to one of those files reads it, changes it and writes it
//! whole. Two sessions doing that at once would each write what they read
//! plus their own change, and the second write would undo the first: a
//! `revoke` of a project's trust that lands between another session's read
//! and write is put back. So a change holds this lock from before the read
//! until after the write.
//!
//! - **The lock is a file beside the store,** named as the store with
//!   `.lock` added (`trust.toml.lock`), created owner-only and opened
//!   without following a link. It is in the state directory with the store,
//!   which no tool can write.
//! - **It is the operating system's lock on an open file,** so it goes with
//!   its holder however that ends, and there is no stale lock to clear.
//!   The credentials file is kept the same way (`cineris-config`).
//! - **A file system that says it cannot lock gives no lock,** and the
//!   change goes ahead: two writers are then the user's to keep apart, as
//!   they were before there was a lock, and nothing stops working. Any other
//!   failure to lock is an error, and nothing is written.
//! - **Readers take no lock.** A store is replaced in one step, so a reader
//!   sees the old file or the new one.

#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "blocking file calls; a store is changed at start-up and on the blocking pool"
)]

use std::fs::File;
use std::io;
use std::path::Path;

use cineris_base::private;
#[cfg(test)]
pub(crate) use cineris_base::private::lock_path;

/// Takes the lock of the store at `file`, creating the store's directory
/// owner-only if it is missing: [`cineris_base::private::hold_lock`]. The
/// lock is held until the returned value is dropped. Waits while another
/// process holds it, which is for one read and one write of a small file.
///
/// # Errors
///
/// When the directory or the lock file cannot be made or opened, or a link
/// stands at the lock file's name.
pub(crate) fn hold(file: &Path) -> io::Result<Option<File>> {
    private::hold_lock(file)
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fs::TryLockError;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    /// A directory in the temporary directory, removed with it.
    pub(crate) struct Scratch(pub(crate) PathBuf);

    impl Scratch {
        pub(crate) fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            // A random part too: Windows soon gives an ended process's id to a new
            // one, and a folder left under the same name would be taken for this one.
            let dir = std::env::temp_dir().join(format!(
                "cineris-policy-lock-{}-{}-{:016x}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed),
                std::hash::BuildHasher::hash_one(
                    &std::collections::hash_map::RandomState::new(),
                    0u8,
                ),
            ));
            let _ = std::fs::remove_dir_all(&dir);
            Self(dir)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Makes `at` a link to the file `to`: `Err` with why where links cannot
    /// be made (a Windows account without the right), and a panic there on
    /// a CI runner, which can.
    pub(crate) fn link(to: &Path, at: &Path) -> Result<(), String> {
        #[cfg(unix)]
        let made = std::os::unix::fs::symlink(to, at);
        #[cfg(windows)]
        let made = std::os::windows::fs::symlink_file(to, at);
        match made {
            Ok(()) => Ok(()),
            Err(error) if std::env::var_os("GITHUB_ACTIONS").is_some() => {
                panic!("the CI runner cannot make a link: {error}")
            }
            Err(error) => Err(format!("cannot make a link here ({error})")),
        }
    }

    /// Whether the lock of the store at `file` is held: a second open of the
    /// lock file cannot take it. Both Linux (`flock`) and Windows
    /// (`LockFileEx`) keep two opens of one file apart, in one process too.
    pub(crate) fn is_held(file: &Path) -> bool {
        let other = File::open(lock_path(file)).expect("the lock file is there");
        match other.try_lock() {
            Ok(()) => false,
            Err(TryLockError::WouldBlock) => true,
            Err(TryLockError::Error(error)) => panic!("{error}"),
        }
    }

    #[test]
    fn a_lock_is_held_until_it_is_dropped_and_its_directory_is_made() {
        let scratch = Scratch::new();
        let store = scratch.0.join("state").join("trust.toml");
        let held = hold(&store).unwrap();
        assert!(held.is_some(), "this file system can lock");
        assert!(lock_path(&store).ends_with("trust.toml.lock"));
        assert!(is_held(&store));
        drop(held);
        assert!(!is_held(&store));
    }
}
