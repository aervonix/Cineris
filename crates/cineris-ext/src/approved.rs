//! The approved copy of an extension's version: the bytes its folder's
//! hash is taken over, kept so that a later change can be shown as a diff
//! against what the person approved, and so that the model can be given
//! the files as they were approved (`docs/steps/29/answered.md`, section
//! 5, "An approved copy", and section 8).
//!
//! **It can never be loaded as the extension.** It is read only into
//! [`ApprovedCopy`], which has, on purpose, no way to become a
//! [`Snapshot`] or a runtime's `Source`: no conversion, no method that
//! gives one, and no access to its files but as read-only text to show. A
//! test holds that list of its public methods
//! (`the_approved_copy_has_no_way_to_become_a_snapshot`). Writing it to
//! disk, and pruning it, are the core's.
//!
//! # The bytes
//!
//! Exactly [`Snapshot::hash`]'s input: the domain line
//! (`cineris extension folder, version 1\n`), then each file in the order
//! of its path's bytes, as its path's length in eight bytes,
//! little-endian, its path, its content's length the same way, and its
//! content. So a copy is checked by hashing it, and one that does not hash
//! to its name is not read at all.

use std::collections::BTreeMap;

use cineris_base::{ContentHash, visible};

use crate::folder::{self, MAX_DEPTH, MAX_FILE_BYTES, MAX_FILES, MAX_TOTAL_BYTES, Snapshot};

/// The longest path a copy holds, in bytes: sixteen names deep, well
/// inside what any extension's folder uses.
pub const MAX_PATH_BYTES: usize = 1024;

/// The most bytes a copy may be: the folder's caps, and each file's path
/// and lengths.
#[must_use]
pub const fn max_bytes() -> usize {
    folder::domain().len() + MAX_TOTAL_BYTES as usize + MAX_FILES * (16 + MAX_PATH_BYTES)
}

/// An approved version's files, read from its copy and checked by its
/// hash. Read-only, and never a [`Snapshot`]: see the module's docs.
#[derive(Clone, PartialEq, Eq)]
pub struct ApprovedCopy {
    files: BTreeMap<String, Vec<u8>>,
    hash: ContentHash,
}

impl std::fmt::Debug for ApprovedCopy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApprovedCopy")
            .field("files", &self.files.keys().collect::<Vec<_>>())
            .field("hash", &self.hash)
            .finish()
    }
}

impl ApprovedCopy {
    /// The bytes of the copy of `snapshot`: exactly what its hash is taken
    /// over.
    #[must_use]
    pub fn encode(snapshot: &Snapshot) -> Vec<u8> {
        let mut bytes = Vec::with_capacity(
            usize::try_from(snapshot.total_bytes()).unwrap_or(0) + folder::domain().len(),
        );
        folder::hash_input(snapshot.files(), |piece| bytes.extend_from_slice(piece));
        bytes
    }

    /// Reads a copy's bytes, which must hash to `hash`, strictly within the
    /// folder's caps: the domain line, then files in strictly ascending
    /// order of their paths, each path UTF-8 of non-empty names that are
    /// not `.` or `..`, and nothing after the last.
    ///
    /// # Errors
    ///
    /// Why the bytes are not a copy of the version of `hash`, in words.
    pub fn read(bytes: &[u8], hash: &ContentHash) -> Result<Self, String> {
        if bytes.len() > max_bytes() {
            return Err(format!(
                "the approved copy is {} bytes, more than the {} one may be",
                bytes.len(),
                max_bytes()
            ));
        }
        if ContentHash::of(bytes) != *hash {
            return Err(format!(
                "the approved copy does not hash to `{hash}`, the version it is kept as"
            ));
        }
        let mut rest = bytes
            .strip_prefix(folder::domain())
            .ok_or("the approved copy does not begin with the folder's domain line")?;
        let mut files = BTreeMap::new();
        let mut total: u64 = 0;
        let mut last: Option<String> = None;
        while !rest.is_empty() {
            if files.len() == MAX_FILES {
                return Err(format!(
                    "the approved copy holds more than {MAX_FILES} files"
                ));
            }
            let path_len = take_len(&mut rest)?;
            if path_len > MAX_PATH_BYTES as u64 {
                return Err(format!(
                    "a path of the approved copy is longer than {MAX_PATH_BYTES} bytes"
                ));
            }
            let path = take(&mut rest, path_len)?;
            let path = std::str::from_utf8(path)
                .map_err(|_| "a path of the approved copy is not UTF-8".to_owned())?
                .to_owned();
            check_path(&path)?;
            if last.as_ref().is_some_and(|last| *last >= path) {
                return Err(format!(
                    "the approved copy's path `{}` is out of order or given twice",
                    visible(&path)
                ));
            }
            let content_len = take_len(&mut rest)?;
            if content_len > MAX_FILE_BYTES {
                return Err(format!(
                    "`{}` in the approved copy is larger than 1 MiB",
                    visible(&path)
                ));
            }
            total += content_len;
            if total > MAX_TOTAL_BYTES {
                return Err("the approved copy holds more than 4 MiB".to_owned());
            }
            let content = take(&mut rest, content_len)?.to_vec();
            last = Some(path.clone());
            files.insert(path, content);
        }
        Ok(Self { files, hash: *hash })
    }

    /// The hash the copy was read under: the approved version's.
    #[must_use]
    pub fn hash(&self) -> ContentHash {
        self.hash
    }

    /// The files' paths and contents, in order, read-only.
    pub fn files(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.files
            .iter()
            .map(|(path, content)| (path.as_str(), content.as_slice()))
    }

    /// The content of the file at `path`, read-only.
    #[must_use]
    pub fn file(&self, path: &str) -> Option<&[u8]> {
        self.files.get(path).map(Vec::as_slice)
    }
}

/// A path the copy may hold: names joined by `/`, none empty, `.` or `..`,
/// at most [`MAX_DEPTH`] of them.
fn check_path(path: &str) -> Result<(), String> {
    let names: Vec<&str> = path.split('/').collect();
    if names.len() > MAX_DEPTH || names.iter().any(|name| matches!(*name, "" | "." | "..")) {
        return Err(format!(
            "`{}` is not a path an extension's folder holds",
            visible(path)
        ));
    }
    Ok(())
}

fn take_len(rest: &mut &[u8]) -> Result<u64, String> {
    let bytes = take(rest, 8)?;
    let mut length = [0_u8; 8];
    length.copy_from_slice(bytes);
    Ok(u64::from_le_bytes(length))
}

fn take<'a>(rest: &mut &'a [u8], length: u64) -> Result<&'a [u8], String> {
    let length = usize::try_from(length)
        .ok()
        .filter(|length| *length <= rest.len())
        .ok_or("the approved copy ends part way through a file")?;
    let (taken, left) = rest.split_at(length);
    *rest = left;
    Ok(taken)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot() -> Snapshot {
        Snapshot::from_files(
            [
                ("extension.toml", "api = 1\n"),
                ("lib/a.js", "export const a = 1;\n"),
                ("main.js", "import './lib/a.js';\n"),
            ]
            .into_iter()
            .map(|(path, content)| (path.to_owned(), content.as_bytes().to_vec()))
            .collect(),
        )
    }

    /// The copy's bytes are the hash's input: they hash to the snapshot's
    /// hash, and read back to its files.
    #[test]
    fn a_copy_is_the_bytes_its_hash_is_taken_over() {
        let snapshot = snapshot();
        let bytes = ApprovedCopy::encode(&snapshot);
        assert_eq!(ContentHash::of(&bytes), snapshot.hash());
        let copy = ApprovedCopy::read(&bytes, &snapshot.hash()).unwrap();
        assert_eq!(copy.hash(), snapshot.hash());
        let files: Vec<(&str, &[u8])> = copy.files().collect();
        let expected: Vec<(&str, &[u8])> = snapshot
            .paths()
            .map(|path| (path, snapshot.file(path).unwrap()))
            .collect();
        assert_eq!(files, expected);
        assert_eq!(copy.file("main.js"), snapshot.file("main.js"));
    }

    /// Bytes that do not hash to the name, or that hash to it and are not a
    /// copy, are refused.
    #[test]
    fn a_copy_that_does_not_hash_to_its_name_or_is_not_one_is_refused() {
        let snapshot = snapshot();
        let mut bytes = ApprovedCopy::encode(&snapshot);
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        assert!(
            ApprovedCopy::read(&bytes, &snapshot.hash())
                .unwrap_err()
                .contains("does not hash")
        );
        // Hashed to themselves, broken copies are still refused by their
        // form.
        let mut cut = ApprovedCopy::encode(&snapshot);
        cut.truncate(cut.len() - 3);
        let error = ApprovedCopy::read(&cut, &ContentHash::of(&cut)).unwrap_err();
        assert!(error.contains("ends part way"), "{error}");
        let mut out_of_order = folder::domain().to_vec();
        for path in ["b", "a"] {
            out_of_order.extend_from_slice(&1_u64.to_le_bytes());
            out_of_order.extend_from_slice(path.as_bytes());
            out_of_order.extend_from_slice(&0_u64.to_le_bytes());
        }
        let error = ApprovedCopy::read(&out_of_order, &ContentHash::of(&out_of_order)).unwrap_err();
        assert!(error.contains("out of order"), "{error}");
        let mut climbing = folder::domain().to_vec();
        climbing.extend_from_slice(&4_u64.to_le_bytes());
        climbing.extend_from_slice(b"../x");
        climbing.extend_from_slice(&0_u64.to_le_bytes());
        let error = ApprovedCopy::read(&climbing, &ContentHash::of(&climbing)).unwrap_err();
        assert!(error.contains("not a path"), "{error}");
        let no_domain = b"something else".to_vec();
        assert!(ApprovedCopy::read(&no_domain, &ContentHash::of(&no_domain)).is_err());
    }

    /// The copy can never be loaded as the extension: its public methods
    /// are these, and none gives a `Snapshot`, a runtime's `Source` or a
    /// path to run from. A method added to it must be added here, and its
    /// reviewer asked whether it opens such a way (section 5 of step 29's
    /// design). This file's text is the list's source: the test reads the
    /// methods declared `pub fn` in the type's `impl`.
    #[test]
    fn the_approved_copy_has_no_way_to_become_a_snapshot() {
        let source = include_str!("approved.rs");
        let start = source.find("impl ApprovedCopy {").unwrap();
        let body = &source[start..];
        let end = body.find("\n}\n").unwrap();
        let methods: Vec<&str> = body[..end]
            .lines()
            .filter_map(|line| line.trim().strip_prefix("pub fn "))
            .map(|rest| rest.split(['(', '<']).next().unwrap())
            .collect();
        assert_eq!(methods, ["encode", "read", "hash", "files", "file"]);
        // No conversion from it either.
        for conversion in [
            "for Snapshot",
            "for Source",
            "for crate::folder::Snapshot",
            "for crate::engine::Source",
        ] {
            assert!(
                !source.contains(&format!("impl From<ApprovedCopy> {conversion}")),
                "{conversion}"
            );
        }
        let signatures = &body[..end];
        assert!(!signatures.contains("-> Snapshot"));
        assert!(!signatures.contains("-> Source"));
    }
}
