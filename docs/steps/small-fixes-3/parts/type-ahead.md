# The third small fixes: what is typed at the first frame

A product fault from the signed approvals, found by step 29's terminal tests of the extension review, and fixed on its own ahead of them.

## What happened

With an approvals key set up and no password asked as a session opens (none to use, or none may be asked), the application throws away what was typed while the program started, so that a password typed ahead of a prompt never reaches the input box ([09-tui.md](../../../architecture/09-tui.md), "The approvals password"). It decided that once `Approvals::to_use` had answered: a call into the program, made after the first frame, that reads the person's key and pins. The throwing away then read everything that had arrived by the time the call returned. Keys the person typed at the first frame, once it was on screen, were thrown away with the rest while the call ran.

Step 29's terminal tests type their request as soon as the input box shows. It never reached the box in 13 of 20 runs on a hosted Linux runner, 1 of 20 on a hosted Windows runner, and 3 of 40 on the reference machine. The tests of the signed approvals did not see it: they type only after the session's header, or after a dialog, by which time the call has long answered.

## The fix

**What a person loses,** in plain terms: the keys typed before the first frame, and any run of typing that started before it, up to a quiet gap; never `Ctrl+C` or `Ctrl+D` after the frame. Nothing typed at the frame otherwise.

- **Only what came before the frame.** While the first open's approvals are still to be decided (`App::decides_typed_ahead`), the loop reads what has arrived *before* it writes the first frame (`secret::password::arrived_on`, for at most the drop's own limit), each event with when its own first byte came. Reading before the write also leaves no gap between the write and the read.
- **Once the call has answered and says to throw the type-ahead away:**
  - the keys, repeats and pastes of that early batch go, a paste written over; a resize or a terminal's reply in it is kept and taken;
  - **the fence.** The end of that read is a fence, as the terminal prompt's is: a key, repeat or paste decoded later whose first byte came by it goes too (`App::typed_ahead_drops`). A paste still open at the frame, split by SSH, ConPTY or a slow terminal, would otherwise reach the input box whole, as would an ESC-led key held across it;
  - **typing that runs on.** When the batch, or a fenced event, held typing, typing that runs on from it is thrown away until the dialogs' quiet (`app::ready::QUIET`, a second) passes with none, so that a password typed ahead is never half kept. The quiet counts from when the program read the first byte of the last key typed ahead, and from when a key thrown away after the frame was read. Keys queued unread while the program's core started are read at the frame, so they count from it: the terminal test of a password typed while the core is held (`approvals::sys_a_password_typed_before_a_subcommand_or_a_run_asks_is_never_echoed`) typed its `Ctrl+D` as soon as the screen showed, which the rule threw away at first. **Time the loop was not reading is never quiet:** when typing ran up to the fence (its last key within the quiet of it), the quiet starts no sooner than when the decision returned (`terminal.now()` after `App::drawn`). Nothing is read while the frame is drawn and `to_use` runs, so keys typed straight through a call longer than the quiet (a cold disk, antivirus, a loaded machine, a network home folder) are read only once it returns, and counted from the frame they were kept: "hunt" before the frame went and "er2" typed during a call of 1.5 s reached the input box (the re-review of this fix). Keys that arrived before the frame but past `arrived_on`'s limit (`DROP_MOST`) are read after the frame and miss the fence; the run-on rule throws them away, its quiet starting no sooner than the decision. The first typing after the gap is kept, and the rule ends there;
  - **a way out is never held back** (the maintainers' decision): `Ctrl+C` and `Ctrl+D` whose first byte came after the fence are taken as at any time, as the password prompt's own rule has it, and they neither go on with the run nor end it. A password holds no control character, so neither is part of the run the rule protects. With that, the terminal test above passes as `main` has it;
  - when nothing typed came before the frame, nothing after it is thrown away, however long `to_use` takes.
- **When it says not to,** the whole batch is kept.
- **The order holds.** What was kept is taken, each event with its own time and burst, before anything read after it, and its frame is drawn at once. Whatever way the loop ends (the program asked to end by a key of the batch, or an error), what is left of the batch is forgotten, a paste written over.
- **Elsewhere, unchanged.** Where no `Approvals` is given, nothing is read early and nothing changes. Where nothing is to be thrown away (the approvals open, as `cineris attach`'s report them since the signed approvals' second pull request, or no key set up), the early batch is kept whole and taken before anything read after it, as it would have been read. The old drain stays for a drop decided outside the first frame: a wrong password at the session's start asks again (`ask_unlock` with a warning), and where `why_not_asked` refuses at that point, the drop is decided then, and everything that has arrived is drained.

The rest of the password's rules are as they were:
- a dialog's field takes keys no sooner than 300 ms after the first frame and a quiet second after the last key it did not take;
- `Ctrl+C` answers with nothing;
- what is typed while the program's core starts is not echoed by the terminal's line mode.

## Tested

In `app::tests`, with a device that delivers what has arrived when it is read, a program whose `to_use` adds input while it runs, and input that arrives after a quiet gap:

- `a_key_typed_at_the_first_frame_is_kept_while_the_approvals_are_decided`: nothing typed before the frame, a key typed during the call is kept.
- `typing_run_on_across_the_first_frame_is_thrown_away_until_a_quiet_gap`: typing before the frame and during the call is thrown away, typing after the gap is kept.
- `typing_that_stopped_a_quiet_before_the_first_frame_does_not_run_on`: the quiet counts from the last key typed ahead, not from the frame.
- `typing_run_on_through_a_slow_decision_is_thrown_away`: typing before the frame and during a call of 50 ms or of 1.5 s is all thrown away (the re-review's two tests, folded into the device with a clock it shares with the call).
- `ctrl_d_within_the_quiet_after_typing_ahead_ends_the_program` and `ctrl_c_within_the_quiet_after_typing_ahead_is_taken`: a way out within the quiet is taken, and a key read with it is still thrown away.
- `a_paste_split_across_the_first_frame_is_thrown_away` and `a_whole_paste_before_the_first_frame_is_thrown_away`: thrown away whole, and written over (the review of this fix found the first reaching the input box).
- `a_reply_before_the_first_frame_is_applied_when_the_typing_is_thrown_away`: a terminal's reply in the batch is still taken.
- `with_no_key_set_up_keys_before_the_first_frame_reach_the_input_box`, and `with_approvals_to_use_a_paste_before_the_first_frame_is_dropped_and_wiped`: a batch kept is taken, and the password's dialog drops a paste it was not ready for, written over.
- `what_is_left_of_the_batch_when_the_program_ends_is_written_over`.

Ten breaks in `mutations/small-fixes-3.breaks`, each caught, and the break of the loop's reads (`step-23/the-loop-reads-past-the-end`) still caught. The terminal tests that found the fault (`review::sys_`): 20 of 20 on the reference machine, and 20 of 20 again on two cores under load, with this fix on step 29's third pull request. The approvals' and the application's terminal tests (`approvals::sys_`, `tui::sys_`, 32 tests): 20 of 20 on the reference machine, with this branch on `main`.
