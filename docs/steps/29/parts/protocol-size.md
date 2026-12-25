# Step 29, the size cut before its fourth pull request

A pull request of its own, between step 29's third and fourth ([../answered.md](../answered.md), "The pull requests"). The fourth adds about 61 KB to a Linux binary that `main` had brought within 9 KB of 19.5 MiB, the line the owner keeps unspent below the 20 MiB budget ([decision 0039](../../../decisions/0039-the-binary-s-budgets-are-20-mib-on-linux-and-25-on-windows.md)). The maintainers asked for step 29's own weight to be cut first, behaviour unchanged, and for room for the signed approvals' next pull requests after it. The candidates were tried one at a time against the fourth pull request's tree; what each did is in [measurements/binary-size.md](../../../measurements/binary-size.md), "Step 29's close: the protocol at "z"".

## What was built

- **`cineris-protocol` at `opt-level = "z"`**, set for it alone in the root `Cargo.toml`. It saves 142 KB of the Linux binary on the reference machine, and on the runners about 135 KB of the musl binary and 88 KB of Windows'.
- **Five of its functions kept inline**, so that the crates that call them build them at "s": the string writer every provider protocol uses, three writers of a replayed reasoning part, and the escape scanner, which a profile of the 200-turn session found. [Decision 0036](../../../decisions/0036-the-shipped-binary-is-optimised-for-size.md) is amended with the table "Functions kept inline", which names each and what showed it hot.
- **`Framed::new` trims through a closure of its own.** A second profile found the standard library's `trim_start_matches` with `char::is_whitespace` running in its "z" form in the index and in `cineris-llm`: at "s" and "z" a crate shares the generic instantiations it builds with the crates built on it, and both are built on the protocol. With a closure the protocol's instantiation is one no other crate needs. Its behaviour is the same: `trim_start` and `trim_end` pass `char::is_whitespace`.
- **The rule** (`xtask/src/rules/kept_inline.rs`, run by `cargo xtask rules`): it reads the decision's table, and fails when a function it names is gone, names two items, or has lost its `#[inline]` (`#[inline(never)]` keeps nothing inline), and when a row of the table cannot be read or the table names none. [CONTRIBUTING.md](../../../../CONTRIBUTING.md), "The repo rules", lists it.

## What was measured

Against the same tree at "s", in the shipped musl `dist` build on the reference machine, the two side by side on an otherwise idle machine: the 200-turn inline session, the binary's CPU in it and its resident memory after the turns, a request's build after 200 turns of reasoning, the first frame, and a request's round trip through the server. Each figure is within the range of the tree at "s"; the table is in decision 0036 and on the measurement page. Measured before `Framed::new`'s trims were written as closures, which only take the protocol's copy out of other crates' paths.

Ten rounds taken cold, with the same side first in each, had put the session at +3% while the binary's CPU was the same on both sides: with both warm and the order alternating, it was gone. The measurement page says how to take such a figure.

## Breaks

In `mutations/step-29.breaks`, under the part `protocol-size`: eight breaks of the rule, each caught by its tests.

## Left open

Nothing. The rule cannot see a generic carried out of the crate at "z": a profile can, or the symbols of an unstripped build compared with the tree's at "s". A check of the symbols on every pull request would need a `dist` build kept unstripped beside the shipped one, which the size check does not make, and a list of names that changes with the code; it was not built. Decision 0036's "Revisit when" says when to look.
