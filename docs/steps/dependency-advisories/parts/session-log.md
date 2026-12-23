# The dependency advisories: the session log

A session log could hold an entry that it could not read back, and the session then never opened again. Found while the exposure of RUSTSEC-2026-0650 was traced ([json-reader.md](json-reader.md)), and there before it.

## What was wrong

`serde_json` with `raw_value` on takes an object whose **first** key is `$serde_json::private::RawValue` for the JSON text its value holds. It writes an object's keys in order, `$` before any letter. So arguments a model sent as `{"path": "a", "$serde_json::private::RawValue": "1"}` read as they were written, and the line they were stored in had the special key first and did not read. A tool call is stored whatever comes of it, with no approval, so any model could do this to its session, and so could anyone whose text the model read.

| Arguments of one stored call | With `serde_json` 1.0.154 | With 1.0.157 alone | Now |
|---|---|---|---|
| The key second, 53 KB of nested text in it | Each later open ended the process: the stack overflowed | The session did not open | Refused, the model told why; the session opens |
| The key second, one character in it | The session did not open | The same | The same as above |
| Nested 124 to 127 levels, with no special key | The session did not open: the entry has levels of its own round them, and the reader takes 128 | The same | The same as above |

The same went for what an extension's tool returned and what it kept in `cineris.state`, and for the definitions of a server's tools, which are stored as values too. A server's structured result is stored as text, so it could not.

## What was built

- **`cineris_base::json`**: which values the harness keeps, and one reader. `take` reads a text from outside and refuses what could not be kept, `check_kept` looks at a value, `read_line` reads the harness's own lines, and `read_strictly` is the reader of a hook's answer that refuses a key given twice, moved here from `cineris-ext`: one reader where there would have been two.
- **At the door,** 100 levels and no such key: a tool call's arguments, a hook command's answer, what a script returns, hands a host function or registers, and a server's tool, left out with the reason. The 100 are the value's own: a hook's replacement arguments and a value for `cineris.state` come in an object that is not counted, so a hook can hand back any arguments a model may send. `cineris.state` takes no value under that key either: the file of a project's values would have it as a key of its own, and gave it back under another name.
- **At the one place that writes,** `entry::encode`: the whole entry, at the reader's own limit, before anything is written.
- **The log's reader** and the reader of a project's file of an extension's values have no key of their own. A line written with the special key before reads, with ` (reserved)` after the key's name, so that no later reader trips over it: the typed entry, an event to a client, `attach`, an export, a fork.

**Every other place where one part reads what another wrote** was looked at for the same key. An event, an answer or an approval request is a value from a session, so it holds none now; an attached terminal passed over such a line before, an approval request among them, which then waited for an answer nobody was asked for. The registration cache and the checks' report hold a schema that `from_js` has taken, and a cached one is held to the same when it is read, since an earlier build may have written it. The statistics, the prompts' history and the index hold no value from outside, only texts and numbers.

**The error** a model or a script gets says what is wrong: "is nested more than 100 levels deep", or "has the key `$serde_json::private::RawValue`, which is reserved".

## A secret behind the escapes of JSON

The same look at the log found a gap in what keeps a secret out of it. A provider's block is stored as the text it came in, so before it is, the filter looks at it with its escapes undone: a key may be spelled with `\u` escapes all through. That was done by reading the block as a value, and a block that did not read (nested past 128 levels) was taken to hold nothing. There were three more ways past it:

- JSON written in a string of the block's JSON has a second layer of escapes.
- Every other text of an entry was looked at as it stands, with no escapes undone: arguments that could not be read, those of an attempt that was given up among them, JSON in a string of arguments that could, and an answer's own text.
- A key of an argument was never masked, even in plain sight: only values were.

What was built:

- **`SecretFilter::redact_escaped`** (`cineris-base`) undoes the escapes of a text itself, a layer at a time, up to eight, and never reads it as a value. So there is no text it cannot look at, however deep it nests and wherever it was cut. The credentials of every layer are found before any is masked, so one that is part plain and part escaped goes to its end: `Bearer abc…\/def…`, as some encoders write it, kept its second half before. What it finds is masked where it is written, escapes and all, and the rest of the text stays to the byte. A text with more layers than that, and `\u` escapes still in the last, is masked whole: what is behind them was not seen. A long run of backslashes is no such text. In 23,093 text files of the crates' sources (276 MiB), whole, line by line and as strings of JSON, it masks nothing that the filter did not mask before. What it costs is in [performance-budgets.md](../../../performance-budgets.md), "Data paths".
- **Two older gaps of the filter,** found by the last look at it and closed in every place that uses it: one of the harness's own keys was kept in part where a known shape began before it and ended in it (`Bearer ` and a key that has a `:` in it), and a PGP private key, whose first line says `PRIVATE KEY BLOCK`, was not masked at all.
- **What masking costs at worst:** where a key is found, every escape of the text is listed to find where it was written, 32 bytes each, so a text of nothing but backslashes with a key under eight layers takes about 32 times its size for a moment. The largest single text from a model, a server or a web page is 4 MiB; one line of a patch of uncommitted changes may be up to 50 MiB, and costs next to nothing extra unless it is such a text. And a private key whose closing line is itself partly in escapes is masked with what follows it.
- **The log's filter is that one,** for every text of every entry, and an export's with it. In JSON that is somebody else's, keys are masked as values are, and a value whose key was masked keeps a name of its own.
- **What is stored for a block that holds a key** is what was stored before for one with the key in plain sight: the message without any of its provider blocks, its text and its tool calls kept, masked, and marked as altered. **The person is told** in a line, as before. **The session that runs** keeps the message as it came and replays it. **The next run** sends the message's text and calls without the block, and the reasoning after it is not sent back, which every provider takes.
- **A block that only nests deeply is kept and replayed,** by this run and the next.
- It needs a provider or a model that writes the user's key in escapes. Found by reading, and shown by the tests below before the fix.

**Other places that could answer "nothing found" for what they cannot read:** the core's export and the terminal's leave out an item that does not read back after masking, and never give it unmasked. The diagnostic log, a server's standard error, a command's output and the knowledge store look at text as it stands, and undo no escapes: a key spelled with them is masked when it reaches the session's log and not before.

## The tests

`cineris-session`'s `reads_back` has the rule as a property: values of any shape, most of them nested around the limit and half with the reserved key somewhere, in each kind of entry that keeps one; whatever is accepted opens again with the values it was given, and what is refused costs the session nothing. Beside it: the edge of the limit for each kind, with nothing written past it; and a log as an earlier build wrote it, opened, resumed, forked and sent on. The core's `turns::a_session_opens_again_whatever_its_calls_arguments_were` runs a model's calls end to end, through a second run of the program, and `ext_state::a_value_the_log_could_not_read_back_is_refused_and_the_session_goes_on` an extension's.

The breaks are in [`mutations/dependency-advisories.breaks`](../../../../mutations/dependency-advisories.breaks).

The secrets: `cineris-base`'s `redact` has the filter's own (`a_credential_behind_escapes_is_masked_where_it_is_written`, `escapes_with_nothing_behind_them_are_left_alone`, `a_text_in_too_many_layers_of_escapes_is_masked_whole`, `a_credential_partly_behind_escapes_is_masked_to_its_end`, `the_harnesss_own_key_is_masked_past_the_end_of_a_shape`, `a_pgp_private_key_is_masked_and_a_public_one_is_not`, and random texts in `whatever_is_masked_holds_nothing_and_loses_nothing_else`), and `cineris-session`'s `a_secret_that_is_a_key_is_masked_and_its_value_kept`. `cineris-core`'s `secrets` runs them end to end: `a_key_behind_escapes_is_masked_wherever_a_session_keeps_it` for an attempt that was given up, JSON in an argument, an answer's text and an argument's name, and `a_deep_block_is_stored_unless_it_holds_a_secret_and_the_next_run_goes_on` for both kinds of block, through a second run.

## Left open

A session that already holds an entry of 124 levels or more stays unreadable: [a-session-with-a-very-deep-entry-from-before-does-not-open.md](../../../outstanding/a-session-with-a-very-deep-entry-from-before-does-not-open.md).
