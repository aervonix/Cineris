# Signed approvals, part: a sweep of the signed stores

A review of the third pull request found that, with the person's approvals open, the model's code could break `user-config.toml` so that it failed to verify, and the failure was read as "no store", which fell back to something wider than a verified, empty store. That store is fixed in its own part. The maintainers asked for the same shape to be looked for in every other signed store: **with a verifier present, a store that is missing, unsigned, signed by another key, of an older version, at an impossible revision, unreadable, or locked must never read wider than a verified, empty one.**

This part swept `pins.toml`, `trust.toml`, the stored approvals (`approvals/<key>.toml`), what was learned (`projects/<key>/knowledge.toml`), the registration cache (`extensions/registered.json`) and the key file (`approval-key.toml`), each store's own read and every caller that turns its result into a decision: the engine, the gates, a session's open and reload, the trust question, what was learned, `ext`, `mcp` and the command line. `user-config.toml` was left to its own part.

## What it found

**No failure the model's code can cause reads wider than a verified, empty store.** Every read refuses or counts nothing, and every caller maps a refusal to nothing approved: no pin, no trust, no git, no project rules, no stored approval, no learned command on the safe list, no MCP server started and every tool held. What differs between a failure and a store deleted whole is only which gates hold, and a deleted store is the residual `docs/security.md` states ("A store deleted whole holds nothing").

| Store | Failure | What the callers do, with a verifier | Wider than empty? |
|---|---|---|---|
| `pins.toml` | missing | Nothing pinned (it is the empty store). | No |
| | empty, truncated, not TOML, a folder, a link, unreadable | Refused (`PinError`): the pipeline leaves every extension of the user's unloaded, holding its gates; a gone one holds none, as when deleted. `mcp` reads `None`: no server of the user's starts (`Unjudged`), every tool is held. | No |
| | unsigned, another key's, an older version (version 1 as a build wrote it), revision 0 or `i64::MAX` changed by hand | Read as not counting: nothing approved; every pin in the file, the held list's included, holds its gates. | No |
| | a version 1 file with a revision, signature or held list | Refused, as above. | No |
| | its lock held | A read takes no lock and reads the set as it is; a change fails and says so. | No |
| `trust.toml` | missing | No project trusted (the empty store). | No |
| | empty, truncated, not TOML, a folder, unreadable, a version 2 file with a signature | Refused: the project is untrusted, its rules set aside, git not trusted (`assemble::judge_pins`, `trust`); a running session holds back its hooks (`ProjectHeld::StoreUnread`) and its MCP servers leave; a session that never loaded the project gates nothing of it, as stated. | No |
| | unsigned, another key's, an older version as a build wrote it, revision 0 or `i64::MAX`, another project's entry copied under this key | Read as not counting: untrusted, nothing approved, every pin and held entry it names holds its gates (`ProjectHeld::Uncounted` in a running session). | No |
| | its lock held | A read takes no lock; a change fails and says so. | No |
| Stored approvals | missing | None. | No |
| | empty, truncated, not TOML, a folder, unreadable, version 1 | Refused: none applies (`assemble`, and `Engine::look` maps an error to `StoredSet::nothing`). | No |
| | unsigned, another key's, another project's file, revision 0 or `i64::MAX`, an earlier signed file put back in a process that read a later one | Read as not counting. | No |
| | a withdrawal deleted | The signed set, never past it: the stated residual. | No |
| | its lock held | A read takes no lock; a withdrawal is out of force in the session at once, and the file's write fails. | No |
| What was learned | missing | Empty, its good copy dropped. | No |
| | truncated, not TOML, a folder, unreadable | The earlier reading, or the good copy, stands in for the prompt; `Snapshot::runs_unasked` gives nothing while degraded, so no learned rule and no check. | No |
| | unsigned ledger, another key's, another project's, version 1, a revision past `2^53` (refused), an earlier ledger put back in a process that saw a later one | `knowledge::judged` grants nothing. | No |
| | a withdrawal deleted; an expiry moved | The signed ledger, never past it (a withdrawal: the stated residual; an expiry: the observer moves it too each time the command runs). | No |
| Registration cache | missing, unreadable, set aside, an entry planted or changed | Taken only where its hash is the registration a signed pin carries; otherwise the script is evaluated again, and under pins that do not count the cache only adds to a gate. | No |
| Key file | missing, replaced, its cost lowered, unreadable, not TOML | The typed password makes no verifier, or one that checks nothing signed: nothing counts. | No |

The sweep's tests (a scratch test, kept in the session's report) read each store-level failure above with the person's verifier and assert that it counts nothing.

## What it fixed

**A change over a project's entry, or over the user's pins, that another program wrote at the last revision a store holds was not refused.** The stored approvals and what was learned already refused one; these two did not.

- `trust.toml`: `TrustStore::propose` added one to the entry's revision unchecked. An entry planted at `u64::MAX` overflowed there: a panic where overflow is checked (every test build), a revision that wraps to 0 where it is not. A denial, not a widening, and only by a file nothing of Cineris writes.
- `pins.toml`: `PinStore::propose` took `saturating_add(1)`, so a set at `u64::MAX` was signed again at the same revision, and one at `i64::MAX` was written past the largest integer TOML holds.
- **Fix:** both go through `trust::next_revision`, which never passes `i64::MAX`, the largest integer TOML holds (as the stored approvals' `MAX_NUMBER`):
  - **over a set or an entry that does not count** (unsigned, another key's; for the pins, an unsigned file with no pins too), the person's yes is written at a fresh revision, 1, as the user's configuration's store does (the maintainers' follow-up): what another program wrote there is no one's word, and cannot keep the person from signing;
  - **over one the person's key signed**, which cannot reach the limit without that key, the change is refused as not understood ("its revision is the last a store may hold…"), and the file is left as it is;
  - a store that cannot be read is as before: refused, and as the reset treats it.
- **Tests:**
  - `trust::tests::a_yes_over_an_entry_not_theirs_at_the_last_revision_writes_at_revision_one` (unsigned and another key's, at `u64::MAX` and `i64::MAX`, worked out with no key too; the result is trusted at revision 1 and verifies; on the code before this part it panicked);
  - `trust::tests::a_change_over_a_signed_entry_at_the_last_revision_is_refused_and_writes_nothing`;
  - `trust::pins::tests::a_yes_over_a_set_not_theirs_at_the_last_revision_writes_at_revision_one` and `a_change_over_a_signed_set_at_the_last_revision_is_refused_and_writes_nothing`.
- **Breaks:** `mutations/signed-approvals-store-sweep.breaks`: `a-projects-next-revision-is-not-bounded`, `the-pins-next-revision-stays-where-it-was` and `a-store-not-theirs-at-the-limit-is-refused`.

## Left open

- A set or an entry signed by the person's key at the limit takes no change; it cannot be made without that key. A revision written at 1 over a store that did not count is below what earlier signed sets had: putting one of those back is the rollback `docs/security.md` already states, since neither store keeps a floor.
