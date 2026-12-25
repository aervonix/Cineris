# 0036: The shipped binary is optimised for size, without ICU, and holds no path of the machine it was built on

- **Status:** Accepted by the owner on 2026-11-16 (the size study's plan B, chosen by the owner; the home paths and the pull-request size job, the owner's picks from the same study). It replaces the line "`opt-level = 3` for `dist`. Size optimisation is held in reserve." of [decision 0012](0012-release-profile.md), which the owner left as it is; the rest of 0012 stands, unwinding on panic included. Its reserve (`panic = "abort"`) is replaced by the order of reserves in [decision 0039](0039-the-binary-s-budgets-are-20-mib-on-linux-and-25-on-windows.md) (the size step, 2026-11-19). **Amended on 2026-12-06 by the maintainers,** at step 29's close: `cineris-protocol` is built at `opt-level = "z"`, and the few of its functions that another crate's hot path calls are kept inline ("Functions kept inline"). **Amended on 2026-12-23 by the owner,** who spent the reserve of [decision 0039](0039-the-binary-s-budgets-are-20-mib-on-linux-and-25-on-windows.md): the whole profile is at `opt-level = "z"`, and what a measurement showed slower there stays at "s" ("Kept at "s"", the size z step).
- **Date:** 2026-11-16

## Context

After step 23 the Windows `dist` binary was 19,226,112 bytes (18.34 MiB), over its 18 MiB budget ([performance-budgets.md](../performance-budgets.md), "Binary size"), and the `main` workflow's `size-windows` job failed on every push (run 43811142390, issue #61). The Linux musl binary had 518,808 bytes left, about one step's worth. Steps 24 to 34 are expected to add 4.5 to 6 MB more on Linux and about 1.3 times that on Windows: the script engine and the extension crate, the MCP client, and the rest.

A read-only size study measured what the binary is made of and what each option saves, on the `main` workflow's runners and on the reference machine. Its figures, its method and the outlook are in [measurements/binary-size.md](../measurements/binary-size.md). Two more findings came with it:

- **A binary built on a developer's machine named its user.** It held 399 to 512 source paths under the build machine's home folder (the panic locations of every third-party crate, which cargo compiles from `~/.cargo/registry/src/…`). CI's binaries held the runner's home folder, whose user is `runner`. Rule 3 of the build plan forbids it wherever the binary is built.
- **A pull request never saw its own size.** Only the `main` workflow checked it, after the merge, which is how step 23's second pull request took Windows over.

## Options

The study's, largest Windows saving first (Windows, Linux musl). The speed figures are the study's, a release build on the reference machine against `opt-level = 3`.

| Option | Saves | Costs |
|---|---|---|
| `opt-level = "s"` and `panic = "abort"` | 10.0 MB, 5.8 MB | Everything "s" costs below, and a panicking tool, background task or highlighter thread ends the whole process (decision 0012's reason for unwinding). |
| `opt-level = "z"` | 6.6 MB, 5.1 MB | The views' frame +100%, highlighting +80%, the map +55%, the first frame +25%. |
| `panic = "abort"` alone | 6.5 MB, 2.2 MB | As above. Unwinding is a third of the Windows binary: 8 to 25 times what decision 0012 measured on a spike. |
| **`opt-level = "s"`** | **5.3 MB, 4.2 MB** | The views' frame +50% (0.15 ms against a 2 ms budget), highlighting from cold +30% (off the UI thread), the map +10%, the first frame faster. |
| Our crates at "s", third-party at 3 | 4.0 MB, 3.2 MB | Less saved, two settings to keep. |
| `opt-level = 2` | 1.0 MB, 0.6 MB | Too little. |
| Highlighting off; reqwest without HTTP/2 | 0.6 MB and 0.5 MB each | Features decisions 0015 and 0004 want. |
| **`idna_adapter` held at 1.0** | **134 KB, 139 KB**, 21 crates | A URL whose host has letters outside ASCII is refused; its `xn--` form works. |

## Decision

- **`opt-level = "z"` for the shipped binary, and "s" for what "z" slows** (since the size z step, 2026-12-23; "s" for all of it before). The level is set on `release`, which `dist` inherits with every package's override, so that every measurement made in `release` (`cargo xtask perf`, the `perf_` tests, `try -f profile=release`) runs code optimised as the shipped binary's is. `release` keeps thin LTO over 16 units, which builds in a fraction of `dist`'s time; nothing builds at `opt-level = 3`. The exceptions are the table "Kept at "s"", below, each with what showed it hot and what it costs, and `cargo xtask rules` fails when the table and the root `Cargo.toml` differ, either way. **The rule is there to catch a mistake, not someone who means to get past it.** It reads the levels in the root `Cargo.toml` where they are written plainly, a table a package and a value a line, and refuses the other forms it knows of; it refuses a profile, a level or another file named in `.cargo/config.toml`, and a second tracked configuration of cargo's. Anything else it does not see: a configuration outside the repository, a variable of the environment, or what a build command passes. `pr-size` and the measurements below stand behind it.
- **`cineris-cli` stays at "z": at "s" it takes the Linux binary over its budget on these levels.** With the levels below and this crate at "s" too, Linux is 25,291,072 bytes, 4,319,552 over 20 MiB and 5,487,432 more than without it, and Windows 245,248 more (`try` run 51489614974, 2026-12-24). It was the same in each of the three trials that had it at "s" and others of our crates at "z" (4.4 to 5.2 MB more than before the step on Linux; the first, 51389766352). With all our crates but `cineris-protocol` at "s", which is how it was before the step, it costs nothing of the kind. The step did not look for the cause: whoever tries this crate at "s" again measures the Linux size first.
- **`cineris-protocol` is at "z" with the rest** (it was the only crate there from step 29's close). Almost all of it is the derived code that writes and reads its types, which no hot path runs. The few of its functions that a hot path of another crate calls are marked `#[inline]`, so that they are built in the crate that calls them, at that crate's level: the table "Functions kept inline" names each, with the crate that calls it and what showed it hot, and `cargo xtask rules` fails when one loses its attribute or its name, or when that crate is not kept at "s".
- **Unwinding stays on.** `panic = "abort"` is the reserve: if Windows nears its budget again, it is the next 6.5 MB, and it is a decision for the owner, against decision 0012's reasons.
- **`idna_adapter` is held at 1.0** by a requirement of `cineris-llm` (`~1.0.0`, in the root `Cargo.toml`), not by the lockfile alone, which the next `cargo update` would undo. The harness refuses a host outside ASCII itself, with the `xn--` form named: the core when it reads a provider's `base_url` (`invalid_provider`), and the transport for any request. A test of `cineris-llm` fails if the adapter moves.
- **No path of the build machine in the binary.** Cargo's `trim-paths` is not stable on the pinned toolchain (1.99.1), so every build of the shipped binary through `xtask` (`size`, `startup --profile dist`, and step 34's `dist`) gives rustc a `--remap-path-prefix` for the home folder, cargo's home, the sysroot, the workspace and the target directory (`xtask/src/shipped.rs`). `cargo xtask size` then reads the binary and fails on any path under a home folder (`/home/…`, `/Users/…`, `C:\Users\…`) or under the build's cargo home. A plain `cargo build --profile dist` does not remap: the shipped binary is built through `xtask`.
- **Each pull request shows its size.** A job of `ci.yml`, `pr-size`, builds `dist` on both systems after the six required jobs pass, or when a tier's time is all that failed, and reports each binary's size, its room and its difference from `main`'s last record; over the budget it fails. It is not a required check ([testing-and-ci.md](../testing-and-ci.md), "Each pull request's binary size").

**Measured again whenever a package's `opt-level` changes, a row of "Kept at "s"" is added or taken out, or a crate starts to call `cineris-protocol` on a hot path:** the measurement that the package's row names, both trees on one machine (`cargo xtask perf-ab`), and the four `perf_` tests that took the figures in "Functions kept inline", each against the tree before the change, in the shipped musl `dist` build, the two side by side on an otherwise idle machine, warm and taking turns to run first. They are the arbiter of this decision, as the rule is only of its table:

| Test | Crate and binary | What it holds |
|---|---|---|
| `perf_two_hundred_turns_in_each_presenter` | `cineris-cli`, `system` | The session's time, the binary's CPU and its resident memory after 200 turns (`CINERIS_PERF_PRESENTERS=inline` for the inline presenter alone) |
| `perf_building_a_request_after_two_hundred_turns_of_reasoning` | `cineris-llm`, `it` | A request's build, prose and dense |
| `perf_start_to_first_frame_under_both_names` | `cineris-cli`, `system` | The first frame. **Not to be left out, and to be run on the levels that will merge, not only on a trial:** nothing else sees it. Headless start-up draws nothing, Windows' figure is too coarse to use, and in the size z step a mix with `cineris-tui` at "z" passed every other measurement of a budgeted path within the rule or within microseconds of it, with its first frame 42 to 45% slower |
| `perf_a_requests_round_trip_through_the_server` | `cineris-rpc`, `it` | A method's round trip, in memory and over a socket |

Each runs with `cargo test --profile dist --target x86_64-unknown-linux-musl -p <crate> --test <binary> <test> -- --ignored --nocapture` in each tree. `cargo xtask perf-ab --base <other checkout> --cargo-profile dist -p cineris-cli -p cineris-llm -p cineris-rpc perf_building_a_request_after_two_hundred_turns_of_reasoning perf_start_to_first_frame_under_both_names perf_a_requests_round_trip_through_the_server` compares the last three in one command, in the host's own `dist` build; the first can be added to it, and takes minutes a round.

## Kept at "s"

What "z" made measurably slower: a budgeted path more than 5% worse at the median, the two sides' ranges apart, on either system, or a budget crossed. Each package below was measured to be needed: "without it" is the final levels with that one package at "z", against the tree before the step ([measurements/binary-size.md](../measurements/binary-size.md), "The size z step"), five rounds or more (`cineris-stats` four), on a Linux runner where no machine is named. `cineris-base`, `-term`, `-config` and `-stats` were measured so with `cineris-tui` at "z". A package's cost is what the levels save more without it, on the runners, for all but `cineris-tui` measured with that crate at "z"; the costs do not add up exactly. `*` is cargo's name for every package that is not one of the workspace's: the third-party crates are one exception, since keeping only the 29 that the hot paths use saves 12 KB more on Linux and would be a list to maintain.

| Package | What showed it hot | Costs, Linux musl | Windows |
|---|---|---:|---:|
| `*` | A search, a stream's decoding, the store of what is known, highlighting. Without them: the store loaded +24 to +27% (its TOML), decoding +21%, a search +8 to +13%, a re-read's diff +15% at the 95th percentile. Highlighting was +41 to +53% with them and several of our crates at "z", and +3 to +7% once the hot ones of them were at "s" | 28,640 | 197,120 |
| `cineris-base` | Text widths, paths and hashes, under every crate below. Without it: the prompt's section 5 +56 to +59%, a permission decision +8 to +32%, the views' frame +24%, a full-screen frame +5 to +16%, their own crates at "s" where they are listed here | 20,480 | 25,600 |
| `cineris-term` | Every frame's drawing. Without it: a key's frame through the loop +21%, a full-screen frame +10 to +29%, the views' frame +19% | 4,096 | 11,264 |
| `cineris-tui` | The interface's first frame. At "z", in the shipped musl `dist` build: +42 to +45% on a Linux runner (3.0 to 4.3 ms). At "s", +1 to +3% there, and on the reference machine +2 to +5%, within noise. A `release` build's was still +7% there, which `cineris-core` at "s" too would cure, for 630,784 bytes; what ships decides. A key's frame with 100,000 files listed was +17 to +20% at "z" too | 233,472 | 330,752 |
| `cineris-config` | Loading four files at each start and reload. Without it: +8.3% on a Linux runner over ten rounds, apart (0.55 to 0.60 ms), +4.3% on a Windows one, within noise | 81,920 | 121,856 |
| `cineris-policy` | A permission decision, on the path of every tool call. Without it: +12 to +53%, and the check of the harness's own commands +98 to +123% | 69,632 | 118,784 |
| `cineris-session` | Opening, resuming and listing sessions. Without it: +46%, +47% and +29% | 49,152 | 103,936 |
| `cineris-stats` | The usage panel's report from a year of history. Without it: +20% with the aggregates kept | 57,344 | 78,848 |
| `cineris-knowledge` | What a command's end tells of a project, and choosing a round's checks. Without it: +28 to +163%, and +35%; the prompt's section 5 +15% | 16,384 | 25,088 |
| `cineris-llm` | Reading a provider's stream and writing a request. Without it: a request after 200 turns of dense reasoning +73 to +106%, of prose +22%, a long answer decoded +5 to +10% | 36,864 | 73,216 |
| `cineris-index` | The index's cold pass and its warm pass with the map. Without it: +57%, and +20 to +29% | 28,672 | 45,568 |
| `cineris-tools` | A changed file's diff, and a search. Without it: a re-read's diff +14% at the median and +26% at the 95th percentile, a search +3% | 110,592 | 174,080 |

## Functions kept inline

Each is in `crates/cineris-protocol/src/message.rs`. With the crate at "z" and none of them kept inline, a request after 200 turns of 16 KiB of dense reasoning took 2.20 ms to build against 1.36 ms at "s" (a release build for the reference machine's own C library, whose figures are not those of the musl build below): every provider protocol writes its strings with the first, and the next three write a replayed reasoning part. The last was found by a profile of the 200-turn session once the first four were kept inline: the one function of the crate's own that stood among the session's hot ones (149 of 11,003 samples), where at "s" it had been built into the writer.

| Function | File | Called from | What calls it hot |
|---|---|---|---|
| `write_json_string_contents` | `crates/cineris-protocol/src/message.rs` | `cineris-llm` | Every provider protocol, for each string of a request |
| `Framed::write` | `crates/cineris-protocol/src/message.rs` | `cineris-llm` | A request, for each replayed reasoning part held in its frame |
| `ReasoningPart::write_raw` | `crates/cineris-protocol/src/message.rs` | `cineris-llm` | A request, for each reasoning part sent back as the provider gave it |
| `ReasoningPart::write_raw_object` | `crates/cineris-protocol/src/message.rs` | `cineris-llm` | A request, for each such part that is one JSON object |
| `next_to_escape` | `crates/cineris-protocol/src/message.rs` | `cineris-llm` | `write_json_string_contents`, for each run of text it escapes |

With all five kept inline, against the same tree at "s", on the reference machine, in the shipped musl `dist` build, the two side by side on an otherwise idle machine ([measurements/binary-size.md](../measurements/binary-size.md), "Step 29's close"): the 200-turn inline session 9.6 to 9.9 s against 9.6 to 9.9 s, the binary's CPU 10.0 to 10.1 s on both, and its resident memory after the turns 38.6 to 38.7 MB against 38.8 to 38.9 MB (six rounds each, both warm); the request build 1.32 to 1.41 ms against 1.32 to 1.42 ms (prose) and 6.35 to 6.62 ms against 6.27 to 6.87 ms (dense); the first frame under both names 1.98 to 2.24 ms against 2.08 to 2.33 ms; a request's round trip through the server, whose every method this crate decodes, 365 to 372 µs against 365 to 404 µs in memory and 381.5 to 382.9 µs against 378.4 to 382.3 µs over a socket (five rounds each).

**A generic can carry "z" out of the crate.** At "s" and "z" the compiler shares generic instantiations between crates: a crate that needs one that a crate it is built on has already built uses that crate's copy. So the crates built on `cineris-protocol`, which are nearly all of them, may use its "z" copies of the generics it builds, the standard library's, serde's and serde_json's. A second profile, of the shipped build, found one on a path that runs: `str::trim_start_matches` with `char::is_whitespace`, which `Framed::new` called through `trim_start`, ran in its "z" form in the index's extraction and in `cineris-llm`'s check of a stored block (0.3% of the session's CPU), with `next_code_point` standing alone as a function of its own, where at "s" it is built into its caller. `Framed::new` now trims through a closure of its own, whose instantiation no other crate needs. Others moved in the symbols, serde_json's writer and reader of a `Value` and the nodes of a `BTreeMap` of them among them, and showed on no path measured. The rule cannot see such a case: a profile can, or the symbols of an unstripped build (`cargo xtask size --breakdown` keeps one) compared with the tree's at "s", and the callers of each that moved.

## Why

- **"s" saves 4 to 5 MB on each system and every speed figure stays far inside its budget,** measured before and after on the reference machine and on both hosted runners ([measurements/binary-size.md](../measurements/binary-size.md)). The harness's hot paths are rendering, highlighting, the map and JSON decoding; each was measured, and the slowest change leaves the figure a small fraction of its budget.
- **Unwinding is what keeps a bug in one tool from ending an hour-long session.** It costs far more than 0012 thought, and that is recorded, but "s" alone brings Windows well under its budget with room for the steps planned.
- **Measuring what ships.** With `release` at 3 and `dist` at "s", every speed figure of record would describe code nobody runs.
- **A host with letters outside ASCII is rare for a model provider,** and its `xn--` form is always available.

## What is given up

- Speed, by the measured amounts, against `opt-level = 3`: the views' frame, highlighting from cold and JSON decoding are slower at "s"; the figures and their budgets are on the measurement page.
- A provider URL whose host has letters outside ASCII must be written in its `xn--` form.
- A `dist` binary built by hand with cargo is not checked and holds the builder's paths; the shipped one is built through `xtask`.
- Each pull request that can change the binary spends runner minutes on two `dist` builds, measured in [testing-and-ci.md](../testing-and-ci.md).
- `cineris-protocol`'s own code runs slower at "z" wherever it is not kept inline: decoding and encoding the protocol's types, which no path measured runs hot.

## Revisit when

- Windows nears its budget again: `panic = "abort"` is the reserve, for the owner to decide.
- A speed figure nears its budget at "s": "s" for our crates and 3 for one hot third-party crate (or the reverse) is the finer setting the study measured.
- A path grows hot in a crate at "z", or a crate at "s" stops being hot: its row is added or taken out with the measurement, and the size of the change on both systems.
- Cargo's `trim-paths` is stable on the pinned toolchain: it replaces the remapping.
- A profile of a hot path finds a function of `cineris-protocol` in it, or a generic in its "z" form: keep the function inline, or give the crate an instantiation of its own as `Framed::new` does, and add its row to "Functions kept inline". And if the protocol grows a hot path of its own, measure it at both levels.
- A provider or a user needs a host outside ASCII: the adapter's newer versions bring ICU back, at the cost above.
