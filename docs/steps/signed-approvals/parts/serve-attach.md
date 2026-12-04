# Signed approvals, part: serve's password and attach's signing

Calls 8, 9 and B of the second pull request ([second-pr-calls.md](second-pr-calls.md)): `serve --socket` can open the person's approvals, the real binary runs the conformance scenarios that sign, and `attach` takes part in signing. It signs only a proposal it builds itself, which closes the residual call 9 would have stated, rather than stating it ([11-rpc-protocol.md](../../../architecture/11-rpc-protocol.md), "Whether a server can keep a signed yes" and "`attach` signs only a proposal it builds itself").

## The rule

- **`serve --socket` at a terminal asks for the approvals' password before it serves.**
  - It takes the terminal first, before the core starts (`approvals::taken_for_the_password`, moved from `headless.rs` unchanged).
  - It asks whenever a key is set up, with something signed or not (`approvals::serves_with`, called by `open_for_serve`). A headless run asks only when something is signed, since it has nothing else to open. A server's signed yeses are typed in `attach` and checked by the key the server's own password made, so a server that asked only once something was signed could never sign the first: after `cineris approvals setup`, or a reset, a person who uses only `serve` and `attach` would be locked out of signing. The maintainers settled this while the part was being placed. It reads no project's entry, since a server has no project of its own.
  - `Ctrl+C` at the prompt ends it with 130, before it serves.
  - With no terminal it runs without the approvals, and says so once on standard error.
  - **`serve --stdio`** always runs without them and says so once. Its standard input and output are the protocol, so it asks no password.
- **The protocol gains two additions.**
  - `ServerCapabilities.approvals_open` is set at `initialize` from the core's own state. It is informative and enforces nothing: a server whose approvals are closed refuses a signed yes all the same.
  - `TrustResource.hash` is the hash a yes pins the resource by: an extension, a hook, an MCP server, or the project rules' pin, which is the same hash on each rule listed. For a resource listed as removed it is the hash it was approved at. It is absent for git and for held-back settings.
  - The schema and TypeScript declarations are regenerated. Two golden values are added: an `InitializeResult` with the capability, and a `TrustRequest` whose resources carry hashes. The golden transcript is unchanged.
- **`attach` signs in its own process, only a proposal it builds itself** (`crates/cineris-cli/src/attach/approvals.rs`, `AttachApprovals`). This applies at a yes to a trust question, and at a held MCP tool's allow, when the yes proposes what it writes.
  - **When a trust question comes, before it is shown** (since the security review of this part, M1), `attach` lists what it asks trust for with its own core over the workspace (`Core::own_trust_resources`): each resource, a hook's command, an MCP server's, an extension's, the rules' text and the held-back settings, with its detail and hash as the in-process question builds them (`assemble::listed`, the same path as a session's question). The dialog shows only that listing, never the server's `resources` or their words. Two things in the dialog still come from the server, and neither is signed. Its heading's root (`request.workspace`) is bound through the proposal: the root and project key the yes signs are shown in `attach`'s own lines before the password, and a proposal of another root or key is refused at the byte comparison. Whether the dialog offers "never for this project" or "keep trusting it" (`request.trusted`) chooses between answers that carry no signature and approve nothing. The claim that the dialog shows none of the server's words holds of what it lists and of what a yes signs. When the server's resources differ from it as a set of kind, name and hash (one added, one left out, one at another hash), the question is answered not now at once, with what differs said, before any yes or password (`same_listing`).
    - **The listing reads the project's entry with no key,** as if its signature were checked (`ProjectTrust::listing_unchecked` in `cineris-policy`), so that a trusted project lists only what is new in it, as the server's core with the key lists it. It approves nothing: its result is a list of resources, and the trust worked out with it is dropped. A session's question never reads the entry so (a break holds that).
  - **At the yes, before the password,** it shows lines its own code derives from the proposal's content: the root and key, the revision, git, each pin's kind, name and hash, and the held list. It never shows the server's summary. Why a derived summary, checked after:
    - the stores cannot be read for a proposal before the password, because a verifier is made only from the key (finding 10);
    - so the summary cannot come from the person's own files before the yes;
    - and the check after the password makes what was shown exactly what is signed.
  - **After the password,** it makes the key with `Core::person_key`, which refuses a password that is not the person's, so the dialog asks again. Then it starts a core of its own over the person's files, opens it with that key, and builds the proposal there:
    - for a trust yes, with `Core::own_trust_question` (`crates/cineris-core/src/own_proposal.rs`), which puts the trust question a session opening in the workspace would put;
    - for a held tool, with `Core::own_held_tool`, which first hashes the definition shown again (`mcp::standing::shown_definition`, which refuses a definition shown with fields the hash would not cover). `attach` refuses when that hash is not the one the question names.
  - **It lists the trust question again with the key,** after the password and before signing (the security review, M1), and signs only when that listing is exactly the one shown, each resource with its detail. An entry another program wrote, signed with another key, counts in the listing before the password and hides what it pins there; read with the key it does not count, everything is listed, and the yes is refused with nothing signed. The listing before the password only decides what to show and what to refuse early: what is signed is what the key-checked listing shows.
  - **It signs only when the two statements are equal, byte for byte:** `statement_of(own) == statement_of(server's)`. Otherwise it names the first difference (another project's key, another root, another revision, git trusted otherwise, a pin more, another hash, a held list changed, a pin dropped), and signs nothing.
  - **It refuses:**
    - any other kind of yes;
    - a registration on the pin the yes adds, before the password: the trust question's pins and a held tool's own pin carry none. The rest of a held tool's proposal is the user's whole pins, or the project's entry, where an extension `cineris ext add` approved carries what it registered; those are held to the signed store by byte equality (the security review, L1: refusing every registration refused every user-scope held tool's allow from the first `ext add`);
    - a key that is not the one its core opened the approvals with (the password reset in another terminal since): said, with `attach` to be started again, and not asked for again (L3);
    - any yes to a server whose `approvals_open` is false, with no password asked.
  - **It holds no key.** `set_up` refuses and `unlock` is not offered. No second dialog holds a `PersonKey`. The application asks through two new `Approvals` methods, `review` and `sign_yes`, with defaults that keep the in-process application as it was.
- **The conformance scenarios that sign run on the real binary,** over `serve --socket` started on a pseudo-terminal with the password typed. Their outcomes are checked:
  - each trust yes is kept, and the session is `trusted`;
  - the held tool's call runs (`the_held_tool_scenario_says_what_it_does`).
  
  They are not compared with another carrier's transcript, because a project's key is its path's. `--stdio` keeps leaving them out, and its comment says why. No test hook opens the approvals.

## What changed in behaviour

- `serve --socket` at a terminal, with a key set up, now asks for the password before it serves, with something signed or not. A script that starts it from a terminal must type it, or start it with no terminal.
- `attach` asks for the password at a trust yes or a held tool's allow, where it used to answer not now. It refuses at a server whose approvals are closed.
- A trust question's resources carry `hash`. A client that does not know the field ignores it.
- `serve` says once on standard error when its stores cannot be read, and goes on without the approvals (the security review, L2: it said nothing).
- `attach` shows its own listing of a trust question and refuses one that differs before anything is asked.

## What is left

- **A held tool's definition** is the server's JSON, shown as sent: `attach` hashes it again and refuses one with a field the hash does not cover, so what is shown is what is pinned.

## The tests

Each fails with its rule broken (the breaks below).

**Unit tests** (`crates/cineris-cli/src/attach/approvals/tests.rs`):

- `only_the_same_statement_is_signed_and_each_difference_is_refused`: another key, another root, another revision, a pin more, another hash, the held list changed, and a dropped pin are each refused, with what differs named.
- `a_trust_yes_is_signed_only_when_built_the_same_here`:
  - the review does not show the server's words;
  - a wrong password asks again;
  - the signature is the person's key over the statement;
  - a pin more is refused.
- `a_proposal_with_a_registration_is_refused_before_the_password`.
- `a_closed_server_or_no_key_here_signs_nothing`.
- `a_held_tools_allow_is_signed_only_at_the_hash_of_the_definition_shown`: another named hash is refused, and so is a definition shown with another field.

**Since the security review of the part** (the same file, and `crates/cineris-cli/src/approvals/tests.rs`):

- `the_trust_question_shows_what_attach_lists_never_the_servers_words`: a hook the server describes as running `cargo fmt` is shown with its file's command.
- `a_resource_left_out_or_at_another_hash_is_refused_before_the_password`.
- `an_entry_signed_with_another_key_hides_nothing_from_what_is_signed`: an entry signed with another key pins the hook `fmt`, the server shows the listing made without the key, and the password is typed; the listing with the key differs, and nothing is signed.
- `a_held_tools_allow_is_signed_beside_an_extension_ext_add_approved` (L1), with the held tool's own pin with a registration refused before the password.
- `a_key_changed_since_is_said_and_not_asked_again` (L3), which also holds the sentence as the person reads it.
- `a_removed_extensions_question_is_listed_alike_and_signed`: a trusted project's approved extension is gone, and the question lists it as removed. The listing without the key and the one with it agree, what it gated included: the entry read without the key counts as if checked, and a project's pins carry no registration, so neither reading names its gates from the cache. The yes is signed.
- `a_front_end_that_lists_its_own_shows_its_listing_not_the_questions` (`crates/cineris-tui/src/app/state/approvals/tests.rs`): the application shows a front end's own listing in place of the question's resources, and answers not now, with why, when the listing refuses.
- `a_server_whose_stores_cannot_be_read_says_so_and_asks_nothing` (L2).
- The held tool's test also refuses a definition shown with a field the hash does not cover, and `sign` refuses a proposal given as it came.

**System tests of `serve`** (`crates/cineris-cli/tests/system/serve.rs`):

- `sys_serve_socket_asks_at_its_terminal_and_the_signing_scenarios_pass_over_it`: `approvals_open` is true, and the four scenarios that sign pass over the socket with the person's key.
- `sys_ctrl_c_at_the_servers_password_ends_it`: 130, before it serves.
- `sys_serve_with_no_terminal_runs_without_approvals_and_refuses_a_signed_yes`:
  - it says so once, and `approvals_open` is false;
  - each rule listed names, in `hash`, a hash the proposal pins, and a held-back setting names none;
  - a signed yes is refused, and the session opens untrusted.
- `sys_serve_stdio_runs_without_approvals_and_says_so`.

**System tests of `attach`** (`crates/cineris-cli/tests/system/tui.rs`), each against a server on a pseudo-terminal with the password typed:

- `sys_attach_signs_a_trust_yes_with_the_password_typed_in_it`: attach's own lines are shown, and the project's trust is kept signed.
- `sys_attach_signs_a_held_tools_allow`: the call runs and the pin is written.
- `sys_attach_says_a_servers_approvals_are_not_open_and_asks_no_password`: this one runs against a server with no terminal.

## Breaks

`mutations/signed-approvals-serve-attach.breaks` holds six:

- attach's key check;
- the statement equality;
- the re-hash of a held tool's definition;
- attach accepting a registration;
- serve not asking at a terminal;
- the capability always true.

The verdicts are in the part's report.

## For the session to place

**For `docs/security.md`**, beside what the signed approvals cover:

> An attached terminal (`cineris attach`) signs a yes only for a proposal it builds itself, with a core of its own over the person's files and the key the typed password makes, and only when that proposal's statement is the server's byte for byte; a held tool's definition is hashed again from what was shown. What it shows before the password is derived from the proposal's content, never the server's text. A server reached over a socket that someone else took over can then get signed only what the person's own files would make; it can still ask, and can show a question that is refused at the password.

**For the outstanding items:** call 9's residual (a server's proposal signed on the strength of its own text) is closed by call B and needs no item. `serve` asks whenever a key is set up, so no item is needed for a server that asks only once something is signed.

**For `answered.md`**, under the second pull request:

> Calls 8, 9 and B are built in `[parts/serve-attach.md](parts/serve-attach.md)` (a link as it reads from `answered.md`): `serve --socket` asks for the password at a terminal, `ServerCapabilities.approvals_open` and `TrustResource.hash` are added, and `attach` signs only a proposal it builds itself and finds equal to the server's, byte for byte. The summary it shows is derived from the proposal's content, because the stores cannot be read for a proposal before the password (finding 10), and the check after makes what was shown exactly what is signed.
