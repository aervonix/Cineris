# The review 30 fixes step, part 3: entries and docs

This part fixes the review's findings 8 and 9, reads `.mcp.json` through no link out of the workspace, widens the trust question's list of variables that change loading, corrects the docs that disagreed with the code, and opens an item for each lower-confidence note it does not fix.
Its breaks are in `mutations/review-30-fixes-entries.breaks`, put together into [mutations/review-30-fixes.breaks](../../../../mutations/review-30-fixes.breaks) at the step's end.

## Finding 8: two servers of one project derived one header variable

- **Fixed** (the maintainers approved a refusal): two of a project's servers whose headers derive one variable (`my-tracker` and `my_tracker` with `Authorization`; `a` with `b_c` and `a_b` with `c`) are each refused at load, with a warning naming the other server and the variable.
- It follows a header written as text: that server alone is refused, the configuration loads, and the project's other servers stand.
- Both files count together, so a server of `.cineris/config.toml` and one of `.mcp.json` are refused as a pair; a server refused for another reason still counts, which is the narrower choice.
- One server's two headers of one variable (`X-Token` and `X_Token`) go to one host, and are not refused.
- The check is `cineris_config::mcp::shared_header_variables`, called at the end of `load.rs`'s `mcp_servers`.
- **Tests:** `cineris-config mcp::tests::two_servers_that_derive_one_variable_are_both_refused`, and `cineris-config::it mcp::two_project_servers_that_derive_one_variable_are_refused` (both in `.cineris/config.toml`, both in `.mcp.json`, one in each), which failed with the fix taken out: neither server had a problem.
- **Breaks:** `two-servers-of-one-variable-are-loaded`, `a-shared-variable-is-not-seen`.
- **Twin:** none. The import already gives each header a variable of its own (`HeaderVariables`), and a user's own servers take their headers from variables the user names.

## Finding 9: an entry could set an MCP framing header

- **Fixed** (the maintainers approved a refusal): `Mcp-Session-Id`, `MCP-Protocol-Version`, `Mcp-Method`, `Mcp-Name`, `Content-Type`, `Accept` and any `Mcp-Param-…`, in any case, refuse a remote entry, the user's and a project's alike (`cineris_config::mcp::framing_header`, in `server_problem`).
- The refusal is in the configuration, not in `cineris-llm`'s `REFUSED_HEADERS`: those are what HTTP sets itself for every fetch, and an extension's fetch may set `Accept` and `Content-Type`.
- `cineris mcp add` refuses such an entry before writing it, through `user_entry_problem`.
- The import refuses such a server as one it does not read (`Refusal::NotUnderstood`, through `givable`), and says so in its list: "is not a server this version reads".
- **Tests:** `cineris-config mcp::tests::a_header_the_client_sets_itself_is_refused`, `mcp::tests::the_first_run_imports_no_server_the_loader_would_refuse` (two servers added to it), and `cineris-config::it mcp::a_header_the_client_sets_itself_refuses_its_server` (the user's file, a project's config and its `.mcp.json`); each failed with the fix taken out.
- **Breaks:** `a-framing-header-in-an-entry-is-taken`, `an-mcp-param-header-in-an-entry-is-taken`, `the-import-takes-a-framing-header`.
- **Twin:** the core's `remote::resolve` checks a header's source again as it connects, but not its name; an entry that reaches it has passed `server_problem` in `definitions.rs`, so it is not changed here.

## `.mcp.json` through a link

- **Changed in the code, as decided:** a `.mcp.json` that a link leads out of the workspace is not read, as one that cannot be read is not: none of its servers is proposed, the warning says why, and a running server from it is stopped as for a removed file.
- `cineris-config` may not depend on `cineris-sandbox` ([01-workspace.md](../../../architecture/01-workspace.md)), so `cineris_sandbox::unfollowed` is not used.
- The path is found as the project's other files are, through `cineris_base::PathResolver`, which follows each link itself, and is refused when its real location is outside the workspace (`ProjectLocator::locate_within`, `Location::within`).
- **A link to another file inside the workspace is read,** since that file is the project's own and the model could write either; refusing it would refuse nothing a repository cannot do without the link.
- The reload's check of where the project's files are compares `.mcp.json` by the same rule, so a refused `.mcp.json` is not taken for moved at every look.
- The file is still opened by its resolved path, as `.cineris/config.toml` is; a link swapped in between the resolution and the open is the race the project's other files have too.
- **Test:** `cineris-config::it mcp::a_projects_mcp_json_linked_out_of_the_workspace_is_not_read`, which failed with the fix taken out: the linked file's server was proposed.
- **Breaks:** `mcp-json-linked-out-of-the-workspace-is-read`, `a-location-outside-the-workspace-is-taken`.
- **Twin:** `.cineris/config.toml` and its local file are found the same way and are read through a link out of the workspace; a project's settings are held back until trust, and the trust question shows them whole, so this is reported to the maintainers, not changed here.

## `LOADING`

- The trust question now says that `npm_config_…` (in either case), `PIP_INDEX_URL`, `UV_INDEX_URL`, `GIT_SSH_COMMAND`, `GIT_EXEC_PATH` and `GIT_CONFIG_…` change how the programs a server starts are found or loaded.
- **Test:** `cineris-core mcp::trust::tests::a_package_managers_or_gits_variable_is_said_to_change_loading`, which failed with the fix taken out.
- **Breaks:** `npm-config-is-not-said-to-change-loading`, `git-config-is-not-said-to-change-loading`, `git-ssh-command-is-not-said-to-change-loading`.

## The docs that disagreed with the code

- **`Leaving::Changed`'s notice** said the server "is not started again until the change is approved"; a server that left a session is never started again in it, so it now says "only in the next session after the change is approved" (`cineris-core mcp::standing::tests::a_running_server_leaves_with_its_trust_or_its_approval`, which failed with the fix taken out; break `a-changed-server-is-said-to-start-once-approved`).
- **Design notes amended in place,** each with a dated line, in [steps/30/answered.md](../../30/answered.md): `.mcp.json` "through handles that follow no link" (3.1), standard error "in the status view" (3.4), and a held tool's yes going on to "the ordinary decision" (3.6).
- **The close's "Untested on Windows"** now says that part 1's four tests ran on Windows in `main`'s run 47568097939.
- **Entries added mid-session:** 13-mcp, "Starting what newly stands", and [steps/30/parts/pr7-commands.md](../../30/parts/pr7-commands.md)'s Q1 now say that a project's entries are read live and start at the next look once approved as they are, and the user's at the next session.
- **13-mcp, "Configuration",** states the framing headers' refusal, the rule of one variable a project's server, and `.mcp.json`'s link.
- 13-mcp's line on counting and batches, and the parsing item, are part 2's.

## The hash's canonical form

- `canonical-keys-in-another-order` reverses `write_canonical`'s key sort, and `hash::tests::a_tools_canonical_form_is_its_known_fields_sorted` catches it.
- **Taking the sort out changes nothing today:** `serde_json` is built without `preserve_order`, so its map is ordered by key already, and the sort is the guard for the day that feature is turned on. That break is kept as `canonical-keys-not-sorted`, `expect: survives`, so that nobody tries it again.
- `a-tools-title-is-not-pinned` and `a-tools-output-schema-is-not-pinned` take a field out of `TOOL_FIELDS`, and `hash::tests::a_change_the_model_would_not_see_is_a_change` catches each.

## The lower-confidence notes, as open items

All for step 32:

- [a-legacy-mcp-http-get-streams-renewal-has-no-time-limit](../../../outstanding/a-legacy-mcp-http-get-streams-renewal-has-no-time-limit.md).
- [an-mcp-session-id-from-the-discovery-probe-is-sent-with-initialize](../../../outstanding/an-mcp-session-id-from-the-discovery-probe-is-sent-with-initialize.md).
- [a-held-tools-yes-outlives-its-pin-for-the-session](../../../outstanding/a-held-tools-yes-outlives-its-pin-for-the-session.md).
- [cineris-mcp-approve-pins-a-duplicated-tool-no-session-uses](../../../outstanding/cineris-mcp-approve-pins-a-duplicated-tool-no-session-uses.md).
- [an-mcp-call-decided-before-a-crash-reaches-the-restarted-server](../../../outstanding/an-mcp-call-decided-before-a-crash-reaches-the-restarted-server.md).
- [an-mcp-servers-approval-does-not-say-its-arguments-can-name-a-workspace-script](../../../outstanding/an-mcp-servers-approval-does-not-say-its-arguments-can-name-a-workspace-script.md).
- [an-mcp-servers-standard-error-tail-can-show-part-of-a-secret](../../../outstanding/an-mcp-servers-standard-error-tail-can-show-part-of-a-secret.md).

## Untested on Windows

- Nothing of this part is untested there by design: the configuration's tests and the core's unit tests run on both systems in CI.
- The link test makes a file link, which a Windows runner can (`make_link`), and its paths are compared by the loader, not by the test's text.

## After the pre-push review

- **A disabled server counts toward a shared variable** as a refused one does: a disabled `my_tracker` in `.mcp.json` has an enabled `my-tracker` in `.cineris/config.toml` refused. The narrower choice: turning one on later would otherwise make the pair.
- **The lifecycle module's own doc** said every entry is the session's at its open; it now says a project's are read live, as 13-mcp does. "Added or restored" became "added": a server that left the session is not started again in it.
- **The configuration reference** (`mcp.servers.*.headers`) now says the shared-variable rule and the framing headers' refusal.
- **Left open:** a project's `.cineris/config.toml` linked out of the workspace is still read (its settings are held back until trust and shown whole), and onboarding's discovery still lists a `.mcp.json` linked out of it, which the loader then refuses: [a-projects-file-linked-out-of-the-workspace-is-still-read-or-listed](../../../outstanding/a-projects-file-linked-out-of-the-workspace-is-still-read-or-listed.md).
- **A local server's skipped line ends now go in their place.** The reader sent the empty lines it skipped in a read as one item after that read's lines. Its own doc promised them between the lines. When a server's blank line came in the same read as the line after it, the blank's byte came after that line. `mcp_servers::sys_a_line_over_the_cap_ends_the_output` read that byte as the line, and failed 4 times in 300 on `main`. Each run of skipped bytes now goes ahead of the line that follows it: `mcp::process::tests::the_empty_lines_skipped_are_passed_on_as_their_bytes` checks the order, and the test passes 300 times in 300. The breaks `the-reader-passes-on-no-skipped-bytes` and `skipped-bytes-before-a-line-are-dropped` are caught.
