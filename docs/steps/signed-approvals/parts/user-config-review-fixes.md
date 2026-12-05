# Signed approvals, third pull request, part: the fixes of the review of the user's own file

An independent review of the user's own file pinned whole ([the design note](user-config-pin.md); [user-config-loader.md](user-config-loader.md), [user-config-store.md](user-config-store.md), [user-config-core.md](user-config-core.md), [user-config-fronts.md](user-config-fronts.md)) found seven things, and wrote four failing tests for them. This part fixes them. The maintainers settled findings 1 and 5 on 2026-12-05, as recommended; each is a commit of its own.

## What was fixed

| # | Finding | Fixed |
|---|---|---|
| 1 | **High.** With the approvals open, a store deleted, unsigned, signed by another key or not understood gave no pin, and the providers' exception (`providers.*` but its waits, `credentials.store`, `[http]`, `models.*`) then took the file as written: a provider's key went to a host the model's code chose, and nothing was asked. | A new pin state, `UserPinState::AwaitingYes`: no verified pin, and someone could approve (the person's approvals are open). The loader judges it against the defaults whole, the providers included; `NoPin` now means nobody can approve in the run (no approvals set up, or not open: no terminal, Esc, `serve --stdio`), and only it keeps the exception (`Judging::providers_as_is`). The core's loads choose it (`user_config::pin_state_with`: with a verifier, `AwaitingYes`), and so does the listing before the password where approvals are set up (`unchecked_pin`), so the keyless and keyed lists agree. The headless switch (`headless::without_a_terminal`) is untouched: a headless run has no verifier, so it is still one revert. Decision 0044, `security.md` section 1, 08 and the B2 rows say that the exception holds only where nobody can approve, Esc and headless being the residual. |
| 2 | **Medium-high.** Under no pin, a yes signed `loaded.user_pin.canonical()`, destinations the question never listed included. | Closed by 1: every key a yes signs is at its approved value or its default, or listed. `look` also asks only over a load judged against the verified pin or the defaults whole, so a load made before the approvals opened can never be signed. The doc of `ApprovalProposal::UserConfig` said a front end shows the content; it says now that the core lists each change as a resource and the front end signs the content proposed (the schema regenerated). |
| 3 | **Medium.** An unsigned store at the last revision made every proposal full, and one not understood made every proposal fail; the look turned both into "nothing to ask", `config approve` said nothing waits after the password, and a reset cleared neither. | `UserConfigStore::propose` overwrites a store that is not the person's: over one that does not verify, at its revision plus one, or a fresh 1 where that is past the last; over one not understood (a newer version, not TOML, not UTF-8, too large), at 1. `commit` compares the bytes read (`read_raw`), understood or not. Only a store that cannot be opened is an error: `look` returns it, the session's open says it (`store_unreadable`) and asks nothing, and `approve_user_config` refuses with `approval_unreadable`, naming the file and what to do. `cineris approvals reset` moves an unreadable store aside, as it does a lock (`ResetReport::user_config_set_aside`): it pinned nothing, so moving it lifts nothing. |
| 4 | **Low.** The listing before the password took the store's content as the pin whether or not it was signed, so the keyed listing after it differed and refused every time. | `unchecked_pin` takes content only when it carries a signature. Where the keyed listing still differs, `approve_user_config` gives it back (`UserConfigApproved::Differs`), and `config approve` and `ext disable` show it and ask once more; a second difference approves nothing. |
| 5 | **Low.** The question's proposal carries the file's literal header values, and it was sent to `serve --socket`'s clients, though `attach` refuses it. | The core cannot tell a client's transport (`ClientInfo` says nothing of it, and `cineris-rpc` builds it), so it is said of the core: `CoreOptions::clients_in_process`, `true` by default, which `serve` sets `false`. Its clients are then never asked, at the open or at a look; the open says where to approve (as it did), and a look tells the session once for each content. `security.md` section 4 says that the signed copy keeps the file's literal header values, owner-only, as the credentials file is. |
| 6 | **Low.** No test of the question listing another profile's widening. | A core test and a break. A file whose only widening is in a profile the session does not run asks nothing until that profile runs: nothing in force waits, so the test widens the file too. |
| 7 | **Low (docs).** 08 said `FileAsIs` was the default until the core chooses. | 08 lists the four states and says there is no default: `LoadOptions::new` takes it. |

## How the stores treat a file that is not the person's

The brief asked to mirror the other signed stores. They differ, and from this one:
- **`pins.toml`** never refuses for its revision: `revision.saturating_add(1)`. A file it does not understand is an error at `propose`, and a reset leaves it as it is, since what it pins (held) keeps gates.
- **The stored approvals** refuse at the last revision (`full`), as this store did, and refuse a file not understood.
- **`trust.toml`** refuses a file not understood, and the session's open says so and asks nothing.

This store now overwrites both a foreign file and one not understood, since it gates nothing once unreadable: no pin means the defaults, the narrow side. The other stores keep gates in what they hold, so overwriting or moving them would lift them; the second sub-agent's sweep of them is the place to judge that.

## Tests

The review's four tests pass, and are now in `crates/cineris-core/tests/it/user_config.rs` under these names:

| The review's | Now |
|---|---|
| `review_a_deleted_store_lets_a_providers_destination_through` | `with_the_approvals_open_a_store_that_does_not_check_holds_a_providers_destination` (deleted, unsigned and not understood) |
| `review_the_first_yes_signs_a_destination_it_did_not_show` | `the_first_yes_lists_every_pinned_value_it_signs` (every non-default value the yes signs is listed) |
| `review_a_forged_store_at_the_last_revision_stops_every_approval` | `a_forged_store_at_the_last_revision_is_overwritten_by_a_yes` |
| `review_an_unreadable_store_makes_config_approve_say_nothing_waits` | `config_approve_over_a_store_it_cannot_read_signs_a_new_one_or_says_why` |

Added besides: `the_listing_before_the_password_is_the_one_after_it`, `a_reset_sets_aside_a_store_it_cannot_read`, `the_listing_before_the_password_takes_only_a_signed_approval`, `a_listing_that_changed_since_it_was_shown_is_given_back_to_ask_again`, `the_question_lists_another_profiles_widening` and `a_client_outside_the_process_is_never_sent_the_files_question` (core); `awaiting_a_yes_a_providers_destination_waits` (config); `a_store_that_is_not_the_persons_is_overwritten_by_a_yes` (policy); and the reset's line in `a_reset_says_each_store_it_left_as_it_was` (CLI). The CLI's second ask after `Differs` has no test of its own: it needs a pty run of `config approve` with the file changed between the listing and the password.

## Breaks

In `mutations/signed-approvals-user-config-{loader,store,core}.breaks`: one each for the `AwaitingYes` choice and the providers' exception, the keyless listing's state, a foreign store at the last revision and one not understood (propose and commit), a store error turned into "nothing to ask", the reset's set-aside, the signed-only keyless pin, the listing given back, another profile's widening, and the server's clients at the open and at a look. The existing breaks on the lines that moved were updated.
