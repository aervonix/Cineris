# Signed approvals, part: the administrator's anchor in the core and the command line

The second part of the fourth pull request, which builds the administrator's anchor designed in [admin-anchor.md](admin-anchor.md) on the first part's check, type and holding ([admin-anchor-base.md](admin-anchor-base.md)). It wires the anchor into the core's open, the yes, the command line's set-up, status and reset, and the application, and writes the rest of the docs.

**Two commits.** Everything that exists only with C4, the owner's call (the open with the anchor, the fallback, the yes held to the anchor, and what reads them), is in a commit of its own named "C4 is the owner's: …", after the first part's C4 commit. Dropping both leaves the anchor's place, its check, set-up's offer, the status and the reset's commands, with no effect on a session.

## What was built

- **The anchors' folder in the core** (`cineris_core::anchor::anchor_file`): `anchor_path()`, moved only in a build with `test-hooks` by `CINERIS_TEST_ANCHORS` to a folder of the test's (the file's name kept), as `CINERIS_TEST_TRACED` is read only in such a build. The shipped build reads the place `anchor_path()` gives whatever the environment says.
- **Set-up** (`cineris approvals setup`, `cineris-cli`'s `approvals::anchor`): after the password is chosen it asks `holds_here()` and, on Linux, `id -Gn` (for a group held by no process now, which `/etc/group` also names); where the anchor does not hold it says why and offers nothing. Otherwise it asks, `N` the default; a yes prints the command for the person's own shell, waits for `Enter`, reads the file back with `Anchor::read` and says whether it holds and whether it is the key just made (its fingerprint and its `made_at`; the type's C4 `is_made_by` is not used, so that this survives dropping C4).
  - **Linux:** `sudo install -D -m 0644 -o root -g root /dev/stdin '<path>' <<'END'`, the anchor's text, `END`, then `sudo -k`, so that `sudo`'s cached credential ends with the command.
  - **Windows:** one elevated PowerShell script that, for both `<program data>\cineris` and `cineris\anchors` in turn, refuses a link or junction, makes the folder or takes ownership of the one there (`takeown /A`: a user may have made it first), resets its list and sets the Administrators group as owner, SYSTEM and the Administrators full control and the user read, inheritance off, by well-known SIDs (`*S-1-5-32-544`, `*S-1-5-18`, the user's SID), then removes any file at the anchor's name and writes the text. A SID that is not `S`, digits and hyphens gets no command.
- **Status** (`cineris approvals status`): whether an anchor is set, where, its fingerprint and when it was made; whether it holds here or the reason; that whether the password's key is the anchor's is checked at the next yes; with C4, whether a session opens with it (it checked every store just now) or asks for the password, and why; and, on Linux, the warning where `sudo -n true` succeeds (NOPASSWD).
- **A reset where an anchor is set** says that the anchor still names the old key and nothing the old key signed is revoked until an administrator replaces it, and prints the command that removes it and the one that installs the new key's.
- **C4: the open** (`cineris_core::anchor::at_start`, `Core::start`). The core reads the anchor once as it starts. Where it holds, its key opens the approvals from the start (`Opened::starting_with`), and nothing asks for the password at the open: the application, a headless run with a terminal or none, `serve` with a terminal or none. An anchor file that is there and refused or unreadable gives one warning, by `AnchorError`'s Display only, and the password is asked as before. The key file is never read to choose.
- **C4: the fallback (C5).** Where a store that carries a signature does not check with the anchor's key, the approvals do not open; the password is asked with `cineris_core::anchor::FALLBACK` ("a store does not check with the administrator's key: type your approvals' password") above it, in the command line's prompt and the application's first unlock dialog alike, and the key it makes opens them alone (`Core::key_to_open`). `Esc` or no terminal goes on as when they are locked.
- **C4: the yes.** `Core::person_key` holds the key the password makes to the anchor (`Core::anchor_refuses`): another key is refused with `KeyRefusal::NotTheAnchors`, which says the approvals were reset since the anchor was installed or their key file changed, and that an administrator must replace the anchor, `cineris approvals reset` making a new key with a fresh salt and printing the commands. The check comes before the key file's open key is compared. A yes that sets the key up at an approval is held to it too.

### What "a store does not check" was chosen to mean

A one-time check, as the core starts and only where an anchor holds, through each store's own report of a signature its key did not make (`Checked::NotTheirs` and `NoPin::NotTheirs`): the user's pins, the trust list's entries, each project's stored approvals, each project's ledger of accepted commands, and the user's own configuration's pin. A store that is unsigned, empty, missing or unreadable does not make it fall back: unsigned and empty count as nothing under any key, and unreadable is said where it is read, as before. The check is not repeated at each look; a store another key signs after the start counts as nothing for that session, as under the password.

## Every reader of "open" (item 4)

Approvals open now say which key checks the stores, not that the person typed a password. Each place that reads `approvals_open()`, `verifier()` or `ApprovalsHeld`'s state was read for whether it took "open" for "the person is here":

| Place | What it does with "open" | Verdict |
|---|---|---|
| `cineris-cli` `approvals::asks_at_start` | Asks for the password when approvals are held and not open | Right: nothing to ask |
| `approvals::open_at_start`, no terminal | Said "no terminal to ask your approvals' password at…" though open | **Fixed:** says nothing when open |
| `approvals::open_for_serve` | Asked for the password whenever a key was set up | **Fixed:** returns at once when open, with the warning if any |
| `approvals::unlock_with` | The first prompt's warning | **Fixed:** the fallback's reason |
| `approvals::key_with`, set-up branch | Set up a key at a yes | **Fixed:** held to the anchor |
| `interactive` `CoreApprovals::state`, `why_asked`, `notice` | The application's view | Right; `why_asked` and `notice` added |
| `cineris-tui` `App::approvals_look`, the type-ahead drop | Dropped type-ahead only when locked | **Fixed:** also when open at the start, so a password typed out of habit never reaches the input box |
| `cineris-core` `Initialize` (`approvals_open` for attach) | Whether the core can check | Right: attach still asks for the password to sign |
| `assemble` (the user's file at load), `reload`'s `ask_at_look`, `user_config` (three places) | Which key checks the user's file | Right |
| `knowledge` (four places), `manage`, `mcp::manage` (two), `mcp::stores`, `mcp::lifecycle`, `ext::manage` (three) | Which key checks; a write's fold | Right: each signature still needs the key the password makes |
| A capped run nested under a session's command | Opens with the anchor too | Right: it checks; it can sign nothing without the password, which it cannot ask |

Nothing reads "open" as a person at the keyboard. Step 29 asks for a user client that declares `reviews` where it needs the person.

## Tests

| Test | What it shows |
|---|---|
| `cineris-core anchor::tests::the_anchors_folder_moves_only_in_a_build_for_tests`, `…::the_test_variables_name_is_the_one_a_shipped_binary_may_not_hold` | The variable moves the folder only with `test-hooks`; empty is none |
| `…::an_anchor_opens_the_approvals_without_a_password_and_checks_the_stores` (C4) | Open from the start with the anchor's key; the user's pin checks; a yes with the anchor's key is taken; no anchor, not open |
| `…::a_store_another_key_signed_falls_back_to_the_password_with_its_reason` (C4) | Not open, the reason; the typed key alone opens them; what the anchor's key signs then does not check; a yes is still refused |
| `…::a_yes_with_another_key_than_the_anchors_is_refused` (C4) | `NotTheAnchors`, and every part of its message |
| `…::a_key_file_rewritten_to_an_old_anchors_key_changes_nothing` (C4) | The anchor's key opens; the old password signs nothing; a store the old key signed falls back |
| `…::a_reset_takes_a_fresh_salt_and_its_own_cost_never_the_key_files` (C4) | After a refusal, a reset over a planted key file takes the cost it is given and a fresh salt; `reset_cost()` is the standard |
| `cineris-cli approvals::anchor::tests` (seven) | The status's lines; `id -Gn` read; the offer made or refused, and why; the Linux command ends `sudo -k`; the Windows command names both folders and the SIDs; the reset's text; the read-back |
| `cineris-cli approvals::tests::an_anchor_opens_without_asking_and_its_fallback_asks_saying_why` (C4) | Nothing asked or said at the open, headless and serve, terminal or none; the status; the fallback asks with its reason, goes on as locked with no terminal, and a yes with the typed key is refused |
| `…::a_yes_that_sets_a_key_up_is_held_to_the_anchor` (C4) | A new key at a yes is refused |
| `cineris-tui app::state::approvals::tests::an_anchors_open_asks_nothing_and_its_fallback_says_why` (C4) | Open at the start: nothing asked, type-ahead dropped; the fallback's reason in the first dialog; the warning said once |
| `cineris-cli::system anchor::sys_a_real_anchor_opens_the_approvals_and_docker_refuses_it` (Linux) | A real anchor of root's under `/tmp`, the binary run as `nobody` with no groups: set, holds, and a session opens with it; the runner's user, holding `docker`, refused and why. Skipped, and says so, where `sudo -n true` fails and under WSL; where `CI` is set it must run |

The `sys_` test runs as `nobody`, not as the runner's user with its groups cleared: the runner's user is listed in `docker` in `/etc/group`, which refuses the anchor whatever the process holds. Its binary is copied by `sudo` into the folder root made, since `nobody` cannot reach the runner's workspace.

## Breaks

`mutations/signed-approvals-admin-anchor-core.breaks`, a part list, now merged into `mutations/signed-approvals-admin-anchor.breaks`. Ordinary: set-up offering where the anchor does not hold; `sudo -k` dropped; the Windows command leaving out `cineris`; the test variable read without the feature. C4: the key file compared to choose; a yes with another key taken; the anchor not read at the open; the fallback not taken; the fallback's reason dropped, at the command line and in the application; after a fallback the anchor's key opening; "open" read as the person typing (the type-ahead drop); a headless run with no terminal saying it went without them; a server asking though open. `signed-approvals-review-fixes-core/person-key-takes-another-password` was repointed to `Core::key_of_the_file`, where the check moved.

`cargo xtask mutate signed-approvals-admin-anchor-core --jobs 2`, on the reference machine, in two runs (the first's time budget ran out): **all 14 caught.** Every break is caught by the test its `caught-by` names; `set-up-offers-where-it-does-not-hold` also by `sys_approvals_setup_chooses_a_password_twice_unechoed`, `key-file-compared-with-the-anchor` by four of the core's stories and `yes-with-another-key-taken` by six tests.

## After the second review

A review of this part and the first part's fixes (2026-12-05) found the C4 core sound: no way for the model's code to make a session open with a key it chose, to have a store signed by another key trusted, or to take a yes past the anchor's check without the anchor's key. What it found, and what changed, settled by the maintainers:

- **The constructor rule had five ways past it.** The kept types now live in modules of their own ([admin-anchor-base.md](admin-anchor-base.md), "The constructor rule"), and the rule holds those modules and the makers' callers.
- **The docs said less than the code refuses** (WSL by interop alone, four privileges, no `microk8s`, root as a residual): `security.md`, page 06 and decision 0045 now say what the code refuses.
- **A `sudo` password typed in a shell the model's code can change** is a residual stated in `security.md`, §3, and decision 0045, and set-up's offer says it on Linux before it asks (`approvals::anchor::sudo_caution`): install the anchor from another account or a root console. Whether to refuse every Linux user who can `sudo`, as Windows refuses an administrator, was the owner's, beside C4: no, on 2026-12-05; the residual is stated instead.
- **WSL is told by its marks too** (`WSLInterop`, `WSLInterop-late`, `/run/WSL`), and `C:\ProgramData` itself, which is not checked, is a residual ([admin-anchor-base.md](admin-anchor-base.md), "Review fixes").
- **The breaks, merged** into `mutations/signed-approvals-admin-anchor.breaks` (51): **all 51 caught.** The 34 outside `xtask` by `cargo xtask mutate --jobs 2` on a hosted Linux runner, whose user is in `docker`, so that `read-not-asking-holds-here` bites there too (try run 47549754416). The 17 of `xtask` (the rule's 16 and the constructor break the repository's rules test catches) by hand on the reference machine, each applied and the tests its `caught-by` names run, since `mutate`'s baseline runs every `xtask` test and one fails until the owner's edit in the third pull request lands; `cargo xtask mutate signed-approvals-admin-anchor` judges them after it.

## Left open

- **For the owner, on Windows** (no Windows machine here; CI runs the unit tests only): run the set-up's command in an elevated PowerShell as printed, with `<program data>\cineris` absent, made by the user first, and an administrator's; check that `icacls` then shows the Administrators owner, SYSTEM and the Administrators full, the user read, no inherited entries, on both folders; that `cineris approvals status` says it holds from a standard user's terminal and does not from an elevated one; and that a session opens with no password.
- **Step 29's re-tests with an anchor-opened core:** call 10 (the key read at each look: an extension approved under the open key counts from the first look) and the review dialog (finds approvals open, skips the unlock, still asks the password at the signature). Step 29 merges first; neither is in this part.
- **Settled when the parts were put together:** `CINERIS_TEST_ANCHORS` is one of the marks a shipped binary may not hold (`xtask/src/shipped.rs`, `TEST_HOOK_MARKS`); `microk8s` and root (any of the four ids 0, or any capability) are refused by `cineris-policy` itself, by the first part's review fixes ([admin-anchor-base.md](admin-anchor-base.md), "Review fixes").
