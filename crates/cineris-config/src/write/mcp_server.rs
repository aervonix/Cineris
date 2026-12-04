//! A server's `[mcp.servers.<name>]` entry added to the user's own
//! configuration file, or taken out of it: what `cineris mcp add`, `import`
//! and `remove` write (since step 30; `docs/architecture/13-mcp.md`,
//! "Managing servers").
//!
//! **The file is the user's, and is edited, never written anew,** as
//! [`disable_extension`](super::disable_extension) edits it:
//!
//! - an entry is added at the file's end, its tables written by the TOML
//!   serialiser, so that a name that is not a bare key is quoted and no
//!   name can leave its table; a name the file has a server of already is
//!   refused;
//! - an entry is taken out where it is written as tables of its own
//!   (`[mcp.servers.<name>]` and the tables under it): those lines go, and
//!   nothing else; one written another way (inline, by dotted keys) is
//!   refused, with what to take out by hand.
//!
//! The new text must read back as the old settings with that one change;
//! the file is read again just before the write, and back from the disk
//! after it.

use std::path::Path;

use toml::{Table, Value};

use super::WriteError;
use super::extension::{Disabled, errors_of, write_edit};
use crate::document;

/// The file's text parsed, refused when it is not a valid configuration.
fn parsed(old: &str) -> Result<Table, WriteError> {
    let parsed = document::parse(old).map_err(|failure| {
        WriteError::NotRead(match failure.line {
            Some(line) => format!("it does not read, at line {line}: {}", failure.message),
            None => format!("it does not read: {}", failure.message),
        })
    })?;
    if let Some(errors) = errors_of(&parsed) {
        return Err(WriteError::NotRead(format!(
            "it is not a valid configuration, so it is not changed: {errors}"
        )));
    }
    Ok(parsed.table)
}

/// The servers' table of `table`, when it has one.
fn servers_of(table: &Table) -> Option<&Table> {
    table.get("mcp")?.get("servers")?.as_table()
}

/// `table` without its empty tables, at any depth: `[mcp.servers]` left
/// empty by a removal reads as no table.
fn pruned(table: &Table) -> Table {
    table
        .iter()
        .filter_map(|(key, value)| match value {
            Value::Table(inner) => {
                let inner = pruned(inner);
                (!inner.is_empty()).then(|| (key.clone(), Value::Table(inner)))
            }
            other => Some((key.clone(), other.clone())),
        })
        .collect()
}

/// `text` read back: it must be `meant`, exactly, but for empty tables.
fn reads_back(text: &str, meant: &Table, why: &str) -> Result<(), WriteError> {
    let back = document::parse(text)
        .map_err(|failure| WriteError::NotRead(format!("{why}: {}", failure.message)))?;
    if errors_of(&back).is_some() || pruned(&back.table) != pruned(meant) {
        return Err(WriteError::NotRead(format!(
            "{why}: it would not read back as only this change"
        )));
    }
    Ok(())
}

/// The text of the user's file `old` with the server `name`'s entry
/// `entry` added at its end.
///
/// # Errors
///
/// [`WriteError::NotRead`]: the file does not read, has a server of that
/// name, or the edit would not read back as meant.
pub fn added_text(old: &str, name: &str, entry: &Table) -> Result<String, WriteError> {
    let mut meant = parsed(old)?;
    if servers_of(&meant).is_some_and(|servers| servers.contains_key(name)) {
        return Err(WriteError::NotRead(format!(
            "it has a server named `{}` already: remove it first",
            cineris_base::in_code(name)
        )));
    }
    let mut servers = Table::new();
    servers.insert(name.to_owned(), Value::Table(entry.clone()));
    let mut mcp = Table::new();
    mcp.insert("servers".to_owned(), Value::Table(servers));
    let mut root = Table::new();
    root.insert("mcp".to_owned(), Value::Table(mcp));
    let added = toml::to_string(&root).map_err(|error| WriteError::NotRead(error.to_string()))?;
    let mut text = old.to_owned();
    if !text.is_empty() {
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push('\n');
    }
    text.push_str(&added);
    let mcp = meant
        .entry("mcp")
        .or_insert_with(|| Value::Table(Table::new()));
    if let Value::Table(mcp) = mcp {
        let servers = mcp
            .entry("servers")
            .or_insert_with(|| Value::Table(Table::new()));
        if let Value::Table(servers) = servers {
            servers.insert(name.to_owned(), Value::Table(entry.clone()));
        }
    }
    reads_back(
        &text,
        &meant,
        "its `[mcp]` cannot take the entry at its end",
    )?;
    Ok(text)
}

/// The key path a line names, when it is a table's header (`[a.b."c d"]`).
fn header_path(line: &str) -> Option<Vec<String>> {
    let trimmed = line.trim();
    if !trimmed.starts_with('[') || trimmed.starts_with("[[") {
        return None;
    }
    let mut table: Table = format!("{trimmed}\n").parse().ok()?;
    let mut path = Vec::new();
    loop {
        let (key, value) = table.into_iter().next()?;
        path.push(key);
        match value {
            Value::Table(inner) if !inner.is_empty() => table = inner,
            Value::Table(_) => return Some(path),
            _ => return None,
        }
    }
}

/// The text of the user's file `old` with the server `name`'s entry taken
/// out; `None` when it has none.
///
/// # Errors
///
/// [`WriteError::NotRead`]: the file does not read, or the entry is not
/// written as tables of its own, or the edit would not read back as meant.
pub fn removed_text(old: &str, name: &str) -> Result<Option<String>, WriteError> {
    let mut meant = parsed(old)?;
    if !servers_of(&meant).is_some_and(|servers| servers.contains_key(name)) {
        return Ok(None);
    }
    let ours = |path: &[String]| {
        path.len() >= 3 && path[0] == "mcp" && path[1] == "servers" && path[2] == name
    };
    let mut text = String::with_capacity(old.len());
    let mut inside = false;
    // Comments and blank lines met inside the entry, kept until it is
    // known whose they are: the next header's, when one that is not ours
    // follows them, and the entry's, when a line of its own does (since the
    // full review of part 7, L2).
    let mut pending = String::new();
    for line in old.split_inclusive('\n') {
        let trimmed = line.trim_start();
        if trimmed.starts_with('[') {
            // Any header ends the entry, an array of tables' included.
            let ours_now = header_path(line).is_some_and(|path| ours(&path));
            if inside && !ours_now {
                text.push_str(&pending);
            }
            pending.clear();
            inside = ours_now;
        } else if inside && (trimmed.is_empty() || trimmed.starts_with('#')) {
            pending.push_str(line);
            continue;
        } else if inside {
            pending.clear();
        }
        if !inside {
            text.push_str(line);
        }
    }
    if let Some(Value::Table(mcp)) = meant.get_mut("mcp")
        && let Some(Value::Table(servers)) = mcp.get_mut("servers")
    {
        servers.remove(name);
    }
    reads_back(
        &text,
        &meant,
        &format!(
            "its entry for `{}` is not written as tables of its own: take it out by hand",
            cineris_base::in_code(name)
        ),
    )?;
    Ok(Some(text))
}

/// Adds the server `name`'s `entry` to the user's file at `path`. See the
/// [module documentation](self).
///
/// # Errors
///
/// As [`added_text`], and [`WriteError::Failed`] when the disk refused.
pub fn add_server(path: &Path, name: &str, entry: &Table) -> Result<(), WriteError> {
    write_edit(path, "`cineris mcp add`", |old| {
        added_text(old, name, entry).map(Some)
    })
    .map(|_| ())
}

/// Takes the server `name`'s entry out of the user's file at `path`:
/// whether there was one. See the [module documentation](self).
///
/// # Errors
///
/// As [`removed_text`], and [`WriteError::Failed`] when the disk refused.
pub fn remove_server(path: &Path, name: &str) -> Result<bool, WriteError> {
    write_edit(path, "`cineris mcp remove`", |old| removed_text(old, name))
        .map(|done| matches!(done, Disabled::Written { .. }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(text: &str) -> Table {
        text.parse().unwrap()
    }

    /// An entry is added at the end, the rest as it was, a name that is
    /// not a bare key quoted; one of a name the file has is refused; it is
    /// taken out again with the tables under it, and nothing else.
    #[test]
    fn an_entry_is_added_at_the_end_and_taken_out_whole() {
        let alone = added_text("[model]\nmain = \"m\"\n", "a", &entry("command = \"a\"")).unwrap();
        assert_eq!(
            removed_text(&alone, "a").unwrap().unwrap().trim_end(),
            "[model]\nmain = \"m\"",
            "the only server taken out"
        );
        let old = "# mine\n[model]\nmain = \"m\"\n\n[mcp.servers.other]\ncommand = \"o\"\n";
        let docs = entry(
            "command = \"docs-mcp\"\nargs = [\"--root\", \".\"]\nenv = { T = { env = \"T\" } }",
        );
        let added = added_text(old, "my.docs", &docs).unwrap();
        assert!(added.starts_with(old), "{added}");
        assert!(added.contains("[mcp.servers.\"my.docs\"]"), "{added}");
        let again = added_text(&added, "my.docs", &docs).unwrap_err();
        assert!(again.to_string().contains("remove it first"), "{again}");
        let removed = removed_text(&added, "my.docs").unwrap().unwrap();
        assert_eq!(removed.trim_end(), old.trim_end());
        // One before another: the other's tables stay.
        let first = removed_text(&added, "other").unwrap().unwrap();
        assert!(first.contains("[mcp.servers.\"my.docs\"]"), "{first}");
        assert!(!first.contains("[mcp.servers.other]"), "{first}");
        assert_eq!(removed_text(old, "absent").unwrap(), None);
        // A comment above the next header is the next header's, and an
        // array of tables after the entry ends it.
        let commented = "[mcp.servers.a]\ncommand = \"a\"\n# its comment\nargs = []\n\n# the \
                         rules'\n[[permissions.rules]]\neffect = \"exec\"\nmatch = \"x\"\naction = \"allow\"\n";
        assert_eq!(
            removed_text(commented, "a").unwrap().unwrap(),
            "\n# the rules'\n[[permissions.rules]]\neffect = \"exec\"\nmatch = \"x\"\naction = \"allow\"\n"
        );
        let inline = "[mcp.servers]\ninline = { command = \"i\" }\n";
        let refused = removed_text(inline, "inline").unwrap_err();
        assert!(refused.to_string().contains("by hand"), "{refused}");
        assert_eq!(
            added_text("", "a", &entry("command = \"a\"")).unwrap(),
            "[mcp.servers.a]\ncommand = \"a\"\n"
        );
    }
}
