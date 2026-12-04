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
/// started only by the hash of its entry as shown, never by `inspect`
/// before it is approved, pinned with its tools on the second yes, and
/// removed with its entry, another's pins kept; an entry its sessions
/// would refuse is not added. A project's removed loses its approvals and
/// keeps its entry.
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
    let other = FakeServer::legacy("2025-06-18").tools(vec![tool("seek")]);
    let spawned = Spawned::with(&[("docs", &[&docs]), ("mine", &[&mine]), ("other", &[&other])]);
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
        &core.trust_reading(&project).unwrap(),
        &cineris_core::Approving {
            servers,
            ..Default::default()
        },
        crate::person_key(),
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
    core.approve_mcp(&project, &probed, crate::person_key())
        .unwrap();
    let again = world.run(core.mcp_probe(&project, "docs", &entry)).unwrap();
    assert!(again.approved, "{again:?}");
    assert_eq!(again.hash, probed.hash, "the same tools, the same hash");

    // A user's server, added: started only by its own entry's hash.
    let file = core
        .add_mcp(
            &project,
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
    // `inspect` starts only a server approved as it is.
    let before = spawned.asked().len();
    let refused = world
        .run(core.mcp_inspect(&project, "mine", &listed.hash.unwrap()))
        .unwrap_err();
    assert!(
        refused.message.contains("is not approved"),
        "{}",
        refused.message
    );
    assert_eq!(spawned.asked().len(), before, "nothing started");
    let probed = world
        .run(core.mcp_probe(&project, "mine", &listed.hash.unwrap()))
        .unwrap();
    assert!(probed.stderr.contains("mine: ready"), "{}", probed.stderr);
    let written = core
        .approve_mcp(&project, &probed, crate::person_key())
        .unwrap();
    assert_eq!(written.len(), 2, "the server and its tool: {written:?}");
    assert!(find("mine").unwrap().approved);

    let inspected = world
        .run(core.mcp_inspect(&project, "mine", &listed.hash.unwrap()))
        .unwrap();
    assert!(inspected.approved, "{inspected:?}");

    // An entry a session would refuse is not written: a provider's key
    // given to a server.
    let refused = core
        .add_mcp(
            &project,
            "keyed",
            &McpEntry {
                command: vec!["keyed-mcp".to_owned()],
                env: vec![("K".to_owned(), "ANTHROPIC_API_KEY".to_owned())],
                ..McpEntry::default()
            },
        )
        .unwrap_err();
    assert!(
        refused.message.contains("nothing was written"),
        "{}",
        refused.message
    );
    assert!(find("keyed").is_none());

    // Another of the user's, approved with its tool.
    core.add_mcp(
        &project,
        "other",
        &McpEntry {
            command: vec!["other-mcp".to_owned()],
            ..McpEntry::default()
        },
    )
    .unwrap();
    let probed = world
        .run(core.mcp_probe(&project, "other", &find("other").unwrap().hash.unwrap()))
        .unwrap();
    core.approve_mcp(&project, &probed, crate::person_key())
        .unwrap();

    // Removed: its pins and its entry go on one yes; the other's pins
    // stay.
    let removal = core.mcp_removal(&project, "mine").unwrap();
    assert_eq!(removal.summary.len(), 3, "{:?}", removal.summary);
    // Not without the person's key: what approved it is signed.
    let refused = core.remove_mcp(&project, &removal, None).unwrap_err();
    assert_eq!(refused.code, "key_needed", "{refused:?}");
    assert!(find("mine").is_some());
    core.remove_mcp(&project, &removal, Some(crate::person_key()))
        .unwrap();
    assert!(find("mine").is_none());
    let kept = world
        .run(core.mcp_probe(&project, "other", &find("other").unwrap().hash.unwrap()))
        .unwrap();
    assert!(
        kept.approved,
        "its server and its tool still pinned: {kept:?}"
    );

    // A project's: its approvals go, its entry stays.
    let removal = core.mcp_removal(&project, "docs").unwrap();
    assert!(
        removal.summary[0].contains("this project's approval"),
        "{:?}",
        removal.summary
    );
    core.remove_mcp(&project, &removal, Some(crate::person_key()))
        .unwrap();
    assert_eq!(find("docs").unwrap().standing, "not approved");
}

/// The import's hash is of what its yes writes, whole: two files that show
/// the same command line, one giving the server a variable and one another,
/// have hashes of their own (the full review of part 7, L1: the hash was of
/// the command line shown alone).
#[test]
fn the_imports_hash_is_of_what_it_writes() {
    let world = World::new("mcp_import_hash", []);
    let core = world.core();
    let project = core.project(&world.workspace).unwrap();
    let cursor = world.home.join(".cursor");
    std::fs::create_dir_all(&cursor).unwrap();
    let hash_of = |variable: &str| {
        std::fs::write(
            cursor.join("mcp.json"),
            format!(
                r#"{{"mcpServers": {{"tracker": {{"command": "tracker-mcp", "env": {{"{variable}": "${{{variable}}}"}}}}}}}}"#
            ),
        )
        .unwrap();
        let import = core.mcp_import(&project, &[]).unwrap();
        assert_eq!(import.added().count(), 1, "{:?}", import.found);
        import.hash
    };
    assert_ne!(hash_of("TRACKER_A"), hash_of("TRACKER_B"));

    // One name in two files is offered once, from the first, so the yes
    // is never half done (the second round of the review).
    std::fs::write(
        world.home.join(".claude.json"),
        r#"{"mcpServers": {"tracker": {"command": "other-tracker"}}}"#,
    )
    .unwrap();
    let import = core.mcp_import(&project, &[]).unwrap();
    let trackers: Vec<_> = import
        .found
        .iter()
        .filter(|one| one.server.name == "tracker")
        .collect();
    assert_eq!(trackers.len(), 2, "{:?}", import.found);
    assert_eq!(import.added().count(), 1, "{:?}", import.found);
    assert_eq!(trackers[0].offered, None);
    assert_eq!(trackers[1].offered.as_ref(), Some(&trackers[0].from));
}

/// What newly stands starts at the next turn's look, as at the open: a
/// user's server not approved as the session opened, approved beside it
/// through the stores as `cineris mcp approve` writes them, goes from
/// `needs_approval` to `ready` with its tool registered; a project's server
/// of a trusted project, not approved as the session opened, does the same
/// once its entry is pinned with the project's trust mid-session (the
/// maintainers' gap, in step 30's seventh part).
#[test]
fn what_newly_stands_starts_at_the_next_look() {
    let world = World::new("mcp_newly_standing", [says("One."), says("Two.")]);
    world.put(
        ".mcp.json",
        r#"{"mcpServers": {"docs": {"command": "docs-mcp"}}}"#,
    );
    let docs = FakeServer::legacy("2025-06-18").tools(vec![tool("find")]);
    let mine = FakeServer::legacy("2025-06-18").tools(vec![tool("look")]);
    let spawned = Spawned::with(&[("docs", &[&docs]), ("mine", &[&mine]), ("probe", &[&mine])]);
    // A user's extension whose name a server of the user's has.
    crate::extension_folders::write_extension(
        &crate::extension_folders::users(&world),
        "",
        "one of mine",
    );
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
    core.add_mcp(
        &project,
        "mine",
        &McpEntry {
            command: vec!["mine-mcp".to_owned()],
            ..McpEntry::default()
        },
    )
    .unwrap();
    core.add_mcp(
        &project,
        "probe",
        &McpEntry {
            command: vec!["probe-mcp".to_owned()],
            ..McpEntry::default()
        },
    )
    .unwrap();
    // Trusted, with nothing of its servers pinned.
    core.trust_project_with(
        &project,
        &core.trust_reading(&project).unwrap(),
        &cineris_core::Approving::default(),
        crate::person_key(),
    )
    .unwrap();
    let hash_of = |name: &str| {
        core.mcp_servers(&project)
            .unwrap()
            .into_iter()
            .find(|one| one.name == name)
            .unwrap()
            .hash
            .unwrap()
    };
    world.run(async {
        let front = Front::start(&world, &core).await;
        until(&front, "mine", ComponentState::NeedsApproval).await;
        until(&front, "docs", ComponentState::NeedsApproval).await;
        // Approved beside the session: the probe's start, then the pins.
        let probed = core
            .mcp_probe(&project, "mine", &hash_of("mine"))
            .await
            .unwrap();
        core.approve_mcp(&project, &probed, crate::person_key())
            .unwrap();
        // One newly standing whose name the user's extension has is kept
        // out at the look, as at the open.
        let probed = core
            .mcp_probe(&project, "probe", &hash_of("probe"))
            .await
            .unwrap();
        core.approve_mcp(&project, &probed, crate::person_key())
            .unwrap();
        front.turn("one").await;
        let ready = until(&front, "mine", ComponentState::Ready).await;
        assert_eq!(ready.tools, 1, "{ready:?}");
        let out = until(&front, "probe", ComponentState::Disabled).await;
        assert!(
            out.error
                .as_deref()
                .is_some_and(|why| why.contains("extension of the same name")),
            "{out:?}"
        );
        // The project's, pinned with its trust mid-session.
        let probed = core
            .mcp_probe(&project, "docs", &hash_of("docs"))
            .await
            .unwrap();
        core.approve_mcp(&project, &probed, crate::person_key())
            .unwrap();
        front.turn("two").await;
        let ready = until(&front, "docs", ComponentState::Ready).await;
        assert_eq!(ready.tools, 1, "{ready:?}");
        front.close().await;
    });
}

/// Before the person's password a core checks nothing of the stores (the
/// signed approvals step). Only the person's key pins: another's is refused
/// and pins nothing, nor opens the approvals. A core opened with the
/// approvals locked lists a server
/// the person approved, and a project's server they trusted with the
/// project, as named and not checked, never approved, and one whose entry
/// changed since as not named; it starts no project's server, and says the
/// project's trust is not checked here. Its session starts none of them;
/// once the person opens the approvals mid-session, the next turn's look
/// starts the one approved as it stands (the key is read afresh at each
/// look).
#[test]
fn before_the_password_nothing_is_checked_and_opening_the_approvals_starts_what_they_name() {
    let world = World::new("mcp_locked_session", [says("One.")]);
    world.put(
        ".mcp.json",
        r#"{"mcpServers": {"docs": {"command": "docs-mcp"}}}"#,
    );
    let docs = FakeServer::legacy("2025-06-18").tools(vec![tool("find")]);
    let mine = FakeServer::legacy("2025-06-18").tools(vec![tool("look")]);
    let spawned = Spawned::with(&[("docs", &[&docs]), ("mine", &[&mine]), ("other", &[&mine])]);
    let given = |spawned: &Arc<Spawned>| {
        let spawned: Arc<Spawned> = Arc::clone(spawned);
        Given {
            servers: Vec::new(),
            tools: Vec::new(),
            spawner: Some(spawned),
            http: None,
        }
    };
    let signing = {
        let given = given(&spawned);
        world.core_with(move |options| options.mcp = given)
    };
    let project = signing.project(&world.workspace).unwrap();
    let listed = |core: &cineris_core::Core, name: &str| {
        core.mcp_servers(&project)
            .unwrap()
            .into_iter()
            .find(|one| one.name == name)
            .unwrap()
    };
    for name in ["mine", "other"] {
        signing
            .add_mcp(
                &project,
                name,
                &McpEntry {
                    command: vec![format!("{name}-mcp")],
                    ..McpEntry::default()
                },
            )
            .unwrap();
    }
    let probed = |name: &str| {
        let hash = listed(&signing, name).hash.unwrap();
        world.run(signing.mcp_probe(&project, name, &hash)).unwrap()
    };

    let mine_probed = probed("mine");
    signing
        .approve_mcp(&project, &mine_probed, crate::person_key())
        .unwrap();
    signing
        .approve_mcp(&project, &probed("other"), crate::person_key())
        .unwrap();
    signing
        .trust_project_with(
            &project,
            &signing.trust_reading(&project).unwrap(),
            &cineris_core::Approving {
                servers: signing.project_mcp_servers(&project).unwrap(),
                ..Default::default()
            },
            crate::person_key(),
        )
        .unwrap();
    assert!(listed(&signing, "docs").approved);
    // `other`'s entry changed since the person pinned it.
    let config = world.dirs().user_config.unwrap();
    let text = std::fs::read_to_string(&config).unwrap();
    let changed = text.replace("other-mcp", "other-mcp-2");
    assert_ne!(changed, text);
    std::fs::write(&config, changed).unwrap();

    // Locked: another's key pins nothing, and opens nothing.
    let core = {
        let given = given(&spawned);
        world.closed_core_with(move |options| options.mcp = given)
    };
    let refused = core
        .approve_mcp(&project, &mine_probed, crate::model_key().key())
        .unwrap_err();
    assert!(refused.message.contains("was not approved"), "{refused:?}");
    // Named and not checked, never approved.
    let named = cineris_core::mcp::NAMED_NOT_CHECKED;
    for name in ["mine", "docs"] {
        let one = listed(&core, name);
        assert_eq!((one.standing, one.approved), (named, false), "{one:?}");
    }
    let other = listed(&core, "other");
    assert!(other.standing != named && !other.approved, "{other:?}");
    let hash = listed(&core, "docs").hash.unwrap();
    let not_started = world
        .run(core.mcp_probe(&project, "docs", &hash))
        .unwrap_err();
    assert!(
        not_started.message.contains("trust is not checked here"),
        "{not_started:?}"
    );
    // The project's server at another hash than its trust names.
    world.put(
        ".mcp.json",
        r#"{"mcpServers": {"docs": {"command": "docs-mcp", "args": ["--more"]}}}"#,
    );
    assert_eq!(
        listed(&core, "docs").standing,
        cineris_core::mcp::PROJECT_NOT_CHECKED
    );

    world.run(async {
        let front = Front::start(&world, &core).await;
        until(&front, "mine", ComponentState::NeedsApproval).await;
        core.open_approvals(crate::person_key()).unwrap();
        front.turn("one").await;
        let ready = until(&front, "mine", ComponentState::Ready).await;
        assert_eq!(ready.tools, 1, "{ready:?}");
        front.close().await;
    });
}
