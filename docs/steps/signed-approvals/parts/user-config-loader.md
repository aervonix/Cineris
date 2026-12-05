# Signed approvals, third pull request, part: the user's own file judged in the loader

The user's own configuration file grants with no approval, and the model's code can write it. This part builds the loader's half of [the design note](user-config-pin.md) ("Each key's class in the user's file", "The narrower of the file and the pin", "A provider's key", "Where it is judged"): `cineris-config` judges the user's file against a pin it is given. The signed store (`cineris-policy`), the core's choice of the pin, the question and the front ends are other parts of the same pull request. The design is in [08-configuration.md](../../../architecture/08-configuration.md), "What your own file may do".

## What was built

- **A class for the user's own file,** beside the project class: `cineris_config::user_pin::UserClass { Free, Protective, Pinned }`, derived in one function (`UserClass::derive`, from the key's name and its project class), with `user_class(&KeyPath)` for a concrete key (a profile's key as the key it sets) and `kept_without_pin(&KeyPath)` for where a provider's key is read and sent (`providers.*` but its two waits, `credentials.store`, `[http]`). `schema::KeyInfo` carries `user` and `kept_without_pin`, and the [reference](../../../configuration/reference.md) has a "From your own file" column. A key the rules cannot place (one whose project class depends on its value, or is kept apart, and that is not named) is `None` from `derive`, and a test fails on it.
- **The user's MCP servers are free here,** as the note's "Not pinned" says: they have signed pins of their own ([13-mcp.md](../../../architecture/13-mcp.md), `approve`).
- **`UserPin`**: the file's pinned part, every key that is not free at the top level and in each `[profiles.<name>]` table (a profile with nothing pinned left out). `UserPin::of(&toml::Table)`; a joined list as a sorted set; a hook's table read and written back, so its defaults are filled in. `UserPin::canonical()` is compact JSON, every object's keys sorted at every depth, `{"file":…,"profiles":{…}}`; `UserPin::from_canonical` reads it back and refuses any text that is not the canonical one. Accessors `file()`, `profile(name)`, `profile_names()`, `is_empty()`. Its `Debug` form redacts as `Loaded`'s does.
- **`LoadOptions::user_pin: UserPinState { NoPin, Verified(UserPin), FileAsIs }`**, `FileAsIs` by default (today's behaviour), documented as what a later part of this pull request makes every caller choose.
- **The judgment, in the merger,** for each layer whose authority is the user's file (the file, and the profiles it defines), with `NoPin` or `Verified`, in `Merger::admit` before the early return for layers that are not a project's:
  - a free key applies; with no pin, a key of the providers' exception set is the file's;
  - a protective key takes the narrower of the file and the pin (`user_pin::narrower_or_same`): the level and the checks' mode by their order against the pin (in a profile, the profile's pin, then the file's pin, then the default), the sandbox's switch, network and System V IPC on their narrow side, an extension's switch only as pinned;
  - an `allow` rule only as pinned (its three fields together), a `deny` or `ask` rule, a protected path or a removed variable always;
  - a pinned key only as pinned; with no pin, not at all;
  - a hook is judged whole, after its defaults (`Merger::judging_for`); one held does not run as the file has it;
  - after the layer (`Merger::restore`): the pin's value put where the file's was held (origin detail `user_pin::KEPT`), and what the file dropped put back (`user_pin::RESTORED`, "approved; your file no longer has it"): a `deny` or `ask` rule, a protected path, a removed variable, a hook, a pinned key, a protective value whose absence would be wider. A dropped `allow` rule stays out. A locked key is neither judged nor put back. No new `LayerKind`: the restored value is the user's layer's (or the profile's), with no file line.
  - a user's file that is not there, with a verified pin, is judged as empty, and so is a profile the pin has and the file no longer defines, when it is chosen.
- **What waits** is in `Loaded::withheld`, told from a project's by a new field: `Withheld::awaits: Awaits { Trust, Yes { approved: Option<Value>, removed: bool } }` (and `Withheld::is_users()`), with the file's value (or, for a removal, the approved one), the approved value (or the default, with no pin), its file and its line. A key the schema does not know that differs from the pin is listed too; it applies neither way.
- **Unpinned gates:** `Loaded::user_gates_waiting: Vec<UserGate { name, event, tools, origin }>`, each of the user's hooks on `tool.before` or `prompt.submit`, enabled and not `observe`, that the pin lacks (or has as no gate). It is not in `settings.hooks`; an empty `tools` means every tool.
- **`Loaded::user_pin`**: the file's `UserPin` as it stands now, what a yes would sign; empty with no user's file. `Loaded::taking` takes the newer one, and keeps the session's gates as it keeps its hooks.

## Tests

All in `crates/cineris-config/tests/it/user_pin.rs`, but for three unit tests in `user_pin::tests` and the reference's row test. No sleeping, no network.

| Test | What it shows |
|---|---|
| `every_key_has_a_user_class` | every key has a class the rules can place; the table is a snapshot (`snapshots/user-class.txt`) |
| `a_free_key_grants_nothing` | a free key's project class is a preference, raises cost or tighten only, or it is named; the protective and pinned keys the note names are so |
| `the_canonical_form_is_fixed` | the golden canonical text; the order a file is written in, a free key and a hook's defaults do not change it; only the canonical text reads back |
| `the_file_as_it_is_is_judged_by_nothing` | `FileAsIs` is the default and changes nothing; `Loaded::user_pin` is `UserPin::of` the file |
| `rules_take_the_narrower_of_the_file_and_the_pin` | the rule rows both ways; a dropped `deny` put back with its origin; a dropped `allow` gone; a rule whose `effect` changed waits |
| `a_level_above_the_pinned_one_waits` | the level and the checks' mode both ways, compared with the pin, a dropped `read-only` put back |
| `the_sandbox_takes_the_narrower_of_the_file_and_the_pin` | the switch, the network and System V IPC both ways; dropped protected paths and variables put back |
| `hooks_run_as_pinned` | an unpinned hook does not run, an unpinned gate waits (tools, every tool, a prompt's), an observer and a disabled hook are no gate; an omitted `enabled` equals `true`; a changed hook runs as pinned, a dropped one still runs |
| `an_extension_stays_as_pinned` | off where pinned on stays on; on where pinned off stays off; dropped, the pinned `false` stays |
| `a_pinned_key_changed_waits` | `profile`, `read_skill_folders`, `sandbox.write`, `shell.program`, `shell.args`, `verify.commands`, a provider's `base_url` and a reserved section keep their pinned values |
| `a_profiles_widening_waits` | a profile's widening held, its free key applied, its pinned `deny` kept; its narrowing applied; the `profile` key choosing a wider pinned profile waits; a profile the file dropped keeps its pin |
| `the_same_pin_judges_a_file_wherever_it_is` | `CINERIS_CONFIG` naming another file is judged against the same pin; with no file at all the pin stays |
| `with_no_pin_the_defaults_are_approved` | no pin: narrowings and free keys apply, widenings wait against the defaults, the gate waits; `providers.*`, `credentials.store` and `[http]` are the file's; with a pin, a provider's `base_url` is pinned |
| `a_lock_wins_over_the_pin` | a locked key is neither judged nor put back |

**Ran:** `cargo xtask test --dependents -p cineris-config` (`cineris-config`, `cineris-core`, `cineris-cli`, `cineris-rpc`): 1451 passed, 25 skipped, on the reference machine. `cargo xtask clippy -p cineris-config`: clean. Windows: on the runners after the push (nothing here is OS-specific).

## Breaks

`mutations/signed-approvals-user-config-loader.breaks`, 29 breaks, one a rule: the class derivation, the judgment's place before the early return, each protective kind's narrower-of, a rule compared without its `effect`, an `allow` the pin lacks, a `deny` that waits, a dropped restriction or protective value not put back, a hook compared before its defaults, an unpinned hook run, a dropped hook not run, an unpinned gate simply not run, an observer taken for a gate, a pinned key taken from the file, a held value not replaced, the no-pin defaults and their exception, a lock overwritten, a profile judged against the file's pin, a dropped profile or a missing file losing the pin, and the statement missing its profiles, sorting or protective keys. **`cargo xtask mutate signed-approvals-user-config-loader`: 29 of 29 did what the list expects, 0 flagged.**

## Measured

Nothing on a budget: the judgment runs only where the caller asks for it, over the user's file's keys once per load (a schema lookup per key). `cineris-config`'s whole test run stays at about 0.2 s.

## Left open

- **Every caller still passes `FileAsIs`.** The core's part chooses `NoPin` or `Verified` (and the headless start's choice, B4 (ii)), gives the engine the pin's `allow` rules for its second check, and makes the gates' tools ask and their prompts wait.
- **`tui.*` and `keys.*` are pinned** by the derivation's rule (the user's alone, and not on the named free list), so with no pin a user's theme and key bindings are the defaults. The note's list of pinned keys does not name them either; whether they belong on the free list (`keys.dialog` binds the answers to an approval) is a question for the maintainers.
- **A changed hook that is a gate both ways** (the pin gates `exec`, the file every tool) runs as pinned; the wider gating the file asks for is not held as a waiting gate. A narrowing left for a yes, by the note's rule that a changed hook runs as pinned.
