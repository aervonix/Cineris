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
