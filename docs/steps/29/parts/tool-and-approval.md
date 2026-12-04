# Step 29, part 2: the tool, the review question and the approval

The second of step 29's four pull requests ([../answered.md](../answered.md), "The pull requests"). The model proposes an extension with `propose_extension`. The checks of the first part run on it. A client of the person's that can sign is asked, and the person's signed yes writes, pins and loads the extension in the same session. The dialog that asks the person is the third part's: until it lands, the application declares no client that can review, and only `serve`'s clients can.

## What was built

- **The protocol:**
  - `ClientCapabilities.reviews`, which a client declares when it can sign a review;
  - `extension/review`, the server's request for it, carrying:
    - the proposal's files whole, and their hash;
    - the folder a yes writes, what is there now (nothing, a link, a file, a folder at a hash, or something that cannot be read) and, for a change, the version the person's pins approve, with its files from the approved copy;
    - the user's pins to sign (`ApprovalProposal::UserPins`) and their summary;
    - what the script registered;
    - each test, with its calls.
  - **Data, not sentences:** the request carries data and no words, for the front end works out what it shows from what it is given. The answer is `approved`, a `signature` and a `note`, and the schema requires a signature with a yes.
  - The golden case `srv-6`, and every kind of what is at the destination in the values file.
- **`propose_extension`** (`ext/propose.rs`). It is declared only where a person may review: in the application's sessions and `serve`'s, never in a headless run.
  - **Its effect and scheduling:** its effect is the extension's own, so a `deny` rule refuses it; it runs alone.
  - **Refused at once, before any check,** with nothing written:
    - at `read-only`;
    - with no client of the person's that declared `reviews`;
    - while the person's approvals are locked (call 12).
  - **Its name is checked next:**
    - it must be a folder's name, and the manifest's;
    - it may not be an MCP server's of the session, nor a project's extension's;
    - it may not differ only in case from one of the user's own;
    - a proposal the person rejected is not asked again.
  - **Then the checks run in their child.** A failure goes back to the model with its reason.
  - **Then the review is put** to the session's user clients that declared `reviews`, and only one answer is taken.
    - A yes counts only with a signature by the person's open key over exactly the proposal asked; otherwise the question stays open.
    - A rejection's note is quoted to the model as the person's words.
    - When the person's pins moved under a yes, the review is asked again with a fresh proposal, at most three times.
- **The approval** (`ext::approving::SessionApprove`), in the order the design gives:
  1. the approved copy and the registration cache's entry;
  2. the pin committed, the store checking the signature and that nothing moved;
  3. the folder written;
  4. the session settled at once, under the lock a turn's start takes, so that the new tools are callable in the same turn.

  **It fails closed:**
  - a refused commit writes no folder;
  - a folder that cannot be written after the pin holds the extension, with its gates.

  **The approved copies:**
  - are kept at `<state dir>/extensions/approved/<hash>`, owner-only, written without following a link;
  - are pruned with the cache against every pin, and never while a store cannot be read;
  - `cineris ext add` keeps one of what it pins too.
- **A reload leaves no moment without a gate:**
  - an extension loaded again is added, never withdrawn first;
  - a held one approved again is released in a fixed order of locks;
  - the engine's wait is keyed by the extension's source and name, so that a new version's hash does not leave the old runtime uncounted.
- **The person's key is read at each look** (call 10), so that the approvals opened in the middle of a session count at once:
  - only the open key counts;
  - an extension that starts counting loads with no gap in its gates;
  - its prompt text waits for the next epoch.
- **The signed registration is taken at load and no other** (from the early review): a registration cache entry whose hash is not the one the person signed in the pin is missing, and the extension is registered again from its approved code. 12-extensions says so.
- **The tests:**
  - `crates/cineris-core/tests/it/proposing.rs`, with the end-to-end test: the proposal, the checks, nothing on disk, the signed yes through the session's own approval, the folder written as shown and pinned by the person's key at the hash shown, and the new tool called through `tool_call` in the same turn;
  - `extensions_approving.rs`, for the approval's order, its failures, the reloads and the key read at each look.

## The reviews

- **The early review of the path into the permission engine and the registry** (an independent reviewer, the maintainers' ask) answered eight questions.
  - **Sound:**
    - nothing is written, pinned, cached or loaded before a valid signature over exactly the proposal shown;
    - only the session's own person's clients may answer, once;
    - what is written is the snapshot shown;
    - paths cannot leave the user's folder, and no built-in tool can be shadowed;
    - every step of the approval fails closed, and reloads keep their gates;
    - capabilities come from the manifest shown;
    - the new tool goes through the permission engine as any extension's does.
  - **Fixed, each with a test and a break:**
    - a name differing only in case from one of the user's own extensions was put to the person, and a yes would have replaced it on Windows, or had both refused elsewhere;
    - the request did not say what a yes replaces, nor carry the approved version for a change;
    - the pin's signed registration was not compared at load, so that a rewritten cache could change a tool or drop a gate;
    - the model was told a new command without its extension's name;
    - two sentences said more than was so (after a refused commit, and after work that did not finish).
  - **Left as they are, with their reasons, as the maintainers agreed:**
    - **The session's script hooks are keyed by an extension's name, not its source and name.** A user's extension approved under the name of a project's extension that is held could release the project's held gates until the end of that settle. Reaching it needs the model to remove the project's folder before proposing, restore it before the yes, and the person's yes. It is an item for step 32: [script-hooks-keyed-by-an-extensions-name-alone](../../../outstanding/script-hooks-keyed-by-an-extensions-name-alone.md).
    - **An MCP server named in another case, added between the check and the yes, is kept apart in the registry.** Its tools and the extension's have different names, so nothing is shadowed.
    - **A prune by another session between the copy and the commit is healed.** The next session writes the copy again and registers the extension from its approved code.

## Measured

- **`propose_extension`'s definition is 2,079 bytes, as the model is sent it, against about 400 tokens estimated.** That is about 693 tokens by the harness's own estimate of 3 bytes a token. Most of it is the description, which teaches the manifest and the tests the checks hold a proposal to.
  - **Where it costs:** it is in the prefix only of the sessions that declare the tool, and does not change there.
  - **Kept, as the maintainers settled (call 13):** a shorter text would cost more in proposals that fail their checks than it saves.
  - **To repeat:** `cargo xtask test -p cineris-core -E 'test(=proposing::a_signed_proposal_is_written_pinned_and_called_in_the_same_turn)' --no-capture` prints it.
