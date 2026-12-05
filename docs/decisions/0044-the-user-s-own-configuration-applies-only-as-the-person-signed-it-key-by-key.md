# 0044: The user's own configuration applies only as the person signed it, key by key

- **Status:** Accepted by the maintainers on 2026-12-05, in the signed approvals step, on the owner's answer of 2026-11-27 that the user's configuration is pinned whole. The owner answered its two calls yes on 2026-12-05. The first open after the upgrade asks once, for every widening, and says plainly what is held and how to approve it. A headless run with no terminal uses no widening of the file.
- **Date:** 2026-12-05

## Context

[Decision 0043](0043-an-approval-counts-only-when-signed-with-a-key-the-person-s-password-makes.md) signs the stores of what the person approved. The user's own configuration file grants too, and the model's code can write it wherever nothing confines commands:
- its permission rules, the level, the sandbox's switches and its hooks;
- the shell program and its arguments, the checks run at a turn's end and the skill folders read unasked;
- an extension's `enabled`, which lets an approved extension's gates go.

The owner chose to pin the file whole, before step 29. A first design pinned a list of the keys that grant. Its review found keys that list missed (`shell.program`, `verify.commands`, `read_skill_folders`, the `profile` key), and found that a gate left out by such a list stopped blocking anything.

## Options

| Option | Assessment |
|---|---|
| Pin a list of the keys that grant | Every key added later is free until someone adds it to the list. The review found five such keys already. |
| **Class every key, and pin by default** | A key with no class fails a test, so a new key cannot be forgotten. Only the keys named free apply unsigned. |
| Sign the whole file as text | Every edit waits for the password: a theme, a model's name, a narrowing. The person learns to type it without reading. |

## Decision

**Every key of the schema has a class for the user's own file, declared beside its class for a project's.** The same classes apply in each profile the file defines.
- **Free:** what is shown, spent or waited for, and a named list. These apply as written.
- **Protective:** the permission rules, the level, the verification mode, the sandbox's switches, its `protect` list, `shell.env_remove`, the hooks, an extension's `enabled` and the switches that read another tool's files (`compat.*`, off their narrow side). These take the narrower of the file and the person's signed version, element by element. A rule is its `effect`, `match` and `action` together. A dropped `deny`, `ask`, `protect` or `env_remove` entry stays in force from the signed version, and so does a dropped hook, while the store verifies; a store deleted or spoiled takes it with it ([an-extensions-gate-lapses-when-its-pin-store-is-deleted](../outstanding/an-extensions-gate-lapses-when-its-pin-store-is-deleted.md)).
- **Pinned:** every other key, a key the schema does not know included. These apply only as signed.

**The signed version** is a store of its own (`user-config.toml`, its own unit in the signed statement). It is read again at every look and signed whole at the person's yes, with the key of decision 0043. It is signed by:
- the application, at a session's open and at a look;
- `cineris config approve` at a terminal, under the guards of the approving subcommands;
- the harness's own writers of the file, at their own yes.

`serve --socket` opens with the person's key at its own terminal, so its sessions use the signed version, and `attach` does not sign it yet. A server's clients are never sent the question, whose proposal carries the file's literal header values: their session is told to approve the file in the application or with `cineris config approve` (the review of the third pull request, finding 5; the maintainers, 2026-12-05).

A narrowing applies with no password.

**A gating hook not signed does not run, and does not let go.** For a `tool.before` hook, each tool it names asks the person. For a `prompt.submit` hook, each prompt waits for the person. With no one to ask, both are refusals.

**The permission engine checks again.** A user `allow` rule that is not in the signed version is set aside, whatever the loader gave the engine.

**Where there is no signed version,** the built-in defaults stand for it. The one exception holds only **where nobody can approve in the run**: no approvals set up, or the approvals not open (a headless run with no terminal, Esc at the password, `serve --stdio`). There the providers, the credential store, `[http]` and the model catalog's entries (`[models.*]`) are used as the file has them, so that such a run still reaches its model. A catalog entry names no host, header or key variable; it only picks among the providers read. **Where the person's key opened the approvals** and the store gives no verified version (missing, unsigned, another key's, unreadable), there is no exception: those keys are judged against the defaults as every other is, wait, are listed in the question, and a yes applies them (the review of the third pull request, finding 1; the maintainers, 2026-12-05). A store the model's code deleted or spoiled therefore sends no key anywhere new.

**The order of the work changes.** The third pull request pins the user's file. The administrator's anchor of decision 0043 moves to a fourth, after it, since the two together would pass the size set for one pull request. Step 29's pull requests wait for the third, not the fourth.

## Why

- **A key cannot be forgotten.** The default is pinned, and the class test fails on any key it cannot place.
- **Narrowing stays cheap.** Only a widening needs the password, so the prompt keeps its meaning.
- **A user's own gate keeps blocking** while it waits, rather than lapsing.
- **The engine's second check** keeps an `allow` rule from a path the loader did not judge.

## What is given up

- **A user with no approvals set up** loses every widening in their file until they set them up: a wider level, `allow` rules, a hook, another shell program.
- **A run with nobody to approve** (a headless run with no terminal, Esc at the password, `serve --stdio`, or no approvals set up) reads the file's providers and catalog entries as they are. A command with the user's rights can point a provider at a host of its own, and the key goes there. Esc and a headless run with no terminal are the residual for a person who has set up approvals; a headless run at a terminal asks for the password whenever the file waits and a key is set up, as the application does.
- **A headless run with no terminal** uses no widening of the file, approved or not: no approval can be checked without the person's key. It names what it left out, and a script or CI states what it needs on its own command line (`--allow`, `-c`).
- **`attach` does not sign the file** in the third pull request, and an item says so.
- **A rollback** of the store to an older signed version, as for every store of decision 0043.

## Revisit when

- A configuration key needs a class that depends on its value in a way the three classes cannot say.
- `attach` gains its own signing of the file.
