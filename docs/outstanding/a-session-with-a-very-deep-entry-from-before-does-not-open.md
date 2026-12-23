A session whose log holds an entry nested 124 levels deep or more, written before the log refused one, does not open.

- Area: cineris-session
- Owner: step 32

| Item | Who | When |
|---|---|---|
| **A very deep entry from an earlier build cannot be read.** The JSON reader takes 128 levels, and an entry has a few of its own round a tool call's arguments. Until the dependency advisories step the log accepted arguments nested up to 127 levels, so ones of 124 to 127 were written as a line that no build reads, and the session does not open: "the entry … cannot be read again: recursion limit exceeded". New ones are refused ([architecture/07-sessions-and-context.md](../architecture/07-sessions-and-context.md), "Reading"). The file is whole, and its text can be read by hand. Arguments of 122 or 123 levels open, but an attached terminal may pass over the line that brings them, which has more levels of its own. **To decide:** whether such an entry is skipped and reported when the session opens, as a damaged line is, or read with a reader that has no limit (`serde_json`'s `unbounded_depth`, with a bound of our own). No session is known to have one. | Step 32 (hardening pass) | Before the first release |
