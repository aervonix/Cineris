# Step 29, part 2: the tool, the review question and the approval

The second of step 29's four pull requests ([../answered.md](../answered.md), "The pull requests"). The model proposes an extension with `propose_extension`. The checks of the first part run on it. A client of the person's that can sign is asked, and the person's signed yes writes, pins and loads the extension in the same session. The dialog that asks the person is the third part's: until it lands, the application neither declares the tool nor a client that can review, and only `serve`'s sessions declare it.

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
- **`propose_extension`** (`ext/propose.rs`). It is declared only where a person may review: in `serve`'s sessions (and the application's, from the third part), never in a headless run.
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

- **The full review of the whole diff** (an independent reviewer, before the pull request) found seven things; each is fixed with a test and a break, but the last.
  - **A registration other than the one the person signed was loaded once the cache entry was gone** (the reviewer's test showed it). The signed hash was compared only with a cache entry; with none, the extension was registered from its code and loaded unchecked, so a script that registers otherwise at run time than under the checks, or a report the checks' child forged, came in once the cache was set aside, pruned or removed. What a cache miss registers is now loaded only when its hash is the one signed, and is otherwise held as one that could not be registered, its gates failing.
    - **Two tests from `main` changed with it, once the signed approvals bound the cache to each pin's registration.** `extensions_found::an_approved_extension_the_cache_misses_is_registered_and_the_first_turn_waits_for_it` pinned a made-up registration only to provoke a miss; a miss whose evaluation registers otherwise than what was signed is not loaded, so it now pins what the script registers, with the cache emptied, and still shows the miss said and the first turn waiting for it. The case of a different signed registration is held by `extensions_approving::a_live_registration_other_than_the_signed_one_is_not_loaded`. `extensions_review::a_cached_entry_that_does_not_fit_the_extension_is_not_used` signs each misfitting entry; the misfit is still not taken, and its script is evaluated, but what it registers is not the misfit signed, so it is now expected not to be loaded, and said, where before it was loaded and its entry rewritten.
  - **A prune by another session between the copy and the commit took the new hash's copy and cache entry for good**, since no pin named them yet: an earlier draft of this record said the next session healed it, and nothing did. Once the pin names the hash, the approval writes the copy again, and its settle registers the extension from its code and keeps that, as signed.
  - **The refusal while the approvals are locked (call 12) had no test.**
  - **The application declared `propose_extension`, which no client of it could answer until the third part's dialog,** so each of its sessions sent the definition's 2,079 bytes for nothing. It declares the tool from the third part, with the dialog; until then only `serve`'s sessions do.
  - **The project's trust was read with a key opened after the session opened,** where call 10 and 12-extensions say it stays as the session opened. It is read with the key as the session opened.
  - **The model was told the folder was written when it could not be.** The result says so only when it was.
  - **A registration at a cache miss waited for its hash alone,** not for an older version's thread being stopped (design section 5). It waits by where the extension was found and its name, as a start to load it does (`cineris_ext::engine::register_found`).
  - **Left as it is: two approvals of one name close together can leave the folder at the first and the pin at the second,** since the folder is written after the store's lock is let go. The extension is then held, its gates failing, until it is approved again: it fails closed, as the design accepts. `destination` outside the home folder is written as the system writes paths; its documentation now says so.

- **From the signed approvals' review: `Entry::hash` mapped an entry that failed to serialize to `null`,** so every such entry would have shared one hash. Nothing in an entry can fail to serialize (strings, flags, integers, lists and JSON values), so a `Result` would have had an error path no test could reach. The value it hashes is now built field by field, with nothing that can fail. Two tests hold it: the value equals the one the entry serializes as, and every field changes the hash. The fixed hash is unchanged, and the signature too.

## Breaks

Each list was run whole on a hosted Linux runner at the commit that settled the full review, `cargo xtask mutate <list>` through the `try` workflow:

| List | Breaks | Did what the list expects |
|---|---|---|
| `mutations/step-29-tool.breaks` (the tool, its refusals, the review question) | 26 | 26 |
| `mutations/step-29-approval.breaks` (the approval's order, the copies, the settle, the key read at each look, the signed registration) | 29 | 29 |
| `mutations/step-29-reload.breaks` (the engine's wait by extension) | 6 | 6 |

Four of step 28's breaks whose code the second part moved (`pinned-missing-entry-left-out`, `pinned-registered-from-the-folder-now`, `a-never-registered-extension-holds-every-gate`, `an-unregistered-extension-is-not-known`) were moved with it, and each is still caught.

## Measured

- **`propose_extension`'s definition is 2,079 bytes, as the model is sent it, against about 400 tokens estimated.** That is about 693 tokens by the harness's own estimate of 3 bytes a token. Most of it is the description, which teaches the manifest and the tests the checks hold a proposal to.
  - **Where it costs:** it is in the prefix only of the sessions that declare the tool, and does not change there.
  - **Kept, as the maintainers settled (call 13):** a shorter text would cost more in proposals that fail their checks than it saves.
  - **To repeat:** `cargo xtask test -p cineris-core -E 'test(=proposing::a_signed_proposal_is_written_pinned_and_called_in_the_same_turn)' --no-capture` prints it.

- **The binary's size,** the `dist` build, against `main` at the same commit:

  | System | Size | Budget | Against `main` |
  |---|---|---|---|
  | Linux (`x86_64-unknown-linux-musl`) | 18.72 MiB | 20 MiB | +228.0 KiB: `cineris_core` +62.3 KiB, `serde_json` +45.1 KiB, `cineris_protocol` +27.7 KiB |
  | Windows | 22.96 MiB | 25 MiB | +327.5 KiB |

  - **Against the estimate:** with the first part's (+304 KiB and +417 KiB), the step has added about 532 KiB on Linux and 745 KiB on Windows. The raised estimate is about 0.6 to 0.9 MB for the whole step ([../answered.md](../answered.md), section 9). Windows is near its top with two parts to come, among them the third part's dialog, which the design counted as most of the step's size, so the estimate is likely to be passed. The budgets hold with room (Windows 2.04 MiB under its own), and the maintainers have been told.
  - **To repeat:** `cargo xtask size --check --against-main`.
- **The tiers on Windows,** both trees on one hosted runner (6.0 ms a process start), the median of 5 runs each:

  | Tier | This part | `main` | Change | Budget |
  |---|---|---|---|---|
  | 1, unit | 16.4 s (3,928 tests) | 17.9 s (3,920) | −1.5 s | 25 s |
  | 2, integration | 45.7 s (2,141 tests) | 45.8 s (2,103) | −0.1 s | 40 s |
  | 3, system | 86.5 s (310 tests) | 87.2 s (310) | −0.7 s | 90 s |

  The 38 new integration tests cost nothing measurable in tier 2. Tier 2 is over its budget on `main` as well. To repeat: `gh workflow run try --ref <branch> -f os=windows -f command=test -f against=main`.
- **Start-up and the first frame:** untouched by design, not measured. Nothing of this part runs before the first frame. At a session's first look the finding adds one hash of each of the user's cache entries whose pin holds a signed registration, off the first frame, and the application does not declare `propose_extension` yet.

## What Windows showed

The dependents' tests of `cineris-ext`, every test of this part among them, passed on a hosted Windows runner at the commit that settled the full review. The Windows tiers above passed. Nothing failed there that passed on Linux.

- **Not tested on Windows:** what is at the destination when it is a link. The test (`a_link_at_the_destination_is_named_as_a_link`) is Linux-only, since making a link on Windows needs a right a runner's account may lack. The code reads it the same way on both systems: `symlink_metadata`, which on Windows also takes a junction as a link.

## Open items

- [script-hooks-keyed-by-an-extensions-name-alone](../../../outstanding/script-hooks-keyed-by-an-extensions-name-alone.md), for step 32, from the early review.
- [the-found-pipelines-project-trust-read-is-never-reached](../../../outstanding/the-found-pipelines-project-trust-read-is-never-reached.md), for a small-fix session: step 28's `project_trust` is never called, as on `main`, so a break of it could not be caught and was dropped.
