# Signed approvals, part: the rebase onto step 28's fixes C

Step 28's fixes C (#138) merged into `main` while the signed approvals were built, and changed the same trust code: an unsigned `TrustStore::drop_pins`, the trust question's list of removed items, `Core::project_removed` and `Core::trust_project_dropping`, a project's hooks taken off a session when its trust is taken away (killed at once), and a project's hooks held back while the trust store cannot be read. This part rebased the branch onto it once, and made main's removal a signed change (the owner's call 4: a removal is signed, as a change of the whole unit).

The branch's 40 commits were squashed, rebased, and split by area for blame: the stores and the core, the front ends, the OS parts, and the docs and break lists, each saying it builds only with the others. The 40 commits are kept on the branch `backup-signed-approvals-before-fixes-c` until the pull request merges. The signed removal is in commits of its own on top.

## The conflicts that were not mechanical

| Where | Both sides | How it was settled |
|---|---|---|
| `ext::hooks::in_session` | Main: an approved hook of a trusted project that is not on its event as approved (changed, taken out, turned off, no longer compiling) holds both gates on every call and every prompt (`held_gates`), since its pin keeps only a hash. The branch: a hook a pin that does not count names (an entry that does not count, or the held list beside a signed one) holds its event as the entry is now, and only while the entry is in the file. | **Both, by one rule** (`uncounted_gates`): a pin that does not count whose hook is there at the pin's hash holds its own event, exactly as pinned; one changed, taken out, turned off or no longer compiling holds both gates on every call, as main's lapsed hook does. The branch's version let a model that can write the project's file lift an uncounted pin's gate by taking the entry out or turning it off: the same gap finding 4 closed. A name the user's own hooks take, or the managed file locks, holds nothing, as in main. Every gate of a pin that does not count is marked `held`, so its failure gives no "correct its entry" way out. |
| `ext::hooks::asked`, `ext::found::removed`, `Core::project_removed` | Main lists the store's pins (`pinned_of`) with no entry as removed. The branch has a held list of pins that hold and approve nothing. | Beside a signed entry, the held pins are listed as removed too, at the hash they are held at, so that the person's signed yes can let them go (until then they hold both gates). An entry that does not count lists nothing as removed: no project is trusted to take an approval from. |
| `assemble::answer_trust` | Main: the yes approves, then calls `drop_pins` (unsigned, a second write). The branch: the yes commits the question's signed proposal. | The question's proposal for a trusted project is **one** `TrustChange::Approve { approved, git_shown, dropping }`: what is listed is approved and what is listed as removed is dropped, at its hash, in the one change the person signs. Nothing is written in two steps, and nothing unsigned. |
| `cineris permissions trust` (`commands.rs`) | Main: shows the removed items, asks "Take these approvals away? [y/N]" at a terminal, and without one says how many it left; then trusts, then drops. The branch: trusts only at a terminal, with the password, the rules and settings shown first. | The removed items are shown before the password, with the rules, extensions and hooks; at a terminal the command asks whether to take them away too (as it asks whether to approve the extensions and hooks shown), and the password signs the whole change once (`Core::trust_project_dropping`, which now takes the reading and the key, as `trust_project_with` does, builds one proposal and commits it, and gives the `Trusted` with its summary and how many went). The password's prompt names the removed ones. Without a terminal nothing is trusted, as on the branch. |
| `ext::manage::remove_extension` | Main took out `within` (the full review of step 28, finding 18). The branch signed the unpin. | The branch's signed form, without `within`, with main's doc. |
| `TrustQuestion`, `look`, `judge_pins` | Main added `removed` and `store_unread`; the branch added `proposal`, `Answered`, and the verifier. | Both. `judge_pins` reads the store with the session's key, so the reload's standing is the same judgement the open made. |
| `docs/security.md`, `01-workspace.md`, `mutations/step-28.breaks` | Text changed on both sides. | Both: the branch's rows with main's name rules for `ext remove` and the MCP SDK's line; main's break of `held_gates` (still once in `in_session`). |

## Main's removal, signed

- **`TrustStore::drop_pins` is gone.** No unsigned writer takes a pin out of a project's entry. `TrustChange::Drop { pins }` takes `Definition`s, and drops each only at the hash given, from the signed pins and the held list alike (`drop_listed`), main's rule; a drop that drops nothing asks nobody. `TrustChange::Approve` has `dropping`, the same rule inside the approval. `TrustProposal::dropped()` says how many went. Each removal is named in the summary the person reads before they sign ("take away the approval of the hook `gate`, removed from the project"; for a held one, "let go of …").
- **The live trust token: trust that stops counting is trust taken away.** The reload's look judges the store with the session's key (`judge_pins`, above), so an entry found unsigned, signed by another key, or holding the project only in its held list, reads as not trusted, and the project's hooks and their held gates leave the session at once, said once, as a revoked trust does. Test: `hook_trust::a_projects_held_gates_leave_when_its_trust_stops_counting` (the signature stripped, and the entry signed again by another key).
- **The hooks held for an unreadable store** are kept as main has them: they fail closed.

## Reads that judge approval

Every read of main's that judges what is approved now passes the session's key: `Core::project_removed` (it had no key argument), and through it `found::removed` and `hooks::asked`; `judge_pins` (the open and every reload). Main's other new reads only restrict (`pinned_of` for whether to look for removed items; the unreadable store's hold) or read no store. A pin that does not count approves nothing anywhere: `pinned_of` and `standing` give nothing for it.

## Main's tests, under signing

Converted to the `Person` helpers, keeping what they assert: `hook_trust.rs` (every `trust_project_with`, the extension approved by `TrustStore::approve`, the store's reads, `trust_project_dropping`), `no_engine.rs` (a user's extension pinned with `PinStore::pin`), the two tests of `ext::hooks` that trusted through the store, and the policy's drop test (now a signed `Drop`, with a signature of another key refused and nothing written). `ext::manage::tests` passes no key to a removal of an unpinned extension.

**Made stronger, not weaker:**
- `an_approved_projects_gate_holds_whatever_its_file_does_to_it` asserts that after the question's yes the entry still counts, holds the hook's pin nowhere (signed or held), and moved by exactly one revision: the drop is in the yes's one signed change. Its old check, `pinned_of` empty, would have passed with the entry left unsigned.
- **A meaning changed:** `ext::hooks::tests::a_hook_an_entry_that_does_not_count_pins_holds_its_event` asserted that an uncounted pin whose hook changed holds its event as it is now; it now asserts both gates on every call, and that one taken out of the file holds both too (it held nothing).

New tests: the policy's `a_drop_lets_go_of_a_held_pin_only_at_the_hash_listed` and `an_approval_drops_what_was_removed_in_the_same_signed_change`; the core's `a_held_hook_that_is_gone_is_listed_as_removed` and `a_projects_held_gates_leave_when_its_trust_stops_counting`.

## Breaks

`mutations/signed-approvals-fixes-c.breaks`: an approval that drops nothing it lists (`an-approval-drops-nothing-it-lists`: the drop left out of the one signed change), the question's yes and `permissions trust` dropping nothing, a drop at another hash, a held hook that is gone not listed as removed, an uncounted hook that changed holding its event as it is now, one taken out holding nothing, and a reload that keeps the hooks of trust that stopped counting. Each was applied by hand, its `caught-by` tests run and failing, and the code put back; with the code as it is, every one of them passes. A drop written unsigned, or in a second write, has no break of its own: no writer that could do either is left (`drop_pins` is gone), and the question's test checks the revision moved by one.

Moved to the code as it is now:
- step 28's fixes' `held-gate-on-one-event` (to `every_call`, which `held_gates` and the uncounted gates both use), `yes-keeps-removed-pins` (to `TrustQuestion::change`'s `dropping`) and `drop-pins-ignores-hash` (to `drop_listed`, with the held pin's test beside the signed one's);
- the full review's `a-drop-leaves-the-held-pin` (to `drop_listed`'s held arm, with the new test);
- the core wiring's `an-uncounted-entry-holds-no-hook-gate` (`in_session`'s `pins`);
- five breaks of `Core::trust_project_with`, whose body is now `Core::trust_project_dropping`'s: the full review's `a-reading-the-files-no-longer-hold-is-pinned`, the review's `trust-project-signs-before-checking-the-key`, step 23's follow-ups' `permissions-trust-leaves-git-out`, and step 28's `pinned-permissions-trust-pins-no-extension` and `permissions-trust-pins-no-hook`.

## What ran

On the final head, on the reference machine:
- `cargo xtask check`: every check passes (fmt, rules, breaks, generated, clippy, no-scripts, deny).
- `cargo xtask test --dependents -p cineris-policy` (`cineris-cli`, `cineris-core`, `cineris-ext`, `cineris-policy`, `cineris-rpc`): 1540 tests, all pass.
- `cargo xtask test -p cineris-tui -p cineris-sandbox`: 1012 tests, all pass.
- `cargo xtask test -p cineris-core --no-default-features --features cineris-core/mcp,cineris-core/sandbox` (the core without the engine, as the nightly runs it): 603 tests, all pass.
- `cargo xtask check no-scripts`: passes.
- `cargo xtask mutate --check` and `mutate --check --tests`: every break applies, and every `caught-by` names a test that exists.
- The Windows lint (`cargo xwin clippy --target x86_64-pc-windows-msvc --workspace --all-targets --locked -- -D warnings`): clean.
- `cargo xtask ci`: passes. Tiers 1 and 2: 5880 tests in 20.8 s; tier 3: 436 tests, 77.2 s above the start of their processes against a budget of 60 s (129%, a warning), which is known to run over on this machine and was not chased here.
- No `stress` and no `mutate` run was made: the new breaks were checked by hand, each applied, its tests run and failing, and the code put back.
