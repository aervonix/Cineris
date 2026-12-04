# Step 29, part 3: the review dialog, its signing, `/extend` and `/extensions`

The third of step 29's four pull requests ([../answered.md](../answered.md), "The pull requests"). The person reads a proposal whole in the application, its flagged capabilities first, and approves it with their password or rejects it with a note. The application declares `reviews` and `propose_extension` from this part.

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
  - A yes asks `Approvals::why_not_asked`, then the password with the review's own lines (*sign*, or *choose* with no key set up), and calls `Reviews::sign` with it on a thread of its own. The signature answers the yes; a password that is not the person's asks again; a failure is said and answers a rejection with no note; `Esc` at the password goes back to the review.
  - A rejection takes a note (`e`) that goes to the model as the person's words; `n` and `Esc` reject with none.
  - Without a `Reviews` (`cineris attach`) a review is rejected at once, as is one the program refuses to show, with why said. A review the core withdraws closes its dialog, and one withdrawn while being worded is never shown.
  - `/extend <request>` goes as the command `extend`, the request as its arguments and no input, for the core to expand; with nothing after it, it says how to use it. `/extensions` lists `extensions/status`: each extension with its standing, then what could not be read.
  - **How it is tested:** with a fake `Reviews` and a fake `Approvals`, in `app::state::review::tests` and two tests in `app::tests::commands`, with app-frame snapshots at 60 and 120 columns and of the viewer. Nineteen breaks in `mutations/step-29-dialog.breaks` are each caught.

## Measured

- **Where the second part's bytes went,** from the symbols of the Linux `dist` build (unstripped, `x86_64-unknown-linux-musl`), `main` against the second part's head: of `serde_json`'s +45.4 KiB, almost all is a `Vec` of each new type read from a JSON value, one inlined copy per type (`checks::Test` 8.6 KiB, `ReviewTest` 8.6 KiB, `ReviewCall` 5.0 KiB, `ReviewHook` 4.5 KiB, `ReviewNamed` 4.1 KiB, `checks::Answer` 3.9 KiB, `ReviewFile` 3.7 KiB). It is the cost of each type the method and the tool's input carry, and the tool's tests and the review's tests differ in shape, so neither cut is cheap.
- **Taken in this part:** the tool's argument schema, 10.8 KiB of code as `json!` built it, is JSON text read with `serde_json::from_str`, which the binary has already. A unit test holds the value read to the one `json!` wrote (`the_schema_is_the_text_read`).
- **Left open:** the built-in tools build their schemas with `json!` too, about 40 KiB on Linux ([../../../outstanding/the-built-in-tools-schemas-are-built-with-code.md](../../../outstanding/the-built-in-tools-schemas-are-built-with-code.md)).
