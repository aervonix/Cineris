//! Managing servers outside a session (step 30's seventh part;
//! `docs/architecture/13-mcp.md`, "Managing servers"): what `cineris mcp`
//! asks the core. The servers are the client's fakes, behind the
//! lifecycle tests' spawner: no process is started.

use std::sync::Arc;

use cineris_core::mcp::{Given, McpEntry, McpWhose};
use cineris_mcp::fake::FakeServer;
use cineris_protocol::methods::ComponentState;

use crate::mcp_lifecycle::{Spawned, tool, until};
use crate::{Front, World, says};

/// A project's `.mcp.json` server is listed but never started before the
/// project is trusted; the trust question proposes it, from `.mcp.json`,
/// and its yes pins it, after which a session starts it with its tool held
/// and `approve`'s second question pins the tool. A user's server is
/// started only by the hash of its entry as shown, pinned with its tools
/// on the second yes, and removed with its entry; a project's removed
/// loses its approvals and keeps its entry.
#[test]
fn servers_are_started_and_pinned_only_by_the_hashes_shown() {
    let world = World::new("mcp_manage", [says("Done.")]);
    world.put(
        ".mcp.json",
        r#"{"mcpServers": {"docs": {"command": "docs-mcp", "env": {"DOCS_TOKEN": "${DOCS_TOKEN}"}}}}"#,
    );
    let docs = FakeServer::legacy("2025-06-18").tools(vec![tool("find")]);
    let mine = FakeServer::legacy("2025-06-18")
        .tools(vec![tool("look")])
        .stderr("mine: ready\n");
    let spawned = Spawned::with(&[("docs", &[&docs]), ("mine", &[&mine])]);
    let core = {
        let spawned = Arc::clone(&spawned);
        world.core_with(move |options| {
            options.mcp = Given {
                servers: Vec::new(),
                tools: Vec::new(),
                spawner: Some(spawned),
                http: None,
            };
        })
    };
    let project = core.project(&world.workspace).unwrap();
    let find = |name: &str| {
        core.mcp_servers(&project)
            .unwrap()
            .into_iter()
            .find(|one| one.name == name)
    };

    // Untrusted: listed from `.mcp.json`, its variable by name, and never
    // started.
    let listed = find("docs").unwrap();
    assert_eq!(listed.whose, McpWhose::ProjectMcpJson);
    assert_eq!(listed.standing, "the project is not trusted");
    assert!(listed.shown.contains("`.mcp.json`"), "{}", listed.shown);
    assert!(listed.shown.contains("DOCS_TOKEN"), "{}", listed.shown);
    let entry = listed.hash.unwrap();
    let refused = world
        .run(core.mcp_probe(&project, "docs", &entry))
        .unwrap_err();
    assert!(
        refused.message.contains("not trusted"),
        "{}",
        refused.message
    );
    assert!(spawned.asked().is_empty(), "nothing started");

    // The trust question proposes it, and its yes pins the entry.
    let servers = core.project_mcp_servers(&project).unwrap();
    assert_eq!(servers.len(), 1, "{servers:?}");
    assert!(
        servers[0].detail.contains("`.mcp.json`"),
        "{}",
        servers[0].detail
    );
    core.trust_project_with(
        &project,
        &cineris_core::Approving {
            servers,
            ..Default::default()
        },
    )
    .unwrap();
    assert!(find("docs").unwrap().approved);

    // A session starts it; its tool is held until `approve` pins it.
    world.run(async {
        let front = Front::start(&world, &core).await;
        until(&front, "docs", ComponentState::Ready).await;
        front.close().await;
    });
    let probed = world.run(core.mcp_probe(&project, "docs", &entry)).unwrap();
    assert_eq!(probed.tools.len(), 1);
    assert!(!probed.tools[0].approved && !probed.approved);
    assert!(
        probed.tools[0].shown.contains("Finds things."),
        "{}",
        probed.tools[0].shown
    );
    core.approve_mcp(&project, &probed).unwrap();
    let again = world.run(core.mcp_probe(&project, "docs", &entry)).unwrap();
    assert!(again.approved, "{again:?}");
    assert_eq!(again.hash, probed.hash, "the same tools, the same hash");

    // A user's server, added: started only by its own entry's hash.
    let file = core
        .add_mcp(
            "mine",
            &McpEntry {
                command: vec!["mine-mcp".to_owned()],
                env: vec![("MINE_TOKEN".to_owned(), "MINE_TOKEN".to_owned())],
                ..McpEntry::default()
            },
        )
        .unwrap();
    assert!(file.starts_with('~'), "{file}");
    let listed = find("mine").unwrap();
    assert_eq!(
        (listed.whose, listed.standing),
        (McpWhose::User, "not approved")
    );
    let wrong = world
        .run(core.mcp_probe(&project, "mine", &entry))
        .unwrap_err();
    assert!(
        wrong.message.contains("changed since it was shown"),
        "{}",
        wrong.message
    );
    let probed = world
        .run(core.mcp_probe(&project, "mine", &listed.hash.unwrap()))
        .unwrap();
    assert!(probed.stderr.contains("mine: ready"), "{}", probed.stderr);
    let written = core.approve_mcp(&project, &probed).unwrap();
    assert_eq!(written.len(), 2, "the server and its tool: {written:?}");
    assert!(find("mine").unwrap().approved);

    // Removed: its pins and its entry go on one yes.
    let removal = core.mcp_removal(&project, "mine").unwrap();
    assert_eq!(removal.summary.len(), 3, "{:?}", removal.summary);
    core.remove_mcp(&project, &removal).unwrap();
    assert!(find("mine").is_none());

    // A project's: its approvals go, its entry stays.
    let removal = core.mcp_removal(&project, "docs").unwrap();
    assert!(
        removal.summary[0].contains("this project's approval"),
        "{:?}",
        removal.summary
    );
    core.remove_mcp(&project, &removal).unwrap();
    assert_eq!(find("docs").unwrap().standing, "not approved");
}
