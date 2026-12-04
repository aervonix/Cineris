A build without the script engine is built and linted, but no test runs its sessions, so what only that build does to hold an extension's gates is not tested.

- Area: cineris-core
- Owner: step 32 (hardening pass)

| Item | Who | When |
|---|---|---|
| **What is open.** `cargo xtask check no-scripts` builds the binary without the `scripts` feature, and `clippy` lints it, but `cargo xtask test` and CI run `cineris-core`'s tests with the default features only. Without the script engine no extension is loaded, and each one that stands approved, or that an entry which does not count pins, holds its gating hooks failing (`crate::ext::without_engine`, from the session's `SessionView`). Its unit tests (`ext::without_engine::tests`) hand it a view; no test opens a session of that build and sees what the view was given. The signed approvals step's break `trust-project-builds-no-uncounted` found it: under `--trust-project`, an entry that does not count gives the session's view its pins (`assemble`, `uncounted`), and in a build with the script engine the extensions' finding reads the entry again, so that a test there cannot tell the assembly's value is gone. In a build without it, that value alone holds the gates, and nothing tests it. **Suggested fix:** a nightly job that runs `cineris-core`'s tests without `scripts` (its integration tests gate what needs the engine with `#[cfg(feature = "scripts")]` already), and the break's `caught-by` gives a test of that build. | The maintainers | Step 32 |
