# The agent loop

The loop lives in `cineris-agent`. It owns no I/O: everything it touches it reaches through a trait, so every behaviour on this page is tested with a scripted provider and fake tools, with no network and no real clock.

| Trait | What the loop asks of it | In `cineris-agent` until the real one exists |
|---|---|---|
| `ModelClient` (`cineris-llm`) | One request in, a stream of events out. | The scripted provider of the test kit, in tests. |
| `ToolSet` | The definitions to declare, and the tool a call names. | Implemented for `Toolbox` of `cineris-tools`. |
| `Policy` | Allow, deny or ask for a planned call, and put the question. It can also say that a call changes nothing, and that the turn stops here ("Approve", below), and it counts the times its rules narrowed, by which a call is decided again ("A call is decided again", below). | `AllowAll`. The engine is `cineris-policy` (step 12), which the core adapts to this trait in step 13. |
| `SessionStore` | Read the session once, append records, end a turn. | `MemorySessionStore`. The log is `cineris-session` (step 8), adapted in step 13. |
| `Context` | What a request contains, whether to compact first, and the compaction. | Built in step 15: not a trait any more, but the loop's own `Context`, made from `ContextParts` (the prompt's facts, the instruction files through the `InstructionFiles` seam, the project profile through the `ProfileSource` seam since step 17, the thresholds, the plan). The loop does its I/O and records for it (`turn::epochs`). See [07-sessions-and-context.md](07-sessions-and-context.md). |
| `Verifier` | One round of the project's checks. | `NoVerifier`: skipped. The core's runs the checks through the session's own shell (step 19, "Verification", below). |
| `EventSink` | Takes the session's events, without blocking. | The core's channel (step 13). |
| `Stats` | Takes the statistics events. | `NoStats`. `cineris-stats` (step 16). |

They are held as trait objects (`Arc<dyn ModelClient>`, `Box<dyn SessionStore>`), not as type parameters. The first draft of this page said "generic over". Objects give the same testability with no type-parameter list on every item and less to compile, and a call through one costs nothing next to a model request. As built in step 7.

## Vocabulary

- A **turn** starts with a user prompt and ends when the session is idle again. It can contain many model requests.
- A **request** is one call to the model and its streamed response.
- A **tool round** is the set of tool calls from one response, and their results.
- An **item** is what front ends display and what the log stores: a user message, an assistant message, a tool call with its result, or a notice.

## Turn state machine

The loop is an explicit state machine. There are no boolean flags such as "is retrying" or "is compacting": the state says it.

```
            ┌──────────────────────────────────────────────────────────────────┐
            ▼                                                                  │
 Idle ─► Preparing ─► Requesting ─► Streaming ─► Deciding ─┬─► ToolRound ──────┤
  ▲          │             │            │           │      ├─► Verifying ──────┘ (on failure)
  │          │             └── Backoff ◄┘           │      └─► Finishing ─► Idle
  │          └─► Compacting ─► Preparing            │
  └──────────────────── Interrupted ◄───────────────┴── (from every state that waits)
```

The picture leaves out four kinds of arrow that the table has: `Compacting` is also entered from `Requesting`, `Streaming` and `Deciding`, when the provider says a request did not fit; `Streaming` goes back to `Requesting` when a speed tier refuses part-way and the request is sent again at standard speed; `Preparing`, `Compacting`, `Requesting`, `Streaming` and `ToolRound` each go to `Finishing` when the turn cannot go on; and `Preparing` goes straight to `Verifying` for a turn that only verifies (`verify/run`, since step 19).

| State | What happens | Leaves when |
|---|---|---|
| `Idle` | Nothing. No timers. | A prompt arrives. |
| `Preparing` | Take steering messages from the queue. Assemble the request. Estimate tokens. | Ready → `Requesting`. Over budget → `Compacting`. Request or cost limit reached → `Finishing` with a `Limit` notice. For a turn that only verifies (`verify/run` on an idle session), → `Verifying` at once, or → `Finishing` with the outcome `limit` when a time limit is spent. |
| `Compacting` | Summarise and start a new context epoch (see [07-sessions-and-context.md](07-sessions-and-context.md)): with a summary prepared in the background if it is good, waited for if it is still running, or one asked for now. | Done → `Preparing`; for a turn that only compacts (`session/compact` on an idle session), → `Finishing`. The summary does not fit, or fails → `Finishing`. |
| `Requesting` | Send the request. Wait for the response to start. | Response starts → `Streaming`. Retryable failure → `Backoff`. The provider says the request does not fit → `Compacting`, once. Other failure → `Finishing`. |
| `Streaming` | Decode events, emit deltas, build the assistant message. Plan each tool call as its block ends, and start the ones with no side effects. | Stream ends → `Deciding`. Retryable failure → `Backoff`. A speed tier refuses part-way and the request is sent again at standard speed → `Requesting`. The request does not fit → `Compacting`, once. Failure for good → `Finishing`, with what arrived kept on the item and the error attached. |
| `Backoff` | The client waits before the next attempt. The retry notice is emitted on the way in. | The next event of the stream → `Requesting`: whatever it is, the wait is over and the request was sent again. (If that event is the final error, the turn then goes from `Requesting` to `Finishing`.) |
| `Deciding` | Record the assistant item. Look at the stop reason. | Tool calls → `ToolRound`. No tool calls, files changed since the last round of checks, rounds left, and time left on the turn's time limits → `Verifying`. A stop reason that says the request did not fit → `Compacting`, once. Otherwise → `Finishing`, or `Preparing` if a continuation is required. |
| `ToolRound` | Plan, approve, run and record every call. Calls that started early are joined here. | All results recorded → `Preparing`. The repetition guard stops the turn → `Finishing`. The policy stopped the turn over a call, or a call's run stopped it ("A stop from a call's run", below) → `Finishing`, with the outcome `denied`. |
| `Verifying` | Run the project's checks ([15-efficiency.md](15-efficiency.md)). After the first release, a check that speculative verification already ran against exactly this state is used instead of being run again. | Passed, skipped, incomplete, the round limit reached, or the round of a turn that only verifies ended → `Finishing`. A check stopped the turn → `Finishing`, with the outcome `denied`. Failed → append the failures as a notice → `Preparing`. Interrupted → `Interrupted`, once the round has stopped what it runs. |
| `Finishing` | Flush the log. Emit `turn.completed`. | The turn completed and a prompt is waiting → `Preparing` as a new turn. Otherwise → `Idle`. After a turn that failed or hit a limit, prompts that were waiting are held ("Steering and queued prompts"). |
| `Interrupted` | Cancel children, record what exists, emit `turn.completed` with outcome `interrupted`. | Always → `Idle`. Queued prompts are held and the front end is told. |

**The table of transitions is code.** Every change of state goes through one function, which checks it against `TRANSITIONS` (`crates/cineris-agent/src/state.rs`) in debug builds. Each transition has a scripted scenario (`crates/cineris-agent/tests/it/transitions.rs`), and one test fails when the scenarios and the table disagree in either direction: a transition with no scenario, or a scenario that makes a transition the table does not have.

**What a request has already been through travels with it,** from state to state, as data: that the context was compacted for it, that the provider said it did not fit and a compaction answered that, that it was sent again with a higher output limit. Each is allowed once, and a new request starts clean. None of it is a flag on the session.

**A completed turn means settled.** `turn.completed` is emitted only when no automatic work remains for that prompt: no retry pending, no compaction running, no tool running. Clients wait on that one event. Pi needed a separate "settled" event because its run-end event could be followed by retries and queued work (see [../reference-notes.md](../reference-notes.md)); this design avoids the second event by making the turn the unit that includes them.

## Streaming

The provider adapter yields neutral model events (see [04-providers.md](04-providers.md)). For each, the loop does three things: update the assistant message being built, emit an `Event` for front ends, and nothing else. Persistence happens once, when the item completes.

| Model event | Loop action | Event to front ends |
|---|---|---|
| Response start | Create the assistant item. | `item.started` |
| Text delta | Append. | `item.delta` (text) |
| Reasoning delta | Append to the reasoning part. | `item.delta` (reasoning) |
| Tool call start | Create a tool-call part. | `item.delta` (tool call started, with name) |
| Tool call arguments delta | Append the JSON fragment. Do not parse yet. | `item.delta` (arguments, coalesced) |
| Block end | Attach the provider's raw block. For a tool call, parse and validate the arguments. | none |
| Usage | Update running usage. | `usage.updated`, throttled to once per frame |
| Response end | Finalise. Append the item to the log. | `item.completed` with the full message |

`item.completed` carries the authoritative content. Deltas are a display convenience and may be coalesced or dropped under backpressure.

**Tool arguments are untrusted partial JSON until the block ends.** They are parsed once, at block end, and validated against the tool's schema. Invalid arguments never reach a tool: the call gets an error result that tells the model what was wrong, and the round continues. Arguments the session's log could not read back are invalid too: nested more than 100 levels deep, or with the key `$serde_json::private::RawValue`, which the JSON reader keeps for itself. What is kept of them is their text.

**Calls start as soon as their arguments are complete.** When a tool call's block ends, the loop plans it at once, while the model is still streaming the rest of the response.

- A call whose plan has no side effects (no write, exec or network effect) starts running immediately.
- A call that changes the session itself (`plan`, `remember`) has no such effect and still waits for the response to end: its plan says that it changes the session ([05-tools.md](05-tools.md), "The tool trait").
- A call that needs approval puts its question to the user immediately.
- A call with side effects that is already allowed starts when the response ends.

The split exists because a response can fail halfway and be retried. A read that ran for nothing costs nothing. A side effect that ran for a message that no longer exists would be wrong. The reasoning, and the later option to start side-effecting calls early too, are in [15-efficiency.md](15-efficiency.md).

**A call starts when its block ends, not before.** [15-efficiency.md](15-efficiency.md) once said a `read` could start as soon as its `path` argument was complete. That would mean parsing arguments twice and running a call whose other arguments are not known yet, against the rule above. As built in step 7, the block's end is the earliest moment.

## Tool rounds

A round has four phases. The split exists so that policy and scheduling work from declared effects before anything runs. Planning and approval begin during streaming, as described above; by the time the response ends, read-only calls may already be finished.

**1. Plan.** For each call, in the model's order, the tool's `plan` function validates arguments and returns an invocation plan with no side effects: the paths it will read or write, the command it will run, whether it needs the network, and its concurrency class.

**2. Approve.** The permission engine decides each plan: allow, deny, or ask (see [06-permissions-and-sandbox.md](06-permissions-and-sandbox.md)). Questions go to the front end one at a time, in call order. Calls that are already allowed start at once while a question for a later call is open. A denied call gets an error result that carries the user's reason if they gave one.

Two more answers, built in step 12:

- **"It changes nothing"** (`Decision::AllowReadOnly`). A shell command is planned as a call that may change anything, and so runs alone. When the engine has analysed the command and found every part of it on the table of commands that only read, the loop schedules the call as read-only: it runs beside other calls, and the shell tool does not look for what it changed. Its effects stay as declared, so it still waits for the response to end.
- **"Stop the turn here"** (`Decision::Stop`, and `Verdict::Stop` as the answer to a question). A denial is normally a result for the model, and the round goes on: the model may find another way. Where that is wrong, the policy says stop: a front end that cannot ask and was told to fail on the first denial (`--fail-on-denial`, [10-headless.md](10-headless.md)), and later the edge of a task lease (step 37).
  - The refused call gets its denial, with the reason.
  - **The turn stops at that call, in the model's order,** as it would if the calls ran one after another. A call the model wrote before it, and that was allowed, runs. A call the model wrote after it that has not started gets a result that says it did not run, and none of those starts from then on. So what a stopped turn did does not depend on which answer arrived first. (The first rule was "whatever has not started does not start", and whether a write before the refused call ran then depended on timing.)
  - An open question is withdrawn and no other is put: a call that was waiting for an answer does not run, wherever it stands. Calls that are already running finish: they were allowed.
  - Where the policy stops the turn over two calls, the turn stops at the first of them in the model's order. A read after the stop that had already started early finishes; nothing after the stop that changes anything can have started, because such a call waits for every call before it to be planned, and for the answer to every question before it that could be a stop.
  - **While a question is open, or waiting its turn to be put, whose answer could be a stop, no call the model wrote after it that has side effects starts.** Calls that only read still run beside the question. Whether an answer could be a stop is the policy's to say (`Policy::answers_may_stop`, built in the fixes to step 12, after the review found a write after the asked call starting and ending while the question was open). It says no only when **no** answer the front end can give is a stop. Today that is a person answering: the choices of an approval have no "stop", so a later edit runs while they decide. A front end that gains a way to stop the turn from a question (the terminal application, step 23; an approval answered over RPC, step 27), and a policy that answers with a stop when nobody can be asked (`--fail-on-denial`), say yes. **Since step 23** the interactive application sets `CoreOptions::answers_may_stop`, since its interrupt key stops the turn from a dialog. When in doubt the answer is yes: slower, and never wrong. The method has no default body: `Policy` is wrapped, so every implementation says ("Lints and formatting" in [testing-and-ci.md](../testing-and-ci.md)).
  - Once the round is recorded, so that every call has its result, the turn ends with the outcome `denied` and an error of the kind `permission` (code `permission_denied`).
  - If the response the call came from is thrown away and sent again, the stop goes with it, and the policy is shown the call again.
- **A stop from a call's run** (since the owner's decision of 2026-11-21, [docs/steps/stop-ends-turn/answered.md](../steps/stop-ends-turn/answered.md)). Some stops happen while a call runs, not when it is decided: the shell's, when a confined command changed protected paths, made the look stop short, left a process the kill could not clear, or found a protected path changed from outside since the last look ("A call is decided again", below; [security.md](../security.md), section 1); and an extension's, when one of its host calls is answered with a stop (nobody can be asked under `--fail-on-denial`, or the person stopped the turn) or a program it ran did any of the shell's. The tool marks its result as the stop (`ToolResult::stopping_turn`, kept by the output policy and by every wrapper of a tool), and the round ends at that call as at a call the policy stopped:
  - the call keeps its own result: it ran (a command that changed a protected path may itself have succeeded);
  - a call the model wrote after it that has not started gets the denial the policy gives every call of a stopped turn ("This call was not allowed to run, and the turn was stopped", with the reason), and none of those starts; an open question is withdrawn;
  - **the model is not asked again**, even when the call was the last of its response, and the turn ends `denied` with the error the policy's stop gives, which `turn.completed` carries. Before, the round ended only on the policy's stop of a call, and a stopped call that was the last of its response was followed by one more request, whose reply of text alone completed the turn;
  - a run kept from a response that was thrown away stops the turn when the response sent again uses it.

**3. Run.** The scheduler runs the allowed calls.

| Concurrency class | Examples | Rule |
|---|---|---|
| Read-only | read, search, list | Run in parallel, up to the limit (default 8, and it counts every running call of the round, whatever its class). A read-only call still waits its turn behind a keyed call it conflicts with (below). |
| Mutating, keyed | write and edit, keyed by canonical path | Calls on the same path run one at a time in call order, and so do calls where one path is inside the other. Calls on unrelated paths run in parallel. |
| Exclusive | shell (default), tools from extensions and MCP servers (always) | Runs alone: it waits for running calls to finish, and later calls wait for it. |

**A read conflicts with a write to what it reads.** A keyed call conflicts with a read-only call that reads one of its paths, lists or walks a directory that holds one, or reads something inside one. `edit a.rs` followed by `read a.rs` in one response therefore sees the edit, and `write src/new.rs` followed by `list src` sees the file. Two read-only calls never conflict. The rule is `Plan::conflicts_with` in `cineris-tools` ([05-tools.md](05-tools.md), "The tool trait"), which works from each plan's effects and paths; it was settled in step 6. A tool from an extension or an MCP server whose spec says exclusive is exclusive whatever its plan says.

Conflicting calls always run in the model's order. Calls that do not conflict run together. The class is part of each tool's contract ([05-tools.md](05-tools.md)), and a tool may refine it per call (for example a shell command that the policy has proven read-only).

As built, one rule decides what may start: a call waits for every earlier call it conflicts with, and for every earlier call whose plan is not known yet, which could turn out to conflict. Planning, a question and a tool run are each a task that reports to the loop, so the decision is made in one place. A task that panics reports an error result in its place, and that holds for a question too: the call gets the error and the next question is put.

- **"The model's order" is the order of the blocks' indexes,** not the order the blocks happened to end in. While the response is arriving, nothing after a tool call that is still being written starts or is asked about.
- **A call that is not scheduled as read-only is taken to have side effects,** whatever effects its plan declares, and so waits for the response to end. A tool from outside whose author declared nothing is exclusive ([05-tools.md](05-tools.md)), and must not start early because its list of effects is empty.
- **Each round has a number, which tools are told** (`RunCx::round`, since step 10). It is one more than the number of rounds of the session whose results have been recorded. So it moves on exactly when the model will see what a round returned: when every result of the round is in the log and in the context, which the next request then carries. A request that fails part-way and is sent again is still the same round. A round whose results could not all be recorded keeps its number, and the next round has it again: to a tool, nothing that round returned has been shown to the model. `plan` uses the number to tell a call written beside another from one written after its result ([05-tools.md](05-tools.md), "`plan`").
- **So is a call whose plan says that it changes the session** (`Plan::changes_session`, since step 10). `plan` and `remember` declare no effect and are scheduled as read-only, because they touch nothing outside the session. Started early, they would replace the plan or propose a memory for a response that might then fail and be thrown away. Two such calls also conflict with each other, so they run one at a time in the model's order: of two `plan` calls in one response the second stands. Beside every other call they run as read-only calls do.
- **A call that repeats the id of another call of the response is dropped,** from the message and from the round. A result names its call by id, so two calls with one id cannot both be answered, and every provider rejects them.

**A call is decided again** (the re-decide step of step 12, [steps/step-12-redecide/answered.md](../steps/step-12-redecide/answered.md)). A call is decided when it is planned, which can be before an earlier call of the same response has run, and before a rule is taken back. With `ln -s . d` as one call and `cp evil d/.bashrc` as a later one, the copy was judged as the file system was before the link, and a call allowed by an approval that was revoked while it waited still ran.

- **Two counts date a decision.** The round counts the calls that finish that may have changed the file system: a call that ran with an effect that is not a read, or that is not scheduled as read-only (a command, `write`, `edit`, a tool from an extension or an MCP server). A command the policy found only reads does not count: every part of it is on the table of commands that only read, none of which makes a link. Nor does `plan` or `remember`, or a call that was denied or never started. The policy counts its narrowings (`Policy::narrowed`): an approval revoked, a learned command taken off, another engine put in force for a change of level. A decision is dated by both **when its planning starts**, so a change made while the plan was worked out is after it.
- **A call that has not started and whose date is behind either count is planned again and decided again,** as soon as the round looks at what may start, whatever its turn. The new plan resolves every path again (a `write`'s path, a command's working directory), the policy is shown it, and the new decision is acted on as the first was: allow (scheduled by the new plan, so a command no longer found to only read runs alone), ask (the round puts the question, in the model's order), deny, or stop. Until it is in, the call is one whose plan is not known: nothing after it that could conflict with it starts, and no question after it is put. Where neither count moved, nothing more is done.
- **What a person allowed is not asked again.** "Allow once" leaves no rule, so a call decided again would be asked the same question. The core's policy keeps the question a person allowed, with the call's accesses as they were shown (its paths where they led, a command's working directory) and the loop's own id for the call (`PlannedCall::item`; a provider's id can repeat): a later decision of that call with the same question about the same accesses is "allow". A new question, or the same about another place, is asked.
- **The model's order is kept** when a decision changes. A call waits for every call it conflicts with that is running, a later one too: decided again, it may be scheduled otherwise. While a call that may change the file system runs, and an answer may be a stop, a later call with side effects waits for every earlier call that has not started, since that call is decided again when the running one ends and may then need an answer. And a call planned again onto a path that a call written after it has already used does not run: its result says so.
- **After the sandbox stops the turn** (a confined command changed protected paths, or the look before a command found a change), the command's result is marked as the stop, which ends the round at it ("A stop from a call's run", above), and the stop counts as a narrowing, so every call of the turn that has not started is decided again, whatever the command was, and the policy's answer is the stop: the turn stops at the first of them in the model's order, a read included. Before this step a read after the stop still ran, since only the calls with side effects were refused, by the wrapper around each tool.
- **A question can be put about a plan an earlier call is about to change:** questions are put as soon as a call is planned, beside an earlier call that is still running or waiting to run. If that call changes what the question named, the call is decided again before it runs and asked again, about what it now does: two questions, and the first one's preview read the path as it then stood.
- **No tool that can make a link runs beside a later call** (settled in step 30). A tool that declared itself read-only or keyed and changed what a path leads to would run beside later calls, each decided before it ended. The built-in tools that can make a link are commands, which run alone; an extension's tool is exclusive in its spec since step 28, and an MCP server's since step 30, whatever its author or its annotations say, so `tool_call` schedules every call of either alone and nothing from outside declares its own scheduling.
- **What it costs.** Where nothing changed: one read of the policy's count when a call's planning starts and one each time the round looks at what may start, and a comparison of two numbers for each call that has not started. A second decision is one more `plan`, on the blocking pool, and one more `decide`.

**4. Record.** Results are appended to the log, and sent to the model, in the model's call order whatever order they finished in. Front ends see each result as it completes.

Every started call ends with exactly one result: success, error, denied or interrupted. This is checked by a debug assertion and by tests, because every provider rejects a history where a call has no result. "Started" means its block ended: a call that could not be planned, was denied, named no tool or never got its turn before an interruption has a result like any other, made by the loop and passed through the same output policy.

**Hooks** (since step 28; [12-extensions.md](12-extensions.md), "Tier 3: hooks"). The loop reaches hooks through one seam, `Hooks` in `cineris-agent`, which the core implements. With no hook whose filter matches, every point is passed at once on a cheap synchronous check (`Hooks::wants`), and nothing else is asked or awaited.
- **`tool.before`** runs in the task that plans a call, after the policy answered allow, allow read-only or ask, before a question is put or the call starts. While its hooks are asked, the call is one whose plan is not known yet: nothing that could conflict with it starts, and no question after it is put. A call the policy denied or stopped is not shown to hooks. Hooks on one event run together, and their answers combine as `deny` over `ask` over `allow`. A hook only narrows: `deny` refuses the call (its result names the hook and its reason), `ask` turns the policy's allow into a question that shows each hook's reason, and `allow` never lifts the policy's question.
- **Replacement arguments**, from exactly one hook, are checked against the tool's schema, planned by the tool, decided by the policy again (a denial or a stop stands), and held to the protected paths (`Hooks::check_replacement`, the core's `ext::protected`). Then a person is always asked, "allow once" or "deny", with the hook's name and both sets of arguments, whatever the policy would have answered: only a `user` client is put it or answers it, a supervisor that opens the session later included, never a supervisor's grant, and where nobody can be asked the call is denied. The hooks are not run on the replacement, which is scheduled by its own decision; for `tool_call` it may not name another tool; a replacement larger than 256 KiB of JSON is refused before any question. The result begins with a line that tells the model which hook put what in place of its arguments, and the item carries the replacement (`replaced`), both only once the question was answered. Two hooks that both replace the arguments refuse the call.
- **A call decided again** is shown to its hooks again, with its new plan and the model's own arguments; what they said before is dropped at once. Observers run at a call's first decision only.
- **`prompt.submit`** is asked as a prompt is taken to start a turn, before anything of the turn is recorded, and as a steering message is delivered at a boundary. A prompt a hook refuses is not recorded and never reaches the model: it is given back to the client that sent it (the `prompt_returned` notice) with the hooks' reasons. A prompt that would have started a turn ends it `denied` (`prompt_denied`); a steering message is dropped and the turn goes on. A hook's context is a notice after the prompt (source `hook`). An interrupt while a prompt's hooks are asked ends the turn `interrupted`, and the prompt is given back. A prompt carries the server's ticket for it (`SessionHandle::prompt_with`), untouched, to its `prompt_returned` notice; one recorded, or handed back undelivered by an interrupt, is told to the sink by its ticket (`EventSink::prompt_settled`), so that the server knows who sent a prompt without matching its parts. The core keeps, for each prompt, only its ticket and the client that sent it, eight at most, never its parts. A prompt that is a command's text (since step 28) is expanded by the core before it reaches the loop, so its hooks see the text it sends; `SessionHandle::prompt_from` carries the command it came from, untouched, wherever the prompt goes, to its record (`UserMessageItem::command`): data the loop carries and never reads, the step's one change to the loop outside its hook points, as the ticket was.
- **`tool.after`** runs in the task that ran a call, after the tool returned and before the result is recorded, and is waited for; only a call that ran is shown to it, with the arguments it ran with and its result. Each hook's text ends the result as a note.
- **`turn.end`** runs as every turn ends, whatever its outcome, on a task of its own under the session's token: the turn does not wait for it. Each hook's text is a notice for the next turn, delivered at its start if it is in by then, else at its next safe boundary.
- **`compaction.before`** is asked once a compaction, before its first summary request, and waited for; a summary prepared in the background asks it on its own task before it is requested. Each hook's text goes into the summary's instructions.
- **What a hook writes is never the harness's voice:** its name is escaped inside the harness's backticks (`cineris_base::in_code`), its text is quoted line by line (`> `) under a line that names the hook, and its `reason` and any failure are folded onto one line, what acts unseen in it is written as escapes, and every text it gives, a failure's included, is cut at 8 KiB.
- **Failure and time.** A hook that fails, does not answer within its time, or answers outside its event's contract counts as `deny` on `prompt.submit` and `tool.before`, with the failure named; on the events that only add (`tool.after`, `turn.end`, `compaction.before`) it is shown to the user and adds nothing. The answer is read strictly. An observer (`observe = true`) is never waited for and its answer is not read; at most four runs of one observer are under way at once (a run beyond them is skipped and logged), under the session's token, so none outlives the session. A hook is waited for 5 s unless it names a time, and 60 s at most; an observer runs 60 s, and 10 minutes at most; all on the session's timer, from when the hook is asked.
- **Stated limit:** a call planned again onto other paths because what its hooks said changed (a replacement dropped on a second decision) counts as a call whose paths moved, and does not run if a later call has used one of them.

## Steering and queued prompts

The user can type while a turn runs. There are two delivery modes, chosen by the front end per message.

| Mode | When the message is delivered | Use |
|---|---|---|
| `steer` | At the next safe boundary of the running turn: after the current tool round's results are recorded, before the next request. If the model is streaming a final answer with no tool calls, the message becomes a new turn instead. | Correct the agent's course without stopping it. |
| `queue` | As a new turn, after the current turn completes. One at a time. | Line up the next task. |

**Edits to the plan** made by the user while the agent works ([05-tools.md](05-tools.md)) are delivered the same way as a steering message: as a notice at the next safe boundary. A notice never starts a turn. One that arrives while the session is idle waits, and is delivered ahead of the next prompt.

The text of the notice is written by the plan itself (`PlanBoard::apply` in `cineris-tools`, step 10): what the user changed, item by item, and the plan as it now is. A `plan` call the model wrote before the notice reached it replaces nothing: the user's edit wins, and the call's result gives the model the current plan ([05-tools.md](05-tools.md), "`plan`"). The result is recorded with its round, and the notice after it, at the boundary.

A safe boundary is the only place a user message can be appended without breaking a tool round. It is the `Preparing` state. An RPC `Op::Prompt` sent while a turn is running must say which mode it wants; the loop rejects it otherwise (`turn_running`) instead of guessing. A prompt is answered at once with the turn it belongs to: the one it started, the running one it steers, or the one it will start, whose id is given when it is queued.

**Only a turn that completed starts the next prompt by itself.** The owner decided this on 2026-11-13, in step 7; the first draft of this page said two things at once.

| The turn ended | What happens to the prompts that were waiting |
|---|---|
| `completed` | The next one starts as a new turn: a steering message that found no boundary first, then the queue, one at a time. When none is left the session is idle. |
| `interrupted` | Steering messages that were never delivered are handed back to the front end, for its editor, in the answer to the interrupt. Queued prompts are **held**, and so is a steering message that arrives after the interrupt, while the turn is still ending. |
| `failed`, `limit` or `denied` | Steering messages that were never delivered, and the queue, are **held**, in that order. |

- **Held prompts are kept, and nothing runs by itself.** An interrupt means stop. And queued prompts are usually steps that assume the one before them worked ("then commit"): after an authentication error or a spent budget each would fail in turn.
- **The front end is told.** `session.updated` carries the number of prompts waiting, and `session.idle` is not sent: by its definition the session has a queued prompt.
- **The next prompt the user sends runs first,** at once, and the held prompts follow it in order.
- **An interrupt that arrives as a turn is finishing** does not change how that turn ended: it had completed. It still means stop, so what was waiting is held all the same. Closing a session does the same.
- **A steering message is answered with the id of the running turn.** If it finds no boundary and becomes a turn of its own, that turn has a new id, which `turn.started` carries.

## Retries

Retries are a separate layer between the loop and the provider's protocol and transport, with its own tests against a fake clock. As built in step 5 it is inside the model client (`ProviderClient` in `cineris-llm`): the client makes the attempts and does the waiting, and the loop sees each failed attempt as an event in the response stream, `Retry` with the error, the wait and the time of the next attempt. The loop's `Backoff` state is the time between that event and the next response's start. The rules themselves are one function with no clock and no I/O, tested row by row.

- **What is retried.** Errors of kind `Transient`: connection failures, timeouts, HTTP 408, 409, 429 (when the provider's error code says it is a rate limit and not a spending limit), 5xx, provider overload codes, and mid-stream failures. The per-protocol classification table is in [04-providers.md](04-providers.md).
- **Schedule.** Exponential backoff with full jitter. Base 1 s, factor 2, cap 30 s, at most 5 attempts per request. All four are configurable.
- **Server hints win.** A `retry-after` header (seconds or date) or a provider reset header sets the wait. If the hint is longer than `retry.max_wait` (default 2 minutes), the loop does not sleep: it finishes the turn with the error and the hint, so a person or a script can decide.
- **Mid-stream failure.** Only side-effect-free calls start before a response completes, so a failed stream has had no side effects. The partial response is discarded from the context, kept in the log as an `attempt` entry for debugging, and the same request is sent again. Results of read-only calls that already ran are kept in a short-lived cache and reused if the new response asks for the same call. Front ends receive `item.reset` so they can clear the partial text.
- **The cache of early results, as built in step 7.**
  - It lives for one request: from its first attempt until its response ends or the turn does. A call is the same call when the tool and the arguments are the same; the new response gives it a new id, and the result is recorded under that one.
  - **A kept result is used when the call's turn to start comes, not when its block ends.** It is held back by the same rules as a new run. If the new response puts a write to the file before the read, the kept read is discarded and the read runs again after the write.
  - A run that is still going when its response fails is kept too, and the new response joins it.
  - **A kept run is not used once a call that runs alone and may change the file system has started** (since step 30, and its review). A command, or a tool from an extension or an MCP server, may change any file and make a link that moves a path, whatever paths its plan names; the calls a kept run was kept for come after it in the model's order, since such a call waits for every earlier one. So when one starts, every kept run is discarded, as a run not asked for again is, one still running included, and the calls run again when their turn comes. Before, a read put after a tool from outside that declared no path was planned again onto the same path and answered with what was read before the tool ran, and a read that a link made by such a tool had moved was answered with a read of where the path led before.
  - Front ends get `item.reset` for the tool result of a call that is thrown away, and see it begin again if it is reused.
  - **A result that is not asked for again is discarded, and forgotten.** The model never saw it. But `read` has already noted in the table of seen files which lines it showed, and a later read would be answered "unchanged since you read it". So the loop makes the table forget every file a discarded call read, before anything else that touches the same file may run. The price is small and on the safe side: the next read of such a file is in full.
  - **The same holds when the history changes under the loop** (since the review of step 13a). A rewind takes away what the model read after the point it goes back to, so whenever the loop reads its history again (`SessionHandle::change_history`, and after a store failure or a panic) it starts a new context epoch of the table of seen files: the next read of any file is in full. After a change of history the table forgets every file, its snapshot too: a file read only in a turn the rewind took away would otherwise pass the staleness guard and be overwritten unseen, and one the rewind put back would be compared with a version taken away. So after a rewind a file is read before it is changed. Compaction starts its epoch in the same place ([07-sessions-and-context.md](07-sessions-and-context.md), "What each part of a session's state follows").
  - An open question for a call of the failed response is withdrawn. An answer already given is not kept: the call is asked about again if it comes back.
- **What a failed attempt used is counted.** If the provider reported usage before the attempt failed, it is added to the session's usage and charged to the ledger: it was used.
- **Visibility.** Each wait emits a `retry` notice with the attempt number, the reason and the time of the next attempt.
- **Idle timeout.** If no bytes arrive on a stream for 90 s (pings count as bytes), the request fails as `Transient`. A separate limit applies to the wait for the first event, and bytes that arrive before it (the keep-alive comments of a server that has queued the request) start that wait again, for ten such limits at most: 60 s from sending the request, which is right for a hosted provider. Both are in the retry settings and both can be set per provider. A local server can send nothing until it has read a long prompt, which can take longer than that on modest hardware: the built-in entries for local servers allow ten minutes to the first event and five of silence after it ([04-providers.md](04-providers.md), "The `openai-chat` protocol").
- **A stream that ends early is a failure too.** A response whose stream ends before the provider's terminal event, or cannot be decoded, is `Transient` and is sent again.

## Rate limits

- Rate-limit headers from each response are parsed into a per-provider state (remaining requests and tokens, reset times) and exposed in `usage.updated`, so a front end can show it.
- The loop does not pace itself ahead of limits. It reacts to 429 and overload responses through the retry layer. Pacing can be added later behind the same state without changing the loop.
- Non-retryable 429 responses exist on every provider (spending caps, exhausted credit). They are classified as `Provider`, not `Transient`, and end the turn with a clear message.
- **A speed tier can have a limit of its own.** When a request at a speed other than standard is refused for that tier's limit, the retry layer may wait, or send the request at standard speed and put the tier in a cooldown. The response stream says which (`SpeedFallback`, `SpeedCooldown`), and the loop turns that into a `speed_fallback` notice for the request and `speed_cooldown` notices when the cooldown starts and ends. The session state shows the speed in effect, which the loop reads from the same table of cooldowns the client obeys. The rules, and why the harness does not switch back and forth, are in [04-providers.md](04-providers.md), "Speed tiers".
- **What the loop sends, as built in step 7.** Each request asks for the speed its role is **set to**: the role's own, and without one the session's for `main` and `standard` for a utility role. The client sends `standard` in its place while the tier cools down or when the model has no such tier. The request still says what was asked for, so the usage record carries both speeds, and the client can notice the end of a cooldown. A change of the setting applies from the next request.
- **A fallback is shown when it is news.** The stream carries a `SpeedFallback` for every request sent at `standard` during a cooldown, and one for every request a provider downgrades. Shown each time, they would be one notice per request for ten minutes. So the loop remembers the last fallback it showed for each role and shows one only when it differs: the first of a cooldown (the refusal that started it and the requests sent at `standard` after it are one piece of news), the first for a tier the model does not offer, the first of a run of requests the provider served at another speed. It is news again after a request of that role ran at the speed that was asked for. Nothing is hidden by this: every request's usage record says the speed it ran at and the speed that was asked for.
- **`speed_cooldown` is always shown,** when a cooldown starts and when it ends.
- **The session state is told when it changes.** After each of these events, and before each request, the loop works out what every role's next request will ask for, and sends `session.updated` when that differs from what front ends were last told. Reading the state never waits for that: it reads the table of cooldowns when it is asked.

## Stop reasons

The loop works with a neutral union. Each protocol adapter maps its own values onto it and keeps the raw value for the log.

| Stop reason | Loop behaviour |
|---|---|
| `end` | Finish the turn. |
| `tool_calls` | Run a tool round. |
| `max_output` | If the last block is an unfinished tool call, resend once with a higher output limit when the model allows it: the cut-off response becomes an `attempt` entry, and the request is sent with the model's own maximum in place of the configured limit. Otherwise mark the item truncated and drop the unfinished call. If the response has tool calls that are complete, they run and the turn goes on. If it has none, the turn ends (`model_stop`), and the user can continue. |
| `context_overflow` | Compact once and retry. If it still does not fit, finish with `ContextOverflow`. |
| `paused` | The provider paused a server-side loop. Append the response unchanged and send the next request. |
| `refusal` | Finish with `ModelStop`. Show the category if the provider gave one. Never retried on the same model automatically. |
| `content_filter` | Finish with `ModelStop`. |
| `malformed_tool_call` | Treat as a failed tool call: record an error result that describes the problem and continue. When the response has no call a result could answer, the model is told in a notice. Counts towards the loop guard below. |
| `error` | Handled by the retry layer or finishes the turn. |
| `interrupted` | Set by the loop, never by a provider. |

A stop reason this build does not know is treated as `end`. A response that ends the turn as a failure (`refusal`, `content_filter`, `error`, and `context_overflow` the second time) keeps its text and loses its tool calls: none of them runs, so none may stay in a message that needs a result for each.

## Loop guards and limits

- **Request limit per turn.** Default 200. Reaching it finishes the turn with a `Limit` notice. Headless mode exposes it as a flag.
- **Cost and token limits.** Optional per turn, per session and per day, from configuration or flags. Checked in `Preparing`. **The day's** (since step 16) are one account shared by every session of a core, which begins with what the day's statistics hold; since the fixes after step 16's review it is brought up to date with what other processes spent before each request, so the limit holds across processes ([18-usage.md](18-usage.md), "Limits on one day"). A limit is an account in a **ledger**, and several sessions can draw on one account, which is how a group of supervised sessions shares one hard cap ([16-run-engine.md](16-run-engine.md)).
- **Repetition guard.** If the model issues the same call with the same arguments and gets the same result three times in a row, the loop appends a notice telling the model the call is repeating without effect. After five, it stops the turn and asks the user. The thresholds are configurable and the guard can be turned off.
- **Wall-clock limit.** Optional, for headless runs.

As built in step 7 (`crates/cineris-agent/src/ledger.rs`, `guard.rs`):

- **An account is a budget and what has been spent of it:** money, tokens, requests and wall-clock time, the four fields of a lease's budget ([06-permissions-and-sandbox.md](06-permissions-and-sandbox.md)). A session's ledger is the accounts it draws on. The first is its lease's. Another may be shared: every clone of an account is the same account, so sessions given one spend from one budget. Each turn also has an account of its own, which holds the limits one turn may not pass.
- **Every request is charged before it is sent.** In `Preparing` each account is asked for one request. An account that is spent refuses, nothing is charged to any, and the turn ends with the outcome `limit`. What the request then uses, in tokens and money, is charged when its response ends. A cap on tokens or money can therefore be passed by the one request that was in flight when it was reached, and by no more.
- **Money counts every cost recorded,** whatever its basis. A request whose model has no known price costs tokens only.
- **The wall-clock limit is checked at the same place,** before a request, on the monotonic clock, and, for a turn that only verifies (`verify/run`), before its round (`Ledger::out_of_time`). A request or a tool that is running is not cut short by it: tools have their own time limits.
- **A limit that is reached** is a `limit` notice for front ends, and a line in the conversation that says why the turn stopped, so the model knows when the user carries on. A turn that only verifies records no line: it sent the model nothing.
- **The repetition guard compares whole rounds:** the calls, their arguments and what came back. For a round of one call that is the rule above. Comparing rounds also catches a model that alternates between two calls. A response whose tool call could not be read counts as a round. When the guard stops a turn its outcome is `limit`, with the error code `repetition`.

## Interruption

See [02-runtime.md](02-runtime.md) for the mechanism. From the loop's point of view, cancellation is an input like any other: the state machine moves to `Interrupted`, records what exists, and returns to `Idle`. After an interruption the history is always valid for the next request, which tests check by sending one.

What "records what exists" means, as built in step 7:

| Interrupted | What is recorded |
|---|---|
| Before the response starts | The prompt. No assistant item. |
| While the response is arriving | The assistant item with what arrived, marked `interrupted`. A tool call whose arguments were complete stays in it and gets a result: its own, if it had started and finished; what it returns when it is cancelled, if it was running; "interrupted", if it never ran. A call that was still being written is left out. An item that had begun and has nothing in it is recorded empty, and is not sent to a model. |
| During a tool round | One result for every call, as above. The call whose question was open is denied. |
| Anywhere else | Nothing more: the log already holds whole items. |

**When the log cannot be written.** A failed append ends the turn ([07-sessions-and-context.md](07-sessions-and-context.md)). The loop then reads the session again from its store at the start of the next turn, so that memory holds what the log holds and a store that repairs on open closes a round that was half recorded. If that read fails, the turn fails and the next one tries again: no request goes out on a history that may have a hole.

**When the loop itself has a bug.** A panic in a tool call, a plan or a question is an error result for that call ([02-runtime.md](02-runtime.md)). A panic anywhere else in a turn (in the context, the verifier, the store, the loop's own code) ends the turn: front ends get `turn.completed` with the outcome `failed` and the code `loop_panicked`, what was waiting is held, and the session is read again from its store before the next turn.

## Several sessions at once

One `Core` runs any number of sessions, each with its own workspace root, state machine and cancellation tree, all on the core thread. The RPC server uses this for several clients. The run engine uses it for parallel attempts ([16-run-engine.md](16-run-engine.md)). Sessions share only read-only data (the catalog, configuration) and the bounded blocking pool.

As built in step 7, a session is two things. `Session` is the loop: one future, for one task, which owns everything it works on. `SessionHandle` is how everything else reaches it: send a prompt, interrupt, give a notice, change a speed, read the state. The two share one small piece of state under a lock (which turn is running, what is waiting to be delivered, the settings a request reads), and whether a turn is running is decided under that lock, so two prompts can never both find the session idle. Sessions share nothing they were not given to share: the model clients, the table of speed-tier cooldowns, and any account of the ledger.

**What can change while a session runs** (added in step 13a, for the core's `session/set`). Through the handle, and under the same lock as the rest of the session's shared state:

- **A role's model** (`set_role_model`): another model, another provider's client, another reasoning level or output limit. **A request keeps the model it was prepared for.** The loop reads the main role's model once for each request, in `Preparing`, and everything that request does afterwards (the stream, the usage, the cost, the statistics event) is accounted to that model, so a change made while a response is arriving applies from the next request. What a new model is sent of an earlier model's reasoning is the provider layer's rule ([04-providers.md](04-providers.md), "The conversation model"); the loop does not touch the history.
- **The level and the lease** (`set_level`) and **the title** (`set_title`), which the loop only reports.
- **The second interrupt** (`interrupt_now`): [02-runtime.md](02-runtime.md), "Cancellation". Each turn has its own second token, so the kill of one turn never reaches the next.
- **An event from outside the loop** (`emit`): the plan changed, a notice from the core, a request that was settled. It takes the session's next `seq`, so that every client sees one sequence.

## Verification

The `Verifying` state, as built in step 19 ([15-efficiency.md](15-efficiency.md), "Automatic verification"; the design and its review are in [steps/19/answered.md](../steps/19/answered.md)). Choosing and running the checks is the core's `Verifier`; this is what the loop does around it.

- **What changed.** A tool round's result says what its call changed, read by `cineris_tools::changed_by`: a `write` or `edit` that succeeded, unless its payload says `unchanged`; a command that ran (passed or failed), the files its look found, by git or by modification times, and the workspace root for a look that did not finish; another tool's declared writes, when it succeeded. A command's declared write of the whole workspace is not a change, and a command the engine found only reads is not looked at. `VerifyCx::written` carries what the turn changed.
- **When a round runs.** When the model ends its turn with no tool call, something changed since the last round, fewer than `LoopConfig::verify_rounds` rounds have run (from `verify.rounds`, 2: run, feed back, run again), and the turn's and the session's own time limits leave time (`Ledger::time_left`, which a round is also given as `VerifyCx::deadline`). After a failure, a model that ends its turn having changed nothing is not checked again: the same checks on the same state would say the same.
- **The loop waits for the round.** On an interrupt it fires the round's `cancel` (and `kill` on a second interrupt), and waits for the verifier to stop what it runs, as a tool round waits for its calls; it does not drop it. Nothing is appended while a round runs, so an interrupted round leaves the history as the last tool round left it.
- **A failure** is appended as one notice (`NoticeSource::Verification`) and the model goes on, unless it was the last round: then the turn completes and reports the failing state, and the model is not sent it. A round in which nothing failed, while an earlier failure of the turn still stands (`VerifyOutcome::StillFailing`), ends the turn `failed` with no notice and no request: there is nothing new to tell.
- **A check that stopped the turn** (a protected path it changed, a process it left that could not be cleared) ends the turn `denied`, with a notice that tells the model why. Its verdict is `failed` when a check of the turn failed and has not passed since (`VerifyOutcome::Stopped`'s `failing`), and `incomplete` otherwise.
- **`turn.completed`'s `verification`** is the turn's verdict, carried whenever a round ran, however the turn then ended (a turn that ran out of time after a failed round still says `failed`): `passed`, `failed`, `incomplete` (none failed, and some did not run to a result) or `skipped`. A turn that completed with no round says `skipped`, as before; an interrupted one has none.
- **Front ends** are told each round as it starts and ends, through `VerifyCx::notify`: a `verification` notice, sent with the turn's id.
- **A steer** that arrives while the checks run waits: it is delivered with the failure's notice in `Preparing`, or starts a new turn when the checks pass. A queued prompt waits for the turn to complete. Only an interrupt cuts the checks short.
- **A turn that only verifies** (`verify/run`, `SessionHandle::verify`) runs on an idle session, as a turn that only compacts does: `Idle → Preparing → Verifying → Finishing → Idle`, with the one transition of its own, `Preparing → Verifying`. It has one round (`VerifyCx::asked`, and `rounds` 1), whatever `verify.mode` says and whether or not anything changed; it sends the model nothing and records nothing in the history, a failure's report, a stop's notice and a limit's included, so a session with no prompt yet writes no log. A time limit that is spent (`Ledger::out_of_time`) ends it `limit` before any check starts. It is not counted as the model's turn in the statistics. The notices waiting stay for the next turn; a steer sent while it runs starts the next turn when it completes, and a queued prompt follows it. While another turn runs, `verify` answers `turn_running`, to be sent again once that turn has ended (with `verify.mode = "auto"`, its end runs the checks when it changed files). Everything else is a turn's: the session is busy, an interrupt stops the checks and waits for them, a check that changes a protected path stops the turn (`denied`), and `turn.completed` carries the verdict. **What a check changed is the turn's checkpoint:** an undo right after a turn that only verifies whose checks changed files puts those back, not the model's turn before it; when they changed nothing, the turn has no checkpoint and an undo takes the turn before.

## What is recorded for adaptation

At the end of each request, tool call and turn (but a turn that only verifies, which is not the model's), the loop emits a statistics event ([14-adaptation.md](14-adaptation.md)): the model and variants in effect, the outcome, durations and usage. Recording is a queue push and never blocks the loop. The events go to a `Stats` trait in `cineris-agent`; `cineris-stats` (step 16) records them, and the core connects the two.

**As built in step 16.**

- **Every request has an event**, a summary's too (`purpose: summary`, with its role), and each request's context record. That now includes one the provider refused as too long, whose record is sent before the compaction. A summary counted by a later turn than the one that started it names that turn (`started_in`). The limits a response reported are an event too (`StatEvent::Limits`), kept as the provider's latest.
- **Where each turn's time goes** (`cineris_agent::timing`). Every moment of a turn is in one part:
  - the model's: `connect`, `first_byte`, `streaming`, `retry` and `summary`;
  - `tools` once the response has ended, shared by the calls running;
  - `approval`: no call running and a question open;
  - `verification`;
  - `harness`.

  The parts are counted on the monotonic clock at each change of state, and rounded so that their milliseconds add up to the turn's `duration_ms`. The client's `ModelEvent::Answered` divides the connection from the wait for the first byte. Each call's own running time, its time queued once allowed and its wait for an answer are in its tool event. A tool that runs while the response is still arriving is in the model's part: the turn was waiting for the model.
- **Utility calls go to their role** (`Models::for_call`). The one built is the summary, to `fast`, then to `main` when `fast` has no model, or refused or failed the summary in the epoch.

## What the loop does not do

- It does not know which provider it is talking to, how tools are implemented, or where the log is stored.
- It does not render anything or read a terminal.
- It does not edit history. Compaction and model changes start a new context epoch; they never rewrite the current one.
