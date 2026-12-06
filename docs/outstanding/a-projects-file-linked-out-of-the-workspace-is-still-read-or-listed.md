A project's `.cineris/config.toml` linked out of the workspace is still read, and onboarding still lists a `.mcp.json` linked out of it.

- Area: cineris-config
- Owner: step 32

| Item | Who | When |
|---|---|---|
| **A project's file linked out of the workspace.** Since the review 30 fixes, a project's `.mcp.json` that is a link leading out of the workspace is not read (`ProjectLocator::locate_within`). Two places still take such a link: a project's `.cineris/config.toml` and its local file are found with `Location::of` and read through it, though their settings are held back until the project is trusted and shown whole in the trust question; and onboarding's discovery (`crates/cineris-config/src/discover.rs`) finds `.mcp.json` with `locate`, so it lists a file the loader then refuses. Found by the review 30 fixes and its pre-push review ([parts/pr3-entries.md](../steps/review-30-fixes/parts/pr3-entries.md)). To settle: decide whether a project's own configuration may be a link out of the workspace (refuse it as `.mcp.json` is, or say why not), and have discovery use `locate_within`, each with a test. | Step 32 (the hardening pass) | Before the first release |
