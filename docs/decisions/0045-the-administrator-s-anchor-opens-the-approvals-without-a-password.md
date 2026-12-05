# 0045: The administrator's anchor opens the approvals without a password

- **Status:** Accepted. C1 to C3 and C5 were settled by the maintainers on 2026-12-05, with the revisions of the design's independent reads. **C4, and its exception to the review's finding 10, were the owner's: yes, on 2026-12-05,** as built, in commits of their own named "C4 is the owner's: …". The owner also answered that a Linux user who can use `sudo` is not refused: the `sudo` password typed in a shell the model's code can change stays a stated residual.
- **Date:** 2026-12-05

## Context

Under [decision 0043](0043-an-approval-counts-only-when-signed-with-a-key-the-person-s-password-makes.md) nothing a session can check a signature with is kept at rest: a session with approvals to use asks for the password as it opens. The full review's finding 12 accepted the cost, and named it: one approved extension makes every session ask, and a prompt at every start makes a fake one look normal. The owner's answer 1 was "the password, now; an administrator's anchor later", offered at set-up where it holds. The design is [steps/signed-approvals/parts/admin-anchor.md](../steps/signed-approvals/parts/admin-anchor.md).

## Options

| Option | Assessment |
|---|---|
| The password at every open (decision 0043 as it was) | No new trust, and a prompt at every start: the cost finding 12 named. |
| The public key in the user's state folder | The model's code writes it: no better than no key. |
| **The public key where only an administrator can write it, used only where that holds** | No prompt at the open; every yes still needs the password. It holds only where the model's code cannot become an administrator with no password, which must be checked at every open. |
| The key in the system's credential store | The store is the user's, open to the user's programs. |

## Decision

- **C1, the place:** one file per user, `/etc/cineris/anchors/<uid>.pub` on Linux and `cineris\anchors\<SID>.pub` in the program data folder the system records on Windows, read only through the managed file's check, moved to `cineris_base::admin_file`. `Anchor::read` is the only way to make an `Anchor`.
- **C2, set-up:** `cineris approvals setup` offers it after the password is chosen, `N` the default, and prints the command for the person's shell; the harness runs no `sudo`. On Linux the command ends `sudo -k`. On Windows it makes or takes both folders, `cineris` and `cineris\anchors`. It then reads the file back through the check and says whether it holds.
- **C3, where it does not hold** (revised): a Linux user namespace; anywhere under WSL, whatever its interop, told by its kernel release, its variables or its marks; a harness run as root (any of the four user ids 0) or holding any capability; a Linux user holding or listed in `docker`, `lxd`, `incus-admin`, `libvirt`, `disk` or `microk8s` (refused, not warned); on Windows any account but a standard, non-elevated one whose privileges are all among a standard user's five, and none in Hyper-V Administrators. `sudo` with `NOPASSWD` is warned of.
- **C4, its effect (the owner's):** where it holds and every store that carries a signature checks with its key, a session's approvals open with it at the start, with no password; the key file is never compared with it. Every yes still needs the password, and a yes whose key is not the anchor's is refused, saying the anchor must be replaced. `Verifier::from_anchor` is a second way to make a `Verifier`: **an exception to finding 10** ("no constructor from bytes, text or a file"), safe only because an `Anchor` is made only by the check.
- **C5, a reset** (with what it does not do): the anchor still names the old key. Where a store does not check with it, the password is asked at the open, saying why ("a store does not check with the administrator's key: type your approvals' password"), and the key it makes checks every store alone. **A reset does not revoke:** what the old key signed still checks with the anchor until an administrator replaces it; the reset says so and prints the commands that remove it and install the new key's.

## Why

1. **A prompt at the open is removed only where nothing the model runs can write the key.** The anchor is the administrator's as the managed file is, and is refused wherever something gives the user's programs root with no password.
2. **A yes still needs the person.** Only the password makes the signing key; the anchor checks, it never signs.
3. **The anchor alone decides.** The key file is the user's, which the model's code could rewrite to an old anchor's key: comparing it would let that code choose.
4. **An open verifier never stands in for the person.** "Open" says which key checks the stores, not that someone typed a password.

## What is given up

- **A reset no longer revokes by itself** where an anchor is set: an administrator must replace it.
- **Finding 10's rule has an exception** (C4), which a rule of `cargo xtask rules` (`xtask/src/rules/makers.rs`) holds to the one constructor.
- **What the holding cannot see** stays: a group from an NSS source no process holds, Docker Desktop's `docker-users` on Windows, `sudo`'s cached credential where `sudo -k` was left out, and a `sudo` password typed in a shell whose files the model's code can change, which a false `sudo` or an alias can capture to give that code root ([security.md](../security.md), section 3). A harness run as root is refused, not a residual.

## Revisit when

- A Linux user who can use `sudo` is to be refused, as Windows refuses an administrator: the owner answered no on 2026-12-05, and the residual is stated instead.
- A way is found for the user's programs to write the anchors' folder where the holding says it holds.
- The secure desktop's prompt on Windows holds ([steps/signed-approvals/parts/secure-prompt.md](../steps/signed-approvals/parts/secure-prompt.md)), which changes what a prompt at the open costs.
