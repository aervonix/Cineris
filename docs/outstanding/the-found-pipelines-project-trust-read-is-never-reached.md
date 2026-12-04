The found pipeline's `project_trust` is never reached: every place that would call it finds the project's trust already read.

- Area: cineris-core
- Owner: the maintainers, a small-fix session

| Item | Who | When |
|---|---|---|
| **What is open.** In `crates/cineris-core/src/ext/found/pipeline.rs`, `decide` reads the trust store once (`read_trust`) and starts its `trust` as `Some` of what it read. Its three uses of `trust.get_or_insert_with(\|\| project_trust(inputs))` (a project's extension's standing, the hash of one held, and the project's pinned extensions not found) therefore never call `project_trust`, and nothing else calls it. Step 28 made it so: the same holds on `main` before step 29. Found while building step 29's second pull request, whose break of `project_trust` no test could catch, so the break was dropped. **What would close it:** take `project_trust` and the `Option` around `trust` away, and use what `read_trust` gave directly; or, if a second read was meant somewhere (after the store changed during the look), make `decide` reach it there and test that. | The maintainers, a small-fix session | Any time |
