//! A proposal's rules: the files of an extension the model proposes, made
//! into a [`Snapshot`] in memory (`docs/steps/29/answered.md`, section 1,
//! "What a proposal may hold").
//!
//! - **At most [`MAX_FILES`] files and [`MAX_TOTAL_BYTES`] in all.**
//! - **Paths of plain ASCII names:** each name of `A`–`Z`, `a`–`z`, `0`–`9`,
//!   `_`, `-` and `.`, joined by `/`. No name may be empty, `.` or `..`,
//!   end in `.`, or be refused by [`folder::unportable`] (a Windows
//!   device's name). No two paths, and no path and folder, may differ only
//!   in ASCII case, and no file may be named as a folder of another. At most
//!   [`MAX_DEPTH`] names deep.
//! - **Text that keeps its lines:** no control character but tab and line
//!   feed, a carriage return only before a line feed, and no U+2028 or
//!   U+2029, at which JavaScript ends a line that a viewer may draw inline.
//!
//! **The rule is a round trip:** a proposal that passes, written as files
//! and read back through handles ([`Snapshot::read_unfollowed`]), has the
//! same hash, on both systems (a property test holds it).

use std::collections::BTreeMap;

use cineris_base::visible;

use crate::folder::{self, Snapshot};

/// The most files a proposal holds.
pub const MAX_FILES: usize = 64;
/// The most bytes a proposal's files hold in all.
pub const MAX_TOTAL_BYTES: usize = 256 * 1024;
/// The most names a path has.
pub const MAX_DEPTH: usize = 16;

/// Why a proposal's files are refused: a reason the model can act on, every
/// path in it escaped.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct ProposalError(pub String);

/// The snapshot of the proposal of `files`, by path, each a file's text,
/// under the rules of the module's docs.
///
/// # Errors
///
/// The first rule a file breaks, and how to mend it.
pub fn snapshot(files: &BTreeMap<String, String>) -> Result<Snapshot, ProposalError> {
    if files.len() > MAX_FILES {
        return Err(ProposalError(format!(
            "a proposal holds at most {MAX_FILES} files, and this one holds {}",
            files.len()
        )));
    }
    let total: usize = files.values().map(String::len).sum();
    if total > MAX_TOTAL_BYTES {
        return Err(ProposalError(format!(
            "a proposal's files hold at most 256 KiB in all, and these hold {total} bytes"
        )));
    }
    // Every file and folder by its name with ASCII's case folded: two that
    // fold alike are one on a system that ignores case.
    let mut seen: BTreeMap<String, (&str, bool)> = BTreeMap::new();
    for (path, content) in files {
        check_path(path)?;
        let names: Vec<&str> = path.split('/').collect();
        for end in 1..=names.len() {
            let is_file = end == names.len();
            let node = &path[..names[..end]
                .iter()
                .map(|name| name.len() + 1)
                .sum::<usize>()
                - 1];
            let folded = node.to_ascii_lowercase();
            match seen.get(&folded) {
                None => {
                    seen.insert(folded, (node, is_file));
                }
                Some((other, other_is_file)) => {
                    if *other != node {
                        return Err(ProposalError(format!(
                            "`{}` and `{}` differ only in case, which a system that ignores case \
                             holds as one: name them apart",
                            visible(other),
                            visible(node)
                        )));
                    }
                    if is_file || *other_is_file {
                        return Err(ProposalError(format!(
                            "`{}` is both a file and a folder of other files: name them apart",
                            visible(node)
                        )));
                    }
                }
            }
        }
        check_text(path, content)?;
    }
    Ok(Snapshot::from_files(
        files
            .iter()
            .map(|(path, content)| (path.clone(), content.as_bytes().to_vec()))
            .collect(),
    ))
}

/// A path of plain ASCII names.
fn check_path(path: &str) -> Result<(), ProposalError> {
    let refuse = |why: &str| {
        Err(ProposalError(format!(
            "`{}` cannot be a path in a proposal: {why}",
            visible(path)
        )))
    };
    let names: Vec<&str> = path.split('/').collect();
    if names.len() > MAX_DEPTH {
        return refuse(&format!("it is more than {MAX_DEPTH} names deep"));
    }
    for name in names {
        if name.is_empty() {
            return refuse(
                "it has an empty name (a `/` at its start or end, or two together): write \
                 names joined by single `/`",
            );
        }
        if name == "." || name == ".." {
            return refuse("a name may not be `.` or `..`: write the path from the folder down");
        }
        if !name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || "_-.".contains(character))
        {
            return refuse(
                "each name is made of ASCII letters, digits, `_`, `-` and `.` alone, joined by `/`",
            );
        }
        if name.ends_with('.') {
            return refuse("a name may not end in `.`, which Windows takes off");
        }
        if let Some(why) = folder::unportable(name) {
            return refuse(why);
        }
    }
    Ok(())
}

/// Text that keeps its lines: no control character but tab and line feed,
/// a carriage return only before a line feed, and no U+2028 or U+2029.
fn check_text(path: &str, content: &str) -> Result<(), ProposalError> {
    let mut line = 1_usize;
    let mut characters = content.chars().peekable();
    while let Some(character) = characters.next() {
        let problem = match character {
            '\n' => {
                line += 1;
                None
            }
            '\t' => None,
            '\r' if characters.peek() == Some(&'\n') => None,
            '\r' => Some(
                "a carriage return that is not before a line feed, which ends a line unseen: end \
                 lines with `\\n` or `\\r\\n`"
                    .to_owned(),
            ),
            '\u{2028}' | '\u{2029}' => Some(format!(
                "`{}`, at which JavaScript ends a line that a viewer may show inline: write it \
                 as an escape in a string",
                character.escape_unicode()
            )),
            other if other.is_control() => Some(format!(
                "the control character `{}`: write it as an escape in a string",
                other.escape_unicode()
            )),
            _ => None,
        };
        if let Some(problem) = problem {
            return Err(ProposalError(format!(
                "`{}` line {line} holds {problem}",
                visible(path)
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(path: &str, content: &str) -> Result<Snapshot, ProposalError> {
        snapshot(&BTreeMap::from([(path.to_owned(), content.to_owned())]))
    }

    fn refused(files: &[(&str, &str)]) -> String {
        snapshot(
            &files
                .iter()
                .map(|(path, content)| ((*path).to_owned(), (*content).to_owned()))
                .collect(),
        )
        .unwrap_err()
        .0
    }

    /// Each path rule, on each side of its line.
    #[test]
    fn paths_are_plain_ascii_names() {
        for fine in [
            "main.js",
            "lib/a-b_c.D9.mjs",
            ".hidden",
            "a..b",
            "com10.js",
            &["a"; MAX_DEPTH].join("/"),
        ] {
            assert!(one(fine, "x").is_ok(), "{fine}");
        }
        for (wrong, says) in [
            ("", "empty name"),
            ("/main.js", "empty name"),
            ("lib//a.js", "empty name"),
            ("lib/", "empty name"),
            ("./main.js", "`.` or `..`"),
            ("lib/../main.js", "`.` or `..`"),
            ("main.", "end in `.`"),
            ("con", "device"),
            ("lib/NUL.js", "device"),
            ("a b.js", "ASCII letters"),
            ("lib\\a.js", "ASCII letters"),
            ("m\u{e4}in.js", "ASCII letters"),
            ("ma\u{200b}in.js", "ASCII letters"),
            ("PROGRA~1", "ASCII letters"),
            (&["a"; MAX_DEPTH + 1].join("/"), "deep"),
        ] {
            let error = one(wrong, "x").unwrap_err().0;
            assert!(error.contains(says), "{wrong:?}: {error}");
        }
        // The path is shown escaped.
        let error = one("a\u{202e}b", "x").unwrap_err().0;
        assert!(error.contains("\\u{202e}"), "{error}");
    }

    /// Two paths that differ only in case, or a file named as another's
    /// folder in any case, are refused; the same folder twice is not.
    #[test]
    fn no_two_paths_differ_only_in_case() {
        assert!(refused(&[("Main.js", ""), ("main.js", "")]).contains("only in case"));
        assert!(refused(&[("Lib/a.js", ""), ("lib/b.js", "")]).contains("only in case"));
        assert!(refused(&[("lib", ""), ("lib/a.js", "")]).contains("both a file and a folder"));
        assert!(refused(&[("LIB", ""), ("lib/a.js", "")]).contains("only in case"));
        assert!(
            snapshot(&BTreeMap::from([
                ("lib/a.js".to_owned(), String::new()),
                ("lib/b.js".to_owned(), String::new()),
            ]))
            .is_ok()
        );
    }

    /// The caps, on each side.
    #[test]
    fn a_proposal_holds_at_most_64_files_and_256_kib() {
        let files = |count: usize| -> BTreeMap<String, String> {
            (0..count)
                .map(|n| (format!("f{n}"), String::new()))
                .collect()
        };
        assert!(snapshot(&files(MAX_FILES)).is_ok());
        assert!(
            snapshot(&files(MAX_FILES + 1))
                .unwrap_err()
                .0
                .contains("at most 64 files")
        );
        let half = "x".repeat(MAX_TOTAL_BYTES / 2);
        let mut full = BTreeMap::from([("a".to_owned(), half.clone()), ("b".to_owned(), half)]);
        assert!(snapshot(&full).is_ok());
        full.insert("c".to_owned(), "x".to_owned());
        assert!(snapshot(&full).unwrap_err().0.contains("256 KiB"));
    }

    /// Each line rule, on each side: tab, LF and CRLF are kept; a lone CR,
    /// another control character, U+2028 and U+2029 are refused, with the
    /// line they are on.
    #[test]
    fn text_keeps_its_lines() {
        for fine in [
            "a\tb\n",
            "a\r\nb\r\n",
            "\u{fe0f}\u{200b}\u{202e} shown escaped in the review",
            "",
        ] {
            assert!(one("main.js", fine).is_ok(), "{fine:?}");
        }
        for (wrong, says) in [
            ("a\rb", "carriage return"),
            ("a\r", "carriage return"),
            ("a\n\r\rb", "carriage return"),
            ("a\u{2028}b", "u{2028}"),
            ("a\u{2029}b", "u{2029}"),
            ("a\u{0}b", "control character"),
            ("a\u{1b}[2Jb", "control character"),
            ("a\u{7f}", "control character"),
            ("a\u{85}", "control character"),
            ("\u{b}", "control character"),
            ("\u{c}", "control character"),
        ] {
            let error = one("main.js", wrong).unwrap_err().0;
            assert!(error.contains(says), "{wrong:?}: {error}");
        }
        assert!(
            one("main.js", "one\ntwo\nthree\u{2028}")
                .unwrap_err()
                .0
                .contains("line 3")
        );
    }
}
