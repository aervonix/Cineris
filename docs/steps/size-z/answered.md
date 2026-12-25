# Answered in the size z step, on 2026-12-24

A step outside the numbered plan. Before it, the Linux binary was within 21,000 bytes of 19.5 MiB, the line the owner holds below the 20 MiB budget, so step 32 had no room. The levels, what showed each exception hot and what it costs are in [decision 0036](../../decisions/0036-the-shipped-binary-is-optimised-for-size.md), "Kept at "s""; the reserve spent and the outlook to step 34 in [decision 0039](../../decisions/0039-the-binary-s-budgets-are-20-mib-on-linux-and-25-on-windows.md); the measurements in [measurements/binary-size.md](../../measurements/binary-size.md), "The size z step"; the runs in [ci.md](ci.md).

## The decisions

- **Spend the reserve (2026-12-23, the owner).** `opt-level = "z"` for the whole profile, with speed measured first, and any hot code that slows down kept at its level, "s". `panic = "abort"` stays unspent.
- **One small slowdown is accepted (2026-12-24, the maintainers):** the loop's verification stage when no check runs, about 0.1 µs longer of the 50 µs its budget gives it on the reference machine (0.57 to 0.68). The maintainers took the runners' figures into it: 0.83 to 1.05 µs on Linux, and 0.7 to 0.9 or 1.0 on Windows, whose clock steps by 0.1. The alternative was `cineris-agent` at "s", for 86,016 bytes on Linux and 133,120 on Windows. A second was accepted on 2026-12-25 (below, "The second accepted slowdown"). The rule stands for everything else.
- **The interface stays at "s" (2026-12-24, the maintainers).** At "z" the first frame of the shipped build took 42 to 45% longer, which the owner's rule does not allow and nobody had accepted. It costs 233,472 bytes on Linux and 330,752 on Windows.

## What the maintainers settled on the way

- **"Measurably slower"** is a budget crossed that `main` meets, or a budgeted path more than 5% worse at the median with the two sides' ranges apart over five rounds, on either system; between 3% and 8%, ten rounds before deciding. A slower path with no budget is recorded and put to them.
- **All third-party crates are one exception,** not a list of the 29 that the hot paths use: the list saves 12 KB more on Linux and would have to be kept.
- **The rows of a review at its size cap have no budget:** they are made on a thread of their own, no frame waits for them, and only a proposal at the cap shows it. On a Linux runner they took 12.6% longer over ten rounds, the ranges apart, and on a Windows one 1.3%, within noise.
- **The fuzzy file match stays in `cineris-tui`.** With the interface at "z" it would have had to move to `cineris-base` to stay fast; with it at "s" there is no reason to.

## What the review before the push found

An independent review of the whole change, and a second look at what changed after it.

| Found | What was done |
|---|---|
| The first frame 42 to 45% slower with `cineris-tui` at "z", in the shipped musl build. The last measurements had left it out: headless start-up draws nothing, and Windows' figure is too coarse to use | `cineris-tui` is at "s"; decision 0036's list of tests to run again says why this one is never to be left out |
| The rule passed a `dist` that inherits a profile between it and `release`, or another profile altogether | `cargo xtask rules` requires `inherits = "release"`; a test and a break |
| The rule passed an inline table that goes on over lines, and a name spelled with an escape | Both fail; tests and breaks |
| The rule did not read `.cargo/config.toml`, whose profiles count over the manifest's | It fails on any profile there; a test and a break |
| The rule read a table in a code fence as the page's table | It is passed over; a test and a break |
| Rows between 3% and 8% without ten rounds | Ten rounds of each, on both systems |
| Seven exceptions rested on three rounds of trials that changed several crates at once | Each measured alone, five rounds: all are needed |
| Starting a shell command, the sandbox launcher, the look at protected paths and the search of 100,000 files not measured for the final levels, three of them printing no number that `perf-ab` reads | They print one, and were measured |
| Windows' clock steps by 0.1 µs in some tests, so a row under about 2 µs cannot show 5% there | Those rows are judged on Linux, and the page says so |
| A cause given for `cineris-cli`'s cost that nobody had looked for, and an older line that said the opposite of this decision | Taken out, and noted |

## The second accepted slowdown

- **A key while idle is probably about 0.015 ms slower** through the terminal in the shipped build, which the maintainers accepted on 2026-12-25: 0.112 to 0.127 ms at the median on the reference machine, of a 2 ms budget. The two sides' ranges overlapped in each run, so the step's rule alone would not call it a slowdown, but the median was above the tree's before the step in every Linux run. On a Windows runner it was the same.

## Left open

- Which of the interface's functions its first frame needs at "s", so that the rest could be at "z": [the item](../../outstanding/the-interface-at-z-but-for-its-first-frame.md).
- `cineris-term`'s interrupt guard is told by its address, and a `release` build on Linux fails its test, as it did before the step: [the item](../../outstanding/the-interrupt-guard-told-by-its-address.md).
