# Signed approvals, part: the calls for the third pull request

The third pull request takes up what the owner chose of (answers 1 and 3 in [../answered.md](../answered.md)):
- the user's own configuration file, pinned whole;
- an administrator's anchor where it holds;
- the secure desktop's credential prompt, offered only if it holds;
- the managed file's group rule (the OS layer's review, finding F5).

Each part's design note was read by an independent reviewer before anything was built: the user's file and the anchor twice, the group rule once. The maintainers settled every call below on 2026-12-05. Those marked as the owner's are built as recommended and kept separable, and wait for the owner.

## What the pull request holds, and what moved

| Part | Settled |
|---|---|
| **A. The managed file's group rule** | **Not in this pull request; the old rule stays.** The rule the item recommended (a group's write refuses only when the process holds the group) was built and reviewed. The review found two gaps, so it was kept on a branch of its own: a POSIX access list, where a write it allows passes when the owning group is not held, a regression; and a group the user is a member of and does not hold now, which `sg` gives with no password. Choosing among the ways to close them is the owner's call, since one loosens a check on what the harness trusts and one adds a Linux `unsafe` module to `cineris-base` against its stated rule. The item says what was built, the gaps, the residuals and the options with their costs: [a-managed-file-writable-by-a-group-the-user-is-not-in-is-not-used](../../../outstanding/a-managed-file-writable-by-a-group-the-user-is-not-in-is-not-used.md). |
| **B. The user's own file pinned whole** | In this pull request: [user-config-pin.md](user-config-pin.md) is the design. It is built in three parts: [user-config-loader.md](user-config-loader.md), [user-config-store.md](user-config-store.md) and [user-config-core.md](user-config-core.md), with the front ends after. |
| **C. The administrator's anchor** | **Designed here, built in a fourth pull request** after this one is merged. Built with B, this one would pass the size the maintainers set for it, about 4,000 lines without tests. [admin-anchor.md](admin-anchor.md) is its design. |
| **D. The secure desktop's prompt** | A spike and its checklist ([secure-prompt.md](secure-prompt.md)). Nothing is run on the owner's machine without the owner there, and the owner runs the checklist. |

## B: the user's own file

| # | Call | Settled |
|---|---|---|
| B1 | What is pinned | Every key of the schema has a class for the user's own file, declared beside its project class: **free**, **protective** or **pinned**. Free keys spend, wait or show. Protective keys take the narrower of the file and the pin. Every other key is pinned, and a key the schema does not know, or a reserved section, is pinned too. A test fails on a key the derivation cannot place. The same classes apply to each profile the file defines, and to the `profile` key. (The first draft pinned a list of grants, and the review found holes in it: `shell.program` and `shell.args`, `verify.commands`, `read_skill_folders`, a dropped `env_remove` entry and the `profile` key.) |
| B2 | What applies and what waits | The narrower of the file and the verified pin, element by element. A rule is identified by its `effect`, `match` and `action` together. A dropped `deny`, `ask`, `protect` or `env_remove` entry, and a dropped hook, stay in force from the pin. An extension turned off where the pin has it on stays on, and one turned on where the pin has it off stays off. With no verified pin, the pin counts as the built-in defaults. |
| B2 | A gate with no pin | A hook whose decision is read (`tool.before`, `prompt.submit`, not `observe`) that the pin lacks does not run. What it would gate is held for the person instead: each of its tools asks (every tool, where its list is empty), and each prompt asks whether to go without it. In a headless run these are refusals. A gate the pin has, changed to cover more tools, makes the added tools ask. (The first draft let such a gate simply not run, so a user's own gate stopped blocking anything.) |
| B2 | Where a provider's key is read and sent | `providers.*` (but its two timeouts), `credentials.store` and `[http]` are pinned where there is a verified pin, and are the file's as it is where there is none **and nobody can approve in the run** (no approvals set up, or not open: no terminal, Esc at the password, `serve --stdio`), so that such a run still reaches its model. Where the person's key opened the approvals and the store gives no verified pin (missing, unsigned, another key's, unreadable), they are judged against the defaults, wait, are listed, and a yes applies them (the review of this pull request, finding 1, settled by the maintainers on 2026-12-05). `security.md` states the residual: Esc and a headless run with no terminal; a headless run at a terminal asks for the password whenever the file waits and a key is set up, as the application does (the second review, A). |
| B2 | The model catalog with no pin (settled by the maintainers while building) | `models.*` joins that exception, under the same condition. A catalog entry names a provider, an id, a protocol, limits, prices and flags, and no host, header or key variable, so with no pin it only picks among the providers already read; without it, the model the first run writes for a shared provider never applies for a user with no approvals. Built as a commit of its own; the full review confirms no `models.*` key names a destination. |
| B3 | When it is signed | At a session's open and at a look, in the application; `cineris config approve` at a terminal, under guards A, B and C; and the harness's own writers of the file, at their own yes. `serve --socket` opens with the person's key at its own terminal, so its sessions use the signed version; `attach` refuses the question's unit in this pull request, and an item says so. A server's clients are never sent the question at all, since its proposal carries the file's literal header values: their session is told where to approve (the review of this pull request, finding 5, settled by the maintainers on 2026-12-05). |
| B4 (iii) | A narrowing | Applies with no password, when the key itself takes effect. |
| B4 (i), **the owner's** | The first open after the upgrade | **Yes** (the owner, 2026-12-05): one question, for every widening at once, as recommended. A user with no approvals set up keeps the file's narrowings and providers, and loses its widenings until they approve them. The owner asked that the first open say clearly what is held and how to approve it. The question's heading says what is held until one yes with the password, and its last line says where to approve later. The open's notice names each held setting with where the file sets it, and the command that approves: `cineris config approve`, which sets up the password where there is none. The design note gives the texts it proposed, and states plainly what this means for such a user. |
| B4 (ii), **the owner's** | A headless run with no terminal | **Yes** (the owner, 2026-12-05): no pin, so no widening of the user's file is used, as recommended, and the switch's commit stays. Approved widenings are left out too. With no terminal the approvals are not open, and no approval can be checked without the person's key. The key file's public key is not trusted for it, since a command could write it (the maintainers). The open names each setting left out on standard error. A script or CI grants what it needs on its own command line (`--allow`, `-c`). The choice is one point in `cineris-cli`'s headless start. |
| — | Settled in the last round of review | `context.instruction_names` stays free, since an instruction file is read only where the agent could read it unasked. `tui.*` is free. `keys.*` is pinned, since `keys.dialog` binds the answers to an approval. `mcp.servers.*` is free, since a server has its own pin. A key reset strips this store's signature, as it strips the others'. |
| — | Settled while building | `compat.*` is protective, `false` its narrow side, so that the first run's choice not to read another tool's files applies with no approvals set up. A pinned key set to the value in force waits for nothing. |

## C: the anchor (built in the fourth pull request)

| # | Call | Settled |
|---|---|---|
| C1 | Where | One file per user under the managed folder. Its check is the managed file's, moved to `cineris_base::admin_file`; `Anchor::read` is the only constructor. |
| C2 | Set-up | The harness prints the command for the person to run and checks the result. On Windows the command takes ownership of a folder made before it. |
| C3 | Where it does not hold (revised) | Refused in a user namespace, under WSL with interop on or unknown, for a Linux user in `docker`, `lxd`, `incus-admin`, `libvirt` or `disk`, and on Windows for any account but a standard, non-elevated one with none of the privileges that write past a list. NOPASSWD gets a warning. |
| C4, **the owner's** | Its effect | **Yes** (the owner, 2026-12-05): the anchor alone decides, and makes a second `Verifier`, an exception to the review's finding 10. Built in a commit of its own. |
| —, **the owner's** | A Linux user who can use `sudo` | **Not refused** (the owner, 2026-12-05). A `sudo` password typed in a shell the model's code can change stays the residual stated in `security.md`, §3, and decision 0045, and set-up's offer says it on Linux before it asks. |
| C5 | A reset | Falls back to the password, which needs the person, and says why. **A reset does not revoke** what the old key signed while the anchor names it. The reset prints the commands to remove the anchor and to install the new key. |
| — | Step 29 | Step 29 asks for the person through a client that declares `reviews`, never through approvals being open, so an anchor does not stand in for the person there. The fourth pull request re-tests step 29's call 10 and its review with a core opened by an anchor; the review dialog, not built yet, is re-tested by the step 29 pull request that adds it. |

## D: the secure desktop

| # | Call | Settled |
|---|---|---|
| D1 | The spike | A standalone program, never merged, on a branch of its own, measuring the five points [secure-prompt.md](secure-prompt.md) lists. |
| D2 | Where it runs | At the reference machine, with the owner there, and not run there while the owner is away. |

## What the third pull request means for step 29

Step 29's pull requests merge after this one. Any configuration key step 29 adds must be given a class for the user's own file, since the class test fails on a key with none. `extensions.*.enabled` is protective: turning an approved extension off waits for the password, and its gates stay until then.
