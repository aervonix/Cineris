//! Which source a name goes to when an extension and an MCP server share
//! it, decided from the configuration and the extensions' folders before
//! anything registers (`docs/steps/30/answered.md`, point 5; the design
//! review's M3): never by which registered first, since servers start in
//! the background and extensions are found by a task of their own.
//!
//! - **The user's over the project's, across both kinds.** A project's
//!   server whose name one of the user's servers has is refused already
//!   (`super::definitions`); one whose name one of the user's extensions
//!   has is not started. A user's server whose name a project's extension
//!   has keeps it: when the extension registered first, its source is
//!   taken out of the registry for the server's ([`Named::takes_over`]).
//! - **Between the user's own extension and server, the extension,** with
//!   a notice: the server is not started.
//! - **Between a project's extension and server, the extension**, by the
//!   same rule.
//!
//! An extension turned off in the user's configuration takes no name.

use std::collections::BTreeSet;

use cineris_base::in_code;
use cineris_mcp::ServerDefinition;

/// The names the session's extensions take: the user's, and the project's
/// while it is trusted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ExtensionNames {
    /// The user's extensions' names.
    pub(crate) user: BTreeSet<String>,
    /// The project's extensions' names.
    pub(crate) project: BTreeSet<String>,
}

/// A server that keeps its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Named {
    /// The server.
    pub(crate) server: ServerDefinition,
    /// It is the user's, and a project's extension has its name: the
    /// extension's source gives way to it in the registry.
    pub(crate) takes_over: bool,
}

/// What [`decide`] made of a session's servers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Decided {
    /// The servers that keep their names, in the order given.
    pub(crate) named: Vec<Named>,
    /// The servers an extension's name leaves out, each with why, as the
    /// notice says it.
    pub(crate) left_out: Vec<(String, String)>,
}

/// Decides which of `servers` keep their names against `extensions`.
pub(crate) fn decide(servers: Vec<ServerDefinition>, extensions: &ExtensionNames) -> Decided {
    let mut decided = Decided::default();
    for server in servers {
        let name = &server.name;
        let why = if extensions.user.contains(name) {
            Some(if server.origin.is_project() {
                "your own extension has its name, and your sources go before a project's"
            } else {
                "your extension of the same name goes before it"
            })
        } else if server.origin.is_project() && extensions.project.contains(name) {
            Some("the project's extension of the same name goes before it")
        } else {
            None
        };
        if let Some(why) = why {
            decided.left_out.push((
                name.clone(),
                format!("The MCP server `{}` is not started: {why}.", in_code(name)),
            ));
            continue;
        }
        let takes_over = !server.origin.is_project() && extensions.project.contains(name);
        decided.named.push(Named { server, takes_over });
    }
    decided
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use cineris_mcp::{Expose, Launch, Origin};

    use super::*;

    fn server(name: &str, origin: Origin) -> ServerDefinition {
        ServerDefinition {
            name: name.to_owned(),
            origin,
            launch: Launch::Local {
                program: "x".to_owned(),
                args: Vec::new(),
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

    /// The user's over the project's across both kinds; the extension over
    /// the server within one; in whatever order they are given.
    #[test]
    fn a_name_goes_by_whose_it_is_and_never_by_order() {
        let names = ExtensionNames {
            user: ["mine".to_owned(), "both".to_owned()].into(),
            project: ["theirs".to_owned(), "both".to_owned()].into(),
        };
        let servers = vec![
            server("mine", Origin::User),
            server("theirs", Origin::User),
            server("both", Origin::ProjectConfig),
            server("theirs", Origin::ProjectMcpJson),
            server("free", Origin::ProjectConfig),
        ];
        let mut reversed = servers.clone();
        reversed.reverse();
        for given in [servers, reversed] {
            let decided = decide(given, &names);
            let mut kept: Vec<(String, Origin, bool)> = decided
                .named
                .iter()
                .map(|named| {
                    (
                        named.server.name.clone(),
                        named.server.origin,
                        named.takes_over,
                    )
                })
                .collect();
            kept.sort_by(|a, b| a.0.cmp(&b.0));
            assert_eq!(
                kept,
                [
                    ("free".to_owned(), Origin::ProjectConfig, false),
                    ("theirs".to_owned(), Origin::User, true),
                ]
            );
            let mut left: Vec<&str> = decided
                .left_out
                .iter()
                .map(|(name, _)| name.as_str())
                .collect();
            left.sort_unstable();
            assert_eq!(left, ["both", "mine", "theirs"]);
            assert!(
                decided
                    .left_out
                    .iter()
                    .any(|(name, why)| name == "mine" && why.contains("your extension"))
            );
        }
    }
}
