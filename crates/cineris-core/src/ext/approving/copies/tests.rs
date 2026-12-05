//! The approved copies' store: written owner-only, atomically and never
//! through a link at its name; read only into an `ApprovedCopy`; and never
//! found as an extension.

use std::sync::Arc;

use cineris_base::{FakeClock, SharedClock};
use cineris_ext::discover::{self, Root};

use super::*;

fn version(body: &str) -> Snapshot {
    Snapshot::from_files(
        [
            (
                "extension.toml",
                "api = 1\nname = \"tracker\"\nversion = \"1\"\nmain = \"main.js\"\n".to_owned(),
            ),
            ("main.js", body.to_owned()),
        ]
        .into_iter()
        .map(|(path, content)| (path.to_owned(), content.into_bytes()))
        .collect(),
    )
}

fn clock() -> SharedClock {
    Arc::new(FakeClock::starting_at("2026-12-04T10:00:00Z").unwrap())
}

/// A copy is written under its hash as the bytes its hash is taken over,
/// owner-only, and read back only as an `ApprovedCopy` of that hash; a
/// second write of it is the same file.
#[test]
fn an_approved_copy_is_written_owner_only_under_its_hash_and_read_back_as_a_copy() {
    let scratch = cineris_testkit::Scratch::outside("cineris-core-unit", "approved_copy_write");
    let state = StateDir::new(scratch.join("state"));
    let snapshot = version("cineris.tool({});");
    write(&state, &snapshot, &*clock()).unwrap();
    let at = path_of(&state, &snapshot.hash());
    assert_eq!(
        at,
        scratch
            .join("state/extensions/approved")
            .join(snapshot.hash().to_hex())
    );
    assert_eq!(std::fs::read(&at).unwrap(), ApprovedCopy::encode(&snapshot));
    assert!(private::is_private(&at).unwrap(), "owner-only");
    let copy = read(&state, &snapshot.hash()).unwrap();
    assert_eq!(copy.hash(), snapshot.hash());
    assert_eq!(copy.file("main.js"), Some(&b"cineris.tool({});"[..]));
    write(&state, &snapshot, &*clock()).unwrap();
    assert_eq!(
        std::fs::read_dir(state.approved_copies_dir())
            .unwrap()
            .count(),
        1
    );
    // A copy under another hash's name is not read as that version.
    let other = version("another");
    std::fs::copy(&at, path_of(&state, &other.hash())).unwrap();
    assert!(read(&state, &other.hash()).is_err());
}

/// The write is atomic: until the new copy takes its name, what was at the
/// name is there whole, and nothing is at it part written.
#[test]
fn an_approved_copy_takes_its_name_whole() {
    let scratch = cineris_testkit::Scratch::outside("cineris-core-unit", "approved_copy_atomic");
    let state = StateDir::new(scratch.join("state"));
    let snapshot = version("cineris.tool({});");
    let at = path_of(&state, &snapshot.hash());
    std::fs::create_dir_all(state.approved_copies_dir()).unwrap();
    std::fs::write(&at, "what was there").unwrap();
    let hold = cineris_testkit::Hold::new(cineris_base::atomic::BEFORE_THE_RENAME);
    let writing = {
        let state = state.clone();
        let snapshot = snapshot.clone();
        std::thread::spawn(move || write(&state, &snapshot, &*clock()))
    };
    hold.reach();
    assert_eq!(std::fs::read_to_string(&at).unwrap(), "what was there");
    hold.release();
    writing.join().unwrap().unwrap();
    assert_eq!(std::fs::read(&at).unwrap(), ApprovedCopy::encode(&snapshot));
}

/// A link at a copy's name is taken away and never written through: what
/// it leads to is untouched, and the copy is a file of its own. A folder of
/// copies that is a link is not written into, nor pruned.
#[cfg(unix)]
#[test]
fn an_approved_copy_is_never_written_through_a_link() {
    let scratch = cineris_testkit::Scratch::outside("cineris-core-unit", "approved_copy_link");
    let state = StateDir::new(scratch.join("state"));
    let snapshot = version("cineris.tool({});");
    let outside = scratch.join("outside");
    std::fs::write(&outside, "the person's file").unwrap();
    std::fs::create_dir_all(state.approved_copies_dir()).unwrap();
    let at = path_of(&state, &snapshot.hash());
    std::os::unix::fs::symlink(&outside, &at).unwrap();
    write(&state, &snapshot, &*clock()).unwrap();
    assert_eq!(
        std::fs::read_to_string(&outside).unwrap(),
        "the person's file"
    );
    assert!(
        !std::fs::symlink_metadata(&at)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert_eq!(std::fs::read(&at).unwrap(), ApprovedCopy::encode(&snapshot));
    // A link at the name is not read through either.
    std::fs::remove_file(&at).unwrap();
    std::os::unix::fs::symlink(&outside, &at).unwrap();
    assert!(read(&state, &snapshot.hash()).is_err());
    // The folder of copies a link: not written into, not pruned.
    let elsewhere = scratch.join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::write(elsewhere.join(snapshot.hash().to_hex()), "x").unwrap();
    std::fs::remove_dir_all(state.approved_copies_dir()).unwrap();
    std::os::unix::fs::symlink(&elsewhere, state.approved_copies_dir()).unwrap();
    assert!(write(&state, &version("other"), &*clock()).is_err());
    assert!(prune(&state, |_| false).is_err());
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 1);
}

/// A copy can never be loaded as the extension: it is a file, which no
/// root takes for an extension's folder, even a root put at the copies'
/// own folder or at the state directory's.
#[test]
fn an_approved_copy_is_never_found_as_an_extension() {
    let scratch = cineris_testkit::Scratch::outside("cineris-core-unit", "approved_copy_found");
    let state = StateDir::new(scratch.join("state"));
    write(&state, &version("cineris.tool({});"), &*clock()).unwrap();
    let resolver =
        cineris_base::PathResolver::new(scratch.path(), cineris_base::PathOptions::new()).unwrap();
    for dir in [state.approved_copies_dir(), state.root().join("extensions")] {
        let root = Root {
            source: cineris_ext::source::Source::User,
            dir: dir.clone(),
        };
        let found = discover::discover(&[root], &resolver);
        assert!(found.found.is_empty(), "{dir:?}: {:?}", found.found);
    }
}

/// Pruning removes the copies of the hashes not kept, and nothing else:
/// not a name that is no hash, not a folder.
#[test]
fn pruning_removes_only_the_copies_not_kept() {
    let scratch = cineris_testkit::Scratch::outside("cineris-core-unit", "approved_copy_prune");
    let state = StateDir::new(scratch.join("state"));
    let kept = version("kept");
    let dropped = version("dropped");
    for one in [&kept, &dropped] {
        write(&state, one, &*clock()).unwrap();
    }
    let folder = state.approved_copies_dir();
    std::fs::write(folder.join("notes"), "n").unwrap();
    std::fs::create_dir_all(folder.join(version("a folder").hash().to_hex())).unwrap();
    assert_eq!(prune(&state, |hash| *hash == kept.hash()).unwrap(), 1);
    assert!(path_of(&state, &kept.hash()).is_file());
    assert!(!path_of(&state, &dropped.hash()).exists());
    assert!(folder.join("notes").is_file());
    assert!(folder.join(version("a folder").hash().to_hex()).is_dir());
    assert_eq!(
        prune(&StateDir::new(scratch.join("none")), |_| false).unwrap(),
        0
    );
}
