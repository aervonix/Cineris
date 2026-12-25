//! A function kept inline under decision 0036: one of a crate built at
//! `opt-level = "z"` that a hot path of another crate calls. Marked
//! `#[inline]`, it is built in the crate that calls it, at that crate's
//! level. The decision's table names each, with the crates whose hot paths
//! call it and the measurement that found it hot; the rule fails when a
//! function the table names is gone, names two items, or has lost its
//! `#[inline]` (`#[inline(never)]` keeps nothing inline), when a crate that
//! calls it is not kept at "s" (the function would go to "z" with it), and
//! when a row of the table cannot be read or the table names none, so that
//! a rename or a tidy-up cannot move a hot path to "z" unmeasured (step 29's
//! close). If no crate is built at "z" any more, the section goes, and this
//! rule with it.

use std::collections::BTreeMap;
use std::ops::Range;

use super::Violation;
use super::opt_levels::Levels;
use crate::mutate::lex::{self, Token};

/// The page whose table lists the functions kept inline.
pub(super) const PAGE: &str = "docs/decisions/0036-the-shipped-binary-is-optimised-for-size.md";

/// The heading of the table's section.
const SECTION: &str = "## Functions kept inline";

/// One row of the table.
#[derive(Debug, PartialEq, Eq)]
struct Kept {
    /// The function's path in its file, as a break's `in:` names an item:
    /// `next_to_escape`, `Framed::write`.
    item: String,
    /// The file, relative to the repository root.
    file: String,
    /// The crates whose hot paths call it, whose level it is built at.
    callers: Vec<String>,
    /// The row's line on the page.
    line: usize,
}

/// A row of the section's table: a function kept inline, or a row the rule
/// cannot read, by its line, whose function would go unchecked.
#[derive(Debug, PartialEq, Eq)]
enum Row {
    Kept(Kept),
    Unreadable(usize),
}

/// The cells of a table's row, or `None` for a line that is no row.
pub(super) fn cells(line: &str) -> Option<Vec<&str>> {
    let row = line.trim().strip_prefix('|')?;
    let row = row.strip_suffix('|').unwrap_or(row);
    Some(row.split('|').map(str::trim).collect())
}

/// Whether a line is a table's separator row: `|---|:---:|`.
fn separator(line: &str) -> bool {
    cells(line).is_some_and(|cells| {
        cells
            .iter()
            .all(|cell| !cell.is_empty() && cell.chars().all(|c| matches!(c, '-' | ':')))
    })
}

/// The rows of the table under `section` on `page`, each with its line's
/// number, its header and separator left out, and what stands in a code
/// fence, which is an example, or in a comment, which nobody reads. `None`
/// when the section is not on the page.
pub(super) fn table_rows<'a>(page: &'a str, section: &str) -> Option<Vec<(usize, &'a str)>> {
    let mut lines = page.lines().enumerate();
    lines
        .by_ref()
        .find(|(_, line)| line.trim_end() == section)?;
    let section: Vec<(usize, &str)> = lines
        .take_while(|(_, line)| !line.starts_with("## "))
        .collect();
    let mut rows = Vec::new();
    let mut hidden: Option<&str> = None;
    for (at, &(index, line)) in section.iter().enumerate() {
        let start = line.trim_start();
        if let Some(end) = hidden {
            if start.contains(end) {
                hidden = None;
            }
            continue;
        }
        hidden = [("```", "```"), ("~~~", "~~~"), ("<!--", "-->")]
            .into_iter()
            .find(|(open, _)| start.starts_with(open))
            .filter(|(open, end)| !start[open.len()..].contains(end))
            .map(|(_, end)| end);
        if hidden.is_some() {
            continue;
        }
        // The header is the row just before the separator.
        let header = section.get(at + 1).is_some_and(|(_, next)| separator(next));
        if cells(line).is_some() && !header && !separator(line) {
            rows.push((index + 1, line));
        }
    }
    Some(rows)
}

/// What a cell that is one piece of code, in backquotes, holds.
pub(super) fn code(cell: &str) -> Option<String> {
    cell.strip_prefix('`')
        .and_then(|cell| cell.strip_suffix('`'))
        .filter(|inside| !inside.is_empty() && !inside.contains('`'))
        .map(str::to_owned)
}

/// The rows of the section's table: the first three cells of each are the
/// function, its `.rs` file and the crates whose hot paths call it, each in
/// backquotes. `None` when the section is not on the page.
fn listed(page: &str) -> Option<Vec<Row>> {
    let mut rows = Vec::new();
    for (line, row) in table_rows(page, SECTION)? {
        let cells = cells(row).unwrap_or_default();
        let callers = cells.get(2).and_then(|cell| {
            cell.split(',')
                .map(|caller| code(caller.trim()))
                .collect::<Option<Vec<String>>>()
        });
        match (
            cells.first().and_then(|cell| code(cell)),
            cells.get(1).and_then(|cell| code(cell)),
            callers,
        ) {
            (Some(item), Some(file), Some(callers)) if file.ends_with(".rs") => {
                rows.push(Row::Kept(Kept {
                    item,
                    file,
                    callers,
                    line,
                }));
            }
            _ => rows.push(Row::Unreadable(line)),
        }
    }
    Some(rows)
}

/// The attributes before the item whose keyword is token `start`, each as
/// the range of the tokens inside its brackets, the nearest first: back
/// over what may come between them and the keyword (`pub`, `pub(crate)`,
/// `pub(in path)`, `const`, `unsafe`, `async`, `extern "C"`, `default`),
/// then over each `#[…]`. A doc comment is no token.
fn attributes_before(source: &str, all: &[Token], start: usize) -> Vec<Range<usize>> {
    let text = |index: usize| all[index].text(source);
    let mut at = start;
    while at > 0 {
        let previous = text(at - 1);
        if matches!(
            previous,
            "pub" | "unsafe" | "async" | "const" | "extern" | "default"
        ) {
            at -= 1;
        } else if previous.starts_with('"') && at >= 2 && text(at - 2) == "extern" {
            at -= 2;
        } else if previous == ")" {
            // `pub(…)`: back to its `pub`, or stop at any other bracket.
            match (0..at - 1).rev().find(|index| text(*index) == "(") {
                Some(open) if open > 0 && text(open - 1) == "pub" => at = open - 1,
                _ => break,
            }
        } else {
            break;
        }
    }
    let mut attributes = Vec::new();
    while at > 0 && text(at - 1) == "]" {
        let close = at - 1;
        let mut depth = 0usize;
        let mut open = None;
        for index in (0..at).rev() {
            match text(index) {
                "]" => depth += 1,
                "[" => {
                    depth -= 1;
                    if depth == 0 {
                        open = Some(index);
                        break;
                    }
                }
                _ => {}
            }
        }
        let Some(open) = open.filter(|open| *open > 0 && text(open - 1) == "#") else {
            break;
        };
        attributes.push(open + 1..close);
        at = open - 1;
    }
    attributes
}

/// Whether the tokens inside an attribute's brackets keep a function inline:
/// `inline` or `inline(always)`, and not `inline(never)`.
fn keeps_inline(texts: &[&str]) -> bool {
    matches!(texts, ["inline"] | ["inline", "(", "always", ")"])
}

/// Checks each function the page's table names against `sources`, and the
/// crates that call it against the manifest's `levels`.
pub(super) fn check(
    sources: &BTreeMap<String, String>,
    levels: &Levels,
    page: Option<&str>,
) -> Vec<Violation> {
    let Some(rows) = page.and_then(listed) else {
        return vec![Violation::new(
            PAGE,
            None,
            format!(
                "the section `{SECTION}` is not here: its table names each function of a crate \
                 built at `opt-level = \"z\"` that is kept `#[inline]` for a hot path of another \
                 crate, which `cargo xtask rules` checks the code against."
            ),
        )];
    };
    if rows.is_empty() {
        return vec![Violation::new(
            PAGE,
            None,
            format!(
                "the table of `{SECTION}` names no function. If no crate is built at `opt-level \
                 = \"z\"` any more, the section goes, and the rule that reads it \
                 (`xtask/src/rules/kept_inline.rs`) with it."
            ),
        )];
    }
    let mut violations = Vec::new();
    let at_row = |row: &Kept, what: String| {
        Violation::new(
            PAGE,
            Some(row.line),
            format!(
                "{what} Name it as it is now, or take the row out with the measurement that \
                 shows the function is no longer hot."
            ),
        )
    };
    for row in &rows {
        let row = match row {
            Row::Kept(row) => row,
            Row::Unreadable(line) => {
                violations.push(Violation::new(
                    PAGE,
                    Some(*line),
                    format!(
                        "a row of `{SECTION}` that the rule cannot read, whose function is then \
                         not checked: its first cell is the function in backquotes (`Type::name` \
                         for a method), its second the `.rs` file it is in, in backquotes, and \
                         its third the crates that call it hot, each in backquotes, with commas \
                         between."
                    ),
                ));
                continue;
            }
        };
        for caller in row.callers.iter().filter(|caller| !levels.at_s(caller)) {
            violations.push(Violation::new(
                PAGE,
                Some(row.line),
                format!(
                    "`{}` is kept inline for `{caller}`, which is not built at \"s\": inlined \
                     there, it is built at \"z\" all the same. Keep `{caller}` at \"s\" (`{}`), or \
                     take it out of the row with a measurement that shows its path is not slower.",
                    row.item,
                    super::opt_levels::MANIFEST
                ),
            ));
        }
        let Some(source) = sources.get(&row.file) else {
            violations.push(at_row(
                row,
                format!(
                    "`{}` is kept inline in `{}`, which is not a tracked Rust file.",
                    row.item, row.file
                ),
            ));
            continue;
        };
        let all = lex::tokens(source);
        let items = lex::items_of(source, &all, &row.item).unwrap_or_default();
        let [item] = items.as_slice() else {
            let found = if items.is_empty() {
                "no item".to_owned()
            } else {
                format!("{} items", items.len())
            };
            violations.push(at_row(
                row,
                format!(
                    "`{}` is kept inline, and `{}` has {found} of that name (`Type::name` names a \
                     method by its `impl`).",
                    row.item, row.file
                ),
            ));
            continue;
        };
        if all[item.start].text(source) != "fn" {
            violations.push(at_row(
                row,
                format!("`{}` in `{}` is not a function.", row.item, row.file),
            ));
            continue;
        }
        let inline = attributes_before(source, &all, item.start)
            .into_iter()
            .any(|inside| {
                let texts: Vec<&str> = inside.map(|index| all[index].text(source)).collect();
                keeps_inline(&texts)
            });
        if !inline {
            violations.push(Violation::new(
                row.file.clone(),
                Some(lex::line_of(source, all[item.start].start)),
                format!(
                    "`{}` has lost its `#[inline]`. Its crate is built at `opt-level = \"z\"` and \
                     a hot path of another crate calls it: with the attribute it is built in the \
                     caller's crate, at \"s\" ({PAGE}, \"Functions kept inline\"). Put it back, \
                     or take its row out of that table with a measurement that shows it is not \
                     hot.",
                    row.item
                ),
            ));
        }
    }
    violations
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::check;
    use crate::rules::opt_levels::levels;

    const FILE: &str = "crates/cineris-protocol/src/message.rs";

    const PAGE: &str = "# 0036\n\n## Functions kept inline\n\n| Function | File | Called from | Why |\n|---|---|---|---|\n\
                        | `write` | `crates/cineris-protocol/src/message.rs` | `cineris-llm` | hot |\n\
                        | `Framed::new` | `crates/cineris-protocol/src/message.rs` | `cineris-llm`, `cineris-core` | hot |\n\
                        \n## Why\n\n| `gone` | `crates/cineris-protocol/src/message.rs` | not read |\n";

    const MANIFEST: &str = "[profile.release]\nopt-level = \"z\"\n\
                            [profile.release.package.cineris-llm]\nopt-level = \"s\"\n\
                            [profile.release.package.cineris-core]\nopt-level = \"s\"\n";

    fn found(source: &str, page: Option<&str>) -> Vec<String> {
        found_with(source, MANIFEST, page)
    }

    fn found_with(source: &str, manifest: &str, page: Option<&str>) -> Vec<String> {
        let sources = BTreeMap::from([(FILE.to_owned(), source.to_owned())]);
        check(&sources, &levels(manifest), page)
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    /// The functions the table names pass with `#[inline]` before them, in
    /// any of the forms an item has: after a doc comment and other
    /// attributes, with `pub(crate)`, `pub(in path)`, `const`, `unsafe` or
    /// `extern "C"`, as `inline(always)`; a row after the section's end is
    /// not read.
    #[test]
    fn a_kept_function_with_its_attribute_passes() {
        for source in [
            "#[inline]\nfn write() {}\nstruct Framed;\nimpl Framed {\n    #[inline]\n    fn new() {}\n}\n",
            "/// Writes.\n#[inline]\n#[must_use]\npub(crate) fn write() {}\nimpl Framed {\n    #[inline(always)]\n    pub const fn new() {}\n}\n",
            "#[inline]\n/// Writes.\npub fn write() {}\nimpl Framed {\n    #[expect(dead_code, reason = \"x\")]\n    #[inline]\n    fn new() {}\n}\n",
            "#[inline]\npub(in crate::message) extern \"C\" fn write() {}\nimpl Framed {\n    #[inline]\n    pub(self) const unsafe fn new() {}\n}\n",
        ] {
            assert_eq!(found(source, Some(PAGE)), Vec::<String>::new(), "{source}");
        }
    }

    /// A kept function without its attribute fails, at its own line, and
    /// says why and what to do; an attribute of another item does not count.
    #[test]
    fn a_kept_function_that_lost_its_attribute_fails() {
        let source = "#[inline]\nfn other() {}\nfn write() {}\nimpl Framed {\n    #[must_use]\n    fn new() {}\n}\n";
        let found = found(source, Some(PAGE));
        assert_eq!(found.len(), 2, "{found:#?}");
        assert!(
            found[0].starts_with(&format!("{FILE}:3: `write` has lost its `#[inline]`")),
            "{found:#?}"
        );
        assert!(found[0].contains("at \"s\""), "{found:#?}");
        assert!(
            found[1].starts_with(&format!("{FILE}:6: `Framed::new` has lost")),
            "{found:#?}"
        );
    }

    /// `#[inline(never)]` keeps nothing inline: a function so marked is
    /// built in its own crate, at "z".
    #[test]
    fn inline_never_does_not_keep_a_function_inline() {
        let source =
            "#[inline(never)]\nfn write() {}\nimpl Framed {\n    #[inline]\n    fn new() {}\n}\n";
        let found = found(source, Some(PAGE));
        assert_eq!(found.len(), 1, "{found:#?}");
        assert!(
            found[0].starts_with(&format!("{FILE}:2: `write` has lost its `#[inline]`")),
            "{found:#?}"
        );
    }

    /// A row whose function is gone, is two items or is not a function
    /// fails at the row; so does a row whose file is not there, and a page
    /// without the section.
    #[test]
    fn a_row_that_names_no_one_function_fails() {
        let page_line = "docs/decisions/0036-the-shipped-binary-is-optimised-for-size.md:7:";
        let gone = found(
            "#[inline]\nfn written() {}\nimpl Framed {\n    #[inline]\n    fn new() {}\n}\n",
            Some(PAGE),
        );
        assert_eq!(gone.len(), 1, "{gone:#?}");
        assert!(
            gone[0].starts_with(page_line) && gone[0].contains("has no item"),
            "{gone:#?}"
        );
        let twice = found(
            "#[inline]\nfn write() {}\nimpl Framed {\n    #[inline]\n    fn new() {}\n}\nimpl Framed {\n    #[inline]\n    fn new() {}\n}\n",
            Some(PAGE),
        );
        assert_eq!(twice.len(), 1, "{twice:#?}");
        assert!(twice[0].contains("has 2 items"), "{twice:#?}");
        let not_a_function = found(
            "#[inline]\nfn write() {}\nimpl Framed {\n    const new: u8 = 0;\n}\n",
            Some(PAGE),
        );
        assert_eq!(not_a_function.len(), 1, "{not_a_function:#?}");
        assert!(
            not_a_function[0].contains("is not a function"),
            "{not_a_function:#?}"
        );
        let elsewhere = check(&BTreeMap::new(), &levels(MANIFEST), Some(PAGE));
        assert_eq!(elsewhere.len(), 2, "{elsewhere:#?}");
        assert!(
            elsewhere[0].message.contains("not a tracked Rust file"),
            "{elsewhere:#?}"
        );
        let no_section = found("fn write() {}\n", Some("# 0036\n\n## Why\n"));
        assert_eq!(no_section.len(), 1, "{no_section:#?}");
        assert!(
            no_section[0].contains("`## Functions kept inline` is not here"),
            "{no_section:#?}"
        );
        assert_eq!(found("fn write() {}\n", None).len(), 1);
    }

    /// A crate that calls a kept function hot is at "s" too: one with no
    /// override, or one at another level, builds it at "z" all the same, and
    /// fails at the row, each such crate by its name.
    #[test]
    fn a_kept_function_whose_caller_is_not_at_s_fails() {
        let source = "#[inline]\nfn write() {}\nimpl Framed {\n    #[inline]\n    fn new() {}\n}\n";
        let without = MANIFEST.replace("cineris-core", "cineris-tui");
        let one = found_with(source, &without, Some(PAGE));
        assert_eq!(one.len(), 1, "{one:#?}");
        assert!(
            one[0].contains(":8: `Framed::new` is kept inline for `cineris-core`, which is not"),
            "{one:#?}"
        );
        let all = found_with(source, "[profile.release]\nopt-level = \"z\"\n", Some(PAGE));
        assert_eq!(all.len(), 3, "{all:#?}");
    }

    /// A row the rule cannot read fails at its line, as it would otherwise
    /// go unchecked: a function or a file out of backquotes, a file that is
    /// not Rust. So does a table that names no function.
    #[test]
    fn a_row_the_rule_cannot_read_fails() {
        let source = "#[inline]\nfn write() {}\n";
        for row in [
            "| write | `crates/cineris-protocol/src/message.rs` | `cineris-llm` | hot |",
            "| `write` | crates/cineris-protocol/src/message.rs | `cineris-llm` | hot |",
            "| `write` | `crates/cineris-protocol/src/message.r` | `cineris-llm` | hot |",
            "| `write` | `crates/cineris-protocol/src/message.rs` | every protocol | hot |",
            "| `write` | `crates/cineris-protocol/src/message.rs` | `cineris-llm`, others | hot |",
            "| `write` | `crates/cineris-protocol/src/message.rs` |",
        ] {
            let page = format!(
                "# 0036\n\n## Functions kept inline\n\n| Function | File | Called from | Why |\n|---|---|---|---|\n{row}\n"
            );
            let found = found(source, Some(&page));
            assert_eq!(found.len(), 1, "{row}: {found:#?}");
            assert!(
                found[0].starts_with(
                    "docs/decisions/0036-the-shipped-binary-is-optimised-for-size.md:7: a row of"
                ) && found[0].contains("cannot read"),
                "{row}: {found:#?}"
            );
        }
        let empty = found(
            source,
            Some(
                "# 0036\n\n## Functions kept inline\n\n| Function | File | Called from | Why |\n|---|---|---|---|\n\n## Why\n",
            ),
        );
        assert_eq!(empty.len(), 1, "{empty:#?}");
        assert!(empty[0].contains("names no function"), "{empty:#?}");
    }
}
