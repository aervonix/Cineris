# Signed approvals, second pull request: the first part put together (2a)

The first part of the second pull request ([answered.md](../answered.md), "The pull requests"; its calls in [second-pr-calls.md](second-pr-calls.md)) was built in two parts side by side: the stored approvals ([stored-approvals.md](stored-approvals.md)) and what was learned ([knowledge.md](knowledge.md)). This record is of putting them together on one branch, and of what was settled then: the fold at every entry of the password (call A), the command line signing only what it showed, and two answers of the maintainers about the application.

## Putting the parts together

The knowledge part was built on the stored approvals' first commit, so the protocol's additions of both were already one. The conflicts were where both parts added beside the same lines, and each kept both parts' behaviour:

- `cineris-policy`'s `signed`: both statements kept (`stored_approvals_statement` with `rule_hash`, and `knowledge_statement`).
- `cineris-core`'s `person`: `Opened` holds the key, the fold's lines kept for a project's next session, and the ledgers' high-water marks, as named fields. `ResetReport` counts `stored` and `learned`; `ApprovalsHeld` has both parts' fields, and `to_use` is true when the stored approvals or the ledger of the project carry a signature, beside the pins and the trust. The status and the reset read and strip both stores.
- The command line's `approvals status` and reset text say both stores; the application's state module imports both parts' sentences; both parts' tests are kept in the core's `signed` stories, the command line's `approvals` tests and the application's approvals tests.
- The golden transcript gains `project/propose` and a signed `project/update` (ids 48 and 49, before the closing `shutdown`), as a new method is added; no line before them changed. The protocol's test that adds an unknown field to every object now treats a `proposal` and `shown` as enforced, as a `rule` is: what is signed, and what was shown of it, refuse a field they do not know (`what_is_signed_refuses_a_field_it_does_not_know`).

No generated file was merged by hand: `cargo xtask regen` wrote them again and found nothing to change.

## The fold at every entry of the password

`Core::fold_at_password(key, project, own)` folds the project's withdrawn stored approvals into their signed set and its withdrawn acceptances into its ledger (`Core::fold_knowledge`), and gives a line for each taken away for good. `own` is the unit a yes signs itself, which folds in its own proposal: a fold here first would move that proposal's base, and the commit would be refused, so it is left out and nothing folds twice. It is called wherever the person types the password:

| Where | `own` |
|---|---|
| The application's unlock (`CoreApprovals::unlock`) | none |
| The application's signed yes (`CoreApprovals::sign`): the trust question, a held tool, "always allow here", a change of what was learned | the stored approvals for "always allow here", what was learned for its change, none otherwise |
| The application's one password for a grant with the approvals locked (`CoreApprovals::unlock_and_sign_knowledge`) | what was learned |
| A headless run's open (`approvals::open_at_start`) | none |
| `cineris permissions trust` (`Core::trust_project_with`) | none |
| `cineris ext add` and `ext remove` of a pinned extension (`Core::add_extension`, `remove_extension`; the project is the one `extension_to_add` and `extension_removal` were given) | none |
| `cineris mcp approve` and `mcp remove` (`Core::approve_mcp`, `remove_mcp`, which now gives the fold's lines) | none |
| `cineris project add`, `accept`, `edit` and `promote` (`Core::change_project_entries_signed`) | what was learned |
| `serve --socket`'s password (`approvals::open_for_serve`, `unlock_with` given no project) | does not fold: the server has no project when it asks (added when the second part was put under this one) |
| A yes signed in `cineris attach` (`AttachApprovals::sign_yes`) | does not fold: it writes no file; the yes's own unit folds in the proposal the server builds, and nothing else does ([security.md](../../../security.md), section 3) |

The signers in the core add the fold's lines to what they say they signed, and the command line prints them under "What your password signed". With no session of the project open the lines are also kept for its next session in the same core, as before. `approvals setup` and `reset` make a new key, under which nothing was signed to fold. There is no `approvals unlock`.

## The command line signs what it showed

`cineris project`'s signed change signed the store as it read after the password, not the entries the preview showed: another session's model could change an entry's command between the two, and the person would sign a command they were never shown. `Core::preview_project_entries` now gives each granted entry's hash as shown (`ProjectPreview::shown`), and `Core::change_project_entries_signed` takes it and refuses `entry_changed`, with nothing written, when an entry is not at it, as `project/update` refuses it.

## The maintainers' answers about the application

- **(5) The project panel offers a command's `y` only where the approvals can sign it.** With none to sign with (`cineris attach`), no password set up, or none that may be asked for in the program (a debugger attached), the hint row says why in the `y`'s place, and `y` says nothing was changed and where it can be. A fact's, a convention's or a flaky test's `y` stays: their acceptance grants nothing. The application tells the panels at each frame and before each of a panel's keys, while a panel has the focus (`Panel::signing`).
- **(6) With the approvals locked, a grant asks for the password once.** `project/propose` still refuses while a key is set up and the approvals are not open, since a ledger made without the key would drop what it accepts. The application then has the change worked out with no key (`Approvals::preview_knowledge`, `Core::preview_project_change`) for the lines above the field, and the one password's key opens the approvals, folds, and signs the change as it is proposed once they are open, only at the entries shown (`Approvals::unlock_and_sign_knowledge`, `Core::sign_project_change`); `project/update` makes it with that signature. No key is kept past that call (answer 2).

## Each rule and the test that holds it

| Rule | Test |
|---|---|
| A signer in the core folds both stores' withdrawals at the password and says each; a yes that signs what was learned leaves it to its own proposal | `cineris-core::it signed::a_signer_in_the_core_folds_every_withdrawal_at_the_password` |
| The command line signs only the entries as its preview showed them | `cineris-core::it signed::the_command_line_signs_only_the_entries_it_showed` |
| A locked application's grant: worked out with no key, then opened and signed with one password, at the entries shown | `cineris-core::it signed::a_locked_application_opens_and_signs_a_grant_with_one_password`; `cineris-tui app::state::approvals::tests::a_grant_with_the_approvals_locked_asks_for_the_password_once` |
| A command's `y` only where the approvals can sign; a fact's and a convention's kept | `cineris-tui app::tests::project::a_commands_y_is_offered_only_where_the_approvals_can_sign` |
| What is signed, and what was shown of it, refuse an unknown field | `cineris-protocol tests::what_is_signed_refuses_a_field_it_does_not_know` |

## The security review of this part

**A store put back was signed again by the fold (high).** The core refused a ledger of what was learned below the highest revision it had found signed for the project, but only where a session read it: the fold at the password (`Project::prepare_fold`) and a signed change (`Project::prepare`) took any ledger whose signature checked, whatever its revision, and signed the next revision on top of it. A ledger put back from before a withdrawal was folded was so signed again, with what the person had taken away. The stored approvals had the same hole where no session of the project was open: the fold made a store afresh, whose floor was 0. Now:

- **One rule for the read and every signed write** (`cineris_knowledge::Accepted::at_floor`): a ledger that checks at a revision below the process's floor for the project is taken as one that does not check. A change carries none of it, and what the person reads first says it was put back and is dropped; a fold folds nothing over it. The core's read (`judged`), its signed change and its fold all apply it.
- **One floor per project for the stored approvals** (`Opened::stored_floor`), which every `ApprovalStore` the core makes of the project shares (`ApprovalStore::sharing_floor`): the session's, `cineris permissions`' and the fold's with no session open. A signed write over a set put back is made past the floor, so that it counts once written.

**The residual, stated as it is.** A store put back from before a later signed write (the ledger, or the stored approvals) is counted by a process that never saw the newer revision. That process's next signed write of it, a fold at the person's password for anything or a yes that signs that store, signs a new revision on top of it, so the approvals put back become current for every process after. What limits it: only approvals the person's key once signed can come back, exactly as they were given, and nothing new can be added that way; a process that saw the newer revision refuses the copy put back, and since this fix builds nothing on it; `cineris approvals reset` clears it. What does not limit it: the fold's lines name only what it takes away, never what it keeps, so the person is not shown that an approval put back is being signed again. It is answer 9's rollback residual ([../answered.md](../answered.md)), and [security.md](../../../security.md) says it in the same words.

**Counters (low).** An id's number at the largest an approvals file may hold (`ap_<n>` past `i64::MAX`, which TOML cannot write) wrapped round in `ApprovalStore::propose`, and a ledger's revision at 2^53 would have written a store that could not be read back. Each refuses the next signed write now, with a reason, and writes nothing (`ApprovalError::Full`, `ChangeError::Full`).

**A withdrawal from another process (low).** It narrows at once in the process that made it. A session of another process already running reads what was learned again at its next read of the store (its next turn, a check, its listing), and the stored approvals only when the person's password is next typed there for the project, or in a session opened after. [security.md](../../../security.md), [06-permissions-and-sandbox.md](../../../architecture/06-permissions-and-sandbox.md) and [14-adaptation.md](../../../architecture/14-adaptation.md) say so.

| Rule | Test |
|---|---|
| A ledger put back is not signed again by a fold at the password | `cineris-core::it signed::a_ledger_put_back_is_not_signed_again_by_a_fold` |
| A signed change over a ledger put back carries none of it, and says why | `cineris-core::it signed::a_signed_change_over_a_ledger_put_back_carries_none_of_it`; `cineris-knowledge::it ledger::a_ledger_below_the_floor_is_no_base_for_a_change_or_a_fold` |
| Stored approvals put back with no session open are not signed again by a fold | `cineris-core::it signed::stored_approvals_put_back_are_not_signed_again_by_a_fold` |
| A withdrawal planted at the hash of the entry accepted does not cancel the yes | `cineris-knowledge::it ledger::a_planted_withdrawal_does_not_cancel_the_persons_yes` |
| A counter at its end refuses the next write cleanly | `cineris-policy approvals::tests::a_counter_at_its_end_refuses_the_next_write_cleanly`; `cineris-knowledge::it ledger::a_ledger_at_its_last_revision_refuses_the_next_write_cleanly` |

The reviewer's test asked that the ledger after the second fold not name the command taken away. The file put back names it, and a fold that signs nothing leaves that file as it is, so the test checks instead that nothing was signed over it: no lines, the revision put back, and its withdrawal still there.

The breaks are at the end of [`mutations/signed-approvals-knowledge.breaks`](../../../../mutations/signed-approvals-knowledge.breaks), under "the assembly of the second pull request".
