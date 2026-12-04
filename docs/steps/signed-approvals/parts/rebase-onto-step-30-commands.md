# Signed approvals, part: the rebase onto step 30's commands, and their signing

Step 30's seventh part (#154) merged into `main` while this pull request was open. It adds `cineris mcp add|import|approve|remove|list|inspect`, `/mcp`, `.mcp.json` read live, and the lifecycle's look starting what newly stands. Its approving subcommands were already behind guards A and B (`cineris_sandbox::session`, and the permission engine's list in `cineris-policy`'s `approving`). Its pins went through the stores as they were; this step's stores propose a change and commit it only signed with the person's key, so its pins are now signed. The branch was rebased commit by commit, and kept as `backup/signed-approvals-before-154` until the pull request merges.

## The conflicts that were not mechanical

| Where | Both sides | How it was settled |
|---|---|---|
| `cineris-core`'s `mcp::manage` (`approve_mcp`, `remove_mcp`, `mcp_removal`) | Main pins with the stores' `approve` and `drop`, and removes on the yes. The branch's stores propose and commit signed. | Both: each change is proposed (`Stores::propose`) and committed with the person's signature (`mcp_commit_signed`), after the key is checked as one that may sign and the core's approvals are opened with it (`mcp_signing_stores`). `approve_mcp(project, probed, key)`, `remove_mcp(project, removal, Option<key>)`. |
| `cineris-cli`'s `mcp` and `ext` | Main asks each question by the hash shown, and with no terminal takes `--hash`. The branch's `ext` signs at the password after the hash is checked. | The signing moved from `ext` into `by_hash` (`ToSign`, `signed`), which both use. `mcp approve`'s second question and `mcp remove` of a pinned server sign at the password, and with no terminal refuse, saying to run them in the person's own terminal; the `--hash` stays a check of what was shown. |
| [13-mcp.md](../../../architecture/13-mcp.md) and [06](../../../architecture/06-permissions-and-sandbox.md) | Main's "Managing servers" and "Starting what newly stands"; the branch's "Leaving" and its guard lists. | Both, with what is signed said where `cineris mcp` asks. |

## What is signed in `cineris mcp`

- **`approve NAME`:** the first yes, which only starts the server once to list its tools, is unchanged. The second, which pins the server and every tool shown, is the person's password at a terminal. With no terminal, `--hash E --hash T` checks the tools' hash and pins nothing. `add` approves as `approve` does.
- **`remove NAME`:** where the stores name the server or its tools, signed or not (`mcp_removal` lists each pin as a change, read without a key), the yes is the password, and each change is committed signed; with no key the core refuses (`key_needed`) and nothing changes, the entry included. An entry nothing pins goes on the plain yes, as before.
- **`import`** writes only the user's configuration, none approved, and is unchanged.
- **A key that may not sign** (not the one the person's password makes, or not the one the approvals are open with) signs nothing and opens nothing, in a core whose approvals are locked too: the core checks it (`signing_key_refusal`) before it opens them.

## Before the password: named, not checked (the maintainers' choice)

A `cineris mcp` process has no key until it asks for the password, so it checks no signature, as `ext list` and `permissions list` already behave. Of the three ways weighed, the maintainers chose the words: `list` says a server the stores name at the hash its entry has now is "named, not checked here: it counts in a session opened with your password" (`cineris_core::mcp::NAMED_NOT_CHECKED`), never approved; a project's server, where the store has an entry for the project that does not name it so, stands with "the project's trust is not checked here" (`PROJECT_NOT_CHECKED`); `inspect` says the same and starts nothing; and a project's server is not started by `approve`, whose refusal says its trust is not checked here and names `cineris permissions trust`, which approves its servers at the password. Asking the password once before they judge is [an open item](../../../outstanding/cineris-mcp-asks-no-password-before-it-judges.md), owned by the maintainers for a later step on the command line.

## A session opened with its approvals locked

Main's lifecycle starts what newly stands at each turn's look, reading the stores afresh through `PinsSource`, which reads the core's opened approvals at each read. So the gap the [rebase onto step 30's MCP pins](rebase-onto-step-30-mcp.md) reported, a session that began with the approvals shut starting none of the servers the person signed even once they are opened, is closed: such a server waits as one not approved, and starts at the next turn once the person opens the approvals. `mcp_manage::before_the_password_nothing_is_checked_and_opening_the_approvals_starts_what_they_name` holds it, with what `cineris mcp` lists before the password, and another's key refused on a locked core.

## Step 30's close (#155)

Step 30's close merged next, and the branch was rebased onto it as well. It adds a direct server's tools declared as `server__tool`, a held MCP tool's question run through every conformance carrier, and a test seam that pins a user's server for a scenario (`Core::mcp_pin_entry`, behind `test-hooks`). Two of its parts wrote what this step signs:

- **The seam pinned unsigned,** through a store call this step removed. It now takes the person's key, opens the core's approvals with it after the same check as `cineris mcp approve`, and commits the pin signed (`mcp_signing_stores`, `mcp_commit_signed`).
- **The held tool's scenario answered its allow unsigned,** which keeps nothing and runs nothing here. A conformance run signs an allow of a tool's definition with the person's key over the question's proposal, as it signs a trust question's yes, and the scenario is among those that sign (`conformance::HELD_TOOL` in `SIGNING`). So `cineris-rpc`'s `sys_every_mcp_scenario_is_the_same_in_process_and_over_the_wire` runs it on both of its carriers, whose cores have their approvals open, and checks what it does there; the real binary's `serve --stdio`, which cannot open the approvals until the second pull request, leaves it out with the other scenarios that sign, and its test asserts that no scenario with a server is left to it ([the open item](../../../outstanding/approvals-signed-with-a-key-that-needs-a-person.md)).

The only conflicts were in the RPC conformance test (both sides' documentation kept, and the signer passed with main's put-back of the configuration) and in [testing-and-ci.md](../../../testing-and-ci.md)'s paragraph on the scenarios (both sides' sentences, the MCP server's pin and the allow said to be signed).

## Tests and breaks

- `cineris-core`: `mcp_manage::servers_are_started_and_pinned_only_by_the_hashes_shown` signs as the test person, and a removal with no key is refused and changes nothing; `before_the_password_nothing_is_checked_and_opening_the_approvals_starts_what_they_name` is new; `what_newly_stands_starts_at_the_next_look` signs as the test person.
- `cineris-cli`: `mcp::sys_mcp_adds_approves_inspects_and_removes_by_the_hashes_shown` approves and removes at the password through a pseudo-terminal, refuses both with no terminal, and reads what `list` and `inspect` say before the password; `by_hash::tests::a_signed_change_is_asked_only_at_a_terminal_and_no_hash_replaces_it` moved from `ext` with the helper. The test machine gives a variable to a run at a terminal too (`Machine::set_var`), for the server's.
- `mutations/signed-approvals-mcp-commands.breaks`: eight breaks, all caught on the reference machine. The front ends' `a-hash-approves-with-no-terminal` now breaks `by_hash`. Step 30's `step-30-pr7-commands` list was run again on the signed code.
