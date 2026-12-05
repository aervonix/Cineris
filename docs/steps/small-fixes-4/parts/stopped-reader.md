# The fourth small fixes: a stopped reader reads what its pipe held

When a command's output is held by a process that left its tree, the runner stops listening a moment after the tree is gone. On Linux a reader waits on its pipe and on the stop together (`OutputPipe::read`, `crates/cineris-sandbox/src/tree/unix.rs`), and when both were ready **it took the stop first**: bytes the command wrote before it exited, which the reader had not yet read, were dropped. With real time the runner's linger and one second of `SETTLE` come before the stop, so only a reader starved of the processor for that long lost anything; a test on the test timer, which ends those waits as soon as they start, lost a word now and then under load.

## What was seen

`cineris-tools`' `process_apart::sys_a_process_that_left_the_tree_holding_standard_error_has_its_reader_stopped` failed once in a tooling step's run of `mutate` in eight shares, its standard error read empty ([steps/tooling-13/parts/a-sharded-mutate.md](../../tooling-13/parts/a-sharded-mutate.md)). `stress -p cineris-tools --count 300 --cores 2 --load 6` of it alone failed 1 time in 300 on `main` (seed 297, its standard output read empty).

## What was built

- **A stopped read gives what the pipe holds first.** Once the stop is seen, the reader reads what the pipe holds, without waiting, and says it was stopped only when the pipe is empty, or says closed when the pipe has closed. Once it has found the pipe empty it stays stopped: what is written after that is not read.
- **Bounded.** After the stop it reads at most 64 KiB, a full pipe at Linux's default size, so a process that goes on writing cannot keep the reader.
- **Only the order changed.** A read that is not stopped is as it was, and nothing else of the runner changed. Windows' reader, which cancels its read, is not touched.
- **Tests** (`tree::unix::tests`, deterministic, on one thread, starting no process): a word written before the stop is read, then the read is stopped while a writer still holds the pipe; a writer that refills the pipe after every read gets exactly 64 KiB read after the stop, then the stop; a stop with nothing in the pipe ends the read at once, and a pipe whose writers have gone reads as closed.
- **Breaks** (`mutations/small-fixes-4.breaks`): `a-stop-drops-what-the-pipe-held` (the stop taken first again), caught by all three tests; `a-writer-keeps-a-stopped-reader` (the bound never spent), caught by the bound's test at once; `a-stopped-read-takes-what-came-after` (a read that found the pipe empty taking what came later), caught by the first test.

## The review

An independent review found no fault the change adds, and checked every reader of a command's output: none tells a stopped read from a closed one, or needs nothing after a stop. What it raised was done: a stopped read that has found its pipe empty now stays stopped, as `OutputStop::stop` says, where before it would read what a writer added later (bounded all the same); the bound's test fails at once rather than at its time limit; and the first break names all three tests that catch it.
- `OutputStop::stop`'s documentation says what a stopped read gives on Linux.

## Measured

`stress -p cineris-tools --cores 2 --load 6` of the `process_apart` test above, on the reference machine:

| Tree | Runs | Failed |
|---|---|---|
| `main` | 300 | 1 (seed 297) |
| `main` | 1000 | 1 (seed 673) |
| With the fix | 300 | 0 |
| With the fix | 1000 | 0 |

The failure was rare, so the counts alone show little; the three unit tests are what show the order, every time, and the first break shows that they catch the old order.
