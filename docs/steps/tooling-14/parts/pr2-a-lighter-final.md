# The fourteenth tooling step, pull request 2: a lighter final run

A final run (`cargo xtask try --final`) took 33 to 48 minutes and was run again whenever `main` moved. Nearly all of it is the Windows A/B: in run 47613616725 that job took 48 minutes, about 8 of them the two builds and 38 the ten runs of the tests, while the tests on Linux 22.04 and the size took about 4 each.

## What was built

The rule, its table and its options are in [testing-and-ci.md](../../../testing-and-ci.md), "What a final run leaves out".

- **`xtask/src/final_rule.rs`** is the rule and runs nothing: where a changed file is, which crates' tests can see it, whether the binary can change (read from `.github/actions/changes`, so that there is one list), and whether an earlier A/B stands.
- **`xtask/src/final_run.rs`** reads the commits' lists of files from GitHub, makes the decision each job acts on, and keeps and reads each A/B job's record of what it did.
- **The A/B is in two halves on two Windows runners**, tiers 1 and 2 on one and tier 3 on the other, five rounds each.
- **`try` has a new input, `narrow`**, empty by default: a run dispatched by hand is whole. `command` stays `final`, so that the workflow's conditions, and the rule that gives the token to a `size` command alone, are as they were.
- **`try-result`** says in its first line whether the run was full, narrowed or reused, and gives the two halves one verdict and one set of tables; `ci-times --ab` reads the two as one A/B too.

## Decided on the way

- **`xtask` is no reader of documentation, and no crate two changes have in common by reading.** Its rules read pages, records, lists of breaks and other crates' sources as text. Counted as a reader of documentation it would put its tests in the A/B of every pull request that touches an open item, and make nearly every reuse fail, since the index of the open items differs after a rebase; the maintainers agreed to leave it out there. Its code also names the folders of many crates, so that two product changes with nothing in common would both "touch" it: its tests are run for them, and it does not count as a crate the branch changes unless its own files did. A product crate that reads a file counts in both.
- **The comparison is by content.** Each file's mode and content hash, before and after, must be the same, and the set of files with them. `git patch-id` ignores whitespace unless told otherwise, and compares patches where the A/B compared trees.
