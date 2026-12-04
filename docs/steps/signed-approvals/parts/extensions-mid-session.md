# Signed approvals, part: a project's extensions when its trust stops counting

The third review's finding 2 made a project's hook commands hold their gates when the project's entry in `trust.toml` stops counting while a session runs, and left a project's extensions loaded in the session to the maintainers ([review-three-fixes.md](review-three-fixes.md), finding 2, "Not changed here"). This part checks them against the same rule: what a store names restricts whatever its signature, so an entry still in the store that stops counting (its signature stripped, signed again by another key, a held entry planted) holds the gates of every extension it names until the person signs again, as at a session's open ([security.md](../../../security.md), row 3 of the mitigations; [12-extensions.md](../../../architecture/12-extensions.md), "A gate is the person's own check, not a bound on the model").

## What the test showed before any fix

The gates lapsed. A trusted project's extension, approved and loaded, with a gate on `list` that lets the call through: after the entry's signature was stripped mid-session, the extensions' re-check at the next turn's start (`Shared::recheck`, `decide` in `crates/cineris-core/src/ext/found/pipeline.rs`) withdrew the extension and held nothing, and the next `list` succeeded with no gate. A session opened with the same entry holds that gate, refusing the call.

Why: `decide` held the gates of what an entry that does not count names only from `Inputs::uncounted`, the entry as the session opened with it, which for an entry that counted then is `None`. Read again, the entry stood untrusted, the extension `Standing::Untrusted`, so it was not loaded and held nothing; and since the store was read whole and the entry's signed pins (`pinned_of`) are empty when it does not count, the extension was forgotten (`ScriptHooks::forget`) as one whose trust was taken away.

## The fix

In `decide`, the project's entry as it is read now stands in for the one the session opened with when it is still in the store, does not count and is no never (`Uncounted::of(&trust_read)`, under `inputs.project` and `!is_trusted() && !is_refused()`); otherwise the entry as the session opened with it, as before. With it:
- each extension the entry names that is found is not loaded, and holds its gates, failing, at the hash pinned, from what the registration cache keeps or, failing that, what the session saw it register;
- what such an entry names is counted among what still stands (`Decided::standing`), so it is not forgotten: with the cache emptied meanwhile, its gate is the one it registered, on `list` alone, not both gates on every prompt and call;
- the session is told once why it is not loaded ("This project's extension `probe` (…) is not loaded: this project's trust does not count in this session (…)."), which an entry that did not count as the session opened was already told as it opened.

The person's signature again makes the entry count, and the next re-check loads the extension, its gate running. A trust revoked or forgotten (no entry left) or a never lets the gates go, as before: an entry deleted whole is the residual the docs state. A session opened with an entry that does not count, and a `--trust-project` run, behave as they did.

**Docs:** `12-extensions.md` says, beside the hooks' sentence, that the project's extensions are held the same way in a session already running. `06-permissions-and-sandbox.md` and `docs/security.md` already state the rule for "every gate it still names", in a session already running as in one opened after, and are unchanged.

## The test

`hook_trust::a_projects_extension_holds_its_gates_when_its_trust_stops_counting`, in `crates/cineris-core/tests/it/hook_trust.rs`. A trusted project's extension `probe` (a tool, and a gate on `list` that lets it through, so that a refused `list` is the gate held and not the gate run), pinned by the person's trust and cached, is loaded, and the first turn's `list` succeeds. Then, with a `config/reload` before the next turn as the interface's look makes one:
- **unsigned** (`strip_signatures`) and **signed by another key** (the same pins): the next turn completes, the extension's tool is not offered, the `list` is refused with "does not count in this session", and the session is told once why `probe` is not loaded. The person signs the project's trust again: the next turn offers the tool and the `list` succeeds.
- **unsigned, the registration cache emptied** before the stop: the same, and the turn's prompt is not refused, so the gate held is the one on `list` that the session saw it register.
- **deleted whole** (`revoke`): the extension is withdrawn and the `list` succeeds: the residual.

It failed on the code before the fix, in its first case (`unsigned: its gate was lifted`).

## Breaks

`mutations/signed-approvals-extensions-mid-session.breaks`, 3 breaks, each applied by hand, the test run and failing for it, and the code put back:
- `an-entry-that-stops-counting-is-not-read-again`: the entry read now is never taken for one that does not count (the code before the fix): the `list` succeeds.
- `an-uncounted-entrys-extension-is-forgotten`: what such an entry names is left out of what stands, so it is forgotten: with the cache emptied, both gates are held and the prompt itself is refused.
- `an-entry-that-stopped-counting-is-not-said`: the notice is given only for a held entry: the session is told nothing of why the extension left.

No break covers the never: a never written mid-session is a trust taken away at the reload, and no test here drives one.

A build without the script engine has no mid-session re-check of extensions, and needs none here: it holds the gates of every extension that stands approved as the session opens (`ext::without_engine`), and of what an entry that does not count names, and nothing it holds is let go before the session ends.

## What ran

On the reference machine, on the final tree:
- `cargo xtask check`: every check passes (fmt, rules, breaks, generated, clippy, no-scripts, deny).
- `cargo xtask test --dependents -p cineris-core`: 1070 tests, all pass.
- `cargo xtask test -p cineris-core --no-default-features --features cineris-core/mcp,cineris-core/sandbox` (the core without the engine, as the nightly runs it): 625 tests, all pass.
- `cargo xtask mutate --check --tests`: every break applies (5373), and every `caught-by` names a test that exists.
- The Windows lint (`cargo xwin clippy --target x86_64-pc-windows-msvc --workspace --all-targets --locked -- -D warnings`): clean.
- No `stress` and no `mutate` run was made. The test adds no `sys_` test; its four cases take about 0.1 s together.
