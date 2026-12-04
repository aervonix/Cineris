# Signed approvals, part: the stored approvals signed

The part of the second pull request ([answered.md](../answered.md), "The pull requests") that puts the person's signature on "always allow in this project", built as the maintainers settled it: version 2 of `approvals/<key>.toml` signed whole, the choice offered only while the approvals are open, a revoke that needs no password, and the fold of the withdrawals at the person's next password. The description as built is in [06-permissions-and-sandbox.md](../../../architecture/06-permissions-and-sandbox.md) ("As built in step 12": the bullets from "Stored approvals are signed by the person" on), [09-tui.md](../../../architecture/09-tui.md) ("The answers") and [11-rpc-protocol.md](../../../architecture/11-rpc-protocol.md) ("The stored approvals signed").

## What was built

- **The protocol** (`cineris-protocol`): `ApprovalProposal::StoredApprovals { key, revision, approvals }` with `ProposedApproval { id, rule }`; `ApprovalRequest.proposal` and `signs`; `ApprovalResponse.signature` read for `allow_project` too; `PermissionsListResult.not_counting`. All additions: a client that does not know them reads the request as before. The golden values have a line for each; the transcript is unchanged.
- **The statement** (`cineris-policy`'s `signed`): the unit `stored_approvals`, over the project key, the revision, and each approval's id and whole rule (effect, match, action), sorted by id. `created_at` is not signed. `statement_of` rebuilds it from the proposal, refusing a rule that does not allow and an id listed twice.
- **The store** (`approvals::ApprovalStore`, rewritten):
  - Version 2: `revision`, `last_id`, `signature`, the `[[approval]]` entries and the unsigned `[[withdrawn]]` list (id, the hash of the signed rule, when). Version 1 is read as unsigned. Read strictly as before; a version 1 file with any field of version 2 is refused.
  - `read(verifier)` gives a `StoredSet`: what counts, what does not and why (`Checked`), and whether the file was put back from before a later signed set this store read or wrote (the floor).
  - `propose(change, verifier)` folds first (the signed set minus its withdrawals, nothing unsigned carried), then adds the change with new ids past every id the file has held; the summary lines say what is kept, what is taken away for good and what is dropped. `commit(proposal, signature, verifier)` checks the signature and the key, checks under the lock that the file is the one proposed against (`Moved` if not), and writes.
  - `withdraw(ids)` needs no key. `fold(key)` signs only a fold of a verified set that has withdrawals. `strip_signature` and `held` for the reset and the status.
  - The store is given the session's project key, and a live key (`reading_key_from`): the engine reads the person's key from the core at each look, never keeps it.
- **The engine**: `propose_stored`, `commit_stored`, `fold_stored`, `not_counting`, `stored`, `read_stored_again`; a look at each decision reads the store again when the live key changed (so stored approvals count from the moment the approvals open); `record(AllowProject)` alone is no approval (not allowed, nothing kept); `revoke` narrows in memory first, then withdraws in the file.
- **The core**:
  - `assemble` builds the store with the project key the session computes and the live key, reads it with the open key, and says how many entries do not count, and the lines of a fold no session was open to hear.
  - `policy`: before a question with "always allow" on offer, the proposal is worked out on the blocking pool; with none (the approvals not open, nothing to add, a file that cannot be read) the choice is taken off. The yes is committed in the engine in force under its lock (`EngineInForce::commit_stored`); unsigned, signed by another key, or moved, the call is refused with a reason that says nothing was kept and the call was not run.
  - `Core::fold_at_password(key, project)` is the fold at the person's password, one function: it folds the project's stores (through an open session of the project, or the file when none is open), tells the project's sessions, or keeps the lines for its next one. `stored_approvals` gives the `StoredSet`; `revoke_approvals` withdraws and has every open session of the project look again. `approvals_held` counts the stored sets that carry a signature and those that carry none, and `to_use` counts the project's; `reset_approvals` takes their signatures off (`ResetReport::stored`).
- **The command line**: `permissions list` says the not-counting entries apart ("not signed: not counting", "not signed by your key: not counting", or "carrying a signature, not checked here"); `permissions revoke` says it withdrew them, with no password; `approvals status` and `reset` count the stored approvals. The application's `CoreApprovals::unlock` and `sign` (unless the yes signs the stored approvals themselves, whose proposal folds already) and the headless run's password at its start call `fold_at_password`.
- **The application**: `a Always allow here` is offered only for a question with a proposal and an application given approvals (`cineris attach` gives none); it asks for the password with the question's `signs`, and answers with the signature; `Esc` at the password goes back to the question (`Signing::Stored`, `App::back_to_question`). `/permissions` says the entries that do not count. The reference screens' application is given open approvals, so that screen 2a still shows the choice.

## Each rule and the test that holds it

| Rule | Test |
|---|---|
| "Always allow" is kept signed, owner-only, version 2, and counts in a later session, trusted or not | `cineris-policy::it approvals::an_approval_for_the_project_is_kept_signed_and_read_back`; `cineris-core::it approvals::allowed_for_the_project_is_stored_outlives_the_run_and_can_be_revoked` |
| An unsigned `allow_project`, or one signed by another key or over another set, keeps nothing and runs nothing, and the result says so | `cineris-policy::it approvals::always_allow_with_no_signature_keeps_nothing_and_runs_nothing`; `cineris-core::it approvals::always_allow_unsigned_keeps_nothing_and_runs_nothing` |
| Not offered with the approvals closed; counts and is offered from the moment they open | `cineris-policy::it approvals::stored_approvals_count_from_the_moment_the_approvals_open`; `cineris-core::it approvals::always_allow_is_offered_only_with_the_approvals_open` |
| Refused: an unsigned entry; a set by another key (the key file replaced, entries signed under the new key); an entry copied in; a whole file copied from another project | `cineris-policy::it approvals::entries_the_person_did_not_sign_for_this_project_count_for_nothing` |
| Refused: a file put back within a session; an entry from before a reset | `cineris-policy::it approvals::a_file_put_back_or_signed_before_a_reset_counts_for_nothing` |
| A version 1 file counts for nothing, is never signed in bulk, and is dropped by the next signed write | `cineris-policy::it approvals::a_version_1_file_counts_for_nothing_and_the_next_signed_write_drops_it` |
| A revoke needs no password and narrows at once; ids are never given twice | `cineris-policy::it approvals::a_revoke_needs_no_password_and_narrows_at_once`; `cineris-policy::it narrowed::revoking_an_approval_stored_for_the_project_narrows` |
| A withdrawal deleted brings the approval back until the fold; the fold only removes, says what; after it nothing comes back; it never signs what does not count | `cineris-policy::it approvals::a_deleted_withdrawal_brings_an_approval_back_only_until_the_fold` |
| The fold at the person's password, through the core: a line, said by the project's next session | `cineris-core::it approvals::the_persons_next_password_folds_what_they_took_back` |
| A planted withdrawal cannot cancel a yes; a change between the question and the yes is `Moved`, nothing written | `cineris-policy::it approvals::a_planted_withdrawal_cannot_cancel_a_yes_and_a_change_in_between_moves_the_file` |
| A file not understood grants nothing and is not overwritten | `cineris-policy::it approvals::a_stored_file_that_is_not_understood_grants_nothing`, `the_store_refuses_to_store_anything_but_an_allow` |
| Status counts them; a reset takes their signatures off, and they ask again | `cineris-core::it signed::stored_approvals_are_counted_by_the_status_and_unsigned_by_a_reset`; `cineris-cli::bin/cineris approvals::tests::a_reset_says_each_store_it_left_as_it_was` |
| The application signs "Always allow here"; `Esc` goes back to the question; not offered without a proposal or without approvals | `cineris-tui app::state::approvals::tests::always_allow_here_signs_the_stored_approvals_with_the_password`, `esc_at_always_allows_password_goes_back_to_the_question`, `always_allow_here_is_not_offered_where_it_cannot_be_signed` |

The breaks are in [`mutations/signed-approvals-stored.breaks`](../../../../mutations/signed-approvals-stored.breaks).

## Residuals

- **A withdrawal deleted brings its approval back until the fold.** The withdrawal is unsigned, so that a revoke needs no password; another program of the person's account can delete it, and the approval it took back counts again, until the person's next password folds it. This sits beside the rollback of the stores (the signed approvals' call 9).
- **The rollback across sessions.** A file put back from before a later signed write counts for nothing in a session that read or wrote the later one (the floor); a session that never saw the later one counts it. That is the stated rollback residual of call 9.
- **The commands that sign inside the core** (`permissions trust`, `ext add`, `mcp approve`) open the approvals with the person's key and do not fold: their files were outside this part. A call of `fold_at_password` after each, with the project it acts on, would close it. *Settled when the parts were put together:* [second-pr-assembly.md](second-pr-assembly.md).

## For the session to place

For `docs/security.md`, section 3 (what the model's code cannot do with the stores):

> A project's stored approvals ("always allow in this project") are signed by the person, over the project's key, the revision and each approval's whole rule, and checked against the key the session computes for its own project: an entry the model's code adds, a set it signs with a key of its own (the key file replaced), an entry or a whole file copied from another project, an entry from before a reset, and a version 1 file count for nothing. A revoke writes an unsigned withdrawal, which narrows at once; deleting it brings the approval back until the person's next password folds the withdrawals into the signed set, beside the rollback residual.

For the outstanding item of the signed approvals:

> The stored approvals are signed (the second pull request's part "stored approvals"). Left: the fold at the password is called by the application's password, its signed yeses and the headless run's start; the commands that sign inside the core (`permissions trust`, `ext add`, `mcp approve`) do not fold yet.

For `answered.md`:

> The stored approvals signed, as settled: version 2 of `approvals/<key>.toml` signed whole under `stored_approvals`; version 1 not counting and dropped at the next signed write; "always allow" offered only with the approvals open, unsigned keeping and running nothing, `Esc` back to the question; a revoke an unsigned withdrawal, folded at the person's next password by `Core::fold_at_password`. Part record: `parts/stored-approvals.md`, linked from there as `[parts/stored-approvals.md](parts/stored-approvals.md)`.
