# 0043: An approval counts only when signed with a key the person's password makes

- **Status:** Accepted by the owner on 2026-11-27, in the signed approvals step
- **Date:** 2026-11-27

## Context

The harness keeps what the person approved in plain files: the user's pins (`pins.toml`) and each project's trust, with what was pinned with it (`trust.toml`). The model's commands run with the user's rights. Where nothing confines them, they can write those files, or run Cineris's own approving subcommands. That is Windows; Linux without Landlock; a workspace that holds Cineris's own files; and `unrestricted` everywhere. Guards A, B and C ([06](../architecture/06-permissions-and-sandbox.md)) narrow the plain routes. The review of step 28 found five more lines past guard B. A guard sees only a session's commands, and a file write needs none. Step 29's `propose_extension` has the model write extensions for the person to approve, which makes the hole wider ([steps/signed-approvals/answered.md](../steps/signed-approvals/answered.md), "The threat note").

A signature helps only if the model's code can neither sign without the person nor change what a session checks signatures against. Anything a process of the user's can write, it can replace: a public key beside the stores, beside the binary, in the OS keyring or in the registry. Anything it can make first, it can squat.

## Options

| Option | Assessment |
|---|---|
| More guards only | Each guard closes one route. A write of a text file needs no route that a guard sees. |
| **The password is the anchor (P):** the signing key is made from the password (Argon2id, then HKDF-SHA256, then an Ed25519 seed); nothing stored is trusted | Holds wherever the user is not an administrator by another route, on WSL included, with no device and no administrator. A session with approvals to use asks for the password when it opens. A forgotten password costs every approval. |
| A public key only an administrator can write (A) | Spares the prompt at a session's opening. It does not hold on Linux under WSL with interop on (`wsl.exe -u root` asks nothing), on a Windows administrator's account at UAC's default, or with a `NOPASSWD` `sudo`. A user with no administrator's rights cannot set it up. |
| Windows Hello, or a TPM key behind a PIN | Hello is Windows only, and only where it is set up. A TPM key can be deleted and made again under the same name with a PIN of the program's own, so it needs an anchor of its own. |
| The OS keyrings | Neither keeps an item from another program of the same user. |
| Argon2id (+44 KB) or `ring`'s PBKDF2 (nothing added) | PBKDF2 costs the guesser far less memory per guess than the person's machine spends. |

## Decision

**An approval counts only when it carries a signature made with the key the person's password makes, at the person's yes.** A session holds only the checking half, which only a typed password makes. No environment variable, flag, configuration key or file grants a signature, and nothing signs without a person typing the password.

- **What is signed.** Each project's entry in `trust.toml` (version 3) is signed whole: its key, a revision, its root, whether git may read the repository's configuration, and every pin. The user's pins (`pins.toml`, version 2) are signed whole too, with a revision. The statement signed is made in one way only, with a domain label, the unit's kind and every field length-prefixed. So an entry cannot be copied to another project, a pin cannot be moved between units, and an old pin comes back only with the whole unit it was signed in.
- **What restricts counts unsigned.** A pin that does not count still holds its gates: an unsigned one, one another key signed, or one in a unit that was changed by hand. It approves nothing. A signed change carries such pins forward as an unsigned `held` list, and lets one go only when the person's yes names it. So a planted held entry can only deny.
- **Every change is a signed change of the whole unit.** A removal is one too, since a pin can hold a gate. The core proposes the unit as the yes would write it, the person signs exactly that, and the core writes it only if the unit is still as proposed. If it is not, it asks again.
- **The key file** (`approval-key.toml`) keeps the salt, Argon2id's cost (64 MiB, 3 passes, 1 lane), a hint of the public key and when it was made. It is never trusted: a replaced or changed one is a denial, never a forgery. A password has at least 12 characters, with nothing else required.
- **When the password is typed.** When a session opens with approvals to use (Esc opens it without them), and at each stored yes. Never once per login.
- **A reset** (`cineris approvals reset`) takes every signature off and makes a new key. It deletes nothing, so every pin keeps its gates and everything asks again. Nothing another program holds stops it, apart from the stated Windows residual ([security.md](../security.md), section 3).
- **No mode for a machine with no person.** A run with no terminal uses no approvals, and CI states what it needs on its command line.
- **The order of the work.** The first pull request signs the stores of what was trusted and pinned. The second signs the stored approvals and the accepted entries of what was learned, and adds headless, `serve` and `attach`. The third pins the user's configuration whole and adds the administrator's public key as an option where it holds. All three merge before step 29.

## Why

- **It holds where the others do not.** Every other anchor that a session can check against without the person can be replaced by a process with the user's rights on at least one supported set-up, the reference machine's included.
- **A stored file is then a denial at worst.** Writing, copying, replaying or swapping anything stored makes something ask again or stop. It never approves.
- **The person sees what they sign.** The yes is the password, typed against a summary of the whole unit. A change the summary does not show cannot be signed.
- **Argon2id** makes each offline guess cost 64 MiB and about 160 ms on one core of the second machine.

## What is given up

- **A prompt when a session opens** with approvals to use, until the third pull request offers the administrator's key where it holds.
- **Scripted and headless approval without a person.** A run with no terminal uses no approvals.
- **A forgotten password costs every approval.** The reset keeps every gate and asks again for each.
- **A store from before this step is unsigned.** It asks again, once.
- **A rollback of a store.** A copy kept from before can put back an approval the person later withdrew, exactly as it was given. Whole-unit signatures and the reset narrow it.
- **What signing cannot close:** a replaced `cineris` on the person's `PATH`; a keylogger, or a program that attaches to the person's console or terminal; an elevated process. These are listed in [security.md](../security.md), section 3, with what narrows each.

## Revisit when

- A system gives a user's programs storage that the user cannot roll back, or a consent prompt drawn outside every console that the harness can use. Either would close a stated residual.
- An anchor that needs the person to replace it holds on WSL with interop on and on an administrator's Windows account. It would then spare the prompt at a session's opening there.
- Argon2id's cost no longer slows a guess meaningfully on current hardware. The cost is kept in the key file, so a reset raises it.
