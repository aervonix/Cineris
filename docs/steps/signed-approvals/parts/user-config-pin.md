# The user's configuration pinned whole: design note

Part of the signed approvals step's third pull request (answer 3: "pinned whole"). This note is written before anything is built. B1 to B3 and B4 (iii) were settled by the maintainers on 2026-12-05. **B4 (i) and (ii) were the owner's,** answered yes on 2026-12-05 ([the calls' record](third-pr-calls.md)); (ii) is kept to one switch point, in a commit of its own.

**Revised after an independent early read.** The first draft pinned a list of grants, and the list had holes: `shell.program` and `shell.args`, `verify.commands`, `permissions.read_skill_folders`, `shell.env_remove` and the `profile` key could each widen with no password. It also gave a rule's identity wrongly. The revision classes every key of the schema for the user's own file, so that a key added later cannot be left out. **Three points changed what the maintainers had settled, and they settled them again on 2026-12-05, as recommended:**
- what is pinned (B1), which is now every key except a named list of free ones;
- where a provider's key may be sent (new);
- a gate hook with no pin (B2).

A last round of the same review settled the rest before building: instruction names stay free, with the reason; `[http]` and `credentials.store` follow the providers' exception; an extension turned on is a widening; a gate is any hook whose decision is read, on `prompt.submit` too.

## What is open

The user's own configuration file (layer 3 in [08-configuration.md](../../../architecture/08-configuration.md)) grants with no approval: its `allow` rules, its permission level, its sandbox settings, its hooks, the shell that runs every command, and its checks. The model's code runs with the user's rights and can write the file. A session's commands are refused the harness's approving subcommands, so they cannot sign a pin or trust a project. But they can write `permissions.mode = "unrestricted"`, or `shell.args = ["-c", "<a script>"]`, into the user's file, and the next session uses it.

Signing the stores leaves this open (the item [approvals-signed-with-a-key-that-needs-a-person](../../../outstanding/approvals-signed-with-a-key-that-needs-a-person.md)). So does an `[extensions.<name>] enabled = false`, which lets an approved extension's gates go: of the full review's three ways a gate lapses through the user's own files, it is the one the first pull request left open.

## Each key's class in the user's file (B1, revised)

Each key in the schema gets a second class beside its project class: what the user's own file may do with it without the person's yes. It is declared once, in `crates/cineris-config/src/schema/sections.rs`, with the rest of the key. The configuration reference gains a column for it, and a test fails on a key with no class.

| Class | Keys | In force |
|---|---|---|
| **Free:** spends, waits or shows, and grants nothing | Every key whose project class is preference, raises cost or tighten only, except the protective ones below. That includes `context.instruction_names`: an instruction file is read only where the agent could read it unasked, not where a rule denies it or it looks like a secret ([security.md](../../../security.md), "An instruction file is read as the agent would read it"), so a name added sends nothing the agent could not read itself. Also these user-only keys: `terminal.*`, `usage.week_start`, `usage.ranges`, `providers.*.idle_timeout`, `providers.*.first_event_timeout`, `context.background`, `stats.*`, `index.map_wait`, `session.durability`, `rpc.approval_timeout`, `rpc.stalled_client`, `adapt.variants.*`, `managed.locked` (read only from the managed file) | The file's, at once |
| **Protective:** has a narrow side | `permissions.rules`, `permissions.mode`, `verify.mode`, `sandbox.enabled`, `sandbox.network`, `sandbox.sysv_ipc`, `sandbox.protect`, `shell.env_remove`, `hooks.*`, `extensions.*.enabled`, `compat.*` (off is narrower; the maintainers, while building) | The narrower of the file and the pin (the table below) |
| **Pinned:** any change waits | Every other key. That is `shell.program`, `shell.args`, `verify.commands`, `sandbox.write`, `permissions.read_skill_folders`, `profile`, `credentials.store`, `session.data_dir`, `project.learn`, `log.level`, `usage.refresh` and `providers.*` (see "A provider's key", below). It includes every reserved section (`[http]`, `[tools]`, `[runs]`, `[skills]`, `[models]`, `[providers.*.capabilities]`) and any key the schema does not know | The pinned value. With no pin, the default. A key set to the value in force waits for nothing |

**The same classes apply to each `[profiles.<name>]` table** the file defines, by profile name. They apply to the `profile` key that chooses one too. Judgment keys on the layer's authority (`Source::authority` is `User`), so a profile defined in the user's file is judged as the file is.

**Not pinned:**
- the command line and the environment layer;
- MCP servers, which have their own pins (step 30).

The environment layer sets only a fixed list (`CINERIS_LOG`, `CINERIS_DATA_DIR`). The command line is typed, but not always by the person: see the residuals below. **The pin is over content, not path:** a file named by `CINERIS_CONFIG` is judged against the same pin. Project layers are untouched: trust still decides them.

## The narrower of the file and the pin (B2)

A rule is identified by all three of its fields (`effect`, `match`, `action`). A pinned `allow read "*"` rewritten to `allow exec "*"` is a new `allow` rule.

| The file, against the pin | In force | Waits for a yes |
|---|---|---|
| An `allow` rule the pin lacks | Not used | The rule |
| A `deny` or `ask` rule the pin lacks | Used (narrowing) | Nothing |
| A `deny` or `ask` rule the pin has and the file dropped | **Still used**, from the pin | Its removal |
| An `allow` rule the pin has and the file dropped | Not used (narrowing) | Nothing |
| `permissions.mode` above the pinned one | The pinned one | The raise |
| `permissions.mode` at or below the pinned one | The file's | Nothing |
| `verify.mode` above the pinned one (`ask` < `auto`) | The pinned one | The raise |
| `sandbox.enabled = false` where the pin has `true` | `true` | Turning it off |
| `sandbox.network = "full"` or `sysv_ipc = true` where the pin has them off | Off | Turning it on |
| A `sandbox.protect` or `shell.env_remove` entry the file dropped | Still used, from the pin | Its removal |
| A hook the pin lacks, or one changed in any way (compared after defaults, so an omitted `enabled` is `true`) | Not run; a changed hook runs as pinned | The hook, or its change |
| A gate the pin lacks: a hook whose decision is read, on `tool.before` or `prompt.submit`, not `observe` | **What it gates is held for the person:** each of its tools asks, each call, as if it had said "ask" (every tool, where its `tools` list is empty); each prompt asks whether to be sent without it. Its code does not run | The hook |
| A hook the file dropped | Still run, as pinned, since a hook can hold a gate | Its removal |
| `[extensions.<name>] enabled = false` where the pin has it on | On, its gates held | Turning it off |
| `[extensions.<name>] enabled = true` where the pin has it off | Off: the person turned it off, perhaps because it misbehaved, and its code is not to run again on the file's word | Turning it on |
| Any pinned key, changed | The pinned value | The change |

- **A narrowing applies with no password** (B4 iii), when the key itself takes effect: at once for the rules, the level and the network; at the next session for `sandbox.enabled`, `protect`, the hooks and the extensions (the reference's "Takes effect" column). A narrowing is not signed. A later yes signs the file as it then is, the narrowing with it, and undoing a narrowing is a widening, which waits.
- **A yes takes effect when the key does,** in the same way.
- **With no verified pin,** the pin counts as the built-in defaults. That is the case before the password, when no password is set up, in a headless run with no terminal, and when the store does not check (unsigned, another key's, another user's). The file's narrowings then apply, every widening waits, and every pinned key has its default. **Except where the provider's key is read and sent:** see the next section. Every other pinned key does take its default there, and the texts below say so: `shell.program` and `shell.args`, `session.data_dir` (sessions are kept in the default folder), `profile`, `compat.*`, `verify.commands`.
- **A gate with no pin (revised).** The first draft let a gate the pin lacks simply not run, so a user's own gate, for a person who has not set up approvals, stopped blocking anything. What it gates now waits for the person instead, so the narrowing holds and its code does not run unapproved. The gates are the hooks whose answer carries a `decision` ([12-extensions.md](../../../architecture/12-extensions.md), "The answer is read by its event's contract"): `tool.before` and `prompt.submit`. The other events only add context, and an unpinned one does not run. In a headless run a question is a refusal: a gate with an empty `tools` list refuses every tool, and an unpinned `prompt.submit` gate refuses the run's prompt.
- **What waits is listed** with its value, its file and its line, as the trust question lists a project's settings (`Loaded::withheld`, with a new class: the user's own, waiting for the person's yes).

## A provider's key (new, for the maintainers)

`providers.*.base_url`, `headers`, `key_env`, `protocol` and `enabled`, `credentials.store`, and the reserved `[http]` (its proxy and certificate authorities) decide where the provider's key is read and where it is sent. They also decide what answers the model's turns, at whatever level is pinned. With the model's code able to write the file, a redirected endpoint takes the key in the next session.

Pinning these the same way breaks every run with no pin: a user with no approvals set up, every headless run. The model could not be reached at all.

**Settled (the maintainers, 2026-12-05):** pinned where there is a verified pin, and the file's as it is where there is none. The open's question lists a changed destination like any other widening. Where there is no pin, `security.md` states that the model's code can send the key elsewhere, a residual of the runs with nobody to approve. The alternative, a residual everywhere, is the draft's position.

## Where it is judged

- **`cineris-config`'s loader** takes the verified pin as an input, `LoadOptions::user_pin`, as it takes a project's trust: nothing is read behind the caller's back.
  - In the merger's `admit`, the judgment for authority `User` comes before the early return for every layer that is not a project's (`merge.rs`, the first line of `admit`).
  - The level's narrower-of compares with the pin, not with the value merged so far.
  - A restored restriction is put back into the merged values on the user's layer, with its origin's detail "approved; your file no longer has it". This needs no new `LayerKind`, so `locked` and `config show` keep their meaning.
- **The engine checks the rules again,** as it does a project's `allow` rules. It is given the verified pin's `allow` rules, and sets aside a user-layer `allow` rule that is not among them. The level, the sandbox, the shell and the hooks rest on the loader alone; the decision record says so.
- **The pin's content is computed in one place,** `cineris-config`'s `UserPin::of(&file)`, from the parsed file, keeping every key whose class is not free. The store, the loader and the question use the same function, so they cannot differ.

## The store and its signature

- **The file** is `user-config.toml` in the state directory, beside `pins.toml`. It holds:
  - a version (1);
  - a revision;
  - the pinned content in a canonical form;
  - a signature under a new unit, `user_config`, by the key the person's password makes.
- **The statement** is the revision plus the pinned content: every table's keys sorted, every joined list sorted, each hook's table in canonical JSON as the registration hash is, then each profile by name. A golden test fixes it.
- **It is read keyless to show what was approved,** and verified after the password, as the other stores are.
- **It is read again and verified at every look,** not cached at the open.
- **Unreadable fails closed:** a store that cannot be read, or does not check, is no pin.
- **Rollback is the residual of every store.** An older signed store put back, with a file that matches it, brings back what was approved then, even if the person approved a narrower set since. Both files are the user's, so the model's code can write both. [security.md](../../../security.md), section 3, says so with the rest.

## When it is signed (B3)

- **The application, at a session's open.** It already asks for the password when approvals are set up. When the file widens past the verified pin, the open then shows the question below. A yes signs the new content (revision + 1).
- **A running session** sees a widening edit at its next look (focus, a key, a turn's start, `/reload`). It asks the same question in the application. Until a yes, the widening waits and the narrowing applies.
- **`cineris config approve`**, at a terminal, shows the same list and asks for the password. It is one of the approving subcommands, so guards A, B and C cover it.
- **The harness's own writers of the file** sign what they write, at a terminal, when approvals are set up, and otherwise say what waits and for which command:
  - `cineris ext disable` (an extension turned off is protective: its gates stay until the yes). It signs at the yes it already asks for, which names the gates.
  - `cineris setup`'s mode and the skill folders' answer (a wider mode and `read_skill_folders` are pinned). Setup sets up no approvals, so it says the value waits for `cineris approvals setup` and `cineris config approve`.
- **`serve --socket`** asks at its own terminal, as it does for the other stores. `serve --stdio` asks nothing.
- **`attach`** does not sign it in this pull request. It needs its own build-and-compare, as the stored approvals did. A follow-up item says so.

## Residuals, stated in security.md

- **The command line and the shell's start-up files.** The model's code can write `~/.bashrc` or the PowerShell profile (`alias cineris='cineris -c permissions.mode=unrestricted'`), or set `CINERIS_CONFIG`. This sits beside the stated residual of a replaced `cineris`. Pinning the file raises the bar from editing one file to editing a start-up file, and no further.
- **A hook's program.** A hook's table is pinned, not the program it names: a rewritten script runs under an unchanged table.
- **A provider's destination with no pin:** as above.
- **Rollback:** as above.

## What a person reads

These are proposed texts, for the owner to see. The owner answered yes to both calls on 2026-12-05, and asked that the first open say clearly what is held and how to approve it. The texts as built are in `cineris-tui`'s `view::dialog` (`USER_CONFIG_FIRST`, `USER_CONFIG_FIRST_AFTER`) and `cineris-core`'s `assemble` (`NOT_SET_UP`, `NOT_OPEN`). Each list gives `key = value` and `file:line` for each widening; a removed restriction gives the whole entry.

**The question, at the open or at a look:**

> Your configuration file has changes that widen what runs without asking you. They wait for your yes; until then, what you approved before stays in force:
>
> - `permissions.mode = "unrestricted"` (approved: `"supervised"`), `~/.config/cineris/config.toml:4`
> - `[[permissions.rules]] effect = "exec", match = "git push *", action = "allow"`, `~/.config/cineris/config.toml:12`
> - the rule `effect = "exec", match = "rm -rf *", action = "deny"` was removed: it still applies
> - `shell.args = ["-c", "…"]` (approved: the shell's own), `~/.config/cineris/config.toml:20`
>
> Changes that narrow already apply. Approve these with your approvals' password, or go on as approved.

Where there is no pin, "approved" reads "default".

**The first open after the upgrade (B4 i).** With approvals set up, the same question, headed:

> This version asks you to approve, once, what your own configuration file allows: its allow rules, a level above the default, the sandbox turned off, opened to the network or to System V IPC, or given more folders to write, its shell and its arguments, its checks, its hooks (including those that block tools), an extension turned off, and the rest that was not a preference. Until you do, they wait, and a hook that blocks tools makes them ask instead.

With **no approvals set up**:

> Your configuration file's allow rules, a level above the default, its sandbox, its shell, its checks, its hooks, its data folder, its profile and its other settings that are not preferences wait until you set up your approvals' password: run `cineris approvals setup` at a terminal. Its deny and ask rules, a lower level and its protected paths apply now, and a hook of yours that decides tools or prompts makes them ask. Your providers are used as the file says.

The owner should see plainly what this means: **every user who has not set up approvals loses their allow rules, shell settings, checks, hooks, data folder and profile** at the upgrade, until they do; their sessions kept in a folder of their own are not found until then.

**A headless run with no terminal (B4 ii)**, in place of `NO_TERMINAL`:

> no terminal to ask your approvals' password at: your extensions, this project's trust and what your own configuration widens (its allow rules, a raised level, the sandbox, the shell, its checks, its hooks, its data folder and its profile) are not used in this run, and a tool or prompt a hook of yours would decide is refused; its deny and ask rules, a lower level, its protected paths and its providers are used

**The release note:**

> Your own configuration file can no longer widen what runs without asking you on its own. Its allow rules, a permission level above the default, turning the sandbox off or opening it up, the shell and its arguments, your checks, your hooks, turning an extension off, and every other setting that is not a preference take effect only once you approve them with your approvals' password. The first session after upgrading asks you once, and again whenever the file changes that way. Narrowing (a deny rule, a lower level) applies at once.
>
> A run with nobody to approve uses none of these widening settings: a script, CI, or an editor's integration through `serve --stdio`. A hook of yours that decides tools makes them refused there. Give such a run its permissions on its own command line (`-c`).

## B4 (ii) kept separable

The headless run with no terminal chooses the user pin in one place: `cineris-cli`'s headless start, which today chooses "without approvals". The default passes `UserPin::None`. If the owner answers otherwise, the alternative passes `UserPin::FileAsIs` (the file's content unjudged, as before this pull request), in that one match arm. It lands in a commit of its own, with its test, so a different answer is one revert.

## Tests

- **The classes:**
  - every key in the schema has a user class;
  - the reference's column is generated from it;
  - a free key's project class is preference, raises cost or tighten only, or the key is on the named list.
- **The loader:**
  - each row of the table, both ways;
  - a rule whose `effect` changes waits;
  - each pinned key, changed, waits: `shell.program`, `shell.args`, `verify.commands`, `profile`, `read_skill_folders`, `sandbox.write`, `providers.*.base_url` with a pin, and a reserved section;
  - a dropped `deny`, `protect`, `env_remove` entry or hook is restored from the pin;
  - a profile's widening is held, and a `profile` key choosing a wider pinned profile waits;
  - `CINERIS_CONFIG` is judged against the same pin;
  - no pin is judged against the defaults, providers excepted;
  - an unpinned `tool.before` gate makes its tools ask (every tool with an empty list), and an unpinned `prompt.submit` gate holds the prompt; headless, both refuse;
  - an extension turned on where the pin has it off stays off;
  - with no pin, `providers.*`, `credentials.store` and `[http]` are the file's, and every other pinned key its default;
  - a yes for a key of the next session applies then.
- **The store:**
  - signed, unsigned, another key's, unreadable;
  - an older revision put back with a matching file (the rollback residual, documented);
  - rewritten mid-session and read again at a look;
  - a golden statement.
- **The core's signed stories:**
  - an open with a widened file waits and says so;
  - a yes applies it;
  - a narrowing applies with no password;
  - a widening edit at a look waits;
  - the engine sets aside an unpinned user `allow` rule even if the loader were bypassed;
  - `serve --stdio` with no pin.
- **The CLI:**
  - `config approve` in a pty (`send_key`);
  - the guards refuse it under a session;
  - a headless run with no terminal uses no widening and prints the text above.
- **The first run after the upgrade:** a user's file with an `allow` rule and no store asks once, then applies.

## Breaks

`mutations/signed-approvals-user-config.breaks`:
- the narrower-of replaced by the file's value, for each protective kind;
- a rule compared without its `effect`;
- a pinned key taken from the file;
- a dropped `deny`, `protect` or `env_remove` entry not restored;
- a dropped hook not run;
- an unpinned gate hook simply not run;
- an unverified store taken as a pin;
- the engine's second check skipped;
- the statement missing a part (profiles, hooks);
- the store cached at the open.

## Docs

- [08-configuration.md](../../../architecture/08-configuration.md): a section beside "Trust and what a project may set", on the user's own file;
- the configuration reference's new column;
- [06-permissions-and-sandbox.md](../../../architecture/06-permissions-and-sandbox.md): the user's grants and the engine's second check;
- [security.md](../../../security.md), sections 1 and 3, with the residuals above;
- the item narrowed to `attach` and closed for the rest;
- a decision record, with B4 (i) and (ii) marked as the owner's.
