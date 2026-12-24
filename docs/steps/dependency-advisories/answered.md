# Answered in the dependency advisories step, on 2026-12-23

The nightly's `dependencies` job had failed on every run since 2026-12-07: `serde_json` 1.0.154, `serde` 1.0.229 (yanked) and `rquickjs-sys` 0.14.0 each had an advisory or a yanked release against it. This step moves to the fixed versions, shows with tests that each bug a user's input could reach is gone, and says what was exposed. It is not a numbered step of the build plan, and it lands as several pull requests, each with a record of its own in [parts/](parts/):

- **The JSON reader** ([parts/json-reader.md](parts/json-reader.md)): `serde_json` 1.0.157 and `serde` 1.0.230.
- **The session log** ([parts/session-log.md](parts/session-log.md)): whatever it accepts, it reads back.
- **The script engine** ([parts/engine.md](parts/engine.md)): `rquickjs` 0.15.0.

## The maintainers' answers

- **The order.** The JSON reader first, then the session log, then the engine, each a pull request of its own.
- **Size.** The bare updates stay under the 19.5 MiB the maintainers hold the Linux binary to, so no step waits for another to make room.
- **`Error.stackTraceLimit`.** A setter that passes a number on and ignores anything else, as libraries set it to a number; not a property that cannot be written.
- **What a model is told.** Arguments refused for their nesting or for a reserved key are refused with an error that says which, so that the model can correct itself. A hundred levels is enough.
- **Speed.** A provider's stream decodes 9 to 14% slower with the fixed `serde_json`. Accepted, as the fix of an advisory and well over its budget; step 33 looks at avoiding it.
