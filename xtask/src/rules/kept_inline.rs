//! A function kept inline under decision 0036: one of a crate built at
//! `opt-level = "z"` that a hot path of another crate calls. Marked
//! `#[inline]`, it is built in the crate that calls it, at "s". The
//! decision's table names each, with the measurement that found it hot; the
//! rule fails when a function the table names is gone, names two items, or
//! has lost its `#[inline]`, so that a rename or a tidy-up cannot move a hot
//! path to "z" unmeasured (step 29's close).

use std::collections::BTreeMap;
use std::ops::Range;

use super::Violation;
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
    /// The row's line on the page.
    line: usize,
}

/// The table's rows: each whose first two cells are in backquotes, the
/// second a `.rs` file. `None` when the section is not on the page.
fn listed(page: &str) -> Option<Vec<Kept>> {
    let mut lines = page.lines().enumerate();
    lines
        .by_ref()
        .find(|(_, line)| line.trim_end() == SECTION)?;
    let code = |cell: &str| {
        cell.strip_prefix('`')
            .and_then(|cell| cell.strip_suffix('`'))
            .filter(|inside| !inside.is_empty() && !inside.contains('`'))
            .map(str::to_owned)
    };
    let mut rows = Vec::new();
    for (index, line) in lines {
        if line.starts_with("## ") {
            break;
        }
        let Some(row) = line.trim().strip_prefix('|') else {
            continue;
        };
        let cells: Vec<&str> = row.split('|').map(str::trim).collect();
        let (Some(item), Some(file)) = (
            cells.first().and_then(|cell| code(cell)),
            cells.get(1).and_then(|cell| code(cell)),
        ) else {
            continue;
        };
        if file.ends_with(".rs") {
            rows.push(Kept {
                item,
                file,
                line: index + 1,
            });
        }
    }
    Some(rows)
}

/// The attributes before the item whose keyword is token `start`, each as
/// the range of the tokens inside its brackets, the nearest first: back
/// over what may come between them and the keyword (`pub(crate)`, `const`,
/// `unsafe`, `async`), then over each `#[…]`. A doc comment is no token.
fn attributes_before(source: &str, all: &[Token], start: usize) -> Vec<Range<usize>> {
    let text = |index: usize| all[index].text(source);
    let mut at = start;
    while at > 0
        && matches!(
            text(at - 1),
            "pub" | "crate" | "super" | "in" | "(" | ")" | "unsafe" | "async" | "const" | "extern"
        )
    {
        at -= 1;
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

/// Checks each function the page's table names against `sources`.
pub(super) fn check(sources: &BTreeMap<String, String>, page: Option<&str>) -> Vec<Violation> {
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
            .iter()
            .any(|inside| inside.start < inside.end && all[inside.start].text(source) == "inline");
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

    const FILE: &str = "crates/cineris-protocol/src/message.rs";

    const PAGE: &str = "# 0036\n\n## Functions kept inline\n\n| Function | File | Why |\n|---|---|---|\n\
                        | `write` | `crates/cineris-protocol/src/message.rs` | hot |\n\
                        | `Framed::new` | `crates/cineris-protocol/src/message.rs` | hot |\n\
                        \n## Why\n\n| `gone` | `crates/cineris-protocol/src/message.rs` | not read |\n";

    fn found(source: &str, page: Option<&str>) -> Vec<String> {
        let sources = BTreeMap::from([(FILE.to_owned(), source.to_owned())]);
        check(&sources, page)
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    /// The functions the table names pass with `#[inline]` before them, in
    /// any of the forms an item has: after a doc comment and other
    /// attributes, with `pub(crate)` or `const`, as `inline(always)`; a row
    /// after the section's end is not read.
    #[test]
    fn a_kept_function_with_its_attribute_passes() {
        for source in [
            "#[inline]\nfn write() {}\nstruct Framed;\nimpl Framed {\n    #[inline]\n    fn new() {}\n}\n",
            "/// Writes.\n#[inline]\n#[must_use]\npub(crate) fn write() {}\nimpl Framed {\n    #[inline(always)]\n    pub const fn new() {}\n}\n",
            "#[inline]\n/// Writes.\npub fn write() {}\nimpl Framed {\n    #[expect(dead_code, reason = \"x\")]\n    #[inline]\n    fn new() {}\n}\n",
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
        let elsewhere = check(&BTreeMap::new(), Some(PAGE));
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
}
