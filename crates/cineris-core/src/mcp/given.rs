//! Servers and tools handed to a core (`CoreOptions::mcp`): a test's seam.
//! Tools handed in are registered as a running server's would be, judged
//! the same way, and the lifecycle starts nothing; with none, the
//! lifecycle starts the servers handed in beside the configuration's, with
//! the spawner handed in when there is one.

use std::sync::Arc;

use cineris_mcp::{ServerDefinition, Spawner, ToolDefinition};
use cineris_tools::Tool;

use super::{held, standing};

/// Servers and tools handed to a core, as the configuration and a running
/// server would give them (`CoreOptions::mcp`): a test's seam, until the
/// lifecycle starts servers and lists their tools itself. Each server is
/// judged as a configured one is: the user's by its pin in `pins.toml`, a
/// project's by its trust; each tool of a server that stands is registered
/// behind `tool_search` and `tool_call`, and held for a person unless it is
/// pinned as it is.
#[derive(Clone, Default)]
pub struct Given {
    /// Server entries, each the user's or a project's by its origin.
    pub servers: Vec<ServerDefinition>,
    /// Tools a running server listed, each with what runs it. When any is
    /// given, no server is started.
    pub tools: Vec<GivenTool>,
    /// What starts the session's local servers in place of the harness's
    /// own spawner: a test's fake processes.
    pub spawner: Option<Arc<dyn Spawner>>,
    /// What the session's remote servers are reached through in place of
    /// the harness's own HTTP: a test's fake servers.
    pub http: Option<Arc<dyn cineris_mcp::http::Connector>>,
}

impl std::fmt::Debug for Given {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Given")
            .field("servers", &self.servers)
            .field("tools", &self.tools.len())
            .field("spawner", &self.spawner.is_some())
            .field("http", &self.http.is_some())
            .finish()
    }
}

/// One tool a running server listed.
#[derive(Clone)]
pub struct GivenTool {
    /// The server's name.
    pub server: String,
    /// The definition as the server sent it.
    pub definition: ToolDefinition,
    /// What the registry runs for it.
    pub tool: Arc<dyn Tool>,
}

impl std::fmt::Debug for GivenTool {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GivenTool")
            .field("server", &self.server)
            .field("definition", &self.definition.name)
            .finish_non_exhaustive()
    }
}

impl crate::Core {
    /// What the lifecycle does when one of the user's running servers lists
    /// its tools again: each judged against `pins.toml` as it is now, and
    /// those not pinned as they are held in the session's table, in place
    /// of what was held of the server. The registry is not touched. A
    /// test's way in, until the lifecycle's own (a later part of step 30).
    ///
    /// # Errors
    ///
    /// When the session is not open.
    #[doc(hidden)]
    pub fn mcp_relisted(
        &self,
        session: &cineris_protocol::SessionId,
        server: &ServerDefinition,
        tools: &[ToolDefinition],
    ) -> Result<(), crate::OpError> {
        let live = self.live(session)?;
        // Read with the session's key, as its table commits with it.
        let verifier = live.policy.held_tools().verifier();
        let user = self.state_dir().and_then(|state| {
            super::stores::user_pins(
                &cineris_policy::PinStore::new(
                    state.pins_file(),
                    std::sync::Arc::clone(&self.inner.options.clock),
                ),
                verifier.as_ref(),
            )
        });
        let pins = standing::Pins {
            user: user.as_ref(),
            trusted: false,
            project: None,
            for_the_run: &[],
        };
        let _ = live.policy.held_tools().judged(
            &server.name,
            server.origin,
            &standing::tools(server, tools, &pins),
        );
        Ok(())
    }
}

impl crate::Core {
    /// Pins the user's server `name` as the configuration in `directory`
    /// defines it now, and none of its tools: a test's way to a server the
    /// person approved whose tools are held, such as the conformance
    /// scenario's (`cineris_testkit::conformance`). What `cineris mcp
    /// approve` would ask a person first, written with no question, and
    /// signed with `key` as the person's password signs it (the signed
    /// approvals step); the core's approvals are opened with it. Blocks.
    ///
    /// # Errors
    ///
    /// When the configuration defines no server of the user's of that
    /// name, `key` may not sign, or the user's pins cannot be written.
    #[doc(hidden)]
    #[cfg(feature = "test-hooks")]
    pub fn mcp_pin_entry(
        &self,
        directory: &std::path::Path,
        name: &str,
        key: &cineris_policy::signed::PersonKey,
    ) -> Result<(), crate::OpError> {
        let project = self.project(directory)?;
        let loaded = self.load(&project, cineris_config::ProjectTrust::Untrusted)?;
        let failed = |message: String| {
            crate::core::error(cineris_protocol::ErrorKind::Config, "mcp_pin", message)
        };
        let server = super::definitions(&loaded)
            .servers
            .into_iter()
            .find(|server| server.name == name && server.origin == cineris_mcp::Origin::User)
            .ok_or_else(|| failed(format!("no server of the user's named `{name}`")))?;
        let not_done = format!("`{name}` was not pinned");
        let stores = self.mcp_signing_stores(&project, key, &not_done)?;
        let proposal = stores.propose(super::stores::Change::PinUsers(vec![
            standing::server_definition(&server),
        ]));
        Self::mcp_commit_signed(&stores, &proposal, key, &not_done)
    }
}

/// The servers a configuration defines, the user's and a project's apart
/// by their origin ([`super::definitions`], which leaves out the entries it
/// refuses), with those handed in (`given.servers`): what a session judges.
pub(crate) fn servers(loaded: &cineris_config::Loaded, given: &Given) -> Vec<ServerDefinition> {
    let mut servers = super::definitions(loaded).servers;
    servers.extend(given.servers.iter().cloned());
    servers
}

/// Registers the tools handed in (`given.tools`) of each of `servers` that
/// stands with `pins`, as the lifecycle registers a running server's: its
/// tools behind `tool_search` and `tool_call`, each not pinned as it is held
/// in `held`. A server that does not stand registers nothing, and is said.
pub(crate) fn register_given(
    given: &Given,
    servers: &[ServerDefinition],
    registry: &cineris_tools::ToolRegistry,
    held: &held::HeldTools,
    pins: &standing::Pins<'_>,
) -> Vec<String> {
    let mut told = Vec::new();
    for server in servers {
        let tools: Vec<&GivenTool> = given
            .tools
            .iter()
            .filter(|tool| tool.server == server.name)
            .collect();
        if tools.is_empty() {
            continue;
        }
        let name = cineris_base::in_code(&server.name);
        let standing = standing::server_standing(server, pins);
        if !standing.may_start() {
            told.push(format!(
                "The MCP server `{name}` was not started: {}.",
                match standing {
                    standing::ServerStanding::TurnedOff => "its entry is turned off",
                    standing::ServerStanding::Changed => {
                        "its entry has changed since you approved it"
                    }
                    standing::ServerStanding::Untrusted => "this project is not trusted",
                    standing::ServerStanding::Unjudged => {
                        "the store that would hold its approval could not be read"
                    }
                    standing::ServerStanding::NeedsApproval
                    | standing::ServerStanding::Approved => "you have not approved it",
                }
            ));
            continue;
        }
        let definitions: Vec<ToolDefinition> =
            tools.iter().map(|tool| tool.definition.clone()).collect();
        let judged = standing::tools(server, &definitions, pins);
        // As the session's table took each: one a person approved since
        // `pins` was read is not held.
        let standings = held.judged(&server.name, server.origin, &judged);
        // Every tool is registered, a held one shown by its name alone
        // (`Hold::line`) until it is approved.
        let registered = tools
            .iter()
            .zip(standings)
            .map(|(tool, standing)| cineris_tools::DynamicTool {
                tool: Arc::clone(&tool.tool),
                hold: match standing {
                    standing::ToolStanding::Held(hold) => Some(hold),
                    standing::ToolStanding::Approved => None,
                },
            })
            .collect();
        if let Err(failure) = registry.set_source_exposed(
            &server.name,
            cineris_tools::SourceKind::Mcp,
            server.description.as_deref().unwrap_or_default(),
            registered,
            server.expose == cineris_mcp::Expose::Direct,
        ) {
            held.unregistered(&server.name);
            told.push(format!(
                "The MCP server `{name}`'s tools were not registered: {failure}."
            ));
        }
    }
    told
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use cineris_base::{FakeClock, SharedClock};
    use cineris_mcp::Origin;
    use cineris_policy::PinStore;
    use cineris_policy::test_support::Person;

    use super::*;
    use crate::mcp::stores::{Stores, user_pins};

    /// A tool a person approved in this session, listed again against a
    /// reading of the stores from before the yes, is registered as the
    /// session's table took it: not held (the second round of the review
    /// of step 30's third part).
    #[test]
    fn a_tool_approved_in_the_session_is_not_held_again_by_an_older_reading() {
        let scratch = cineris_testkit::Scratch::outside("cineris-core-unit", "mcp_given_stale");
        let clock: SharedClock = Arc::new(FakeClock::starting_at("2026-12-04T10:00:00Z").unwrap());
        let pins = PinStore::new(scratch.path().join("pins.toml"), clock);
        let server = standing::tests::server("docs", Origin::User, "docs-mcp");
        // The stores as read before the yes: the server approved, the tool
        // not yet.
        let person = Person::new();
        person.pin(&pins, &standing::server_definition(&server));
        let older = user_pins(&pins, Some(&person.verifier())).unwrap();
        let registry = Arc::new(cineris_tools::ToolRegistry::new());
        let held = held::HeldTools::new(
            &registry,
            Stores::new(
                Some(pins),
                None,
                crate::person::Opened::with(person.verifier()),
            ),
        );
        // Named as the registered tool's spec is: `tool_search`.
        let definition = standing::tests::tool("tool_search", "Find a page");
        let given = Given {
            servers: Vec::new(),
            tools: vec![GivenTool {
                server: "docs".to_owned(),
                definition: definition.clone(),
                tool: Arc::new(cineris_tools::ToolSearch::new(Arc::new(
                    cineris_tools::ToolRegistry::new(),
                ))),
            }],
            spawner: None,
            http: None,
        };
        let reading = standing::Pins {
            user: Some(&older),
            trusted: false,
            project: None,
            for_the_run: &[],
        };
        let servers = [server];
        assert!(register_given(&given, &servers, &registry, &held, &reading).is_empty());
        assert!(
            registry.held("docs/tool_search").is_some(),
            "the sanity case"
        );
        let shown = held.held("docs/tool_search").expect("held");
        let proposal = held.propose(&shown);
        let signature =
            person.sign(&cineris_policy::signed::statement_of(&proposal.view().unwrap()).unwrap());
        assert_eq!(
            held.approve(&shown, &proposal, Some(&signature)),
            held::Approval::Pinned
        );
        register_given(&given, &servers, &registry, &held, &reading);
        assert_eq!(registry.held("docs/tool_search"), None);
        assert!(held.held("docs/tool_search").is_none());
    }
}
