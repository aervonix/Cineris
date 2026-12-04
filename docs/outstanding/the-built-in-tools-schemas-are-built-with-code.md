The built-in tools' argument schemas are built with `json!`, which costs about 40 KiB of the shipped binary on Linux where JSON text read at the tool's making would cost a call.

- Area: cineris-tools
- Owner: the maintainers, a small-fix session

| Item | Who | When |
|---|---|---|
| **What is open.** `serde_json`'s `json!` builds its value with code of its own, map insert by map insert, inlined. Measured from the symbols of the Linux `dist` build at step 29's second pull request (unstripped, `x86_64-unknown-linux-musl`), the constructors that hold the built-in tools' schemas are `RememberTool::new` 10.1 KiB, `SearchTool::new` 8.4 KiB, `EditTool::new` 7.1 KiB, `PlanTool::new` 7.0 KiB, `ListTool::new` 5.0 KiB and `WriteTool::new` 3.0 KiB: about 40 KiB, likely more on Windows. Step 29's third pull request made the same change to its own tool's schema (`propose_extension`, 10.8 KiB): a `const` of JSON text, read with `serde_json::from_str`, which the binary has already, and a unit test that the value read is the one `json!` wrote, byte for byte ([../steps/29/parts/dialog.md](../steps/29/parts/dialog.md), "Measured"). **What would close it:** the same for each built-in tool, with that equality test for each, a measurement of start-up before and after (each tool reads a few KB of JSON when it is made), and each tool's size before and after, from `cargo xtask size --breakdown` or the symbols. | The maintainers, a small-fix session | Any time |
