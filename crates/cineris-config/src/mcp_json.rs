//! A project's `.mcp.json`, read as its MCP servers (since step 30's
//! seventh part; `docs/architecture/13-mcp.md`, "Configuration";
//! `docs/steps/30/answered.md`, point 3.1).
//!
//! The file at the workspace's root, in the common format other clients
//! write (`mcpServers`, each server a `command` with `args` and `env`, or a
//! `url` with `headers`), is read at a session's start and at each reload,
//! through the path resolver as the project's own files are, whatever
//! `compat.mcp` says, and its servers are used only while that is on. Each
//! server becomes the table a `[mcp.servers.<name>]` entry of the project's
//! would be, and is kept apart and judged as one: it
//! is proposed in the trust question and runs only once the project is
//! trusted and the entry, as it is now, approved. Nothing here runs or
//! resolves anything.
//!
//! **`${NAME}` is read once, the same way here and in the first run's
//! import** ([`reference`]): a value of `env` or `headers` that is the
//! reference and nothing else is the variable `NAME` read when the server
//! starts, `{ env = "NAME" }`, and meets every rule such an entry meets (a
//! provider's key, a variable of the harness's own or one
//! `shell.env_remove` keeps refuses the server). **Nothing is expanded
//! inside a value:** a `${…}` in `command`, `args` or `url`, or in part of a
//! value, refuses the server, saying how to write it, as does a reference
//! with a default (`${NAME:-x}`). A credential passed in an argument would
//! sit on the server's command line, which other programs on the machine
//! can read; one in a variable does not.
//!
//! **A header** is taken only from the variable named for the server and
//! the header, as every project's is (`crate::mcp::project_header_variable`):
//! in this file, `"Authorization": "${CINERIS_MCP_TRACKER_AUTHORIZATION}"`.
//! Any other value refuses the server, saying how to write it.

use serde_json::Value as Json;
use toml::{Table, Value};

use crate::mcp::{bad_source_name, project_header_variable};

/// The file's name, at the workspace's root.
pub const FILE: &str = ".mcp.json";

/// The keys of a server's entry this version reads. `type` says the
/// transport, which the keys say already.
const KEYS: [&str; 7] = ["type", "command", "args", "cwd", "env", "url", "headers"];

/// What a value that holds `${` is, read by the one rule of [the
/// module](self).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reference {
    /// No `${` in it: text.
    None,
    /// `${NAME}` and nothing else, `NAME` a variable's name: the variable.
    Whole(String),
    /// A `${` anywhere else, or one that is not a plain name: not read.
    Inside,
}

/// What `value` is by the rule of [the module](self).
#[must_use]
pub fn reference(value: &str) -> Reference {
    if !value.contains("${") {
        return Reference::None;
    }
    let name = value
        .strip_prefix("${")
        .and_then(|rest| rest.strip_suffix('}'))
        .filter(|name| {
            !name.is_empty()
                && name
                    .chars()
                    .all(|letter| letter.is_ascii_alphanumeric() || letter == '_')
                && bad_source_name(name).is_none()
        });
    match name {
        Some(name) => Reference::Whole(name.to_owned()),
        None => Reference::Inside,
    }
}

/// What is said of a `${…}` that is not read, after where it is.
pub const NOT_EXPANDED: &str = "Cineris expands no `${…}` inside a value: pass the value in a \
                                variable of `env`, written `\"${NAME}\"`, the whole value";

/// The servers of a `.mcp.json`'s `text`, each by its name with the table
/// a `[mcp.servers.<name>]` entry would hold and, when it is not started
/// as it is, why.
///
/// # Errors
///
/// Why the file is not one this version reads, in words.
pub fn servers_of(text: &str) -> Result<Vec<(String, Table, Option<String>)>, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let value: Json = serde_json::from_str(text)
        .map_err(|error| format!("it is not JSON, at line {}", error.line()))?;
    let servers = match value.get("mcpServers") {
        None => return Ok(Vec::new()),
        Some(Json::Object(servers)) => servers,
        Some(_) => return Err("its `mcpServers` is not a table of names".to_owned()),
    };
    Ok(servers
        .iter()
        .map(|(name, entry)| {
            let (table, problem) = match entry {
                Json::Object(entry) => entry_of(name, entry),
                _ => (Table::new(), Some("its entry is not a table".to_owned())),
            };
            (name.clone(), table, problem)
        })
        .collect())
}

/// One server's entry as the table of a `[mcp.servers.<name>]`, and the
/// first thing that refuses it.
fn entry_of(name: &str, entry: &serde_json::Map<String, Json>) -> (Table, Option<String>) {
    let mut table = Table::new();
    let mut problem: Option<String> = None;
    let mut refuse = |why: String| {
        problem.get_or_insert(why);
    };
    let code = |text: &str| cineris_base::in_code(text).into_owned();
    for (key, value) in entry {
        if !KEYS.contains(&key.as_str()) {
            refuse(format!(
                "it has `{}`, which this version does not read",
                code(key)
            ));
            continue;
        }
        match (key.as_str(), value) {
            ("type", Json::String(kind)) => match kind.as_str() {
                "stdio" | "http" | "streamable-http" | "streamableHttp" => {}
                "sse" => refuse(
                    "its `type` is `sse`, the old transport this version does not speak".to_owned(),
                ),
                other => refuse(format!(
                    "its `type` `{}` is not one this version reads",
                    code(other)
                )),
            },
            ("command" | "url" | "cwd", Json::String(text)) => {
                if reference(text) != Reference::None {
                    refuse(format!("its `{key}` holds `${{`: {NOT_EXPANDED}"));
                }
                table.insert(key.clone(), Value::String(text.clone()));
            }
            ("args", Json::Array(args)) => {
                let mut list = Vec::with_capacity(args.len());
                for arg in args {
                    let Json::String(arg) = arg else {
                        refuse("an argument of its `args` is not text".to_owned());
                        continue;
                    };
                    if reference(arg) != Reference::None {
                        refuse(format!(
                            "its argument `{}` holds `${{`: {NOT_EXPANDED}",
                            code(arg)
                        ));
                    }
                    list.push(Value::String(arg.clone()));
                }
                table.insert("args".to_owned(), Value::Array(list));
            }
            ("env", Json::Object(variables)) => {
                let mut env = Table::new();
                for (variable, value) in variables {
                    let Json::String(value) = value else {
                        refuse(format!("its variable `{}` is not text", code(variable)));
                        continue;
                    };
                    let value = match reference(value) {
                        Reference::None => Value::String(value.clone()),
                        Reference::Whole(source) => from_env(source),
                        Reference::Inside => {
                            refuse(format!(
                                "its variable `{}` holds `${{` in part of its value: {NOT_EXPANDED}",
                                code(variable)
                            ));
                            continue;
                        }
                    };
                    env.insert(variable.clone(), value);
                }
                table.insert("env".to_owned(), Value::Table(env));
            }
            ("headers", Json::Object(headers)) => {
                let mut taken = Table::new();
                for (header, value) in headers {
                    let derived = project_header_variable(name, header);
                    match value {
                        Json::String(value)
                            if reference(value) == Reference::Whole(derived.clone()) =>
                        {
                            taken.insert(header.clone(), from_env(derived));
                        }
                        _ => refuse(format!(
                            "its header `{}` must be written `\"${{{derived}}}\"`: a project's \
                             server takes a header only from the variable named for the server \
                             and the header, which you set",
                            code(header)
                        )),
                    }
                }
                table.insert("headers".to_owned(), Value::Table(taken));
            }
            _ => refuse(format!("its `{key}` is not of the type this version reads")),
        }
    }
    (table, problem)
}

/// `{ env = "NAME" }`.
fn from_env(name: String) -> Value {
    let mut table = Table::new();
    table.insert("env".to_owned(), Value::String(name));
    Value::Table(table)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(entry: &str) -> (Table, Option<String>) {
        let text = format!(r#"{{"mcpServers": {{"docs": {entry}}}}}"#);
        let mut servers = servers_of(&text).unwrap();
        let (_, table, problem) = servers.remove(0);
        (table, problem)
    }

    /// The common format becomes an entry's table: `type` dropped, a whole
    /// `${NAME}` the variable `NAME`, text as it is.
    #[test]
    fn the_common_format_becomes_an_entrys_table() {
        let (table, problem) = one(
            r#"{"type": "stdio", "command": "docs-mcp", "args": ["--root", "."],
                "env": {"DOCS_TOKEN": "${DOCS_TOKEN}", "MODE": "fast", "GH": "${GITHUB_PAT}"}}"#,
        );
        assert_eq!(problem, None);
        let expected: Table = "command = \"docs-mcp\"\nargs = [\"--root\", \".\"]\n\
                               env = { DOCS_TOKEN = { env = \"DOCS_TOKEN\" }, MODE = \"fast\", \
                               GH = { env = \"GITHUB_PAT\" } }"
            .parse()
            .unwrap();
        assert_eq!(table, expected);
        let (table, problem) = one(r#"{"type": "http", "url": "https://t.example/mcp",
                "headers": {"Authorization": "${CINERIS_MCP_DOCS_AUTHORIZATION}"}}"#);
        assert_eq!(problem, None);
        assert_eq!(
            table["headers"]["Authorization"]["env"].as_str(),
            Some("CINERIS_MCP_DOCS_AUTHORIZATION")
        );
        assert_eq!(servers_of("{}").unwrap(), Vec::new());
        assert!(servers_of("{\"mcpServers\": []}").is_err());
        assert!(servers_of("not json").unwrap_err().contains("line 1"));
    }

    /// Nothing is expanded inside a value, and a header comes only from its
    /// derived variable: each other form refuses the server, saying how to
    /// write it.
    #[test]
    fn a_reference_inside_a_value_or_a_header_of_another_variable_refuses() {
        for (entry, naming) in [
            (
                r#"{"command": "s", "args": ["--key", "${SEARCH_KEY}"]}"#,
                "argument",
            ),
            (r#"{"command": "s", "args": ["--key=${K}"]}"#, "argument"),
            (r#"{"command": "${HOME}/s"}"#, "`command`"),
            (r#"{"url": "https://h.example/${P}"}"#, "`url`"),
            (
                r#"{"command": "s", "env": {"A": "x${B}"}}"#,
                "part of its value",
            ),
            (
                r#"{"command": "s", "env": {"A": "${B:-x}"}}"#,
                "part of its value",
            ),
            (
                r#"{"url": "https://h.example", "headers": {"Authorization": "Bearer x"}}"#,
                "CINERIS_MCP_DOCS_AUTHORIZATION",
            ),
            (
                r#"{"url": "https://h.example", "headers": {"Authorization": "${GITHUB_TOKEN}"}}"#,
                "CINERIS_MCP_DOCS_AUTHORIZATION",
            ),
            (r#"{"command": "s", "type": "sse"}"#, "`sse`"),
            (r#"{"command": "s", "envFile": ".env"}"#, "`envFile`"),
            (r#"{"command": "s", "args": [1]}"#, "not text"),
        ] {
            let (_, problem) = one(entry);
            let said = problem.unwrap_or_default();
            assert!(said.contains(naming), "{entry}: {said}");
        }
        assert_eq!(reference("${A}"), Reference::Whole("A".to_owned()));
        assert_eq!(reference("${1A}"), Reference::Inside);
        assert_eq!(reference("$A"), Reference::None);
    }
}
