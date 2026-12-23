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

## The independent review

Round 1 was asked first for a diff that gets less than it should, and found none for a narrowed run. What it confirmed, each fixed with a test:

| Finding | Done |
|---|---|
| **An A/B was reused when `main` had changed a crate the branch changes,** if the branch's own file there was one that means a full run (`crates/cineris-cli/Cargo.toml`): the file was set aside before its crate was noted | A branch that changes a file every crate can see has no A/B to stand on once `main` has gained any crate's file (`reuse-reaches-all-and-main-gained-a-crate`) |
| **The look for a file's readers took 0.75 to 0.9 s a file:** every string of every crate against every path, 46 s for 50 files, in each job | The strings are read once into an index, and a path is looked up in it; `mutate --changed` uses the same |
| **`ci-times --ab` wrote a narrowed A/B as a full one,** and a split one as on one runner | Every table says which crates it is of, that its halves ran on two runners and each one's start; a reused run is said to be that |
| `ci --tiers --factors-from` read one round of a split final, with tier 3 at nothing | It reads the A/B whole, and refuses a narrowed one or one with a half missing |
| `try-result` showed the start probe's tests as a tier, called the base `main` whatever it was, and with `--os linux` did not say first that a run was narrowed | Each half's own last round is not shown as a tier report, the base has the name the run was given, and the first line is always said |
| The one test of the whole decision was ignored on Windows with a reason that said the nightly ran it, and it did not | It is in the nightly's list, which a test holds to the reason's words |
| Three files of `xtask` on the list of those that no A/B needs are ones it does | They are off the list, and a test looks at what the files that build and read an A/B use |
| `src/lib.rs` is a name many tests give a file of their own, so that a crate's own `lib.rs` counted nine crates as readers | A crate's Rust file is not looked for by the end of its path |
| A break named a test that passes with it made; the usage texts and two pages still said three jobs, one job or no tests | Corrected |
| Round 2: only the tiers half's record was asked what was left out, and a missing half was said on the screen and not in the page | Both records are asked, and what is written says when the halves differ or one is missing |
| Round 2: the test of the list missed a grouped `use` and the list's folders, and the paired tables gave one start for two runners | It reads both, over two more files, and the tables give both starts |

## A run that ends when its command does

The final run of pull request 188 waited 13 minutes after its report was printed, until its step's limit, for a `git` a test had left behind: `try.yml` piped the command's output on Windows, and the leftover held the pipe. The maintainers asked for the fix here. `try` now puts its whole output in the file `TRY_LOG` names, by starting itself again with that file as its output, and the step waits for it alone and ends with its exit code. The next step prints the file whatever became of the run, so the log is no longer live on Windows, and names every process begun since the run and still there, as a warning and in the summary. Linux's step is as it was. What leaves the `git` is an open item: [a-test-leaves-a-git-behind-on-windows](../../../outstanding/a-test-leaves-a-git-behind-on-windows.md).
