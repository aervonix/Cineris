# Step 29, part 4a: reviewing a hand edit

The first half of step 29's fourth pull request ([../answered.md](../answered.md), "The pull requests"). An extension of the user's whose files changed outside a proposal, by the person or by a program, is held, and the person reviews it as it is now from the application: `/extensions` offers it, the core puts the same review a proposal gets, marked as changed outside one, and a signed yes approves and loads it in the same session. The other half (part 4b) does the `source` read, `/extend <name>`'s mark and `ext add`'s diff.

## The design, as built on

The design is the step's ([../answered.md](../answered.md), sections 3, 5, 7 and 8). This part settles the following in building it:

- **A client method, `extensions/review { session_id, name }`,** for `user` clients only; any other role is refused `role_not_allowed`. It waits for the person's answer and gives it: `approved`, or `rejected` with their `note`, or neither, with `said` saying why nothing was approved. A review that cannot be put is refused with the new code `review_refused`, and the error says why. It runs beside the RPC lane, so an interrupt or a prompt never waits behind it.
- **What it takes:** a user's extension that the session holds, judged at the call as `extensions/status` judges it: `changed`, `not_approved`, or held; and `unjudged` while the person's approvals are locked, since that is how every user extension stands then.
- **What it refuses, before anything is read:**
  - a session with no `user` client that declared `reviews`;
  - approvals that are locked where no front end in the process can open them;
  - a project's extension, which goes through the project's trust question;
  - one that stands approved as it is, one turned off, and one gone;
  - an unknown name;
  - a second review while another one of the session is open, a proposal's included. A proposal waits for the open review; a hand edit is refused.
- **The read and the checks.** The folder is read once with `Snapshot::read_unfollowed`, as `cineris ext add` reads it. Its manifest must name the extension, and each file must be text. The checks are a proposal's checks without tests: parse and registration, in their child.
- **The same review as a proposal's.** The code that asks and acts on the answer is shared (`ProposeTool::ask`). The request carries the files whole, the diff against the approved copy, what is at the destination, what a yes changes, and `changed_outside: true`, with no turn. The locked-approvals path is a proposal's.
- **What a yes does.** It goes through `SessionApprove`, as a proposal's does: the approved copy, the cache entry, the pin, then the folder, then the session settled at once. A held extension's gates are released into its hooks with no gap. The folder step now leaves a folder that already holds the snapshot, as `ext add` leaves one it approves in place, and puts back anything else as shown. A proposal's folder never holds the snapshot before its yes, so for proposals nothing changes.
- **A rejection changes nothing.** Nothing is remembered of it, unlike a proposal's rejection: the extension stays held, and the person may ask again.
- **A hand edit's files are a folder's.** The front end rebuilds the snapshot under the folder's caps (256 files, 1 MiB a file, 4 MiB in all), not a proposal's rules (64 files, ASCII paths). It does the same for the approved version's files, which a proposal or `ext add` approved as a folder. A proposal's own files are still held to a proposal's rules.
- **The notice.** The held user extension's notice says that its files are not the ones the person approved, that it is held until they review them, and how: with `/extensions` in the application, or `cineris ext add <folder>` at a terminal. The gate's notice says the same way back.

## What was built

- **`cineris-protocol`.**
  - New: `ExtensionsReviewParams`, `ExtensionsReviewResult`, the op `extensions/review`, and the error code `review_refused`.
  - `ExtensionReviewRequest` gains `changed_outside`, which is written only when true.
  - The schema and the TypeScript declarations were regenerated.
  - The golden transcript gains six lines: a marked review approved, and a review rejected with a note. The values file gains a result with no answer.
- **`cineris-rpc`.** `extensions/review` is routed beside the lane.
- **`cineris-core`.**
  - `ext/propose/hand_edit.rs` (new) holds the refusals, the read, the checks, the shared ask and the words of the result.
  - The `ProposeTool` gains a lock that keeps one review open at a time, and its ask is shared by both paths.
  - `Core` routes the op and refuses non-user roles.
  - `ext/manage::listed_now` is the judging `extensions/status` already did, now reused.
  - `approving/session.rs` leaves a folder that already holds what was shown.
  - `ext/review.rs` reads a marked review's files under the folder's caps.
  - The notices (`found/pipeline.rs`, `script_hooks.rs`) name `/extensions`.
- **`cineris-tui`.**
  - `/extensions`, after its list, opens a picker offering to review each of the user's held extensions; picking one sends `extensions/review`, and what came of it is said.
  - The review dialog's head says "These files were changed outside a proposal: by you, or by a program, the model's commands included where nothing confines them." when the request is marked.
  - A turn's end no longer closes or drops a marked review, which belongs to no turn; only the core withdraws it, by its id.
- **`cineris-cli`.** `Reviews::shown` and the signing accept a marked review exactly as a proposal's. Its tests section says it has none: the script was parsed and evaluated once to read what it registers.

## Tests

- **Core** (`crates/cineris-core/tests/it/hand_edits.rs`, eight tests):
  - a hand edit held, reviewed, approved and loaded in the same session, its gate held before and after;
  - a rejection leaving it held, and asked again;
  - a folder changed after the read, put back as shown;
  - a folder never approved, reviewed and loaded;
  - each refusal: an unknown name, one approved as it is, a project's, no front end that can sign, approvals locked with nothing to open them, a supervisor and an observer;
  - a second review while one is open.
- **`cineris-tui`:** `/extensions`' offer and pick, and no offer with none held (`app::tests::commands`); the dialog's line, and a turn's end leaving a marked review (`app::state::review::tests`).
- **`cineris-cli`:** a marked review with a file name a proposal may not have, shown, checked against its hash and signed as a proposal's.
- **`cineris-protocol`:** the golden transcript's round trip and coverage, and the values file. **`cineris-rpc`:** the route beside the lane.
- `cargo xtask test --dependents -p cineris-protocol`: 6,837 passed.

## Breaks

`mutations/step-29-hand-edits.breaks` has 19 breaks, one for each rule above. All 19 are caught on Linux and on Windows, each by the tests the list names (a `try` run of `mutate step-29-hand-edits`). The break that leaves a changed folder as it is is also caught by `extensions_approving::a_reload_replaces_tools_and_hooks_with_no_moment_without_a_gate`.

The refactor of `propose_extension`'s ask moved code that eight older breaks named, so they were updated to the code as it is now: five in `step-29-signing`, which now name `ProposeTool::ask`; one each in `step-29-tool`, `step-29-dialog` and `step-28`.

## What the independent review found, and how it is fixed

The independent review of the fourth pull request found two faults in the hand edit's review, and asked for three more breaks.

- **A hand edit's yes reloaded the extension in the middle of a turn** (medium-low).
  - `extensions/review` runs beside the lane, and its yes settled the session at once, under the extensions' lock only.
  - A proposal's call is exclusive, so no extension's tool runs while it reloads (section 6). A hand edit's review belongs to no turn.
  - So a person who edited `probe` while the model called `probe/x`, then approved the review, had its source replaced, and its old runtime stopped under the running call.
  - **Fixed:** a hand edit's yes commits at once: the copy, the cache's entry, the pin and the folder. It settles the session at once only when no turn runs (`Settle::WhenIdle`). It takes the lock a turn's start holds while it looks at the extensions, so that no turn starts meanwhile. That lock is taken before the extensions' lock, in a turn start's order.
  - While a turn runs, the session is settled when a turn next starts with none running, since that start finds the pins file changed. Until then the session keeps what it had: the version loaded before, or the extension held, its gates failing, with no gap (worded so in the second round, below).
  - The result tells the person which: loaded now, or when a turn next starts with none running.
  - `docs/steps/29/answered.md` section 5, `12-extensions.md` and `09-tui.md` say so.
  - **Tests:**
    - `hand_edits::a_yes_while_a_turn_runs_loads_at_the_next_turns_start`: a second call of the old version's tool, its runtime started by a first, waits for its approval while the person approves the hand edit. The call then runs in the old runtime and succeeds, the gate is held throughout, and the next turn's start loads the new version.
    - The first test checks that with no turn running it loads at once.
- **A hand edit's review could stay open indefinitely** (low).
  - Its cancel token was its own, and the review was put as a person's question, which does not end when its askers leave.
  - So a review whose reviewer left, or whose session ended, held the session's one review open: later proposals waited, and later hand edits were refused.
  - **Fixed:** a hand edit's review is put as a request that ends with its askers (`Clients::ask_people_once`). It ends as no answer when no `user` client that declared `reviews` is left in the session, and when the session ends, which withdraws such requests.
  - **Tests:** `hand_edits::a_review_ends_when_no_reviewer_is_left`, where a person's other front end asks, the reviewer disconnects, and the next review is put; and `hand_edits::a_review_ends_with_its_session`.
- **The approved version read as a folder had no break.** `review::tests::an_approved_version_is_read_as_a_folder` (in `cineris-cli`) reads a change whose approved version holds a name a proposal may not have. The new break, which reads it as a proposal's, is caught by it.
- **A folder left in place, not rewritten (the part's question 7).** The first test puts an empty folder of the user's own beside the extension's files, which no snapshot holds. A yes leaves it there, since the folder still holds what was shown. The new break makes the yes write the folder again.

Six breaks were added for these, so the list now has 25. Two of `step-29-tool`'s breaks were updated to the new code: the interrupt's, for `put_review`'s new argument, and the people-only path's.

A seventh break was tried and dropped: one that kept a session's end from withdrawing its open requests. A session ends only once every client has left it, or at a shutdown that withdraws every request first, so a review has always lost its reviewers before its session ends. That break is caught only by the undo's test of the same path, `asking::an_undos_question_put_as_its_session_ends_is_withdrawn_by_the_end`.

All 25 breaks are caught, each by the tests the list names (`mutate step-29-hand-edits --jobs 2`).

## Second review round

The review of the fixes above found one wrong message and four smaller things.

- **"Stays held, its gates failing" was not always true** (medium).
  - A hand edit written while a turn runs is never looked at by the session: no turn has started since, so the old version is still loaded, not held.
  - **Fixed:** the result and the page say, for both cases: "A turn was running, so this version is loaded when a turn next starts with none running. Until then the session keeps what it had: the version loaded before, or the extension held, its gates failing." The words are one constant, `AT_A_LATER_START`, shared by the approval's result and the review's.
  - `answered.md` section 5, `12-extensions.md` and `09-tui.md` say the same.
  - `a_yes_while_a_turn_runs_loads_at_the_next_turns_start` asserts the new words, and the first test asserts their absence.
- **"At the next turn's start" can be one turn later** (low). A turn queued behind the running one starts from the loop and does not look at the extensions. The words "when a turn next starts with none running" cover it, and `answered.md` names the case. No code changed.
- **`ext add`'s second "nothing to do" had no test that bites it** (low).
  - The `Add` arm asks the password from a terminal, so the arm itself cannot run in a test.
  - **Fixed:** what it does after the key, read again, evaluate where the folder changed, and judge "nothing to do" or show the change again, is now one function, `after_the_key`. The arm calls it, and so does `a_change_read_again_as_the_approved_version_is_nothing_to_do`, which asserts that nothing is asked again.
  - The new break `ext-add-read-again-asks-what-is-approved-already` in `step-29-source` is caught by that test.
- **"No turn runs" was not "idle"** (low).
  - `verify/run` marked its turn running without the lock a turn's start takes, so a hand edit's yes could look between the look and the mark. **Fixed:** the run is marked under that lock, held only for the moment of the mark; the checks run after it is let go.
  - **Left as it is: `turn.end` hooks are not waited for.** The agent's `turn_ended` spawns them on a task of their own, which closing the session stops. A hand edit's yes may then settle while such a hook of the edited extension still runs. When the settle replaces the extension's hooks, what of the old ones still runs is stopped, as a withdrawal stops it (step 28; `script_hooks::replace` cancels the old hook's runs). The old runtime is stopped with it. So the old `turn.end` hook ends without adding its notice, and a hook that fails says so as any failed hook does. Only a notice for the next turn is lost; no gate is involved, since `turn.end` only observes. The agent crate is not changed for it.
- **Nothing showed that the settle holds turn starts off** (low).
  - **Tested:** `hand_edits::a_hand_edits_settle_holds_turn_starts_off` holds a hand edit's yes at `BEFORE_THE_LOADED_ARE_PUT`, inside the settle. It shows that the lock a turn's start takes is held then (a `turn/start` would wait for it) and free once the yes is done, and that the next turn finds the new version.
  - The new break `a-hand-edits-settle-lets-turns-start`, which lets the lock go at once, is caught by it.

The hand edits' list now has 26 breaks, and `step-29-source`'s has one more.

## Stress

`stress --count 300` was run on the runners, and no test failed in any iteration it reached. The job's time limit ended the slower ones early:

| Crate | Linux | Windows |
|---|---|---|
| `cineris-core` | 167 iterations | 62 iterations |
| `cineris-tui` | all 300 | 194 iterations |

## Left open, and asked

- **Two notices for a gated hand edit.** A changed extension of the user's that holds a gate is told twice at its session's start: the not-loaded notice, and the gate's notice. Both now name the way back. A build without the engine tells it once, combined. It is an item for step 32: [a changed extension that holds a gate is told twice](../../../outstanding/a-changed-extension-that-holds-a-gate-is-told-twice.md).
- **Before the session's extensions are found** (its first turn), `extensions/review` judges only the user's own extensions, as `extensions/status` does. An untrusted project's extension of the name is then refused as unknown, not as a project's.
- **No review in a build without the script engine.** It is refused, with words, and that build's notice (`without_engine.rs`) is left as it was: it names only the ways out that work there.
