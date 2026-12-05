# The fourth small fixes: test points and stamps

Four settled items, given by the maintainers: two breaks caught only some of the time, a store's lock no test had a second writer come inside, and the Windows gap of a file rewritten at its size within one step of the clock. Nothing about how a store or a feature behaves changed, except how often the files of the last item are read again.

## A break of the test hooks' permits

`tooling-7/one-let-go-lets-every-thread-go` takes `state.permits -= 1;` out of `Shared::may_go` (`crates/cineris-base/src/hook.rs`). Its test, `hook::enabled::tests::one_thread_is_let_go_and_the_others_stay`, waited until one of two stopped threads had gone, and then looked at how many were stopped: with the break the second thread goes too, but only when it next runs, which the look could come before.

**The fix:** the test reads the hook's own record. Both threads are counted as stopped before the permit is given (`wait_reached_times(2)`); once one has left, the permit it went on must be spent (`permits == 0`, under the hook's lock, where the thread took it before it left), and one is still stopped. With the break the permit is never spent, so the test fails whatever order the threads wake in. Nothing waits on a time.

**Counts:** on the reference machine, beside other runs. With the fix reverted (the break made by hand), `stress -p cineris-base --count 300 --cores 2 --load 6` of the test failed 300 times in 300; with the fix, the test passed 100 times in 100 under the same load. The break run alone 20 times (`mutate tooling-7/one-let-go-lets-every-thread-go --again`, one run each): caught by its own test 20 times in 20. In the run of every break this change touches it was caught by four tests, its own among them.

## The test of the map turned off

`cineris-core::it index::with_the_map_off_no_pass_runs_in_the_background` proved an absence: with the break `step-18/the-map-off-still-indexes` a background pass starts, and the test saw it only if the pass reached the index's gate before the close.

**The fix:** two awaited points where an opening session decides (`cineris_core::THE_MAP_PASS_IS_STARTED` before `repo.warm()`, `cineris_core::NO_MAP_PASS_IS_STARTED` on the other side), compiled only with the test hooks. The test holds both, letting every arrival pass and counting it (`skipping(usize::MAX)`), and once the session is open asserts one arrival at "no pass" and none at "a pass": the decision is seen whatever the pass did after it. The break's `caught-by` is unchanged.

**Counts:** on the reference machine, beside other runs. With the break made by hand, `stress -p cineris-core --cores 2 --load 6` of the test failed 300 times in 300, in three runs of 100, every time at the decision's count (`(1, 0)` where `(0, 1)` was asked), before the turn; with the code as it is, it passed 100 times in 100 under the same load. The break's own run: caught by its test.

**Other tests of the same shape,** looked for (background work nobody awaits, and an assertion that it did not happen with no signal of the decision): the background work of `cineris-core` (the index's pass, the extensions' finding, the MCP servers' start, the shell's version probe, the read-ahead, the knowledge observer's writes, the usage and statistics threads) and the tests that say it did not happen. Most wait on a made signal first: the probe thread is joined by `Core::shutdown`, the observer's writes by `project/list`, the extensions' finding by the first turn, the index's start by a probe at the start. **One is of the shape,** and three breaks rely on it: `later_write_ran_while_the_question_was_open` (`cineris-core/tests/it/approvals.rs`, used by `approvals::with_fail_on_denial_a_later_call_waits_for_the_open_question`, `approvals::with_answers_may_stop_a_later_call_waits_for_the_open_question` and `sandbox::while_commands_are_confined_a_later_call_waits_for_the_open_question`) yields 2,000 times while a question is open and then asks whether a later write ran. Where everything the write waits for runs on the test's own thread the count is made, but a wait on the blocking pool would let a loaded machine pass the break (`step-13a/an-answer-never-stops`, `step-23/the-interface-cannot-hold-later-calls`, `step-26/a-question-does-not-hold-later-calls-while-confined`). Whether the write's path waits on the pool was not confirmed. A point at the loop's decision to hold a later call (`cineris-agent`, `round.rs`) would make it certain; that is outside these items, and left to the maintainers. Of lower weight, `hook_wiring::sys_a_sessions_own_hooks_run_as_it_opens_and_closes` asserts that a session-end hook's file is not there before the close, which a hook started early might not have written yet; no break relies on that assertion.

## The trust store's and the stored approvals' lock

`TrustStore::update` and `ApprovalStore::update` hold the store's lock from the read to the write. As the pins' store's test does, each store now has a point between its read and its write, compiled only with the test hooks (`trust::BEFORE_THE_TRUST_IS_WRITTEN`, `approvals::BEFORE_THE_APPROVALS_ARE_WRITTEN`), and a test that holds the first writer there and brings a second one in (`trust::tests::a_writer_between_anothers_read_and_write_waits_and_both_changes_are_kept`, two refusals; `approvals::tests::` the same name, two withdrawals). The lock is held, so the second waits and both changes are kept; where it was not, the test waits until the second too is at the point, and the last write loses the other's change every time. The breaks that let the lock go after the read and before the write are in [`mutations/small-fixes-4-stores.breaks`](../../../../mutations/small-fixes-4-stores.breaks), not step 12's lists. No test showed a lost write with the code as it is.

**Verdicts:** both breaks caught by their test, each by its own alone.

## A file rewritten at its size within one step of the clock

On Windows a stamp is the modification time and the size, so a second write of the same size inside one step of the file system's clock leaves it as it was (on Unix the file and its change time tell most such writes apart, but not a rewrite in place where the change time moves once a tick). The configuration's reload (`WatchList`) treats a file modified within two seconds of its stamp as unsettled, and looks again. The rule is now one helper, `cineris_base::is_unsettled` and `FileStamp::is_unsettled_at` (`UNSETTLED_WINDOW`, two seconds, either way), followed by each reader the items listed:

| Reader | What it does now | Test |
|---|---|---|
| The project's knowledge (`cineris_knowledge::Project::is_current`) | A snapshot is not current while either file was modified within two seconds of its reading: read again at every look until it settles. The engine's learned rules are made from a reading that looks as the files do, settled or not (`Project::looks_as_read`), or no rule would be in force for two seconds after each write. | `cineris-knowledge::it project::a_file_written_just_before_its_reading_is_read_again_until_it_settles`; `cineris-core::it knowledge::sys_an_accepted_command_runs_unasked_while_its_store_was_just_written` |
| The shells' versions (`cineris-core` `shell_cache`) | The answer of a shell modified within two seconds of when it was looked at is not kept: asked again the next time. | `shell_cache::tests::the_answer_of_a_shell_written_a_moment_before_is_not_kept` |
| The editing tools' check before the write (`cineris-tools` `change`) | A file modified within two seconds of when the change opened it has its content read again and compared before the write; changed, the call stops as for any change. | `change::tests::an_unsettled_file_rewritten_at_its_size_is_not_replaced` |
| The usage report's kept aggregates (`cineris-core` `usage`) | Aggregates read from a file modified within two seconds of the report are not kept: the next report reads it again. | `usage::tests::aggregates_read_from_a_file_written_a_moment_before_are_not_kept`; `cineris-core::it usage::the_aggregates_of_a_file_written_a_moment_before_are_read_again` |
| The index's cached outlines (`cineris-index` `walk::Stamp`) | Unchanged: it already had the rule (the `u` flag, read again by every pass until it settles, since step 18), with its test and its break (`step-18/an-unsettled-record-is-trusted`). The item listed it in error. | |

Every test sets the file's time and uses the test's clock: nothing waits. The breaks are in [`mutations/small-fixes-4-stamps.breaks`](../../../../mutations/small-fixes-4-stamps.breaks). `step-17/a-snapshot-another-change-overtook-gives-its-rules` was re-pointed at `looks_as_read`, the code it breaks as it is now. The docs that describe these stamps say the rule ([05-tools.md](../../../architecture/05-tools.md), [14-adaptation.md](../../../architecture/14-adaptation.md), [18-usage.md](../../../architecture/18-usage.md)).

**Verdicts:** every break of the list caught by the tests it names (seven), and `step-17/a-snapshot-another-change-overtook-gives-its-rules`, re-pointed, by its own test.

Both items on the gap are settled: the newer one's readers each follow the rule, and the older one's knowledge store, the Unix rewrite in place included, is read again while unsettled.

## Left open

- The survey's one test of the shape (above), for the maintainers.
- Nothing else: the five items are settled and their files deleted.
