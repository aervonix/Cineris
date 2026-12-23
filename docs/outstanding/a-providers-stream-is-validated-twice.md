The provider decoders validate each `RawValue`'s text twice since `serde_json` 1.0.157, which made decoding 9 to 14% slower.

- Area: cineris-llm
- Owner: step 33

| Item | Who | When |
|---|---|---|
| **A provider's stream is validated twice.** `serde_json` 1.0.157, the fix of RUSTSEC-2026-0649, checks the text of a `RawValue` a second time as it is read from JSON, and both provider decoders read their members as `RawValue`s. On a Linux runner a large tool call of real code decodes at 199 MB/s of the stream where it was 226 (`perf_decoding_a_large_tool_call_of_real_code`), and a long answer in 28.7 ms where it took 25.2; on a Windows runner 143 MB/s where it was 158 ([steps/dependency-advisories/parts/json-reader.md](../steps/dependency-advisories/parts/json-reader.md), "Measured"). The budget is 80 MB/s on a runner, so nothing is over it. **To look at:** members read with a type of our own that keeps the text's place without `RawValue`, or fewer layers of `RawValue` in one event, and whether either is worth its code. | Step 33 (performance) | Before the first release |
