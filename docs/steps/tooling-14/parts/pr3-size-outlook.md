# The fourteenth tooling step, pull request 3: the size outlook

Two finished pull requests waited a day because nothing had sized them together on current `main`: each pull request's size job measures it alone, on `main` as it was at the push.

## What was built

- **`cargo xtask size --stack ENTRY…`** (`xtask/src/size_stack.rs`): current `main`, then each entry on top of the last, a row each. It stacks with `combine`'s own code (`xtask/src/combine.rs`, cut in two so that something can be done after each entry), and builds each tree with its own manifest. It works on a Windows runner through `try`, since it clones the repository and needs nothing of the runner's checkout.
- **`cargo xtask size --symbols --against REF`** (`xtask/src/size_symbols.rs`): the symbols of two builds compared by name, with rows that add up to the two files' difference.
- **`a-size-build-without-a-feature` is settled:** `size --features` and `--no-default-features` (the thirteenth tooling step) are what it asked for.

[testing-and-ci.md](../../../testing-and-ci.md) has both commands, "The size of what is about to merge" and "Two binaries' symbols compared".
