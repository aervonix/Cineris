# The fourteenth tooling step, on the way: the Linux test job keeps the main branch's build

Asked for by the maintainers on 2026-12-23, ahead of the step's second pull request: a pull request of security updates to `Cargo.lock` could not pass `test-linux`.

## What went wrong

rust-cache's key ends in a hash of `Cargo.lock`, so a pull request that changes it restores `main`'s entry as a partial match, and rust-cache then deletes every restored file built more than a week before. `main` saves an entry only when its key changes: this one was 17 days old. The pull request (#188) built 172 crates, 151 of them third-party, where a run with the lockfile as it was builds the workspace's own 21: `build tests` took 167.5 s, and the job was stopped at its five minutes twice, once with every test passed (run 51405877558; the third attempt drew a faster runner, built for 117.0 s and passed). Two runs on the same day with the lockfile as it was took 72.4 and 107.9 s to build.

`build-windows` met this on 2026-12-05 and was given `main`'s own build. The Linux job had the same exposure as an open item, to be settled when it came near its limit.

## What was built

`test-linux` restores the main branch's newest build of the whole workspace after rust-cache has restored its own, dates the checkout against it, and on `main` saves one, all with the steps, the key and the script `build-windows` has ([testing-and-ci.md](../../../testing-and-ci.md), "The workspace's own build, cached"). `WORKSPACE_BUILD` is the workflow's now, and no longer one job's. Only `main` saves, which `cargo xtask rules` holds, and no job or required check changed its name. A test holds both jobs' steps to their order, their one key and their conditions.

Considered and left: a key that changes each week, which makes `main` save young entries, and each week's first runs build from cold, pull requests' included; and rust-cache's own settings, none of which turns the clean-up off.

## Measured on the runners, before the merge

A pull request gains from this only once `main` has saved an entry, so a scratch branch stood in for `main`: its first run saved its Linux build, and its second had the lockfile change of #188 on top. rust-cache's own entry was `main`'s, 17 days old, as #188 met it.

| | `build tests` | Third-party crates built | The job |
|---|---:|---:|---:|
| #188 as it was, two attempts of three (run 51405877558) | 167.5 s and 117.0 s | 151 | stopped at 5 min; passed |
| The same change on a saved build (run 51419999844) | 79.2 s | 10 | 3 min 22 s |
| The saving run, its lockfile unchanged (run 51419118782) | 86.5 s | 0 | 3 min 55 s |

- The ten are the crates the change updates and those built on them (`serde`, `serde_json`, `toml`, `schemars`, `syntect` and their like). Every crate of the workspace is built on one of them, and was built too: a change of a leaf crate builds less.
- **The entry is 450 MB** (429 MiB, compressed). It took `main`'s stand-in 7 and 10 s to save, and a pull request 8 s to restore.
- **What it pushes out:** the repository held 1.84 GB in six entries that day, of GitHub's 10. A push to `main` now adds about 1.04 GB, 587 MB of it Windows', so about eight pushes fill what is left, and GitHub then drops what was read longest ago: the superseded workspace builds, which nothing reads, before rust-cache's entries, which every run reads. `cargo xtask cache prune --delete` drops them sooner.
- **Both runs were red, and only because of the branch they ran on:** `sys_the_repository_follows_its_own_rules`, on both systems, and `lint-linux`, which runs the same rules, refuse a workflow that saves a cache off `main`, as the stand-in's had to. The branch and its two entries are deleted.

**After the merge** the first run of `main` saves the first entry, and the next pull request's log says `The restored build was made from <commit>` under "Date the checkout against that build".

## The independent review

One round, which found no way for the job to serve a stale build with green checks, and nothing a pull request can write that another run reads. Fixed: the save came before the step that says every test passed, so a job cut off while it saved would not have said so; six sentences, in the pages, `CONTRIBUTING.md` and `cache prune`'s usage, were still of Windows alone; and the open item did not name `ts-client` and `try`, which restore the same rust-cache entry and nothing beside it. Left: the key holds the system's name and not its image, on both systems, so that a build made on a newer image could be restored on an older one, where a build script that cannot start would fail and say so; adding it would drop Windows' entries once.
