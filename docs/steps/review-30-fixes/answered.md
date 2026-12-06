# Answered in the review 30 fixes step, on 2026-12-05

This step is not a numbered step of the build plan. An independent review of step 30's MCP client, on `main` at `1f19c8a9`, found four medium and five low defects; this step fixes each before step 32's hardening builds on the code, with a test that fails without its fix and a break that test catches. It is done in three pull requests, each with a record of its own in [parts/](parts/).

## Where it ended

- **The pull requests.**
  - [#181](https://github.com/aervonix/Cineris/pull/181) covers a local server's process (findings 1, 2, 5 and 6, and a project's start limit). Merged on green.
  - [#182](https://github.com/aervonix/Cineris/pull/182) covers the transports (findings 3, 4 and 7). Merged by the maintainers with Windows tier 2's time alone red: the runner was slow (7 to 9 ms a process start), and `main` failed the same way on such a runner. Its A/B on one runner put tier 2 0.3 s faster ([ci.md](ci.md)).
  - The third covers a project's entries (findings 8 and 9), the docs, and this record.
- **One departure from the review's fix**, accepted by the maintainers: the session's close counts the starts in flight and waits for them inside its existing bound. It does not set each server gone under its registering lock ([parts/pr1-process.md](parts/pr1-process.md)).
- **The breaks** of the four parts are put together in [mutations/review-30-fixes.breaks](../../../mutations/review-30-fixes.breaks): 42 breaks, each caught. The Windows-only ones were run on a Windows runner.
- **Linux size:** +20,480 bytes for the first part, +0 for the second, and the third's figure is in its pull request. Every part stayed under the 19.5 MiB line kept for step 32.
- **Left open, for step 32:**
  - [an-mcp-message-is-parsed-whole-before-it-is-counted](../../outstanding/an-mcp-message-is-parsed-whole-before-it-is-counted.md), rewritten to say why answers are not counted;
  - [a-server-leaving-the-workspace-can-set-a-gone-server-idle](../../outstanding/a-server-leaving-the-workspace-can-set-a-gone-server-idle.md);
  - [a-projects-file-linked-out-of-the-workspace-is-still-read-or-listed](../../outstanding/a-projects-file-linked-out-of-the-workspace-is-still-read-or-listed.md).
