//! Servers and tools handed to a core (`CoreOptions::mcp`): a test's seam,
//! judged as the lifecycle will judge a running server's, until the
//! lifecycle starts servers and lists their tools itself.

use std::sync::Arc;

use cineris_mcp::{ServerDefinition, ToolDefinition};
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
    /// Tools a running server listed, each with what runs it.
    pub tools: Vec<GivenTool>,
}

impl std::fmt::Debug for Given {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Given")
            .field("servers", &self.servers)
            .field("tools", &self.tools.len())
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
        let user = self.state_dir().and_then(|state| {
            super::stores::user_pins(&cineris_policy::PinStore::new(
                state.pins_file(),
                std::sync::Arc::clone(&self.inner.options.clock),
            ))
        });
        let pins = standing::Pins {
            user: user.as_ref(),
            trusted: false,
            project: None,
            for_the_run: &[],
        };
        live.policy.held_tools().judged(
            &server.name,
            server.origin,
            &standing::tools(server, tools, &pins),
        );
        Ok(())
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
        held.judged(&server.name, server.origin, &judged);
        // Every tool is registered, a held one shown by its name alone
        // (`Hold::line`) until it is approved.
        let registered = tools
            .iter()
            .zip(&judged)
            .map(|(tool, judged)| cineris_tools::DynamicTool {
                tool: Arc::clone(&tool.tool),
                hold: match judged.standing {
                    standing::ToolStanding::Held(hold) => Some(hold),
                    standing::ToolStanding::Approved => None,
                },
            })
            .collect();
        if let Err(failure) = registry.set_source_with_holds(
            &server.name,
            cineris_tools::SourceKind::Mcp,
            server.description.as_deref().unwrap_or_default(),
            registered,
        ) {
            held.unregistered(&server.name);
            told.push(format!(
                "The MCP server `{name}`'s tools were not registered: {failure}."
            ));
        }
    }
    told
}
