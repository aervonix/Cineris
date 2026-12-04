`cargo xtask size` builds the binary with its default features only, so a runner cannot measure a build without a feature such as `mcp`, and Windows' size without the MCP client is an estimate.

- Area: tooling
- Owner: the maintainers (tooling)

| Item | Who | When |
|---|---|---|
| **Why it is open.** The build plan's step 30 asks for the size difference of the build without `mcp` to be recorded. On Linux it was measured with two plain `dist` builds, 819,328 bytes ([steps/30/parts/pr8-close.md](../steps/30/parts/pr8-close.md), "The size"); `try` runs `xtask` commands only, and `size` has no way to leave a feature out, so on Windows the maintainers settled an estimate from Linux's ratio of new code (1.4 times, about 1.15 MB). **What would close it:** a `--features` option for `size` (with `--no-default-features`), its record kept apart from the shipped build's and never compared with `main`'s, so that `gh workflow run try -f os=windows -f command="size --no-default-features --features scripts"` measures it. | The maintainers, a tooling step | When a later step needs a feature's size on Windows measured, not estimated |
