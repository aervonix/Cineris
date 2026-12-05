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

use cineris_config::Env;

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

#[cfg(test)]
mod tests;
