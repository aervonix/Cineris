# Step 29, part 3: the review dialog, its signing, `/extend` and `/extensions`

The third of step 29's four pull requests ([../answered.md](../answered.md), "The pull requests"). The person reads a proposal whole in the application, its flagged capabilities first, and approves it with their password or rejects it with a note. From this part the program declares `reviews` for the application, and the application's sessions declare `propose_extension`.

## The design, as built on

The design is the step's ([../answered.md](../answered.md), sections 3, 4 and 6, and call 12). What this part settles in building it:

- **The program words the review, the interface draws it.** `cineris-tui` sees neither the core nor the policy, so the program gives the application a `Reviews`, as it gives it an `Approvals`.
  - **`Reviews::shown`** works out what the dialog shows from the request's files alone: their hash, checked against the request's; the manifest in the approval's words (`found::in_words_where`); the broad capabilities (`cineris_ext::broad`); the section 7 text; for a change, each file's diff against the approved version; and every file whole, each character that acts unseen written as its escape, with a count per file. It refuses a request whose files do not hash to its hash, or whose proposal does not pin exactly that hash and registration.
  - **What the request says in words of its own is not drawn.** What it registered is the server's report, quoted as its author's words; a false one is refused at load (part 2).
  - **The work runs off the interface's thread,** as every approvals call does: a diff of 256 KiB is not a frame's work.
- **The yes is the password, in one call** (`Reviews::sign`, on the call's own thread). The key the password makes signs the proposal the request carries, rebuilt into its statement as the store makes it.
- **A review put while the approvals are locked carries no proposal** (call 12). The core puts it so only where a front end in its own process can open them (`CoreOptions::unlocks`, the application's), and refuses at once elsewhere, as in part 2, so that over `serve` and `attach` nothing unlocks.
  - At the yes, in the same call: the key the password makes (or sets up, with no key yet) opens the core's approvals; the core makes the proposal for that pending review (`Core::propose_review`, which no RPC method reaches); the call checks that it pins exactly the files shown; and the key signs it.
  - **The password and the key never leave that call,** and the password is asked once.
  - The answer is the signature, which the core checks against the proposal it made. A proposal the pins moved under asks again, now with a proposal, as any review is asked again.
- **The dialog** (`Asks::Review`) opens in the viewer, the flags first, then the manifest in words, what it registered, the section 7 text, the tests, the diffs, and every file whole. Approving is offered only once every row has been on screen (the rewind dialog's `seen_whole`, started again when the width changes). Rejecting takes a note, which goes to the model as the person's words.
- **`/extend <request>`** is a built-in command the core expands, as a custom command is: the harness's line asking for an extension proposed with `propose_extension`, then the request as the person typed it. `/extend <name> <request>`, which marks an extension for the `source` read, is part 4's, with the read.
- **`/extensions`** lists the session's extensions with their standings (`extensions/status`). Reviewing a held one is part 4's.

## What was built

- **In the application.** `cineris-tui` answers `extension/review` with a dialog of its own, `Asks::Review`, drawn from what the program's `Reviews` worded and never from the request's own words.
  - `Reviews::shown` runs on a thread of its own, which wakes the loop.
  - The dialog then opens in the viewer, with its search: the flags first as warnings, what a yes replaces, then the sections in the program's order.
  - A file's and a diff's lines keep a numbered row, and a line too long for the width goes on below with its number blank. A diff's line is coloured by its first character, and a section whose unseen characters are written as escapes is flagged with their count.
  - Approving is offered only once every row has been on screen, in the dialog or the viewer, at the window's width; a change of width starts the reading again. It is offered only where the program gave `Approvals`.
  - A yes asks `Approvals::why_not_asked`, then the password with the review's own lines (*sign*, or *choose* with no key set up), and calls `Reviews::sign` with it on a thread of its own. The signature answers the yes; a password that is not the person's asks again; a failure is said ("Your yes was not signed: …", which reads before the program's words whether they give why or say the review is put again) and answered as a failure; `Esc` at the password goes back to the review.
  - A rejection takes a note (`e`) that goes to the model as the person's words; `n` and `Esc` reject with none.
  - **An answer that is not the person's says so.** Every answer the application gives without the person's choice sets the response's `failed` to why, in the program's words, with `approved` false and no note, so that the core does not take it as their no: a review without a `Reviews` (`cineris attach`), one the program refuses to show or fails at inside, approvals that may not be asked here at the yes, a failed signing, and a call no thread can be made for. The person's `n`, `Esc` and note never set it, and a rejection pressed while a yes is signed stays their no when the program's failure comes after it; that failure is then not said either. A review the core withdraws closes its dialog, and one withdrawn while being worded is never shown.
  - `/extend <request>` goes as the command `extend`, the request as its arguments and no input, for the core to expand; with nothing after it, it says how to use it. `/extensions` lists `extensions/status`: each extension with its standing, then what could not be read.
  - **How it is tested:** with a fake `Reviews` and a fake `Approvals`, in `app::state::review::tests` and two tests in `app::tests::commands`, with app-frame snapshots at 60 and 120 columns and of the viewer. Nineteen breaks in `mutations/step-29-dialog.breaks` are each caught.
  - **What the early review changed.**
    - A review's sections are wrapped once for each width and kept on its dialog. The dialog draws its few head rows fresh and fits over the kept sections, and the viewer shows them whole. A frame of a proposal at its cap now costs about 0.02 ms in the viewer and 0.1 ms inline after a note's key, where it cost 57 ms and 93 ms (a release build, at 120 by 50, with a 256 KiB file and a 5,957-line diff, on a busy machine).
    - While a yes is being signed, only the plain rejection is offered, since a note begun then was overtaken by the signature.
    - A change of width takes away at once what was offered at the old width.
    - `Ctrl+O` right after leaving the viewer reopens it.
    - A review withdrawn while its password is asked closes the password ask. The trust and held-tool questions still leave theirs open, which is another step's to change.
    - A call for which no thread can be made is answered as a failure, a show's and a signing's, each said.
    - Thirteen breaks more; with the two of `failed`, 34 in all, each caught.
  - **At a terminal:** two `sys_` tests in `crates/cineris-cli/tests/system/review.rs` run the real binary in a pseudo-terminal, keys sent with `send_key`. The scripted model proposes a one-tool extension; the review opens in the viewer and is read to its end; then either `y` and the password, after which the extension is written to the user's folder as shown and the turn goes on, or `e` with a note, after which nothing is written and the note reaches the model. They found a fault from the signed approvals: with a key set up and no password asked at the open, what a person typed at the first frame was thrown away with what was typed while the program started, and the tests' request never reached the input box in 13 of 20 runs on a hosted Linux runner. It is fixed in a pull request of its own, ahead of this one ([the third small fixes](../../small-fixes-3/parts/type-ahead.md)); with it, both tests passed 20 times of 20 on each system.
  - **A cost that was over its budget (rule 11), and is now off the frame.** Making a review's rows for a width costs 35 to 62 ms at the proposal's cap. As first built, it was paid once on the interface's thread: on the frame where the review first appeared, and on the first frame after a resize. Every frame after a key, signing included, was well inside the 2 ms of [the budgets](../../../performance-budgets.md), so the key-to-frame budget held, but such a frame was a visible pause. As the maintainers settled, the rows are now made on the review's own thread:
    - the call that words the review makes them for the width at the time, so that the first frame finds them made;
    - a frame at another width, or after the look changed, asks one call for them, and no other while it is out, however often the width changes;
    - rows made with a look that has changed since are not kept;
    - until they come, the dialog and the viewer say the review is being laid out, approving is not offered, and what the viewer shows does not count as read;
    - a failure to make them ends the review as the program's failure, never the person's no.

    Three tests in `app::state::review::tests` hold this, and no rows are made on the interface's thread in any of them. `perf_a_reviews_frames_at_the_cap`, ignored, times the frames at the cap in a release build and holds each to one frame at 60 a second, and the keys' frames to 2 ms at the 99th percentile. Nine breaks take the place of the one that held the rows to one making per width: 42 in all, each caught.
- **In the program.** `cineris-cli`'s `review` module implements the application's `Reviews`, from what `cineris-core` reads of a review's files (`Core::review_read`, in `ext/review.rs`, since the program sees neither the extension engine nor the policy).
  - **One check, before anything else, in both `shown` and `sign`:** the files the review names, hashed as the registry hashes them, against the hash it names; where it carries a proposal, that the proposal is exactly one pin of the person's own, of the extension's name, at that hash, with the registration shown, and exactly what the person's pins' store proposes now for that one approval, worked out afresh with their open key (`Core::pins_now`): no other pin, held list or revision; and, for a change, that the files it is diffed against hash to the approved version it names, and that this is the version the pins approve. A review carrying a proposal is shown only with the approvals open, as the core that put it had them. `sign` checks again once the key is open, and signs only the statement the checked proposal gives.
  - **What else a yes changes** is worked out from the pins as they stand with the person's open key against the proposal's next file, never from the request's `summary` nor from the store's summary lines: each entry the held list gains (a pin of a set that does not count with the key, moved there), in the store's words; each held entry it loses other than this extension's own; and each pin of the signed set that goes. A held entry kept as it is is no change, since a yes approves nothing of it: it is said apart, as a plain line ("1 other entry stays held, as it is"), in the section and not above the password. The changes are shown in a section before the files and above the password.
  - **What it shows, in order:** what the extension may do, the flags first; what it registered, each tool's schema as data, escaped; what it adds to the system prompt; its tests; for a change, each changed file's diff (with `similar`, three lines of context); and every file whole, the main module first. Each character that acts unseen is written as its escape and counted per file (`cineris_base::visible_counted`); a tab in a line's indentation is drawn as spaces, and a carriage return before a line feed is dropped, neither counted, and a tab after the indentation is its escape, counted, so that `"a\tb"` does not read as `"a    b"`. A file whose only change is how its lines end says so, with the counts. The password's lines name what is approved, the flags first.
  - **While the approvals are locked** (call 12), a core whose front end can open them (`CoreOptions::unlocks`, set only by the application) puts the review with no proposal, after the same checks. At the yes, the application's key opens them and the core, asked in its own process (`Core::propose_review`), makes the proposal, gives it to the open question for the signature's check, and keeps the store's own for the commit, in the session's slot for it (the tool runs alone, so a session has at most one). A yes before that is refused, and the question stays open. Such a review shows no diff, and says why: the version the person approved is not known until their approvals are open, nor what else a yes changes, and nothing it says claims to know what the pins approve. When the password opens them and the approval would change more than this one pin (as above: a held entry kept as it is does not count, so a review is put again only when, for example, the set does not count with the key and its pins move to the held list), which the review could not show, nothing is signed: the application has the core put the review again (`Core::review_again`, a mark in the session's slot for that hash and that answer only), says what else it would change and that the person will be asked for their password once more, and answers with a failed answer (`ExtensionReviewResponse::failed`), which the core never counts as their no (it counts toward the asks a call makes, as pins that moved do). **A change of a version they approve, proposed while the approvals are locked, asks twice:** the review showed no diff, so at the yes it is put again with its diff, the password asked once more. So is any review whose pins moved between its showing and the yes (another session of the person's approved something meanwhile), as they stand then. Any other failure to show or sign is answered with `failed` and the front end's words: the call ends with them, quoted as the front end's, nothing written and nothing recorded as rejected; a plain no is the person's, and takes and ignores any mark. The last refusal of a call put again as many times as it may be says how many times it was put and why each could not be kept. The review is put again with its proposal and what it changes, and the person types their password again: neither the key nor the password is kept between the two. `serve` and `attach` never put one: only the application sets `unlocks`, apart from the options a server shares (`server_options`).
  - **The protocol:** the request's proposal became optional, and its `registered` gained everything the registration's hash covers (each tool's input schema and `read_only`, each command's arguments, each hook's time limit), without which a front end could not hold what it signs to what it shows. No release has carried `extension/review`, so this corrects an unreleased method and is not a new protocol version; the golden transcript changed because the contract did.
  - **`/extend`** is a built-in the core expands only where the tool's own checks before any other would let a review be put: a session that declares `propose_extension`, not at `read-only`, with a `user` client that declared `reviews`, and the approvals open or the core able to open them at the yes (`unlocks`); elsewhere it says why in the tool's words. It is matched in any case, as the application matches it: the harness's line, then the request. It is not listed among the commands, and a user's own command of that name is listed as not used.
  - **How it is tested:** the core's locked path end to end (`proposing`: the review with no proposal, signed once the core proposes; a yes before that refused; `propose_review` refused for another hash or session, and while locked, which the types already rule out; a review that would also carry a pin as held put again and signed the second time; a plain rejection recorded; the mark for one answer only; a failed answer not the person's no; a marked open review put again; a plain no over a mark; the last refusal counting the asks), `/extend` where the tool is declared and where it is not, and where its checks would refuse a review, the server's options without `unlocks`, and the program's checks, escapes, diffs, line endings, tabs, what else a yes changes (a held entry kept as it is signing at the first yes; pins that moved since shown, and a change proposed while locked, put again) and password lines in `review::tests`. Thirty-three breaks in `mutations/step-29-signing.breaks` are each caught.

## Measured

- **Where the second part's bytes went,** from the symbols of the Linux `dist` build (unstripped, `x86_64-unknown-linux-musl`), `main` against the second part's head: of `serde_json`'s +45.4 KiB, almost all is a `Vec` of each new type read from a JSON value, one inlined copy per type (`checks::Test` 8.6 KiB, `ReviewTest` 8.6 KiB, `ReviewCall` 5.0 KiB, `ReviewHook` 4.5 KiB, `ReviewNamed` 4.1 KiB, `checks::Answer` 3.9 KiB, `ReviewFile` 3.7 KiB). It is the cost of each type the method and the tool's input carry, and the tool's tests and the review's tests differ in shape, so neither cut is cheap.
- **Taken in this part:** the tool's argument schema, 10.8 KiB of code as `json!` built it, is JSON text read with `serde_json::from_str`, which the binary has already. A unit test holds the value read to the one `json!` wrote (`the_schema_is_the_text_read`).
- **Left open:** the built-in tools build their schemas with `json!` too, about 40 KiB on Linux ([../../../outstanding/the-built-in-tools-schemas-are-built-with-code.md](../../../outstanding/the-built-in-tools-schemas-are-built-with-code.md)).
- **This part's size,** `dist` builds on hosted runners against `main`, with the second part beneath it (measured at the commit before the last rebase onto `main`, which brought only `xtask` and the workflow):
  - Linux (`x86_64-unknown-linux-musl`): 18.91 MiB of 20 MiB, +372.0 KiB with the second part, which alone was +228.0 KiB: this part about +144 KiB. The crates that grew most: `cineris_core` +79.5 KiB, `serde_json` +52.3 KiB, the standard library +48.1 KiB.
  - Windows: 23.20 MiB of 25 MiB, +495.0 KiB with the second part (+327.5 KiB alone): this part about +168 KiB.
  - The step's estimate was raised with them ([../answered.md](../answered.md), section 9).
- **The tiers.**
  - **Linux 22.04 runner, with both parts:** unit 79%, integration 76%, system 77% of their budgets.
  - **Windows, against `main` on one runner, the median of five rounds:**

    | Tier | Both parts | `main` | Change | Budget |
    |---|---|---|---|---|
    | 1, unit | 24.7 s | 23.9 s | +0.7 s | 25 s |
    | 2, integration | 61.1 s | 58.0 s | +3.1 s | 40 s |
    | 3, system | 113.9 s | 113.3 s | +0.6 s | 90 s |

    - Of tier 2's +3.1 s, `cineris-core` is +2.83 s, mostly the second part's tests of proposing, and `cineris-tui` +0.15 s. Tier 3's two new tests are this part's terminal tests, +0.4 s each.
    - `main` is already at 145% of tier 2 on Windows ([../../../outstanding/windows-tier-2-at-its-budget.md](../../../outstanding/windows-tier-2-at-its-budget.md)). The two parts take it to 153%, past the one and a half times at which CI fails. This was said to the maintainers, who judge it with the item.
- **A review's frames at the proposal's cap** (`perf_a_reviews_frames_at_the_cap`, a release build on hosted runners), in ms:

  | | Linux | Windows |
  |---|---|---|
  | The first frame, which opens it in the viewer | 5.61 | 4.52 |
  | A scroll's frame, at the 99th percentile | 0.045 | 0.056 |
  | A note key's frame, at the 99th percentile | 0.144 | 0.163 |
  | The frame right after a resize | 0.086 | 0.115 |
  | The first frame after the rows came | 0.147 | 0.163 |
  | The rows, made on their thread (no frame waits for them) | 50.2 | 53.3 |

  The first frame was 35 to 62 ms before the rows moved to the review's thread. It still joins the head and the rows whole for the viewer, which takes about 5 ms once, within one frame at 60 a second. Every other frame is well inside 2 ms.
- **Stress at this part's head** (before the last two rebases onto `main`, which changed tests, `xtask` and the workflow only):
  - `cineris-tui`: 300 rounds on Linux. On Windows, 202 rounds before the runner's job limit stopped it. Every test passed every time.
  - The core's proposing tests: 300 rounds on each system.
  - The program's review tests, its two terminal tests among them: 20 rounds on each system.
- **On Windows:** nothing in this part is built for one system alone, and its tests run on both, the terminal tests under ConPTY. The breaks were run on Linux only; none of them is in code that only one system builds.

## Where this part stands (2026-12-05)

Opened as a draft, to merge after the second part, which waits for the signed approvals' parts.

- **Built, reviewed and fixed:**
  - the dialog, `/extend`, `/extensions` and the review's signing, with the unlock before a locked review;
  - the full independent review's findings: the answer's `failed` field, the terminal tests, a locked change put again with its diff, and `/extend` offered only where a review can be put;
  - after a pause on 2026-12-04, the review's rows made on its own thread, as the maintainers settled (above, "A cost that was over its budget").
- **The fault the terminal tests found** is fixed on `main` in the third small fixes.
- **Checked** at this part's head, with the second part beneath it, on `main`:
  - `cargo xtask ci`, and `cineris-tui`'s 891 tests;
  - the dialog's 42 breaks, each caught;
  - the stress, the frame-time test, the sizes and the tiers ("Measured", above).
