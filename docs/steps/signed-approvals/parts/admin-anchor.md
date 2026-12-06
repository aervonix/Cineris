# The administrator's anchor: design note

Designed in the signed approvals step's third pull request, and **built in a fourth**, after the third is merged: the third would otherwise pass the size the maintainers set for it (2026-12-05). Answer 1: "the password, now; an administrator's anchor later", offered at set-up where it holds. Answer E: the anchor comes in the third pull request.

This note is written before anything is built. The maintainers settled C1 to C3 and C5 on 2026-12-05. **C4 was the owner's: yes, on 2026-12-05** ([third-pr-calls.md](third-pr-calls.md)). It is built as recommended, in a commit of its own, and the decision record states its exception to the review's finding 10.

**Revised after an independent early read.** The first draft had three gaps:
- It missed an administrator with UAC turned off.
- It did not say how an `Anchor` could be made only by the check.
- It let the user's key file choose between the anchor and the password.

The revision also adds:
- a refusal in a user namespace;
- a refusal on WSL when the interop state is unknown;
- WSL's second interop name;
- the reset's non-revocation, stated.

**Two points changed what the maintainers had settled, and they settled them again on 2026-12-05, as recommended:**
- C3: a standard user only on Windows, in place of a UAC test;
- C3: the `docker`, `lxd` and `disk` groups are refused, not warned.

A last round of the same review added: the privileges a Windows token holds, beside its groups; `libvirt` and `incus-admin`; `uid_map` read as numbers; why a fallback asks, and which key checks after it; and what the runners' test needs.

**Revised again after a review of the first part as built** (2026-12-05, settled by the maintainers; [admin-anchor-base.md](admin-anchor-base.md), "Review fixes"). Where the sections below differ, this list holds:
- **C3, Linux:** a harness run as root is refused (any of the real, effective, saved and file-system ids 0), and so is one holding any capability (`CapEff`, `CapPrm` or `CapAmb` non-zero). `microk8s` joins the groups refused.
- **C3, WSL: no anchor anywhere on WSL,** whatever its interop, told by its release, its variables, or (after the second review) the existence of `WSLInterop`, `WSLInterop-late` or `/run/WSL`. Through the Windows drives, code in the Linux can put a program in the Windows user's start-up folder that runs `wsl.exe -u root` at the next log-on, so an administrator's file there is not out of its reach. Set-up says so.
- **C3, Windows:** a token's privileges are held to a standard user's five (`SeChangeNotify`, `SeShutdown`, `SeUndock`, `SeIncreaseWorkingSet`, `SeTimeZone`), not checked against a list of four; Hyper-V Administrators is refused; Docker Desktop's `docker-users`, a local group with no well-known SID, is a residual stated in [security.md](../../../security.md), beside groups from NSS that no process holds.
- **C1, Windows:** every folder from `<program data>\cineris` down to the file is checked (`admin_file::read_below`), since a user may make `cineris` first and own it, and swap an old `anchors` folder back after the anchor was replaced. C2's command takes ownership of `cineris` as well as of `anchors`.
- **C1:** `Anchor::read` asks where the anchor holds itself, before it reads anything.
- **C2:** the Linux command ends with `sudo -k`, so sudo's cached credentials do not outlast the install; set-up also checks `id -Gn` for the groups.
- **The constructor rule** is a rule of `cargo xtask rules`, read by token (`xtask/src/rules/makers.rs`), not a test of `cineris-policy`.

## What it is for

Under the password anchor, nothing a session can verify with is kept at rest, so a session that has approvals to use asks for the password when it opens. The review's finding 12 accepted that cost: one approved extension makes every session ask, and a prompt at every start makes a fake one look normal.

An administrator's anchor removes the prompt at the open. It is the person's public key, kept where only an administrator can write it, and a session verifies the stores against it without the password. Every yes still needs the password, since only the password makes the signing key.

## Where it is (C1)

There is one file per user, under the managed folder:
- **Linux:** `/etc/cineris/anchors/<uid>.pub`, with the effective user id read from `/proc/self/status`.
- **Windows:** `cineris\anchors\<SID>.pub`, in the program data folder the system records, with the user's SID from the token.

The file holds the public key in hexadecimal and a `made_at` line saying when set-up wrote it.

**The check is the managed file's own, moved to `cineris-base`.**
- `cineris-config`'s `managed::check` is crate-private, and `cineris-policy` does not depend on `cineris-config`. So the check moves into a module both can reach: `cineris_base::admin_file::read`, which walks the path and returns the bytes only of a file no one but an administrator can change.
  - On Linux this is the walk and `unix_refusal`.
  - On Windows it is the access check that already lives in `cineris-base`.
- `cineris-config`'s managed file calls it; nothing in its behaviour changes. No crate edge is added.
- **In `cineris-policy`, `Anchor::read(path)` is the anchor's only constructor,** built on `admin_file::read`:
  - It has no constructor from bytes, text or a file the check did not pass.
  - It has no test-only constructor in any build another crate can turn on.
  - The managed file's test convenience (a file a test names is read unchecked) is not copied: the anchor is always checked.
- **The check is the old rule:** any group's write refuses, since the third pull request kept it (the item [a-managed-file-writable-by-a-group-the-user-is-not-in-is-not-used](../../../outstanding/a-managed-file-writable-by-a-group-the-user-is-not-in-is-not-used.md)). So the gaps the review found in the narrower rule (access lists, and a group the user can `sg` into) do not reach the anchor. If the owner later chooses the narrower rule, the anchor's check keeps the old one unless the narrower rule closes both gaps.

An anchor that fails the check is not used. The session asks for the password, as today, and warns once in the managed file's words.

## Set-up (C2)

`cineris approvals setup` offers the anchor once the password is chosen, where it holds (C3). The harness does not run `sudo`. It prints one command for the person to run in their own shell, then checks that the anchor holds:

```
sudo install -D -m 0644 -o root -g root /dev/stdin /etc/cineris/anchors/1000.pub <<'END'
<the public key, and when>
END
```

On Windows the command is an elevated PowerShell one. It makes the folder or takes ownership of the one already there (a user may have made it first). It replaces the folder's list with the administrators' and SYSTEM's full control and the user's read, with inheritance off, then writes the file.

`cineris approvals status` says whether an anchor is set and holds, and whether the key the password makes is the anchor's. It can say the second only after the password.

## Where it does not hold (C3, revised)

Each condition is checked at set-up and again at every open, since each can change.

- **Linux in a user namespace** is refused: `/proc/self/uid_map` is not the initial map, one line of the numbers 0, 0 and 4294967295 (read as numbers: the file pads its fields), or it cannot be read. There, an `/etc` owned by the namespace's root passes the owner check.
- **Linux under WSL** is refused when interop is on, or when its state cannot be read. WSL is told by `/proc/sys/kernel/osrelease` naming Microsoft, or by `WSL_DISTRO_NAME` or `WSL_INTEROP` being set. Interop is told by `/proc/sys/fs/binfmt_misc/WSLInterop` or `WSLInterop-late` reading `enabled`. With interop on, `wsl.exe -u root` gives any program of the user root with no password, so `/etc` is the model's to write.
- **Windows: only a standard user, not elevated** (revised). The token's elevation type is `TokenElevationTypeDefault` and `TokenIsElevated` is false; it holds the Administrators group neither enabled nor deny-only; and it holds none of `SeBackupPrivilege`, `SeRestorePrivilege`, `SeTakeOwnershipPrivilege` and `SeDebugPrivilege`, enabled or not, since each writes past a folder's list (a Backup Operator's, for one). The first draft tested for a token linked to an elevated one. That passes an administrator with UAC turned off, whose token is full and has no linked token. It also took a UAC level for a boundary, which Microsoft says no level is.
- **A Linux user holding or listed in `docker`, `lxd`, `incus-admin`, `libvirt` or `disk`** is refused (revised: the draft warned). Each gives root with no password and no scoping.
- **`sudo -n true` succeeding (NOPASSWD)** gets a warning, not a refusal, since the rule may be scoped to other commands. `approvals status` repeats it.

## Its effect (C4, the owner's)

- **The anchor alone decides.** A session whose anchor holds makes its `Verifier` from it and does not ask for the password at the open. The stores, the trust and the user's pin are verified against it. The key file is never compared with the anchor to choose between them, because the key file is the user's: the model's code could rewrite its public key to match an old anchor.
- **Every yes still asks for the password,** and the key it makes must be the anchor's. A yes with another key is refused, and the refusal says the anchor must be replaced. That happens when the person typed another password after a reset.
- **A second way to make a `Verifier`:** `Verifier::from_anchor(&Anchor)`. It is an exception to the review's finding 10 ("no constructor from bytes, text or a file"), safe only because an `Anchor` is made only by the check. The decision record states it as pending the owner.

## A reset (C5, with what it does not do)

`cineris approvals reset` makes a new key, and the anchor still names the old one.

- **What the person signs with the new key** does not verify against the anchor. When the stores do not verify, the session asks for the password at the open and uses the key it makes. This is the C5 fallback, and needs the person. It is no lock-out.
- **A fallback says why:** "a store does not check with the administrator's key: type your approvals' password", so that a prompt at the open, which the anchor otherwise removes, is never shown without its reason (finding 12). After a fallback every store is checked with the typed key alone, never with the anchor's and the typed key in turn.
- **What the old key signed still verifies against the anchor, with no password,** until an administrator replaces or removes the anchor. That includes copies the model's code kept, and anything signed with an old password that leaked. People reset after a leak, so **a reset does not revoke.**
- The reset says so, and prints two commands: one that removes the anchor and one that installs the new key. `security.md` states it.

## Tests

- **The check, in `cineris-base`:** each path's facts, through the same pure refusal functions as the managed file's tests, with injected facts; nothing reads a test's file unchecked.
- **The namespace:** the initial map, another map, and none.
- **WSL:** `osrelease` and the variables; `WSLInterop` and `WSLInterop-late`; enabled, disabled, and unreadable on WSL.
- **Windows:**
  - a standard user;
  - a filtered administrator (deny-only);
  - an administrator with UAC off (enabled, not elevated);
  - an elevated harness.
- **The groups:** `docker`, `lxd` and `disk`, held and listed.
- **A session with an anchor** opens without a password and verifies the stores (`cineris-policy`'s unit tests make the `Anchor` there; see below).
- **Failures:**
  - stores signed by another key ask for the password;
  - a user's own file at the anchor's path is refused, with the warning;
  - a yes with a key other than the anchor's is refused;
  - the key file rewritten to an old anchor's key changes nothing;
  - the Windows folder made by the user before set-up is refused.
- **The constructor:** the repository's rules check fails on any other constructor of `Anchor` or `Verifier`.
- **Breaks** (`mutations/signed-approvals-admin-anchor.breaks`):
  - the anchor read unchecked;
  - the namespace not checked;
  - one interop name dropped;
  - the UAC test put back;
  - the key file compared;
  - a yes with another key taken.

**The anchor in the core's stories.** A test cannot make a root-owned file. The core's stories reach a session opened with an anchor only through `cineris-policy`'s choice of verifier, `opening_verifier(anchor, …)`, which policy's unit tests cover. Linux runners have `sudo` with no password, so one `sys_` test there installs a real anchor and opens a session against it. It is skipped, and says so, where `sudo -n` fails. What it needs:
- **The runner's user is in `docker`,** which the anchor refuses. The test runs the session under `sudo setpriv --reuid=<uid> --regid=<gid> --clear-groups`, and asserts apart that the refusal fires with `docker` held.
- **Its folder is made by root directly under `/tmp`** (sticky, and the name root's), since the test kit's scratch places are under folders the user owns, which the check refuses.
- **The session is pointed at it** by a variable that exists only in a build with `test-hooks`, as `CINERIS_TEST_TRACED` does. No variable or file moves the anchors' folder in the shipped build.
- **It is removed** with `sudo rm`, whatever the test's outcome.

## What it changes for step 29

Step 29's first three pull requests merged before this one. Step 29 adds no configuration key. Where it needs the person present, it asks for a user client that declares `reviews` (`policy.reviewers()`), never for approvals being open, so an anchor that opens a core's approvals at its start, a `serve` with no terminal included, does not stand in for the person there.

What this pull request re-tests with a core opened by an anchor:
- **Step 29's call 10, the key read at each look:** an extension approved under the open key counts from the session's first look, which with an anchor is its start (`extensions_approving::on_a_core_the_anchor_opened_a_pinned_extension_counts_from_the_first_look`).
- **Step 29's review:** it is still put to the client that declared `reviews`, and only a yes signed with the person's key is taken (`proposing::on_a_core_the_anchor_opened_a_review_is_asked_and_only_its_key_signs`).
- **Step 29's review dialog:** it finds approvals open, skips the unlock, and still asks the password at the signature, as every signature does (`review::tests::on_a_core_the_anchor_opened_a_review_skips_the_unlock_and_still_asks_the_password`, in `cineris-cli`).

It also adds the rule the code keeps from then on: **an open verifier never stands in for the person;** nothing reads "open" as "the person is here".

## Docs

- [security.md](../../../security.md), section 3: the anchor's place, its refusals, its residuals and the reset's non-revocation;
- [06-permissions-and-sandbox.md](../../../architecture/06-permissions-and-sandbox.md): where a session's verifier comes from;
- [08-configuration.md](../../../architecture/08-configuration.md): the anchors folder, and the check moved to `cineris-base`;
- `cineris-base`'s note on its `unsafe` modules, if the move changes which module holds the Windows check;
- the decision record.
