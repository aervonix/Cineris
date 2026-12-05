# Step 29, the close: the fourth pull request's own work

The fourth pull request is built in three parts:
- the hand edit's review ([hand-edits.md](hand-edits.md));
- the `source` read, `/extend <name>` and `ext add`'s diff ([source.md](source.md));
- this page, the close.

This page records what was done beside the two parts: the size cuts, the tests the done criteria still lacked, the pages, the independent review in two rounds with the maintainers' sweep, the step's break lists put together, and the close's runs. The step's report is in [../answered.md](../answered.md), from "What step 29 built".

## Two size cuts

The maintainers asked for cheap savings in the fourth pull request, with sizes before and after. Both cuts change no behaviour.

- **`Entry::hash` builds its objects with one function.** Each object used to be collected from an array of its own length, which put a sort in the binary for each of the three lengths, about 13 KiB. Inserting the fields one by one gives the same value, since the hash sorts the keys itself. The golden hash test holds it.
- **`propose_extension` reads its `tests` from text.** The argument is read from its JSON text with `serde_json::from_slice`, as the checks' child reads it. The binary then has one reader of a test, not a second one from a JSON value, about 15 KiB. The error the model is told drops serde's "at line … column …", which would name a place in a text the model never wrote. That is shown by `ext::propose::tests::tests_that_are_not_tests_are_refused_without_a_place`.

**The Linux `dist` build** (the `gnu` target the size tool builds locally):

| | Bytes |
|---|---|
| Before the cuts, with the third part and the `source` part | 20,123,256 |
| After both cuts | 20,086,968 |
| Saved | 36,288 (35.4 KiB) |

By crate: the standard library −13,958, `serde_json` −12,538, `cineris_ext` −5,754, bytes in no symbol −4,166, `cineris_core` +128. To repeat: `cargo xtask size --at COMMIT --breakdown`, at each side.

## The tests the done criteria lacked

**"Without the declared tool list changing":** the end-to-end test `proposing::a_signed_proposal_is_written_pinned_and_called_in_the_same_turn` now holds each of the turn's three requests to the first. It compares each tool's name, description and schema, and checks that none of the extension's tools is declared. The new tool is reached through `tool_call`.

**"Comes back to the agent with the reason":** `proposing::a_proposal_that_fails_its_checks_comes_back_to_the_model_with_the_reason` has two proposals.
- One has a syntax error in `main.js`, and one has a test that expects 2.
- Both tool results are errors saying the proposal did not pass its checks, so the person was not asked. The first names the file and its line, and the second what the test got.
- No review is put, and nothing on disk changes.

## The pages

- **[12-extensions.md](../../../architecture/12-extensions.md):**
  - The review's items 3 and 5 now say what was built: approve and sign, or reject with a note; "edit" left out; "approve for this project" an item.
  - A new paragraph, "Changes and hand edits, as built in step 29's fourth pull request", covers the hand edit's review, the `source` read, `/extend <name>` and `ext add`'s diff.
- **[06-permissions-and-sandbox.md](../../../architecture/06-permissions-and-sandbox.md):** "A read of an extension's approved files".
- **[05-tools.md](../../../architecture/05-tools.md):** `propose_extension`'s row names `source`.
- **[09-tui.md](../../../architecture/09-tui.md):** `/extend <name>`, `/extensions`' offer of a review, and a hand edit's review.
- **[security.md](../../../security.md):** the self-written extensions row.
- **Two new items:**
  - [a-changed-extension-that-holds-a-gate-is-told-twice](../../../outstanding/a-changed-extension-that-holds-a-gate-is-told-twice.md), for step 32, as the maintainers settled, not fixed here;
  - [the-trust-question-shows-no-diff-of-a-projects-changed-extension](../../../outstanding/the-trust-question-shows-no-diff-of-a-projects-changed-extension.md).

## The independent review, first round

A reviewer read the whole pull request against the design and wrote failing tests for the first two findings:

| # | Finding | Fixed |
|---|---|---|
| 1, high | `turn/start` admits `user` and `supervisor` clients, and `/extend <name>` marked the turn whoever sent it. A supervisor could therefore spare the person's question on a `source` read | The mark comes only from a `user` client's call. A supervisor's `/extend <name> …` expands as a plain `/extend <request>`. Test `proposing_source::a_supervisors_extend_with_a_name_marks_nothing_and_the_read_is_asked`; break `a-supervisors-extend-marks-its-turn` ([source.md](source.md)) |
| 2, medium-high | "The model proposed it" was remembered by name, so any later version of that name was read unasked, the person's hand edit included | Kept by the approved snapshot's hash. Test `proposing_source::a_later_version_than_the_models_approved_proposal_is_asked`; break `any-version-of-a-proposed-name-is-read-unasked` |
| 3, medium | A hand edit's yes settled the session at once. `extensions/review` runs beside the RPC lane, so that could replace an extension's tools in the middle of a turn | A hand edit's yes commits at once, and settles the session only when no turn runs, under the lock a turn's start takes. Otherwise it settles when a turn next starts with none running ([hand-edits.md](hand-edits.md)) |
| 4, medium | A hand edit's review whose reviewers had all gone stayed open, holding the session's one review | It ends when everyone it was put to has gone, and at the session's end (`Clients::ask_people_once`) |
| 5, low | Missing breaks and tests: the approved version read under a folder's caps, and a yes leaving in place a folder that still holds what was shown | Both added |

**Also fixed:** `ext add` checks "approved as it is already" again after its second read.

**Found sound:** the maintainers asked whether a `changed_outside` review that outlives a turn's end could be answered after the extension changed again. It cannot approve anything but what was shown. The yes is signed over the hash shown, and the folder is written back to that version, so a later change is not approved with it (`hand_edits::a_folder_changed_after_the_read_is_put_back_as_shown`).

## The maintainers' sweep

After the first round the maintainers asked for two searches of the workspace.

**Every other place a turn, command or request takes a person's authority from a client without checking that it is a `user` client.** Every op a supervisor may drive was gone through: session new, open, fork, rewind and undo; turn start and interrupt; compact; set; plan update; verify run; permissions revoke; shutdown.
- **`turn/start`'s `command`:** only `/extend` yielded a mark (finding 1). File commands expand to text, and an extension's command runs at the session's level as any prompt does. `CommandSource::User` says where a command's definition lives, not who sent it.
- **Already `user`-only:**
  - raising a level or loosening what is enforced: `session/new`'s overrides, `session/set`, a profile;
  - accepting knowledge;
  - `extensions/review`.
- **Questions:** supervisors answer only approval questions, within their grant. Every person-only question is put to `user` clients alone: a replaced call's arguments, the `source` read, a held MCP tool, reviews, trust.
- **Socket peers** declare their role, and the socket admits only the user's own processes ([security.md](../../../security.md), section 5). That is the person by design.

**Every other approval in step 29 remembered by name:**
- **Keyed by hash already:** the session's rejected proposals, the review's mark to put it again, the pins, the approved copies and the cache's entries.
- **`/extend <name>`'s mark is by name, for one turn, and is kept.** Within a turn the loaded version changes only through the model's own approved proposal, and a hand edit's yes no longer settles while a turn runs.
- **Script hooks by name** are the existing item [script-hooks-keyed-by-an-extensions-name-alone](../../../outstanding/script-hooks-keyed-by-an-extensions-name-alone.md) (step 32).

## The independent review, second round

A second reviewer read only the fixes. It found no deadlock or lock-order inversion, and no gate that lapses. Its findings were all fixed in [hand-edits.md](hand-edits.md), "Second review round":

| # | Finding | Fixed |
|---|---|---|
| 1, medium | After a yes given while a turn ran, the person was told the extension "stays held". If the edit came during that turn, the version loaded before was still in use | Worded true either way, in the code and the pages: the session keeps what it had, the version loaded before, or the extension held, until a turn starts with none running |
| 2, low | The load can come one turn later than "the next turn's start" | The same wording |
| 3, low | `ext add`'s second check had no test that ran it | The work after the key is one function, tested, with a break |
| 4, low | `verify/run` set the session running without the lock a turn's start takes | It takes it while it marks the run. A `turn.end` hook still running when a settle replaces its extension is stopped as a withdrawal stops it, and only its notice is lost (recorded, not changed: the agent crate is not this step's) |
| 5, low | Nothing showed that the settle holds turn starts off | `hand_edits::a_hand_edits_settle_holds_turn_starts_off`; break `a-hand-edits-settle-lets-turns-start` |

## The breaks, put together

The step's ten lists, one for each part, were put together into [mutations/step-29.breaks](../../../../mutations/step-29.breaks) (`cargo xtask mutate --merge step-29 …`): 254 breaks, 26 of them in code that only one system builds (20 Linux, 6 Windows).

| Part's list | Breaks |
|---|---|
| `checks-lib` | 21 |
| `bare-child` | 23 |
| `wiring` | 22 |
| `tool` | 27 |
| `approval` | 29 |
| `reload` | 6 |
| `signing` | 33 |
| `dialog` | 42 |
| `hand-edits` | 26 |
| `source` | 25 |

Some part records count their list before later parts added to it: `checks-lib` 19, `tool` 26. The table above is the count at the close.

The whole list was run on the runners at the close, shared out among eight runners on each system. Every break did what the list expects except `moved-does-not-ask-again`, which no longer built once the ask returned a result of its own. Its `replace` was corrected, and it is caught ([../answered.md](../answered.md), "The close's runs").

## The close's runs

They are in [../answered.md](../answered.md), "The close's runs", and the pull request's CI in [../ci.md](../ci.md).

## A conflict with a budget

**Windows' tier 2 is a conflict (rule 11).**
- **The measurement:** the step's three open pull requests together add +4.2 s to it, against `main` on one runner (64.2 s against 60.0 s, at 8 ms a process start). All of it is `cineris-core`'s integration tests of proposing, approving, hand edits and the `source` read. Each costs about 0.1 s on Windows, mostly the core and the world a test builds.
- **`main` is over already:** its tier 2 is at 150% of its budget on that runner, the line where CI fails ([the-windows-integration-tier-is-over-its-budget-on-main](../../../outstanding/the-windows-integration-tier-is-over-its-budget-on-main.md)). The step adds about a tenth of the budget to it.

**The recommendation:** merge each of the step's pull requests as the maintainers settled for the second: by hand, when tier 2 is the only job that fails. The tier is brought back under its budget through the item for `main`'s, which owns the whole tier. If the maintainers want the step's share down before that, the refusal tests are the place to fold: each builds a core for one refusal (`hand_edits`, `proposing`, `proposing_source`). How much that would save has not been measured.
