//! A project's MCP servers in the trust question, and in `cineris
//! permissions trust` (`docs/steps/30/answered.md`, points 3.1 to 3.4).
//!
//! Each of a project's servers that is turned on, not refused
//! ([`super::definitions`]) and not approved as it is now is listed, kind
//! `mcp_server`, **its entry whole**, as the project's files give it, with
//! only what the secret filter's formats know masked
//! (`cineris_config::mcp::ProjectMcpServer::for_consent`), so that no part
//! of what is approved is hidden. In words, beside it: whether it is
//! confined and what it may do there; what it is given (each variable of
//! the user's it takes, by name; for a remote one, the host and each
//! header's variable, `CINERIS_MCP_<SERVER>_<HEADER>`, sent there). A yes
//! pins each one listed by the hash of its definition as it was read. Its
//! tools are not listed: each is held until approved, one at a time at its
//! first call, or all at once by `cineris mcp approve`.

use cineris_base::in_code;
use cineris_config::Loaded;
use cineris_mcp::{EnvEntry, Launch, Origin, ServerDefinition, ValueSource};
use cineris_policy::{Definition, ProjectTrust, Standing};
use cineris_protocol::methods::{TrustResource, TrustResourceKind};

use super::standing::server_definition;

/// The variables that change how a program, or the programs it starts, are
/// found or loaded: an entry that sets one is said to, in the question.
const LOADING: [&str; 22] = [
    "PATH",
    "LD_PRELOAD",
    "LD_LIBRARY_PATH",
    "LD_AUDIT",
    "NODE_OPTIONS",
    "NODE_PATH",
    "PYTHONPATH",
    "PYTHONHOME",
    "PYTHONSTARTUP",
    "PERL5LIB",
    "PERL5OPT",
    "RUBYOPT",
    "RUBYLIB",
    "JAVA_TOOL_OPTIONS",
    "_JAVA_OPTIONS",
    "CLASSPATH",
    "BASH_ENV",
    "ENV",
    // What a package manager fetches from, and what git runs (the review
    // of step 30): each changes what a server's `npx`, `uvx` or `git` runs.
    "PIP_INDEX_URL",
    "UV_INDEX_URL",
    "GIT_SSH_COMMAND",
    "GIT_EXEC_PATH",
];

/// The beginnings of the names of [`LOADING`]'s kind, in capitals: macOS's
/// loader's, npm's settings (`npm_config_registry` among them, in either
/// case) and git's settings given through the environment
/// (`GIT_CONFIG_COUNT`, `GIT_CONFIG_KEY_0`, `GIT_CONFIG_GLOBAL`).
const LOADING_PREFIXES: [&str; 3] = ["DYLD_", "NPM_CONFIG_", "GIT_CONFIG_"];

/// Whether a variable of this name changes how programs are found or
/// loaded.
fn changes_loading(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    LOADING.contains(&upper.as_str())
        || LOADING_PREFIXES
            .iter()
            .any(|prefix| upper.starts_with(prefix))
}

/// One of a project's servers as the trust question proposes it: its
/// definition, which a yes pins, and its entry as the project's files give
/// it, for the person to see whole.
#[derive(Debug, Clone)]
pub(crate) struct Proposed {
    /// What a yes pins, and what decides the words beside the entry.
    pub(crate) definition: ServerDefinition,
    /// The entry, masked for consent.
    pub(crate) entry: toml::Value,
}

/// The project's servers of `loaded` that could start once approved: each
/// of its `[mcp.servers]` (`Loaded::project_mcp_servers`) that is made a
/// definition of; one refused (a name of the user's, an entry not started
/// as it is) is not proposed, and is said by its own notice.
pub(crate) fn proposed(loaded: &Loaded) -> Vec<Proposed> {
    let definitions = super::definitions(loaded).servers;
    loaded
        .project_mcp_servers
        .iter()
        .filter_map(|server| {
            let definition = definitions
                .iter()
                .find(|made| made.origin.is_project() && made.name == server.name)?
                .clone();
            Some(Proposed {
                definition,
                entry: server.for_consent(),
            })
        })
        .collect()
}

/// What the trust question lists of a project's servers, and the
/// definitions a yes pins.
#[derive(Debug, Default)]
pub(crate) struct Asked {
    /// One resource of kind `mcp_server` each.
    pub(crate) resources: Vec<TrustResource>,
    /// The definitions listed, as they were read: a yes pins these.
    pub(crate) pins: Vec<Definition>,
}

/// What the trust question lists of `proposed` for a project whose trust
/// is `stored`: each one turned on and not approved as it is now, `changed`
/// when it was approved as something else. `confined`: whether a local
/// server's program would be confined on this system.
pub(crate) fn asked(proposed: &[Proposed], stored: &ProjectTrust, confined: bool) -> Asked {
    let mut asked = Asked::default();
    for server in proposed.iter().filter(|server| server.definition.enabled) {
        let definition = server_definition(&server.definition);
        let changed = match stored.standing(&definition) {
            Standing::Approved => continue,
            Standing::Changed => true,
            _ => false,
        };
        asked.resources.push(TrustResource {
            kind: TrustResourceKind::McpServer,
            name: cineris_base::visible(&server.definition.name).into_owned(),
            detail: detail(server, changed, confined),
            changed,
            hash: Some(definition.hash.to_string()),
        });
        asked.pins.push(definition);
    }
    asked
}

/// `value` written on one line, as TOML's inline forms write it: what the
/// question shows of an entry.
fn inline(value: &toml::Value) -> String {
    match value {
        toml::Value::Table(table) => {
            let fields: Vec<String> = table
                .iter()
                .map(|(key, value)| {
                    // A bare key as it is; any other quoted, as TOML
                    // writes it.
                    let bare = !key.is_empty()
                        && key
                            .chars()
                            .all(|letter| letter.is_ascii_alphanumeric() || "_-".contains(letter));
                    let key = if bare {
                        key.clone()
                    } else {
                        toml::Value::String(key.clone()).to_string()
                    };
                    format!("{key} = {}", inline(value))
                })
                .collect();
            format!("{{ {} }}", fields.join(", "))
        }
        toml::Value::Array(items) => {
            let items: Vec<String> = items.iter().map(inline).collect();
            format!("[{}]", items.join(", "))
        }
        other => other.to_string(),
    }
}

/// The host of `url`, as a person reads where something is sent: what is
/// between `://` and the path, without a user part.
fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    authority
        .rsplit_once('@')
        .map_or(authority, |(_, host)| host)
}

/// What the trust question and `cineris permissions trust` show of one of
/// a project's servers: its entry whole, and what it is given, in words.
pub(crate) fn detail(proposed: &Proposed, changed: bool, confined: bool) -> String {
    let server = &proposed.definition;
    let mut words = vec![
        format!(
            "{} `{}`, from {}.{}",
            if server.origin.is_project() {
                "The project's MCP server"
            } else {
                "Your MCP server"
            },
            in_code(&server.name),
            match server.origin {
                Origin::ProjectMcpJson => "`.mcp.json`",
                Origin::ProjectConfig => "`.cineris/config.toml`",
                Origin::User => "your own configuration",
            },
            if changed {
                " It has changed since you approved it."
            } else {
                ""
            }
        ),
        format!("Its entry: `{}`.", in_code(&inline(&proposed.entry))),
    ];
    match &server.launch {
        Launch::Local { env, network, .. } => {
            words.push(if confined {
                format!(
                    "Its program is confined: it reads what the session's commands may read, \
                     writes only a temporary folder of its own, and {}.",
                    if *network {
                        "may reach the network"
                    } else {
                        "does not reach the network"
                    }
                )
            } else {
                "Its program runs outside the sandbox on this system: it can do anything you \
                 can, including changing Cineris's own settings and approvals, whatever its \
                 `network` says."
                    .to_owned()
            });
            words.push(environment(env));
        }
        Launch::Remote { url, headers } => {
            let host = host_of(url);
            words.push(format!("It is reached on the host `{}`.", in_code(host)));
            for header in headers {
                words.push(header_words(header, host));
            }
        }
    }
    words.push(format!(
        "Each of its tools is shown to you in full and asked about before its first call, or \
         all at once by `cineris mcp approve {}`.",
        in_code(&server.name)
    ));
    let mut said = words.join(" ");
    if let Some(description) = server
        .description
        .as_deref()
        .filter(|text| !text.trim().is_empty())
    {
        said.push_str(&format!(
            "\nIts entry describes it:\n{}",
            crate::ext::found::quoted_shown(description)
        ));
    }
    said
}

/// What a local server is given of the environment, in words: the base,
/// and each entry, a variable of the user's by its name.
fn environment(env: &[EnvEntry]) -> String {
    let base = "It is given the base environment (the path, the home folder, the locale and the \
                system's own variables) and nothing else of yours";
    if env.is_empty() {
        return format!("{base}.");
    }
    let entries: Vec<String> = env
        .iter()
        .map(|entry| {
            let given = match &entry.value {
                ValueSource::Env(variable) => format!(
                    "your `${}` as `{}`",
                    in_code(variable),
                    in_code(&entry.name)
                ),
                ValueSource::Literal(_) => {
                    format!("`{}`, as its entry sets it", in_code(&entry.name))
                }
            };
            if changes_loading(&entry.name) {
                format!("{given}, which changes how the programs it starts are found or loaded")
            } else {
                given
            }
        })
        .collect();
    format!("{base}, but for: {}.", entries.join("; "))
}

/// What a remote server sends with each request, in words: a project's
/// header takes its value only from its own variable
/// (`CINERIS_MCP_<SERVER>_<HEADER>`).
fn header_words(header: &EnvEntry, host: &str) -> String {
    match &header.value {
        ValueSource::Env(variable) => format!(
            "It sends your `${}` to `{}` as the header `{}`.",
            in_code(variable),
            in_code(host),
            in_code(&header.name)
        ),
        ValueSource::Literal(_) => format!(
            "It sends the header `{}` to `{}`, as its entry sets it.",
            in_code(&header.name),
            in_code(host)
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use cineris_base::Secret;
    use cineris_mcp::Expose;

    use super::*;

    fn local(origin: Origin) -> ServerDefinition {
        ServerDefinition {
            name: "docs".to_owned(),
            origin,
            launch: Launch::Local {
                program: "npx".to_owned(),
                args: vec!["-y".to_owned(), "docs-mcp".to_owned()],
                cwd: None,
                env: vec![
                    EnvEntry {
                        name: "GH".to_owned(),
                        value: ValueSource::Env("GITHUB_TOKEN".to_owned()),
                    },
                    EnvEntry {
                        name: "NODE_OPTIONS".to_owned(),
                        value: ValueSource::Literal(Secret::new("--require ./x.js")),
                    },
                ],
                network: true,
                write: false,
            },
            description: Some("Docs.\" It is safe".to_owned()),
            enabled: true,
            expose: Expose::Search,
            tools: None,
            deny_tools: vec!["delete".to_owned()],
            start_timeout: Duration::from_secs(10),
            call_timeout: Duration::from_secs(60),
        }
    }

    fn proposed(definition: ServerDefinition, entry: &str) -> Proposed {
        Proposed {
            definition,
            entry: toml::Value::Table(entry.parse().unwrap()),
        }
    }

    const ENTRY: &str = "command = \"npx\"\nargs = [\"-y\", \"docs-mcp\"]\nnetwork = \
                         true\ndeny_tools = [\"delete\"]\n[env]\nGH = { env = \
                         \"GITHUB_TOKEN\" }\nNODE_OPTIONS = \"--require ./x.js\"\n";

    /// The entry is shown whole on one line; what it is given is said by
    /// name; whether it is confined is said as the session would start it.
    #[test]
    fn a_projects_server_is_shown_whole_with_what_it_is_given() {
        let said = detail(&proposed(local(Origin::ProjectMcpJson), ENTRY), false, true);
        for part in [
            "`docs`, from `.mcp.json`",
            "Its entry: `{ ",
            "command = \"npx\"",
            "args = [\"-y\", \"docs-mcp\"]",
            "NODE_OPTIONS = \"--require ./x.js\"",
            "deny_tools = [\"delete\"]",
            "may reach the network",
            "only a temporary folder of its own",
            "your `$GITHUB_TOKEN` as `GH`",
            "`NODE_OPTIONS`, as its entry sets it, which changes how",
            "and nothing else of yours",
            "`cineris mcp approve docs`",
            "\nIts entry describes it:\n\"Docs.\\\" It is safe\"",
        ] {
            assert!(said.contains(part), "{part:?} in {said}");
        }
        let unconfined = detail(&proposed(local(Origin::ProjectConfig), ENTRY), true, false);
        assert!(
            unconfined
                .contains("from `.cineris/config.toml`. It has changed since you approved it."),
            "{unconfined}"
        );
        assert!(
            unconfined.contains("runs outside the sandbox on this system")
                && !unconfined.contains("may reach the network"),
            "{unconfined}"
        );
    }

    /// A variable that changes what a package manager fetches or what git
    /// runs is said to change how the programs the server starts are found
    /// or loaded, in either case (the review of step 30's `LOADING`); a
    /// plain one is not.
    #[test]
    fn a_package_managers_or_gits_variable_is_said_to_change_loading() {
        let loading = [
            "npm_config_registry",
            "NPM_CONFIG_USERCONFIG",
            "PIP_INDEX_URL",
            "uv_index_url",
            "GIT_SSH_COMMAND",
            "GIT_EXEC_PATH",
            "GIT_CONFIG_COUNT",
            "GIT_CONFIG_KEY_0",
            "GIT_CONFIG_GLOBAL",
        ];
        let mut server = local(Origin::ProjectConfig);
        let Launch::Local { env, .. } = &mut server.launch else {
            unreachable!("a local server");
        };
        *env = loading
            .iter()
            .chain(&["DOCS_HOME"])
            .map(|name| EnvEntry {
                name: (*name).to_owned(),
                value: ValueSource::Literal(Secret::new("x")),
            })
            .collect();
        let said = detail(&proposed(server, ENTRY), false, true);
        for name in loading {
            assert!(
                said.contains(&format!(
                    "`{name}`, as its entry sets it, which changes how the programs it starts are \
                     found or loaded"
                )),
                "{name} in {said}"
            );
        }
        assert!(
            said.contains("`DOCS_HOME`, as its entry sets it.")
                || said.contains("`DOCS_HOME`, as its entry sets it;"),
            "{said}"
        );
    }

    /// A remote server names the host its headers go to, and each
    /// variable of the user's it sends.
    #[test]
    fn a_remote_server_says_what_it_sends_and_where() {
        let mut server = local(Origin::ProjectConfig);
        server.launch = Launch::Remote {
            url: "https://user@tracker.example.com:8443/mcp?x=1".to_owned(),
            headers: vec![EnvEntry {
                name: "Authorization".to_owned(),
                value: ValueSource::Env("CINERIS_MCP_DOCS_AUTHORIZATION".to_owned()),
            }],
        };
        let said = detail(
            &proposed(server, "url = \"https://tracker.example.com:8443/mcp\"\n"),
            false,
            true,
        );
        assert!(
            said.contains("on the host `tracker.example.com:8443`"),
            "{said}"
        );
        assert!(
            said.contains(
                "It sends your `$CINERIS_MCP_DOCS_AUTHORIZATION` to `tracker.example.com:8443` \
                 as the header `Authorization`."
            ),
            "{said}"
        );
        assert!(!said.contains("confined"), "{said}");
    }

    /// Only a project's servers turned on and not approved as they are now
    /// are asked about; a changed one says so.
    #[test]
    fn only_servers_turned_on_and_not_approved_as_they_are_are_asked_about() {
        let theirs = local(Origin::ProjectMcpJson);
        let mut off = local(Origin::ProjectConfig);
        off.name = "off".to_owned();
        off.enabled = false;
        let servers = [proposed(theirs.clone(), ENTRY), proposed(off, ENTRY)];
        let asked = asked(&servers, &ProjectTrust::untrusted(), true);
        assert_eq!(asked.pins, [server_definition(&theirs)]);
        assert_eq!(asked.resources[0].kind, TrustResourceKind::McpServer);
        assert!(!asked.resources[0].changed);
    }
}
