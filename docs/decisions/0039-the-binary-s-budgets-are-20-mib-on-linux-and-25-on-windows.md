# 0039: The binary's budgets are 20 MiB on Linux and 25 on Windows

- **Status:** Accepted by the owner on 2026-11-19: option A of the size step, with the owner's order of the reserves. It replaces decision 0036's "`panic = "abort"` is the reserve"; the rest of 0036 stands. Revisited on 2026-11-26, when step 28 merged: its measured size, above its range in the outlook, and the outlook to step 34 again. The owner's decision of 2026-11-26: the budgets and the reserves stand unchanged, and step 30's choice of its MCP client is the next point to decide ("Revisited when step 28 merged", below). The owner spent the first reserve, a client of our own, on 2026-11-27; step 30's close measured again, and the owner decided on 2026-12-04 to spend nothing yet and to measure again after step 29 and the signed approvals merge ("Revisited at step 30's close", below). **On 2026-12-23 the owner spent the second reserve, `opt-level = "z"`** ("Revisited: "z" is spent", below); `panic = "abort"` is the only one left.
- **Date:** 2026-11-19

## Context

After step 25 the shipped Windows binary was 18,210,816 bytes, 96.5% of its 18 MiB budget, and the Linux musl binary 15,006,120, 89.4% of its 16 MiB. The size step cut 732,672 bytes on Windows and 499,712 on Linux without changing behaviour, and projected steps 28 to 34 at 3.8 to 7.3 MB more on Windows and 2.95 to 5.6 MB on Linux: over both budgets at the low end of the range, and over Windows' from step 28 ([measurements/binary-size.md](../measurements/binary-size.md), "The size step"). Of that range, QuickJS (step 28) is measured; step 30's MCP SDK is the widest guess.

[Decision 0036](0036-the-shipped-binary-is-optimised-for-size.md) named `panic = "abort"` as the reserve. Today it saves 2,039,808 bytes on Linux and 6,384,640 on Windows, and it is the option that changes what a bug does to a session ([decision 0012](0012-release-profile.md)).

## Options

The three the size step put to the owner, with what each leaves at step 34 at the low and the high end of the outlook ([steps/size-step/answered.md](../steps/size-step/answered.md)):

| | Budgets (Linux, Windows) | Spent by step 34 | Left at step 34 (Linux; Windows) |
|---|---|---|---|
| A | 20 MiB, 25 MiB | Nothing | 3.5 to 0.9 MB; 4.9 to 1.4 MB, every reserve unspent |
| B | 16 MiB, 18 MiB | Abort at step 28, whole-profile "z" on Linux by step 30 | 2.5 to −0.15 MB; 4.0 to 0.5 MB |
| C | 18 MiB, 22 MiB | Abort if step 30 lands in the upper half of its range | 1.4 to −1.2 MB; 1.8 to −1.7 MB before abort |

## Decision

- **The budgets are 20 MiB on Linux (both targets) and 25 MiB on Windows**, checked as before by `cargo xtask size --check` in the `main` workflow, `nightly` and each pull request's `pr-size` job.
- **The size is looked at again twice before step 34:** when step 28 merges, with the engine and its bindings measured, and when step 30's design chooses its MCP client.
- **The reserves, in order:** at step 30, an MCP client of our own in place of `rmcp`, which costs no speed; `opt-level = "z"` for the whole profile (1.1 MB on Linux, 1.7 MB on Windows), whose cost in speed the size step measured on the session log, the permission engine and the verifier; `panic = "abort"` (2.0 MB, 6.4 MB), last. This replaces decision 0036's "`panic = "abort"` is the reserve".

## Why

- **The footprint the vision asks for is start-up, memory and smooth rendering,** and the binary's size moves them little: when step 33's fix took 4.4 MB off, the first frame on the reference machine went from 1.89 to 1.55 ms, against 20 ms.
- **Unwinding is worth most at steps 28 and 30,** which bring scripts and MCP servers whose data the harness did not write. Spending abort to make room for them would give up the containment they most need.
- **The budgets leave room at the high end of the outlook** and keep every reserve, so that a step that lands high is met by a reserve, not by a budget raised in haste.

## What is given up

- A larger download and install: up to about 7 MB more on Windows and 4 MB more on Linux than the old budgets allowed.
- The old budgets' pressure: a step has more room before it must look for cuts. The pull request's `pr-size` job still shows each step's growth against `main`.

## Revisit when

- Step 28 merges: its measured size against the outlook.
- Step 30's design chooses its MCP client.
- A step lands outside its range in the outlook.

## Revisited when step 28 merged (2026-11-26), and the owner's decision

Written by the maintainers from the measurements, at the revisit this decision names, and decided by the owner on 2026-11-26.

**Measured.** The shipped `dist` binary, built on hosted runners by `cargo xtask size`:

| | Linux musl | Windows |
|---|---:|---:|
| Before step 28, at `119f09c2` (`main` just before its first pull request, #117) | 14,522,792 bytes | 17,498,112 bytes |
| When step 28 merged, at `69090915` | 17,513,528 bytes (16.70 MiB) | 21,224,448 bytes (20.24 MiB) |
| Growth in all | +2,990,736 | +3,726,336 |
| **Step 28's own:** the sum of its pull requests' own size checks | **+2,884,240** | **+3,613,696** |
| The other pull requests' between (#123 +4,096 and +4,608; #125 +98,304 and +96,768; #128 nothing and +6,656; #130 +4,096 and +4,608; #119 and #120 nothing) | +106,496 | +112,640 |

Step 28's own, by pull request (Linux, then Windows): #117, the engine and its host functions, +1,261,936 and +1,383,424; #118, `fetch`, +69,664 and +109,056; #121, extensions found and loaded, +352,352 and +480,768; #122, skills, +143,360 and +192,000; #124, protected writes, +20,480 and +28,672; #126, the hooks' seam, +307,296 and +445,952; #127, script hooks, +135,200 and +182,784; #129, custom commands, +225,312 and +286,720; #131, managing extensions and the harness's own approvals, +368,640 and +504,320. The figures add up, to the byte, to the two ends measured. The records are in [steps/28/ci.md](../steps/28/ci.md).

**Against the outlook, step 28 landed above its range on both systems:** +2.88 MB on Linux against +1.3 to +1.8 MB, 1.1 MB over its high end, and +3.61 MB on Windows against +1.45 to +2.0 MB, 1.6 MB over; 1.6 to 2.2 times its range on Linux, and 1.8 to 2.5 times on Windows. **The engine came in as measured beforehand; our own code is what the outlook missed.** A build of the same code with the engine's feature off (`scripts`, a branch never merged) is 1,737,296 bytes smaller on Linux and 2,094,592 on Windows: QuickJS linked alone was measured at +823,600 and +762,880, so the script hosting behind the feature is about 0.9 and 1.3 MB of it, and step 28's code outside the feature (custom commands, skills, command hooks, the management, the permission engine's refusal of the harness's own approving commands and their own check) about 1.15 and 1.5 MB more. The outlook had priced our own code at 0.4 to 0.6 MB on Linux for a step of its size. In the Linux binary's symbols (`cargo xtask size --breakdown`, which leaves C code out) the crates that grew most are `cineris_core` +450 KB, `cineris_ext` +214 KB, `serde_json` +84 KB, `cineris_policy` +83 KB, `cineris` +81 KB, `cineris_agent` +65 KB, `tokio` +57 KB and `rquickjs_core` +47 KB.

**What is left, and the outlook again.** To the budgets: 3,457,992 bytes on Linux and 4,989,952 on Windows. The outlook for steps 29 to 34 ("The outlook to step 34" in [measurements/binary-size.md](../measurements/binary-size.md), less step 28's row) was +1.65 to +3.8 MB on Linux and +2.35 to +5.3 MB on Windows. Taken again with step 28's ratio, each low end 1.6 times and each high end 2 times as large:

| Steps 29 to 34 | Linux musl | Windows | Against what is left |
|---|---:|---:|---|
| The outlook as written | +1.65 to +3.8 MB | +2.35 to +5.3 MB | within at the low end on both; over at the high end by 0.34 MB on Linux and 0.31 MB on Windows |
| Every step's range taken again | +2.6 to +7.6 MB | +3.8 to +10.6 MB | within at the low end on both; over at the high end by 4.1 MB on Linux and 5.6 MB on Windows |
| The guesses taken again, step 30 as written | +1.9 to +5.0 MB | +2.6 to +7.0 MB | within at the low end, by 1.6 MB on Linux and 2.4 MB on Windows; over at the high end by 1.5 MB and 2.0 MB |

Step 30's range is mostly a library's recorded cost (`rmcp`), which the ratio for our own code does not fit; the third row leaves it as written, and is the one the maintainers take as likely. On it, the reserves in their order cover the high end: an MCP client of our own at step 30, then `opt-level = "z"` for the whole profile (1.1 MB on Linux, 1.7 MB on Windows), then `panic = "abort"` (2.0 MB, 6.4 MB).

**The owner's decision (2026-11-26).** The budgets, 20 MiB and 25 MiB, and the reserves in their order, stand unchanged, and **step 30's design, as it chooses its MCP client, is the next point to decide whether a reserve is spent.**

## Revisited at step 30's close (2026-12-04), and the owner's decision

Written by the maintainers from the measurements at step 30's close, and decided by the owner on 2026-12-04. The owner spent the first reserve on 2026-11-27, an MCP client of our own in place of `rmcp` ([steps/30/answered.md](../steps/30/answered.md), point 1).

**Measured.** The shipped `dist` binary, built by `cargo xtask size` on hosted runners at the close's head (on `main` with all of step 30's other pull requests): **Linux musl 19,041,528 bytes (19.04 MB, 18.16 MiB), 1,929,992 left under 20 MiB (1.93 MB, 1.84 MiB); Windows 23,249,920 bytes (23.25 MB, 22.17 MiB), 2,964,480 left under 25 MiB (2.96 MB, 2.83 MiB).** Step 30 added +1,040,512 bytes on Linux and +1,398,272 on Windows in all, by its pull requests' own size checks ([steps/30/parts/pr8-close.md](../steps/30/parts/pr8-close.md), "The size"). The MCP client behind its feature, `mcp`, costs **848,000 bytes** (0.85 MB, 0.81 MiB) on Linux (two plain `dist` builds, with and without it); on Windows about 1.19 MB (1.13 MiB), an estimate from Linux's ratio. **The owner decided on a first measure** taken on the reference machine at a head that did not yet hold parts 6 and 7 (18,644,224 bytes on Linux, 2.33 MB left; Windows about 3.4 MB left, an estimate), which left about 0.4 MB too much room on each: the figures here replace it.

**The outlook to step 34** (in MB, with MiB beside the totals (1 MB is 1,000,000 bytes, 1 MiB 1,048,576; the budgets are 20 MiB, 20.97 MB, on Linux and 25 MiB, 26.21 MB, on Windows)): the signed approvals about +0.3 on Linux and +0.4 on Windows; step 29 +0.6 to +0.9 and +0.85 to +1.25; steps 32 to 34 with the fixes between, as the revisit above took them again, +0.1 to +1.4 and 0 to +2.0. In all +1.0 to +2.6 MB (0.95 to 2.48 MiB) on Linux and +1.25 to +3.65 MB (1.19 to 3.48 MiB) on Windows; what is to come is estimated on both systems, Windows' more loosely. The split differs from the design note's (point 1: steps 29 and 32 to 34 together +0.5 to +2.4 on Linux and +0.6 to +3.4 on Windows): step 29's own estimate, +0.6 to +0.9, is newer than the revisit's ratio taken again (+0.4 to +1.0 and +0.56 to +1.4), and takes its place, so the two together are now +0.7 to +2.3 and +0.85 to +3.25.

| | Left under the budget at step 34: low end; middle; high end | With "z" for the whole profile (1.14 MB, 1.09 MiB, on Linux; 1.72 MB, 1.64 MiB, on Windows): the high end |
|---|---|---|
| Linux musl | +0.93; +0.13; −0.67 MB (+0.89; +0.12; −0.64 MiB) | +0.47 MB (0.45 MiB) |
| Windows | +1.71; +0.51; −0.69 MB (+1.64; +0.49; −0.65 MiB) | +1.04 MB (0.99 MiB) |

The middle is within both budgets without a reserve, Linux's by only 0.13 MB; the high end is over both by about 0.7 MB (0.64 to 0.65 MiB), and "z" alone covers it, leaving `panic = "abort"` unspent. **The owner's decision (2026-12-04).** Spend nothing yet. Measure again after step 29 and the signed approvals merge, and spend "z" then only if the high end still crosses a budget. `panic = "abort"` stays unspent either way. The owner decided on the first outlook (the middle +0.53 and +0.95 MB, the high end over by about a quarter of a MB); the corrected one, above, has the same shape with less room, and is put to the owner with the close's pull request.


## Revisited: "z" is spent (2026-12-23), and the owner's decision

`main` had come within 21,000 bytes of 19.5 MiB on Linux, the line the owner holds below the budget, so step 32 could not land. **The owner decided on 2026-12-23 to spend the next reserve, `opt-level = "z"` for the whole profile,** with speed measured first and any hot code that is measurably slower kept at "s". **Of the reserves, only `panic = "abort"` is left, unspent.**

**Measured** ([measurements/binary-size.md](../measurements/binary-size.md), "The size z step"): **Linux musl 19,803,640 bytes (18.89 MiB), −643,072, 1,167,880 left under 20 MiB and 643,592 under the 19.5 MiB line; Windows 24,132,096 bytes (23.01 MiB), −1,028,608, 2,082,304 left under 25 MiB.** Everything at "z" would have saved 1,654,752 and 2,572,288 bytes; what stays at "s" gives back about 60% of it ([decision 0036](0036-the-shipped-binary-is-optimised-for-size.md), "Kept at "s"").

**Two slowdowns are accepted, the maintainers' decisions of 2026-12-24 and 2026-12-25.** The first is the loop's verification stage when no check runs, 0.57 to 0.68 µs on the reference machine, of a 50 µs budget. Keeping it would have taken `cineris-agent` at "s", 86,016 bytes on Linux and 133,120 on Windows. The second is a key's frame while idle, through the terminal, of a 2 ms budget at the 99th percentile: in the shipped build 0.112 to 0.127 ms at the median on the reference machine, and 0.002 and 0.015 ms longer in two runs on Linux runners. Its ranges overlapped in each run, but its median was above the tree's before the step in every Linux run, so it is probably real; on a Windows runner it was the same. "Any hot code that slows down stays at its level" holds for everything else, the interface included: at "z" its first frame was 42 to 45% slower, and it stays at "s".

**The outlook to step 34, taken again** (in MB of 1,000,000 bytes). No step of the four has been measured: every figure is a guess, the size step's range for the step with each low end 1.6 times and each high end twice as large, as step 28's landing showed, and the middle between them. It is the range the revisit at step 30's close used, by step.

| Step (all guesses) | Linux: low; middle; high | Windows: low; middle; high |
|---|---|---|
| 32, Hardening pass | 0.00; +0.15; +0.30 | 0.00; +0.20; +0.40 |
| 33, Performance pass | −0.15; +0.08; +0.30 | −0.20; +0.08; +0.40 |
| 34, Release engineering | +0.08; +0.24; +0.40 | +0.11; +0.35; +0.60 |
| Fixes between the steps | +0.08; +0.24; +0.40 | +0.11; +0.35; +0.60 |
| **In all** | **+0.01; +0.71; +1.40** | **+0.02; +0.98; +2.00** |
| Left under the budget at step 34 | +1.16; +0.46; −0.23 | +2.06; +1.10; +0.08 |
| Left under the 19.5 MiB line | +0.63; −0.07; −0.76 | (the line is Linux's) |

**On Linux the budget holds in the middle, by 0.46 MB, and not at the high end, over by 0.23 MB; the 19.5 MiB line holds at the low end only,** the middle being over it by 0.07 MB and the high end by 0.76. On Windows the whole range is within the budget, by 0.08 MB at the high end. The line stands. What is left to win on Linux short of a decision is in [the open item on the interface](../outstanding/the-interface-at-z-but-for-its-first-frame.md). `panic = "abort"` would save 2.0 MB on Linux and 6.4 MB on Windows (measured on 2026-11-19), and stays the owner's to spend.
