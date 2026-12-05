//! `cargo xtask cache prune`: the main branch's superseded GitHub Actions
//! caches, which no run will read again, listed, and deleted when asked.
//!
//! Two kinds are kept on the main branch. The Windows build's
//! (`workspace-build-<OS>-<toolchain>-<checkout settings>-<commit>`) is saved
//! on every push, and a run restores the newest of its OS. rust-cache's
//! (`v0-rust-<job>-<OS>-<arch>-<environment>-<lockfile>`) is saved when its
//! key changes, and a run restores the newest of the key without its
//! lockfile's hash. Every older entry of either kind is never read again,
//! and they filled the repository's 10 GB, after which GitHub's eviction
//! chose what went (docs/testing-and-ci.md, "The workspace's own build,
//! cached").
//!
//! It reads by default, and deletes only with `--delete`, with the token of
//! whoever runs it. The main workflow's `prune-caches` job does the same
//! after each push to main, with a token that can write the caches alone.

use std::fmt::Write as _;

use serde_json::Value;

use crate::Result;

const USAGE: &str = "\
usage: cargo xtask cache prune [--delete] [--ref REF]

Lists the GitHub Actions caches of the main branch (or REF, a full ref such
as refs/heads/main) that no run will read again, through gh: of the Windows
build's (`workspace-build-<OS>-…`), all but each OS's newest; of
rust-cache's (`v0-rust-…`), all but the newest of each key without its
lockfile's hash, which is the one a run restores. It prints what it keeps,
what it would delete, and the sizes, and deletes nothing.

--delete deletes them, with gh's own token (it needs the repository's
`actions: write`, which a maintainer has).

Where the tree has no .git, name the repository:
`GH_REPO=OWNER/REPO cargo xtask cache prune`.";

/// One cache entry, as `GET /repos/{owner}/{repo}/actions/caches` lists it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Entry {
    pub(crate) id: u64,
    pub(crate) key: String,
    pub(crate) bytes: u64,
    pub(crate) created: String,
}

/// The group an entry is the newest of, when it is one of the kinds this
/// prunes: the Windows build's by its OS, rust-cache's by its key without
/// the lockfile's hash. `None` for any other cache, which is left alone.
pub(crate) fn group(key: &str) -> Option<String> {
    if let Some(rest) = key.strip_prefix("workspace-build-") {
        let os = rest.split('-').next().filter(|os| !os.is_empty())?;
        return Some(format!("workspace-build-{os}"));
    }
    if key.starts_with("v0-rust-") {
        let (group, lockfile) = key.rsplit_once('-')?;
        return (!lockfile.is_empty() && group != "v0-rust").then(|| group.to_owned());
    }
    None
}

/// The entries to keep and the entries to delete: the newest of each group
/// kept (by its creation time, then its id), every other of the group to
/// delete, and an entry of no group kept. Each list in the order given.
pub(crate) fn superseded(entries: &[Entry]) -> (Vec<&Entry>, Vec<&Entry>) {
    let mut newest: std::collections::BTreeMap<String, &Entry> = std::collections::BTreeMap::new();
    for entry in entries {
        let Some(group) = group(&entry.key) else {
            continue;
        };
        let slot = newest.entry(group).or_insert(entry);
        if (entry.created.as_str(), entry.id) > (slot.created.as_str(), slot.id) {
            *slot = entry;
        }
    }
    entries.iter().partition(|entry| {
        group(&entry.key)
            .is_none_or(|group| newest.get(&group).is_some_and(|kept| kept.id == entry.id))
    })
}

/// The entries with each listed once: the pages are asked for by number,
/// and an entry saved between two of them moves every later one down a
/// place, so the last of a page comes again as the first of the next.
pub(crate) fn distinct(mut entries: Vec<Entry>) -> Vec<Entry> {
    let mut seen = std::collections::BTreeSet::new();
    entries.retain(|entry| seen.insert(entry.id));
    entries
}

/// The entries of one page of `GET …/actions/caches`.
pub(crate) fn parse(json: &str) -> Result<Vec<Entry>> {
    let value: Value =
        serde_json::from_str(json).map_err(|error| format!("the caches: {error}"))?;
    let caches = value
        .get("actions_caches")
        .and_then(Value::as_array)
        .ok_or("the answer has no `actions_caches`")?;
    caches
        .iter()
        .map(|cache| {
            let text = |name: &str| cache.get(name).and_then(Value::as_str).map(str::to_owned);
            Ok(Entry {
                id: cache
                    .get("id")
                    .and_then(Value::as_u64)
                    .ok_or("a cache with no id")?,
                key: text("key").ok_or("a cache with no key")?,
                bytes: cache
                    .get("size_in_bytes")
                    .and_then(Value::as_u64)
                    .unwrap_or(0),
                created: text("created_at").unwrap_or_default(),
            })
        })
        .collect()
}

fn megabytes(bytes: u64) -> u64 {
    bytes / (1024 * 1024)
}

/// What `prune` prints: each entry kept and each to delete, with sizes and
/// the totals.
pub(crate) fn report(kept: &[&Entry], gone: &[&Entry], deleting: bool) -> String {
    let mut text = String::new();
    for entry in kept {
        let _ = writeln!(
            text,
            "keep    {} ({} MB)",
            entry.key,
            megabytes(entry.bytes)
        );
    }
    let verb = if deleting { "delete " } else { "would delete" };
    for entry in gone {
        let _ = writeln!(text, "{verb} {} ({} MB)", entry.key, megabytes(entry.bytes));
    }
    let total = |entries: &[&Entry]| megabytes(entries.iter().map(|entry| entry.bytes).sum());
    let _ = writeln!(
        text,
        "{} kept, {} MB; {} {}, {} MB.{}",
        kept.len(),
        total(kept),
        gone.len(),
        if deleting { "deleted" } else { "to delete" },
        total(gone),
        if deleting || gone.is_empty() {
            ""
        } else {
            " Nothing was deleted: --delete deletes them."
        }
    );
    text
}

/// `cargo xtask cache …`
pub(crate) fn run(arguments: &[String]) -> Result<()> {
    let Some((verb, rest)) = arguments.split_first() else {
        return Err(USAGE.to_owned());
    };
    if verb != "prune" {
        return Err(format!("`cache {verb}`?\n{USAGE}"));
    }
    let mut delete = false;
    let mut reference = "refs/heads/main".to_owned();
    let mut words = rest.iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "--delete" => delete = true,
            "--dry-run" => delete = false,
            "--ref" => {
                let value = words
                    .next()
                    .ok_or_else(|| format!("`--ref` needs a ref\n{USAGE}"))?;
                if !value.starts_with("refs/") {
                    return Err(format!(
                        "`--ref {value}`: a full ref, such as refs/heads/main\n{USAGE}"
                    ));
                }
                reference.clone_from(value);
            }
            "--help" | "-h" => return Err(USAGE.to_owned()),
            other => return Err(format!("`{other}`?\n{USAGE}")),
        }
    }
    let mut entries = Vec::new();
    for page in 1.. {
        let json = crate::runs::gh(&[
            "api",
            &format!(
                "repos/{{owner}}/{{repo}}/actions/caches?ref={reference}&sort=created_at&direction=desc&per_page=100&page={page}"
            ),
        ])?;
        let found = parse(&json)?;
        let last = found.len() < 100;
        entries.extend(found);
        if last {
            break;
        }
    }
    let entries = distinct(entries);
    let (kept, gone) = superseded(&entries);
    if delete {
        for entry in &gone {
            crate::runs::gh(&[
                "api",
                "-X",
                "DELETE",
                &format!("repos/{{owner}}/{{repo}}/actions/caches/{}", entry.id),
            ])
            .map_err(|error| format!("deleting {}: {error}", entry.key))?;
        }
    }
    print!("{}", report(&kept, &gone, delete));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Entry, distinct, group, parse, report, superseded};

    fn entry(id: u64, key: &str, created: &str) -> Entry {
        Entry {
            id,
            key: key.to_owned(),
            bytes: id * 1024 * 1024,
            created: created.to_owned(),
        }
    }

    #[test]
    fn an_entry_is_grouped_with_those_a_run_chooses_the_newest_of() {
        assert_eq!(
            group("workspace-build-Windows-48594a2f-acac433d-cdc521ab").as_deref(),
            Some("workspace-build-Windows")
        );
        assert_eq!(
            group("v0-rust-test-Windows_NT-x64-97438d56-c37e0c69").as_deref(),
            Some("v0-rust-test-Windows_NT-x64-97438d56")
        );
        for other in [
            "workspace-build-",
            "v0-rust-",
            "v0-rust-x",
            "node-cache-Linux-abc",
            "corpus-1",
        ] {
            assert_eq!(group(other), None, "{other}");
        }
    }

    #[test]
    fn the_newest_of_each_group_is_kept_and_every_other_cache_too() {
        let entries = [
            entry(9, "workspace-build-Windows-t-s-ccc", "2026-12-05T09:01:00Z"),
            entry(8, "workspace-build-Windows-t-s-bbb", "2026-12-05T08:48:00Z"),
            entry(7, "workspace-build-Linux-t-s-aaa", "2026-12-05T08:00:00Z"),
            entry(
                6,
                "v0-rust-test-Linux-x64-42e0805e-c37e0c69",
                "2026-12-04T12:52:00Z",
            ),
            entry(
                5,
                "v0-rust-test-Linux-x64-42e0805e-f7753512",
                "2026-12-04T10:28:00Z",
            ),
            entry(
                4,
                "v0-rust-test-Linux-x64-52ff54b7-f7753512",
                "2026-12-04T10:29:00Z",
            ),
            entry(3, "corpus-1", "2026-11-01T00:00:00Z"),
            // Listed out of order: the time decides, not the place.
            entry(2, "workspace-build-Windows-t-s-old", "2026-12-04T00:00:00Z"),
            entry(
                10,
                "workspace-build-Windows-t-s-newer",
                "2026-12-05T09:30:00Z",
            ),
            // Another cache of the same name's shape, older: not this
            // command's, and kept whatever its age.
            entry(11, "corpus-0", "2026-10-01T00:00:00Z"),
        ];
        let (kept, gone) = superseded(&entries);
        let ids = |list: &[&Entry]| list.iter().map(|entry| entry.id).collect::<Vec<_>>();
        assert_eq!(ids(&kept), [7, 6, 4, 3, 10, 11]);
        assert_eq!(ids(&gone), [9, 8, 5, 2]);
        // Two of one time: the larger id is the later.
        let tied = [
            entry(1, "workspace-build-Windows-a", "2026-12-05T00:00:00Z"),
            entry(2, "workspace-build-Windows-b", "2026-12-05T00:00:00Z"),
        ];
        let (kept, gone) = superseded(&tied);
        assert_eq!((ids(&kept), ids(&gone)), (vec![2], vec![1]));
    }

    #[test]
    fn the_report_says_what_is_kept_what_goes_and_whether_it_went() {
        let entries = [
            entry(
                300,
                "workspace-build-Windows-t-s-new",
                "2026-12-05T09:00:00Z",
            ),
            entry(
                200,
                "workspace-build-Windows-t-s-old",
                "2026-12-05T08:00:00Z",
            ),
        ];
        let (kept, gone) = superseded(&entries);
        let dry = report(&kept, &gone, false);
        assert!(
            dry.contains("keep    workspace-build-Windows-t-s-new (300 MB)\n"),
            "{dry}"
        );
        assert!(
            dry.contains("would delete workspace-build-Windows-t-s-old (200 MB)\n"),
            "{dry}"
        );
        assert!(
            dry.ends_with(
                "1 kept, 300 MB; 1 to delete, 200 MB. Nothing was deleted: --delete deletes them.\n"
            ),
            "{dry}"
        );
        let done = report(&kept, &gone, true);
        assert!(
            done.ends_with("1 kept, 300 MB; 1 deleted, 200 MB.\n"),
            "{done}"
        );
    }

    #[test]
    fn an_entry_two_pages_both_gave_is_kept_or_deleted_once() {
        // The newest of its group, listed again at the top of the next page.
        let listed = vec![
            entry(9, "workspace-build-Windows-t-s-ccc", "2026-12-05T09:01:00Z"),
            entry(8, "workspace-build-Windows-t-s-bbb", "2026-12-05T08:48:00Z"),
            entry(9, "workspace-build-Windows-t-s-ccc", "2026-12-05T09:01:00Z"),
            entry(8, "workspace-build-Windows-t-s-bbb", "2026-12-05T08:48:00Z"),
        ];
        let entries = distinct(listed);
        let (kept, gone) = superseded(&entries);
        let ids = |list: &[&Entry]| list.iter().map(|entry| entry.id).collect::<Vec<_>>();
        assert_eq!((ids(&kept), ids(&gone)), (vec![9], vec![8]));
    }

    #[test]
    fn a_page_of_caches_is_read() {
        let json = r#"{"total_count":2,"actions_caches":[
            {"id":11,"key":"workspace-build-Windows-a","size_in_bytes":1048576,"created_at":"2026-12-05T09:01:00Z","ref":"refs/heads/main"},
            {"id":12,"key":"v0-rust-lint-Linux-x64-1-2","size_in_bytes":0,"created_at":"2026-12-05T09:02:00Z"}]}"#;
        let entries = parse(json).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(
            (
                entries[0].id,
                entries[0].key.as_str(),
                entries[0].bytes,
                entries[0].created.as_str()
            ),
            (
                11,
                "workspace-build-Windows-a",
                1_048_576,
                "2026-12-05T09:01:00Z"
            )
        );
        assert_eq!(entries[1].bytes, 0);
        assert!(parse("{}").is_err());
        assert!(parse(r#"{"actions_caches":[{"key":"x"}]}"#).is_err());
    }
}
