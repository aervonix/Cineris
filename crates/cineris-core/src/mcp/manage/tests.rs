//! What a server is started with, outside a session.

/// An untrusted project's held-back settings never reach the load a server
/// is started and judged confined by: its `sandbox.write` is in the listed
/// load alone. A trusted project's is in both, as its sessions run with it
/// (the full review of part 7, M1: the user's server was started by the
/// listed load, an untrusted project's widening applied).
#[test]
fn an_untrusted_projects_held_back_settings_never_start_a_server() {
    let scratch = cineris_testkit::Scratch::outside("cineris-core-unit", "mcp_loads");
    let work = scratch.join("work");
    std::fs::create_dir_all(work.join(".cineris")).unwrap();
    std::fs::write(
        work.join(".cineris/config.toml"),
        "[sandbox]\nwrite = [\"../elsewhere\"]\n",
    )
    .unwrap();
    let env = cineris_config::Env::empty(cineris_config::Platform::CURRENT).with(
        if cfg!(windows) { "USERPROFILE" } else { "HOME" },
        scratch.join("home").to_str().unwrap(),
    );
    let mut dirs = cineris_config::Dirs::from_env(&env);
    dirs.config = Some(scratch.join("config"));
    dirs.managed_config = Some(scratch.join("managed.toml"));
    for trusted in [false, true] {
        let mut options = crate::CoreOptions::new(
            env.clone(),
            std::sync::Arc::new(cineris_testkit::timer::FakeTimer::manual(
                &cineris_base::FakeClock::starting_at("2026-12-04T10:00:00Z").unwrap(),
            )),
        );
        options.dirs = Some(dirs.clone());
        options.trust_project = trusted;
        let core = crate::Core::start(options).unwrap();
        let project = core.project(&work).unwrap();
        let loads = core.mcp_loaded(&project).unwrap();
        let widened = |loaded: &cineris_config::Loaded| {
            loaded
                .settings
                .sandbox
                .write
                .iter()
                .any(|entry| entry == "../elsewhere")
        };
        assert_eq!(loads.trusted, trusted);
        assert!(widened(&loads.listed), "listed as the files have it");
        assert_eq!(widened(loads.run()), trusted, "trusted: {trusted}");
    }
}

/// Starts every server as the one fake.
struct One(cineris_mcp::fake::FakeServer);

impl cineris_mcp::Spawner for One {
    fn spawn(
        &self,
        _server: &cineris_mcp::ServerDefinition,
    ) -> Result<cineris_mcp::ServerPipes, cineris_mcp::SpawnError> {
        Ok(self.0.spawn())
    }
}

/// Where the loads are used (the second round of the review of part 7):
/// an untrusted project's `shell.env_remove`, which waits for trust,
/// neither refuses the user's entry that `add` writes, nor its listing,
/// nor reaches what its starter keeps from it when it is probed.
#[test]
fn an_untrusted_projects_held_back_settings_reach_no_users_server() {
    let scratch = cineris_testkit::Scratch::outside("cineris-core-unit", "mcp_held_back");
    let work = scratch.join("work");
    std::fs::create_dir_all(work.join(".cineris")).unwrap();
    std::fs::write(
        work.join(".cineris/config.toml"),
        "[shell]\nenv_remove = [\"HELD_BACK\"]\n",
    )
    .unwrap();
    let env = cineris_config::Env::empty(cineris_config::Platform::CURRENT).with(
        if cfg!(windows) { "USERPROFILE" } else { "HOME" },
        scratch.join("home").to_str().unwrap(),
    );
    let mut dirs = cineris_config::Dirs::from_env(&env);
    dirs.config = Some(scratch.join("config"));
    dirs.state = Some(scratch.join("state"));
    dirs.managed_config = Some(scratch.join("managed.toml"));
    let mut options = crate::CoreOptions::new(
        env,
        std::sync::Arc::new(cineris_testkit::timer::FakeTimer::manual(
            &cineris_base::FakeClock::starting_at("2026-12-04T10:00:00Z").unwrap(),
        )),
    );
    options.dirs = Some(dirs);
    let fake = cineris_mcp::fake::FakeServer::legacy("2025-06-18").tools(vec![serde_json::json!(
        {"name": "look", "description": "Looks.", "inputSchema": {"type": "object"}}
    )]);
    options.mcp = crate::mcp::Given {
        servers: Vec::new(),
        tools: Vec::new(),
        spawner: Some(std::sync::Arc::new(One(fake))),
        http: None,
    };
    let core = crate::Core::start(options).unwrap();
    let project = core.project(&work).unwrap();
    core.add_mcp(
        &project,
        "mine",
        &super::McpEntry {
            command: vec!["mine-mcp".to_owned()],
            env: vec![("K".to_owned(), "HELD_BACK".to_owned())],
            ..super::McpEntry::default()
        },
    )
    .unwrap();
    let listed = core.mcp_servers(&project).unwrap();
    let mine = listed.iter().find(|one| one.name == "mine").unwrap();
    assert_eq!(mine.standing, "not approved", "{mine:?}");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let probed = runtime
        .block_on(core.mcp_probe(&project, "mine", mine.hash.as_ref().unwrap()))
        .unwrap();
    assert_eq!(probed.tools.len(), 1);
    assert!(
        !probed.withheld.iter().any(|one| one == "HELD_BACK"),
        "{:?}",
        probed.withheld
    );
}
