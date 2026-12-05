# Signed approvals, part: the store of the user's configuration's pin

Part of the third pull request. The design is [user-config-pin.md](user-config-pin.md), "The store and its signature"; this part builds that section in `cineris-policy`, the protocol's unit a front end signs, and the store's path. What is pinned, and its canonical text, are the loader's (`UserPin::canonical` in `cineris-config`, built beside this part): the store treats the content as opaque text.

## What was built

- **A unit of its own,** `Unit::UserConfig`, labelled `user config` in the signed bytes. Its statement is the revision, then the content's canonical text, each with its length before it (`signed::user_config_statement`). A signature over another unit's statement with the same fields is no pin. A golden test fixes the bytes and their hash.
- **The store,** `cineris_policy::user_config::UserConfigStore`, at `StateDir::user_config_file` (`user-config.toml` in the state directory, beside `pins.toml`). The file holds `version = 1`, `revision`, `content` and `signature`, and is read strictly: an unknown key, a wrong type, or a version other than 1 refuses it whole.
  - `unchecked()`: the keyless read, to show what was approved. It gives the revision, the content and whether a signature is there, and approves nothing.
  - `verified(Option<&Verifier>)`: the revision and the content only when the signature is the key's over exactly them. Otherwise it is `NoPin`, with why: `Missing`, `NoKey`, `Unsigned`, `NotTheirs` (another key's, another unit's, or changed since it was signed), or `NotRead` (unreadable, cut short, a folder at its name, a newer version).
  - `propose(content, &Verifier)`: the next revision and its statement. It is `None` when the verified pin is that content already. Over a file that is not the person's pin, the revision is that file's plus one.
  - `commit(&proposal, &Signature, &Verifier)`: it checks the signature over exactly the proposal, then, under the store's lock, that the file is still the bytes the proposal was made from (a change or a deletion is `Moved`). Only then does it write, owner-only and atomically, never through a link.
  - **The store keeps nothing between calls.** Every call reads the file again, so the core's look at a focus, a key, a turn's start or `/reload` sees a file rewritten mid-session.
- **The protocol's unit,** `ApprovalProposal::UserConfig { revision, content }` (`"unit": "user_config"`), read strictly as the other units are, and `statement_of`'s arm for it. A front end that signs it makes the store's statement byte for byte, and a test holds the two together. The generated schema and declarations were written again, and the values file has an example.
- **Rollback is the stated residual.** An older signed file put back verifies, and a test documents it. Nothing tries to prevent it ([security.md](../../../security.md), section 3).

## The front ends

- **`attach` does not sign this unit in this pull request:** `known` refuses it as another unit before the password (`OTHER_UNIT`), and its summary says so if it were ever reached. A test of "always allow here" with a `user_config` proposal checks the refusal.
- **The interactive application's `sign`** makes the statement from any proposal through `statement_of`, so it signs this unit as it signs the others, once the core puts the question. Nothing in it matched on units without a default.
- **The TUI** does not match on units.

## The protocol, for 11-rpc-protocol.md

Proposed text for the protocol page's signed approvals list (not written here, as the page is outside this part):

> **The user's own configuration signed, since the signed approvals' third pull request,** an addition: `ApprovalProposal` gained the unit `user_config` (`revision`; `content`, the pinned content's canonical text, signed as it is), read strictly. A build from before reads the unit as unknown and refuses it, which signs nothing.

## Tests

In `crates/cineris-policy/src/user_config/tests.rs`:
- `a_signed_pin_is_read_back_with_its_key_and_again_at_every_look`: signed; keyless; no key; the same content asks nothing; a second yes at revision 2; rewritten mid-session and read again; owner-only.
- `no_file_is_no_pin_and_the_first_yes_is_revision_one`;
- `an_unsigned_store_is_no_pin`;
- `another_keys_store_is_no_pin`;
- `a_signature_over_another_units_statement_is_no_pin`: four other units, and this unit at another revision or content;
- `an_older_signed_store_put_back_verifies_the_stated_rollback`;
- `an_unreadable_or_truncated_store_is_no_pin_and_says_why`: cut short, not TOML, missing fields, empty, an unknown key, a folder at its name;
- `a_newer_version_is_no_pin`;
- `a_commit_after_the_store_changed_or_with_another_signature_writes_nothing`: changed, deleted, another key, another statement;
- `a_front_end_signs_exactly_the_stores_statement`: `statement_of` of the view, also through JSON;
- `the_statement_is_golden`: the bytes spelt out, and their SHA-256;
- `a_store_round_trips_any_text`.

The protocol's values test reads the new unit, and refuses a `content` that is not text.

## Breaks

`mutations/signed-approvals-user-config-store.breaks`, 12 breaks:
- the statement without its revision, without its content, or of another unit;
- `statement_of` making other bytes;
- the verified read taking any signature;
- a newer version read;
- a commit taking any signature, or writing over a store that moved;
- the same content asked again;
- the revision restarted over a store that is not the person's, or not raised;
- the store written open to others.

Each was caught by `cargo xtask mutate signed-approvals-user-config-store` in one run of `--jobs 2`: 12 did what the list expects, none flagged.

## What ran

- `cargo xtask test --dependents -p cineris-policy`: 1,740 passed (`cineris-policy`, `cineris-cli`, `cineris-core`, `cineris-ext`, `cineris-rpc`);
- `cargo xtask test -p cineris-protocol`: 28 passed;
- `cargo xtask clippy -p cineris-policy` and `cargo xtask check`: clean.
