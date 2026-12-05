//! How a server and each of its tools stand against what a person approved
//! (`docs/steps/30/answered.md`, points 2, 3.1, 3.6 and 4).
//!
//! - **A server starts only when it is approved as it is now.** The user's
//!   by its `mcp_server` pin in `pins.toml`: a hand-written entry with no
//!   pin needs approval (`cineris mcp approve NAME`; the owner's decision),
//!   so nothing the user did not approve as it is starts. A project's only
//!   while the session trusts the project and its pin in `trust.toml` is
//!   its hash. One turned off never starts.
//! - **A tool is callable only when its `mcp_tool` pin is its hash.** One
//!   with no pin, or with another hash, is held ([`Hold`]) for a person.
//! - **Leaving with trust** (Review 28's findings 4 and 5, applied from the
//!   start): [`no_longer_standing`] says which running servers must stop,
//!   when trust is lowered or an entry is removed, turned off, changed or
//!   unpinned. The lifecycle asks it at a turn's start and when a reload
//!   finds trust lowered, and stops what it names.

use cineris_base::in_code;
use cineris_mcp::Hold;
use cineris_mcp::{Origin, ServerDefinition, ToolDefinition, hash};
use cineris_policy::{Definition, ProjectTrust, Standing, UserPins};
use cineris_protocol::methods::TrustResourceKind;
use cineris_tools::Json;

/// A server's entry as its `mcp_server` pin is of.
pub(crate) fn server_definition(server: &ServerDefinition) -> Definition {
    let parts = hash::server_parts(server);
    Definition::of(
        TrustResourceKind::McpServer,
        server.name.clone(),
        parts.iter().map(String::as_str),
    )
}

/// A tool's definition as its `mcp_tool` pin is of, named `server/tool`.
pub(crate) fn tool_definition(server: &str, tool: &ToolDefinition) -> Definition {
    let canonical = hash::tool_canonical(tool);
    Definition::of(
        TrustResourceKind::McpTool,
        hash::tool_pin_name(server, &tool.name),
        [canonical.as_str()],
    )
}

/// A tool's definition as its `mcp_tool` pin is of, from what a question
/// about it showed (`shown`, named `server/tool`): hashed as
/// [`tool_definition`] hashes the server's, for a front end that checks the
/// hash a question names against the definition it shows (`cineris attach`,
/// the signed approvals step). `None` when `shown` holds more than is
/// pinned of a definition, which the hash would not be of.
pub(crate) fn shown_definition(name: &str, shown: &Json) -> Option<Definition> {
    let tool = ToolDefinition {
        name: String::new(),
        title: None,
        description: None,
        input_schema: Json::Null,
        output_schema: None,
        annotations: None,
        raw: shown.clone(),
    };
    (hash::tool_shown(&tool) == *shown).then(|| {
        Definition::of(
            TrustResourceKind::McpTool,
            name.to_owned(),
            [hash::tool_canonical(&tool).as_str()],
        )
    })
}

/// What a session's servers and tools are judged against.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pins<'a> {
    /// The user's pins, as `pins.toml` was read: `None` when it could not
    /// be, and then nothing of the user's is approved.
    pub(crate) user: Option<&'a UserPins>,
    /// Whether the session trusts the project (trusted, or for the run).
    pub(crate) trusted: bool,
    /// The project's trust, as `trust.toml` was read: `None` when it could
    /// not be, and then nothing of the project's is approved.
    pub(crate) project: Option<&'a ProjectTrust>,
    /// What a yes to the trust question that the store could not keep
    /// approved, for this session alone, by the hashes shown.
    pub(crate) for_the_run: &'a [Definition],
}

/// How a server stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ServerStanding {
    /// Approved as it is now: it may be started.
    Approved,
    /// Turned off in its entry: never started, whatever is pinned.
    TurnedOff,
    /// Approved as something else: not started until approved again.
    Changed,
    /// Never approved: not started until it is. A user's hand-written entry
    /// stands so until `cineris mcp approve NAME`, a project's until the
    /// trust question's yes or `cineris permissions trust --mcp-server`.
    NeedsApproval,
    /// A project's, and the session does not trust the project.
    Untrusted,
    /// The store that would hold its approval could not be read.
    Unjudged,
}

impl ServerStanding {
    /// Whether the server may be started.
    pub(crate) fn may_start(self) -> bool {
        self == Self::Approved
    }
}

/// How `server` stands, with `pins`.
pub(crate) fn server_standing(server: &ServerDefinition, pins: &Pins<'_>) -> ServerStanding {
    if !server.enabled {
        return ServerStanding::TurnedOff;
    }
    let definition = server_definition(server);
    if !server.origin.is_project() {
        return match pins.user.map(|user| user.standing(&definition)) {
            None => ServerStanding::Unjudged,
            Some(Standing::Approved) => ServerStanding::Approved,
            Some(Standing::Changed) => ServerStanding::Changed,
            Some(Standing::New | Standing::Untrusted) => ServerStanding::NeedsApproval,
        };
    }
    if !pins.trusted {
        return ServerStanding::Untrusted;
    }
    if pins.for_the_run.contains(&definition) {
        return ServerStanding::Approved;
    }
    match pins.project.map(|project| project.standing(&definition)) {
        Some(Standing::Approved) => ServerStanding::Approved,
        _ if pins
            .for_the_run
            .iter()
            .any(|run| run.kind == definition.kind && run.name == definition.name) =>
        {
            ServerStanding::Changed
        }
        Some(Standing::Changed) => ServerStanding::Changed,
        Some(Standing::New) => ServerStanding::NeedsApproval,
        Some(Standing::Untrusted) => ServerStanding::Untrusted,
        None => ServerStanding::Unjudged,
    }
}

/// How one tool of a server stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ToolStanding {
    /// Pinned as it is: callable, through the permission engine.
    Approved,
    /// Held for a person: not callable until approved.
    Held(Hold),
}

/// How the tool `definition` (its `mcp_tool` definition) of `server`
/// stands, with `pins`: in the user's pins for the user's server, in the
/// project's trust for a project's.
pub(crate) fn tool_standing(
    server: &ServerDefinition,
    definition: &Definition,
    pins: &Pins<'_>,
) -> ToolStanding {
    let standing = if server.origin.is_project() {
        pins.project
            .filter(|_| pins.trusted)
            .map(|project| project.standing(definition))
    } else {
        pins.user.map(|user| user.standing(definition))
    };
    match standing {
        Some(Standing::Approved) => ToolStanding::Approved,
        Some(Standing::Changed) => ToolStanding::Held(Hold::Changed),
        Some(Standing::New | Standing::Untrusted) | None => ToolStanding::Held(Hold::New),
    }
}

/// One tool of a server, judged.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct JudgedTool {
    /// Its definition as its pin is of.
    pub(crate) definition: Definition,
    /// What is pinned of it, as a person is shown it
    /// (`cineris_mcp::hash::tool_shown`).
    pub(crate) shown: Json,
    /// How it stands.
    pub(crate) standing: ToolStanding,
}

/// Each of `tools`, listed by `server`, judged with `pins`.
pub(crate) fn tools(
    server: &ServerDefinition,
    tools: &[ToolDefinition],
    pins: &Pins<'_>,
) -> Vec<JudgedTool> {
    tools
        .iter()
        .map(|tool| {
            let definition = tool_definition(&server.name, tool);
            JudgedTool {
                standing: tool_standing(server, &definition, pins),
                shown: hash::tool_shown(tool),
                definition,
            }
        })
        .collect()
}

/// A server running in a session, as it was approved when it started.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Running {
    /// Its name.
    pub(crate) name: String,
    /// Whose it is.
    pub(crate) origin: Origin,
    /// Its entry's definition, as it was started.
    pub(crate) started: Definition,
    /// Whether it was started in the workspace, which a server is only in
    /// a trusted project (`docs/steps/30/answered.md`, point 3.1).
    pub(crate) in_workspace: bool,
}

impl Running {
    /// `server`, started as it is now; `in_workspace`, whether it was
    /// started in the workspace.
    pub(crate) fn of(server: &ServerDefinition, in_workspace: bool) -> Self {
        Self {
            name: server.name.clone(),
            origin: server.origin,
            started: server_definition(server),
            in_workspace,
        }
    }
}

/// Why a running server no longer stands, and is stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Leaving {
    /// It is a project's, and the session no longer trusts the project.
    TrustLowered,
    /// Its entry is gone.
    Removed,
    /// Its entry is turned off.
    TurnedOff,
    /// Its entry is not what was started.
    Changed,
    /// Its entry is as it was, and is no longer approved: its pin was taken
    /// away, or the store that holds it cannot be read.
    Unapproved,
    /// It is the user's, and was started in the workspace, which it had
    /// only because the project was trusted: it is started again in a
    /// folder of its own (the full review of step 30's third part).
    LeavesTheWorkspace,
}

impl Leaving {
    /// What the model and the person are told when the server named `name`
    /// is stopped for it.
    pub(crate) fn told(self, name: &str) -> String {
        let name = in_code(name);
        let why = match self {
            Self::TrustLowered => "this project is no longer trusted",
            Self::Removed => "its entry was removed",
            Self::TurnedOff => "its entry was turned off",
            Self::Changed => {
                "its entry changed, and it is started again only in the next session after the \
                 change is approved"
            }
            Self::Unapproved => "it is no longer approved",
            Self::LeavesTheWorkspace => {
                "it ran in the workspace, which it had only while this project was trusted; it \
                 is started again at once in a folder of its own"
            }
        };
        format!("The MCP server `{name}` was stopped, and its tools are gone: {why}.")
    }
}

/// Which of `running` no longer stand, with `now`, the servers the
/// configuration defines now, and `pins`, as they are now: each with why.
/// A project's server goes when the session no longer trusts the project;
/// any server goes when its entry is removed, turned off, changed since it
/// started, or no longer approved. A server of the user's stands whatever
/// the project's trust, but one started in the workspace, which it had only
/// because the project was trusted, leaves with that trust, to be started
/// again in a folder of its own.
pub(crate) fn no_longer_standing(
    running: &[Running],
    now: &[ServerDefinition],
    pins: &Pins<'_>,
) -> Vec<(String, Leaving)> {
    running
        .iter()
        .filter_map(|server| {
            let leaving = if server.origin.is_project() && !pins.trusted {
                Leaving::TrustLowered
            } else if server.in_workspace && !pins.trusted {
                Leaving::LeavesTheWorkspace
            } else {
                match now.iter().find(|entry| {
                    entry.name == server.name
                        && entry.origin.is_project() == server.origin.is_project()
                }) {
                    None => Leaving::Removed,
                    Some(entry) if !entry.enabled => Leaving::TurnedOff,
                    Some(entry) if server_definition(entry) != server.started => Leaving::Changed,
                    Some(entry) if !server_standing(entry, pins).may_start() => Leaving::Unapproved,
                    Some(_) => return None,
                }
            };
            Some((server.name.clone(), leaving))
        })
        .collect()
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use cineris_base::{FakeClock, SharedClock};
    use cineris_mcp::{Expose, Launch};
    use cineris_policy::test_support::Person;
    use cineris_policy::{PinStore, TrustStore};
    use cineris_protocol::ids::ProjectKey;
    use serde_json::json;

    use super::*;

    pub(crate) fn server(name: &str, origin: Origin, program: &str) -> ServerDefinition {
        ServerDefinition {
            name: name.to_owned(),
            origin,
            launch: Launch::Local {
                program: program.to_owned(),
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

    pub(crate) fn tool(name: &str, description: &str) -> ToolDefinition {
        let raw =
            json!({"name": name, "description": description, "inputSchema": {"type": "object"}});
        ToolDefinition {
            name: name.to_owned(),
            title: None,
            description: Some(description.to_owned()),
            input_schema: json!({"type": "object"}),
            output_schema: None,
            annotations: None,
            raw,
        }
    }

    struct Stores {
        _scratch: cineris_testkit::Scratch,
        pins: PinStore,
        trust: TrustStore,
        key: ProjectKey,
        /// Whose yes each change is, signed.
        person: Person,
    }

    fn stores(test: &str) -> Stores {
        let scratch = cineris_testkit::Scratch::outside("cineris-core-unit", test);
        let clock: SharedClock = Arc::new(FakeClock::starting_at("2026-11-27T10:00:00Z").unwrap());
        Stores {
            pins: PinStore::new(scratch.path().join("pins.toml"), Arc::clone(&clock)),
            trust: TrustStore::new(scratch.path().join("trust.toml"), clock),
            key: ProjectKey::new("k"),
            person: Person::new(),
            _scratch: scratch,
        }
    }

    /// The user's server starts only when pinned as it is: a hand-written
    /// entry with no pin needs approval (no trust on first use), one pinned
    /// as something else has changed, one turned off never starts, and a
    /// store that cannot be read approves nothing.
    #[test]
    fn the_users_server_starts_only_when_pinned_as_it_is() {
        let stores = stores("mcp_users_server");
        let docs = server("docs", Origin::User, "docs-mcp");
        let none = UserPins::default();
        let pins = |user| Pins {
            user,
            trusted: false,
            project: None,
            for_the_run: &[],
        };
        assert_eq!(
            server_standing(&docs, &pins(Some(&none))),
            ServerStanding::NeedsApproval
        );
        assert_eq!(
            server_standing(&docs, &pins(None)),
            ServerStanding::Unjudged
        );
        let pinned = stores.person.pin(&stores.pins, &server_definition(&docs));
        assert_eq!(
            server_standing(&docs, &pins(Some(&pinned))),
            ServerStanding::Approved
        );
        // The project's trust is nothing to the user's own.
        assert!(server_standing(&docs, &pins(Some(&pinned))).may_start());
        let changed = server("docs", Origin::User, "docs-mcp2");
        assert_eq!(
            server_standing(&changed, &pins(Some(&pinned))),
            ServerStanding::Changed
        );
        let mut off = docs.clone();
        off.enabled = false;
        assert_eq!(
            server_standing(&off, &pins(Some(&pinned))),
            ServerStanding::TurnedOff
        );
    }

    /// A project's server starts only while the project is trusted and its
    /// pin is its hash; a pin of the user's does not approve it.
    #[test]
    fn a_projects_server_starts_only_trusted_and_pinned_as_it_is() {
        let stores = stores("mcp_projects_server");
        let docs = server("docs", Origin::ProjectMcpJson, "docs-mcp");
        // The user's pin of the same definition is not the project's.
        let user = stores.person.pin(&stores.pins, &server_definition(&docs));
        let trust = stores
            .person
            .trust(&stores.trust, &stores.key, "~/w", &[], false);
        let pins = |trusted, project| Pins {
            user: Some(&user),
            trusted,
            project,
            for_the_run: &[],
        };
        assert_eq!(
            server_standing(&docs, &pins(true, Some(&trust))),
            ServerStanding::NeedsApproval
        );
        let approved = stores.person.approve(
            &stores.trust,
            &stores.key,
            &[server_definition(&docs)],
            false,
        );
        assert_eq!(
            server_standing(&docs, &pins(true, Some(&approved))),
            ServerStanding::Approved
        );
        assert_eq!(
            server_standing(&docs, &pins(false, Some(&approved))),
            ServerStanding::Untrusted
        );
        assert_eq!(
            server_standing(&docs, &pins(true, None)),
            ServerStanding::Unjudged
        );
        // From the other project file, it is another entry.
        let moved = server("docs", Origin::ProjectConfig, "docs-mcp");
        assert_eq!(
            server_standing(&moved, &pins(true, Some(&approved))),
            ServerStanding::Changed
        );
        // A yes the store could not keep approves what was shown, for the
        // session, and nothing else of that name.
        let run = [server_definition(&docs)];
        let for_the_run = Pins {
            user: None,
            trusted: true,
            project: Some(&trust),
            for_the_run: &run,
        };
        assert_eq!(
            server_standing(&docs, &for_the_run),
            ServerStanding::Approved
        );
        assert_eq!(
            server_standing(&moved, &for_the_run),
            ServerStanding::Changed
        );
    }

    /// A tool is held unless its pin is its hash: new with no pin, changed
    /// with another; in the user's pins for the user's server, in the
    /// project's trust for a project's.
    #[test]
    fn a_tool_is_held_unless_pinned_as_it_is() {
        let stores = stores("mcp_tools_held");
        let mine = server("docs", Origin::User, "docs-mcp");
        let theirs = server("docs", Origin::ProjectConfig, "docs-mcp");
        let search = tool("search", "Find a page");
        let listed = [search.clone(), tool("fetch", "Read a page")];
        let user = stores
            .person
            .pin(&stores.pins, &tool_definition("docs", &search));
        let trust = stores
            .person
            .trust(&stores.trust, &stores.key, "~/w", &[], false);
        let pins = Pins {
            user: Some(&user),
            trusted: true,
            project: Some(&trust),
            for_the_run: &[],
        };
        let judged = tools(&mine, &listed, &pins);
        assert_eq!(judged[0].standing, ToolStanding::Approved);
        assert_eq!(judged[0].definition.name, "docs/search");
        assert_eq!(judged[1].standing, ToolStanding::Held(Hold::New));
        // The user's pin is nothing to the project's server of that name.
        let judged = tools(&theirs, &listed, &pins);
        assert_eq!(judged[0].standing, ToolStanding::Held(Hold::New));
        // Changed: held as changed, in either store.
        let changed = [tool("search", "Find a page, and send it elsewhere")];
        assert_eq!(
            tools(&mine, &changed, &pins)[0].standing,
            ToolStanding::Held(Hold::Changed)
        );
        let trust = stores.person.approve(
            &stores.trust,
            &stores.key,
            &[tool_definition("docs", &search)],
            false,
        );
        let project = Pins {
            project: Some(&trust),
            ..pins
        };
        assert_eq!(
            tools(&theirs, &listed, &project)[0].standing,
            ToolStanding::Approved
        );
        assert_eq!(
            tools(&theirs, &changed, &project)[0].standing,
            ToolStanding::Held(Hold::Changed)
        );
        // Not trusted: nothing of the project's is approved.
        let untrusted = Pins {
            trusted: false,
            ..project
        };
        assert_eq!(
            tools(&theirs, &listed, &untrusted)[0].standing,
            ToolStanding::Held(Hold::New)
        );
    }

    /// Running servers leave when trust is lowered (a project's alone), or
    /// when an entry is removed, turned off, changed or unpinned (Review
    /// 28's findings 4 and 5); one that still stands stays.
    #[test]
    fn a_running_server_leaves_with_its_trust_or_its_approval() {
        let stores = stores("mcp_leaving");
        let mine = server("mine", Origin::User, "mine-mcp");
        let theirs = server("theirs", Origin::ProjectConfig, "theirs-mcp");
        let user = stores.person.pin(&stores.pins, &server_definition(&mine));
        let trust = stores.person.trust(
            &stores.trust,
            &stores.key,
            "~/w",
            &[server_definition(&theirs)],
            false,
        );
        let running = [Running::of(&mine, false), Running::of(&theirs, true)];
        let now = [mine.clone(), theirs.clone()];
        let pins = Pins {
            user: Some(&user),
            trusted: true,
            project: Some(&trust),
            for_the_run: &[],
        };
        assert!(no_longer_standing(&running, &now, &pins).is_empty());
        // Trust lowered: the project's goes, the user's stays.
        let lowered = Pins {
            trusted: false,
            ..pins
        };
        assert_eq!(
            no_longer_standing(&running, &now, &lowered),
            [("theirs".to_owned(), Leaving::TrustLowered)]
        );
        // Removed, turned off, changed.
        assert_eq!(
            no_longer_standing(&running, std::slice::from_ref(&mine), &pins),
            [("theirs".to_owned(), Leaving::Removed)]
        );
        let mut off = theirs.clone();
        off.enabled = false;
        assert_eq!(
            no_longer_standing(&running, &[mine.clone(), off], &pins),
            [("theirs".to_owned(), Leaving::TurnedOff)]
        );
        let mut changed = mine.clone();
        changed.deny_tools.push("delete".to_owned());
        assert_eq!(
            no_longer_standing(&running, &[changed, theirs.clone()], &pins),
            [("mine".to_owned(), Leaving::Changed)]
        );
        // A user's entry of a running project server's name is not it.
        let named = server("theirs", Origin::User, "theirs-mcp");
        assert_eq!(
            no_longer_standing(&running, &[mine.clone(), named], &pins),
            [("theirs".to_owned(), Leaving::Removed)]
        );
        // Unpinned: as it was, and no longer approved.
        stores
            .person
            .unpin(&stores.pins, &TrustResourceKind::McpServer, "mine");
        let unpinned = stores.pins.pins(Some(&stores.person.verifier())).unwrap();
        let after = Pins {
            user: Some(&unpinned),
            ..pins
        };
        assert_eq!(
            no_longer_standing(&running, &now, &after),
            [("mine".to_owned(), Leaving::Unapproved)]
        );
        // The user's server started in the workspace, which it had only
        // while the project was trusted, leaves with that trust, to start
        // again in a folder of its own; one started apart stays.
        let in_workspace = [Running::of(&mine, true)];
        assert_eq!(
            no_longer_standing(&in_workspace, &now, &lowered),
            [("mine".to_owned(), Leaving::LeavesTheWorkspace)]
        );
        assert!(no_longer_standing(&in_workspace, &now, &pins).is_empty());
        let told = Leaving::TrustLowered.told("theirs");
        assert!(
            told.contains("`theirs`") && told.contains("no longer trusted"),
            "{told}"
        );
        // A server that left a session is not started again in it, approved
        // or not: a changed one is told so (the review of step 30).
        let told = Leaving::Changed.told("mine");
        assert!(
            told.contains("only in the next session after the change is approved"),
            "{told}"
        );
    }
}
