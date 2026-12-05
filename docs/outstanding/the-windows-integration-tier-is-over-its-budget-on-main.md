Tier 2 on Windows is over its 40 s budget on `main`, mostly in `cineris-core`'s integration tests, so a pull request can fail `test-windows-tiers` by the runner it draws.

- Area: cineris-core
- Owner: the maintainers

| Item | Who | When |
|---|---|---|
| **The Windows integration tier is over its budget on `main`, and a usual runner takes it past one and a half times.** CI has warned on every merge since 6009c957: tier 2 above the start of the tests' processes, against its 40 s budget, was 57.1 s (143%) at 6009c957 (run 47337784510, a runner whose process start was 7 ms), 42.8 s (107%) at c5a09b64f (run 47363308975, 6 ms) and 42.1 s (105%) at 6f28b3916 (run 47385716757, 5 ms). A pull request that changes no tier 2 test then failed it: #160's run 47494863260 drew an 8 ms runner, a usual one, and the same 2105 tests came to 60.7 s (152%), past the line at which the check fails. `cineris-core` is most of it: 21.1 to 31.0 s of the tier, against 4.6 s or less for each other crate. To settle: make the slowest of `cineris-core`'s integration tests faster on Windows, or move those that start processes or wait on files to tier 3, measured on one runner against `main` (`cargo xtask ab --base`, or a `try` run with `against=main`), until tier 2 is within its budget on a usual runner. The budget is not loosened. | the maintainers | a small fix after the signed approvals' second pull request |
