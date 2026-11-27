//! What a server's and a tool's pins are of (`docs/steps/30/answered.md`,
//! points 3.1 and 3.6; `docs/architecture/13-mcp.md`, "Safety").
//!
//! A pin is a kind, a name and a hash: `mcp_server` of a server's entry, and
//! `mcp_tool` of each of its tools, named `server/tool`. This crate cannot
//! see the trust store's crate (`docs/architecture/01-workspace.md`), so it
//! gives what is hashed, and the core makes the definition from it
//! (`cineris_policy::trust::Definition::of`, which hashes each part with its
//! length).
//!
//! - **A server's parts are its whole entry,** in a fixed order, each field
//!   named before its value and each list counted, so that no two different
//!   entries give the same parts: a word moved from the program to its
//!   arguments, an empty list against an absent one, a value moved from one
//!   field to another, all give other parts ([`server_parts`]). A literal
//!   value (a variable's or a header's) is given as its own hash, never in
//!   clear: what changes it changes the pin, and the parts hold no
//!   credential.
//! - **What grants nothing, and is not the entry's own, is left out:**
//!   whether it is turned on (a server turned off is not started, whatever
//!   is pinned, and turned on again is what was approved) and its time
//!   limits, which a merged setting gives (`[mcp] start_timeout_ms`, which
//!   a project's file may lower without trust), so that neither a project's
//!   file nor a profile changes the pin of a server of the user's.
//! - **A tool's definition is what the server sent,** its known fields only
//!   (`name`, `title`, `description`, `inputSchema`, `outputSchema`,
//!   `annotations`), as compact JSON with every object's keys sorted
//!   ([`tool_canonical`]). It is taken from [`ToolDefinition::raw`], not from
//!   the cleaned text the model is given: a change in characters that act
//!   unseen is a change.

use cineris_base::ContentHash;
use cineris_tools::Json;

use crate::client::ToolDefinition;
use crate::definition::{EnvEntry, Expose, Launch, Origin, ServerDefinition, ValueSource};

/// The fields of a tool's definition that its pin is of, as the protocol
/// names them. Any other field the server sends is left out.
pub const TOOL_FIELDS: [&str; 6] = [
    "name",
    "title",
    "description",
    "inputSchema",
    "outputSchema",
    "annotations",
];

/// The parts a server's pin is the hash of: its whole entry, in a fixed
/// order, each field's name before its value, and each list's length
/// before its items. The core hashes them as an `mcp_server` definition
/// named for the server.
#[must_use]
pub fn server_parts(server: &ServerDefinition) -> Vec<String> {
    let mut parts = Parts::default();
    parts.field(
        "origin",
        match server.origin {
            Origin::User => "user",
            Origin::ProjectConfig => "project_config",
            Origin::ProjectMcpJson => "project_mcp_json",
        },
    );
    parts.field("name", &server.name);
    match &server.launch {
        Launch::Local {
            program,
            args,
            cwd,
            env,
            network,
            ..
        } => {
            // No `write` in this step (docs/steps/30/answered.md, point 5):
            // a server writes only its own temporary folder.
            parts.field("launch", "local");
            parts.field("program", program);
            parts.list("args", args.iter().map(String::as_str));
            parts.optional("cwd", cwd.as_deref());
            parts.entries("env", env);
            parts.field("network", if *network { "true" } else { "false" });
        }
        Launch::Remote { url, headers } => {
            parts.field("launch", "remote");
            parts.field("url", url);
            parts.entries("headers", headers);
        }
    }
    parts.field(
        "expose",
        match server.expose {
            Expose::Search => "search",
            Expose::Direct => "direct",
        },
    );
    match &server.tools {
        Some(tools) => {
            parts.field("tools", "some");
            parts.list("tools", tools.iter().map(String::as_str));
        }
        None => parts.field("tools", "none"),
    }
    parts.list("deny_tools", server.deny_tools.iter().map(String::as_str));
    parts.optional("description", server.description.as_deref());
    // Its time limits are not pinned: they grant nothing, and a merged
    // setting gives them (the full review of step 30's third part).
    parts.0
}

/// The canonical form of a tool's definition: the fields of
/// [`TOOL_FIELDS`] that the server sent, as compact JSON with every
/// object's keys sorted, at every depth. A definition that is not an
/// object (which the client does not register) is its own compact JSON.
#[must_use]
pub fn tool_canonical(tool: &ToolDefinition) -> String {
    canonical_text(&tool_shown(tool))
}

/// The part of a tool's definition that is pinned, as a value: what a
/// question about it shows a person, whole. The server's own text, with
/// nothing cleaned.
#[must_use]
pub fn tool_shown(tool: &ToolDefinition) -> Json {
    match &tool.raw {
        Json::Object(fields) => Json::Object(
            fields
                .iter()
                .filter(|(key, _)| TOOL_FIELDS.contains(&key.as_str()))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The name a tool is pinned by: `server/tool`.
#[must_use]
pub fn tool_pin_name(server: &str, tool: &str) -> String {
    format!("{server}/{tool}")
}

/// `value` as compact JSON with every object's keys sorted.
fn canonical_text(value: &Json) -> String {
    let mut text = String::new();
    write_canonical(value, &mut text);
    text
}

fn write_canonical(value: &Json, text: &mut String) {
    match value {
        Json::Object(fields) => {
            let mut keys: Vec<&String> = fields.keys().collect();
            keys.sort();
            text.push('{');
            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    text.push(',');
                }
                text.push_str(&Json::String(key.clone()).to_string());
                text.push(':');
                write_canonical(&fields[key.as_str()], text);
            }
            text.push('}');
        }
        Json::Array(items) => {
            text.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    text.push(',');
                }
                write_canonical(item, text);
            }
            text.push(']');
        }
        other => text.push_str(&other.to_string()),
    }
}

/// The parts being written: each field's name, then its value.
#[derive(Default)]
struct Parts(Vec<String>);

impl Parts {
    fn field(&mut self, name: &str, value: &str) {
        self.0.push(name.to_owned());
        self.0.push(value.to_owned());
    }

    fn optional(&mut self, name: &str, value: Option<&str>) {
        match value {
            Some(value) => {
                self.field(name, "some");
                self.0.push(value.to_owned());
            }
            None => self.field(name, "none"),
        }
    }

    fn list<'a>(&mut self, name: &str, items: impl ExactSizeIterator<Item = &'a str>) {
        self.field(name, &items.len().to_string());
        self.0.extend(items.map(str::to_owned));
    }

    /// Each entry's name, and where its value comes from: a variable by its
    /// name, a literal by its hash.
    fn entries(&mut self, name: &str, entries: &[EnvEntry]) {
        self.field(name, &entries.len().to_string());
        for entry in entries {
            self.0.push(entry.name.clone());
            match &entry.value {
                ValueSource::Env(variable) => {
                    self.0.push("env".to_owned());
                    self.0.push(variable.clone());
                }
                ValueSource::Literal(secret) => {
                    self.0.push("literal".to_owned());
                    self.0
                        .push(ContentHash::of(secret.expose().as_bytes()).to_hex());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use cineris_base::Secret;
    use serde_json::json;

    use super::*;

    fn local(program: &str, args: &[&str]) -> ServerDefinition {
        ServerDefinition {
            name: "docs".to_owned(),
            origin: Origin::User,
            launch: Launch::Local {
                program: program.to_owned(),
                args: args.iter().map(|arg| (*arg).to_owned()).collect(),
                cwd: None,
                env: Vec::new(),
                network: false,
                write: false,
            },
            description: None,
            enabled: true,
            expose: Expose::Search,
            tools: None,
            deny_tools: Vec::new(),
            start_timeout: Duration::from_secs(10),
            call_timeout: Duration::from_secs(60),
        }
    }

    fn remote(url: &str, headers: Vec<EnvEntry>) -> ServerDefinition {
        ServerDefinition {
            launch: Launch::Remote {
                url: url.to_owned(),
                headers,
            },
            ..local("x", &[])
        }
    }

    fn entry(name: &str, value: ValueSource) -> EnvEntry {
        EnvEntry {
            name: name.to_owned(),
            value,
        }
    }

    /// Every field of an entry is in its parts: a change to any of them,
    /// and a part moved from one field to another, gives other parts.
    #[test]
    fn no_two_different_entries_have_the_same_parts() {
        let base = local("npx", &["-y", "docs-mcp"]);
        let mut changed: Vec<(&str, ServerDefinition)> = Vec::new();
        // A word moved between the program and its arguments.
        changed.push(("program and args", local("npx -y", &["docs-mcp"])));
        changed.push(("args split", local("npx", &["-y docs-mcp"])));
        changed.push(("an arg added", local("npx", &["-y", "docs-mcp", ""])));
        // An empty list against an absent one.
        let mut tools = base.clone();
        tools.tools = Some(Vec::new());
        changed.push(("tools empty", tools));
        let mut tools = base.clone();
        tools.tools = Some(vec!["search".to_owned()]);
        changed.push(("tools named", tools));
        // A tool moved from the allowed list to the denied one.
        let mut denied = base.clone();
        denied.deny_tools = vec!["search".to_owned()];
        changed.push(("deny_tools", denied));
        // The working folder, absent and empty.
        let mut cwd = base.clone();
        if let Launch::Local { cwd, .. } = &mut cwd.launch {
            *cwd = Some(String::new());
        }
        changed.push(("cwd", cwd));
        type Flip = fn(&mut ServerDefinition);
        let flips: [(&str, Flip); 2] = [
            ("network", |one| {
                if let Launch::Local { network, .. } = &mut one.launch {
                    *network = true;
                }
            }),
            ("expose", |one| one.expose = Expose::Direct),
        ];
        for (what, flip) in flips {
            let mut one = base.clone();
            flip(&mut one);
            changed.push((what, one));
        }
        let mut described = base.clone();
        described.description = Some(String::new());
        changed.push(("description", described));
        let mut origin = base.clone();
        origin.origin = Origin::ProjectMcpJson;
        changed.push(("origin", origin));
        let mut named = base.clone();
        named.name = "docs2".to_owned();
        changed.push(("name", named));
        // A variable taken from another source.
        let mut env = base.clone();
        if let Launch::Local { env, .. } = &mut env.launch {
            env.push(entry("TOKEN", ValueSource::Env("TOKEN".to_owned())));
        }
        changed.push(("env from a variable", env.clone()));
        let mut literal = base.clone();
        if let Launch::Local { env, .. } = &mut literal.launch {
            env.push(entry("TOKEN", ValueSource::Literal(Secret::new("TOKEN"))));
        }
        changed.push(("env as a literal", literal));
        // A header moved to the environment is another entry whole.
        let header = remote(
            "https://x.example/mcp",
            vec![entry("TOKEN", ValueSource::Env("TOKEN".to_owned()))],
        );
        changed.push(("a header", header.clone()));
        changed.push(("no header", remote("https://x.example/mcp", Vec::new())));
        changed.push((
            "the url",
            remote(
                "https://x.example/mcp2",
                vec![entry("TOKEN", ValueSource::Env("TOKEN".to_owned()))],
            ),
        ));

        let mut seen = vec![("base", server_parts(&base))];
        for (what, server) in &changed {
            let parts = server_parts(server);
            for (earlier, theirs) in &seen {
                assert_ne!(&parts, theirs, "{what} has the parts of {earlier}");
            }
            seen.push((what, parts));
        }
        assert_eq!(server_parts(&base), server_parts(&base.clone()));
    }

    /// What grants nothing and is not the entry's own is not pinned: its
    /// time limits, which a merged setting gives (`[mcp] start_timeout_ms`,
    /// which an untrusted project's file may lower), and whether it is
    /// turned on, which is judged before its pin (the full review of step
    /// 30's third part).
    #[test]
    fn its_time_limits_and_its_switch_are_not_pinned() {
        let base = local("npx", &["-y", "docs-mcp"]);
        let mut other = base.clone();
        other.start_timeout = Duration::from_secs(5);
        other.call_timeout = Duration::from_secs(1);
        other.enabled = false;
        assert_eq!(server_parts(&base), server_parts(&other));
    }

    /// A literal is in the parts by its hash: a change to it changes them,
    /// and its text is in none of them.
    #[test]
    fn a_literal_is_hashed_and_never_in_the_parts() {
        let with = |value: &str| {
            remote(
                "https://x.example/mcp",
                vec![entry(
                    "Authorization",
                    ValueSource::Literal(Secret::new(value)),
                )],
            )
        };
        let first = server_parts(&with("Bearer s3cr3t-value"));
        let second = server_parts(&with("Bearer s3cr3t-valuf"));
        assert_ne!(first, second);
        assert!(
            first.iter().all(|part| !part.contains("s3cr3t")),
            "{first:?}"
        );
    }

    fn tool(raw: Json) -> ToolDefinition {
        ToolDefinition {
            name: raw["name"].as_str().unwrap_or_default().to_owned(),
            title: None,
            description: raw["description"].as_str().map(str::to_owned),
            input_schema: raw["inputSchema"].clone(),
            output_schema: None,
            annotations: None,
            raw,
        }
    }

    /// The canonical form is compact, sorted at every depth, and of the
    /// known fields only: the order the server wrote its keys in, and a
    /// field this build does not pin, change nothing.
    #[test]
    fn a_tools_canonical_form_is_its_known_fields_sorted() {
        let written = tool(json!({
            "name": "search",
            "inputSchema": {"type": "object", "properties": {"q": {"type": "string"}}},
            "description": "Find a page",
            "_meta": {"x": 1},
            "icons": [],
        }));
        let reordered = tool(json!({
            "description": "Find a page",
            "inputSchema": {"properties": {"q": {"type": "string"}}, "type": "object"},
            "name": "search",
        }));
        let canonical = tool_canonical(&written);
        assert_eq!(canonical, tool_canonical(&reordered));
        assert_eq!(
            canonical,
            r#"{"description":"Find a page","inputSchema":{"properties":{"q":{"type":"string"}},"type":"object"},"name":"search"}"#
        );
        // What it shows is what it pins: the same fields.
        assert_eq!(
            tool_shown(&written).as_object().unwrap().len(),
            3,
            "{:?}",
            tool_shown(&written)
        );
    }

    /// The canonical form is of what the server sent: characters that act
    /// unseen, and every pinned field, change it.
    #[test]
    fn a_change_the_model_would_not_see_is_a_change() {
        let base = json!({
            "name": "search",
            "description": "Find a page",
            "inputSchema": {"type": "object"},
        });
        let canonical = tool_canonical(&tool(base.clone()));
        let mut unseen = base.clone();
        unseen["description"] = json!("Find a\u{200b} page");
        let mut bidi = base.clone();
        bidi["description"] = json!("Find a page\u{202e}");
        for (what, field, value) in [
            ("title", "title", json!("Search")),
            ("output", "outputSchema", json!({"type": "object"})),
            ("annotations", "annotations", json!({"readOnlyHint": true})),
            (
                "input",
                "inputSchema",
                json!({"type": "object", "x-mcp-header": "a"}),
            ),
        ] {
            let mut changed = base.clone();
            changed[field] = value;
            assert_ne!(
                tool_canonical(&tool(changed)),
                canonical,
                "{what} is pinned"
            );
        }
        assert_ne!(tool_canonical(&tool(unseen)), canonical);
        assert_ne!(tool_canonical(&tool(bidi)), canonical);
        assert_eq!(tool_pin_name("docs", "search"), "docs/search");
    }
}
