# Answered in step 29, on 2026-12-03

Step 29 lets the model write its own extensions, which the person approves before they run. It covers the `propose_extension` tool, the checks a proposal passes before the person sees it, the review dialog, loading at once in the same session, the diff flow for changes, `/extend`, and hot-reload of extensions end to end ([build-plan.md](../../build-plan.md), "Step 29"; [12-extensions.md](../../architecture/12-extensions.md), "Self-written extensions"). It builds on step 28's runtime, pins and guards ([../28/answered.md](../28/answered.md), [../step-28-fixes/answered.md](../step-28-fixes/answered.md)). It also builds on the signed approvals, through whose stores every approval here is made; their record is on their own branch until it merges.

Each pull request of the step has a record of its own in [parts/](parts/).

## The design, before building

Written before any code. An independent reviewer, who had not seen the reasoning, read it against the code and the pages, and the note below has their findings folded in: [The review of the design](#the-review-of-the-design) lists each and what changed. The maintainers' answers are in [The answers](#the-answers).

### The threat note

**What is new.** Until this step everything an extension ran was approved by the person first: its folder's hash pinned, its bytes checked against the pin before they ran. Here the model writes the code, and some of it runs before anyone approves it (the checks). The model may be steered by text it read: a file in the repository, a web page, a tool's result.

**Who acts against the person:**

- **The model,** through the proposal it writes: the code, the manifest, the tests, the text for the system prompt, and the files' names and contents.
- **The model's code,** run by the checks before any approval, and after an approval by the runtime as any extension's.
- **The model's commands.** Where nothing confines them (Windows, Linux without Landlock, `unrestricted`), they have the user's rights. They can write the extension folders, the stores and the state directory, plant links in the workspace, and connect to the harness's socket.

**What must hold:**

1. **No code of the model's runs with any host function that acts before the person's signed yes.** The checks run it in a process of its own. Its host is a stub, so no file, process, network, question to the person or store is reached through it. The process itself is held from everything the system lets it shed (section 2). What an escape from the engine there could still reach is stated per system in section 2: on Linux nothing but its report; on Windows reads, the network, the screen and the places labelled low; no harness memory on either.
2. **Nothing is written or loaded before that yes** (section 1).
3. **The person approves exactly what they were shown.** The snapshot whose files the dialog shows is the snapshot whose hash is signed, written, pinned and run, never a second read of anything the model can write (section 3).
4. **Only the person approves.** The approval is a question to a person, answered with their password, through the signed stores. It is never a permission rule, a level, a supervisor's grant, an RPC client that cannot sign, or a headless run (section 7).
5. **No widening after approval without a new approval.** A change by the model, or a hand edit (the model's commands included), holds the extension until the person approves it as it now is. Its tools are withdrawn and its gates are held failing, as step 28 does for any changed extension (section 5).
6. **No hidden text reaches the person or the prompt.** A proposal's paths are plain ASCII names. Its files may hold no character that breaks a line unseen, and every other character that acts unseen is shown as an escape and counted. What reaches section 7 is the approved prompt file through step 28's `plain`, which drops every variation selector.
7. **A gate never lapses** across a change, a reload or a rejected change (section 5).

**What the checks cannot promise.** A script can always tell a test from real use if it wants to: by its arguments, by the clock, by what the stubbed host answers. So passing tests are evidence for the model and information for the person, never a safety guarantee. The guarantee is the manifest: what it allows, shown in words and enforced at every host call, then the permission engine, then the sandbox. The dialog says so.

### 1. Where a proposal lives, and what "nothing before approval" means

**A proposal lives in the core's memory only,** as the arguments of its `propose_extension` call made into a snapshot (`cineris_ext::folder::Snapshot`). It is held for the length of that call and dropped when the call ends. No scratch folder exists anywhere. A folder on disk would be a place the model's commands could write between the check and the yes, and a place discovery might one day look.

**What a proposal may hold** (`cineris_ext::proposal`):

- **At most 64 files and 256 KiB in all.** That is far more than a model writes in one call, and little enough to be read whole in the review (section 3). A folder reviewed after a hand edit keeps the folder's caps (256 files, 4 MiB).
- **Paths of plain ASCII names:** each name of `A`–`Z`, `a`–`z`, `0`–`9`, `_`, `-` and `.`, as the registry's names are, joined by `/`. No name may be empty, `.` or `..`, end in `.`, or be refused by `folder::unportable` (a Windows device's name). No two paths may differ only in case. At most 16 names deep. A look-alike letter, a zero-width or bidirectional character, or a `~` (Windows's short names) cannot appear in a path at all.
- **Files only.** A proposal cannot express a link or an empty folder.
- **Text that keeps its lines.** Each file is UTF-8. It holds no control character other than tab and line feed, and a carriage return only before a line feed. It holds no U+2028 or U+2029: JavaScript ends a line at each, and a viewer that draws one inline would show `// note⏎cineris.exec(…)` as a comment. A script that needs such a character writes it as an escape in a string.

**The rule is a round trip.** A proposal's snapshot, written by the writer of section 3 and read back through handles (`Snapshot::read_unfollowed`), has the same hash. A property test holds it over generated proposals at the rules' edges, on both systems.

**Before the person's signed yes, nothing of the proposal is:**

- written under either root of extensions (the user's `<config dir>/extensions/`, the project's `.cineris/extensions/`), or anywhere else on disk;
- pinned in `pins.toml` or `trust.toml`;
- entered in the registration cache or the approved copies (section 5);
- in the session's registry, hooks, commands, section 6 or section 7;
- run anywhere but the checks (section 2).

**What is written before the yes, and why that is not loading it:**

- The session log records the call's arguments, that is the proposal's files, and its result, as it records every tool call. No loader reads the log as an extension.
- The review question crosses to the front end as any question does. No password or key crosses: signing happens in the front end, as in the signed approvals.

A test holds each of these: after a proposal that passed its checks and was rejected, and after one that was interrupted at the dialog, no file under either root, no store, no cache entry, no approved copy and no registry source differs from before.

### 2. The checks: the model's code before any approval

**When it is refused before any check:**

- The session's level is `read-only`: an approval writes files, which that level promises not to do. The result says to change the level, or to use `cineris ext add`.
- The session's approvals are not open (the person declined the password as the session opened, or a server nobody opened), so nothing could be committed. The result says how they are opened.
- No client of the session can sign a review (section 3).

**The checks run in a fixed order, and the first failure ends them:**

1. **The arguments are read against the tool's schema.**
2. **The snapshot is built** under the rules of section 1.
3. **The manifest is read strictly** (`Manifest::of`, step 28's reader, unchanged), then linted:
   - its `name` must be the proposal's name, and a name a session finds on every system (`ext::manage::folder_name_refused`);
   - its `main` and its `prompt` must be files of the proposal;
   - the name, compared with ASCII's case folded as discovery compares it, must be free: no MCP server's source of that name, no project's extension of that name (a project's extension is changed in the project's files and approved through the trust question), and no extension of the user's other than the one being changed (section 5).
   
   Broad capabilities are flagged (section 4); they are not errors.
4. **Every module parses, and the script registers** (a dry run of registration): the main module is evaluated once, and what it registered is read.
5. **The tests run** (below).

Steps 4 and 5 run in the child process below. The core checks everything the child reports (below).

**Each failure goes back to the model as the tool's result, with the reason,** and the person is not asked:

- a manifest error, as the strict reader words it;
- a syntax error with its file, line and column;
- what the main module threw;
- a registration refused, and why;
- each test that failed: its name, what was expected, what came back, and the host calls it made.

**The tests.** A proposal may carry up to 32 test cases. Each names a tool, a command or a hook of the extension, with its arguments (or, for a hook, its event), what the stubbed host answers to each host call in turn, and either the result expected (equal as JSON) or the text an expected error contains. A test with no expectation passes when its call returns without an error, and its host calls are shown. An answer the test gave and no call used is noted beside its result, and does not fail it. An answer is taken only by a call of the function it names: a call of another function is rejected and leaves the answer for the next.

**How the model's code runs: a process of its own, with no host.**

- **Its own process, started bare.** The core starts the harness's own binary as an internal subcommand, `cineris __ext-check`. It writes the proposal to the child's standard input and reads a report from its standard output, at most 256 KiB, then stops reading. The child is given:
  - an empty environment: no provider key, token or `CINERIS_…` variable can be in it;
  - no inherited handle but its three standard streams, and on Windows no console (`CREATE_NO_WINDOW`), so that it cannot reach the harness's console (the signed approvals' `AttachConsole` residual);
  - an empty folder of its own as its working folder, removed after it.
- **What it sheds once it starts, before it reads the proposal.**
  - **On Linux:** it closes every descriptor but its three streams, then loads, for every thread, `PR_SET_NO_NEW_PRIVS` and a seccomp filter that is a list of what it may call, every other call refused with `EPERM`: memory, futexes, threads (`clone` only with `CLONE_THREAD`), signals to itself, clocks, `getrandom`, reads and writes of its three streams, and its own exit, with `fcntl`, `ioctl` and `prctl` kept to the few requests the standard library makes. It opens no file of any kind once it has shed, so the engine's time zone is UTC. This holds with or without Landlock, which only the kernel's age decides. Where the sandbox enforces, it is also started through a sandbox launcher of its own: no write root, not even the session's temporary folder; no network; reads kept to what the binary needs to start (`Reach::Only`: its own file and, for a dynamically linked build, the system's library folders). The filter was first written as a list of what it refused; the early review of the sandbox showed what that left open (`setxattrat`, a descriptor's owner signalled by the kernel, priorities, inter-process objects, `/proc` and the user's terminals), and it was rewritten before any of it merged.
  - **On Windows,** where nothing confines programs in the first release, it runs under:
    - a low-integrity token, so that it can write none of the user's files but the few places labelled low (`AppData\LocalLow`, the registry's `AppDataLow`);
    - a Job Object that allows it one process, limits its memory, holds it to every limit of the user interface (no other process's windows, no clipboard, its own atom table, no change of the display or the system's settings, no switch of desktop, no logging off), and kills it when the job is closed;
    - no console, so that it cannot attach to the harness's.
- **What an escape from the engine there could reach,** stated in the pages:
  - **Linux, with Landlock or without:** nothing but its own report, its memory, threads and time, and its processor until the deadline. Landlock, where it enforces, is a second wall.
  - **Windows:** the user's files to read, the network, the places labelled low to write, and the person's screen to draw on and read; no other write, no other process, no clipboard and no console. A desktop of its own would take the screen away, and an AppContainer the reads and the network: items.
  - **Everywhere:** never the harness's memory. On Linux the filter refuses every way into another process, and nothing under `/proc` can be opened. On Windows a low-integrity process gets no right to read a medium-integrity one's memory.
  - This needs a memory-safety bug in QuickJS, the residual step 28 accepted for approved code. Here it is code nobody approved, so it is narrowed this far.
- **No host function does anything.** In the child, the script's runtime is step 28's engine (`ScriptRuntime` from `Source::Snapshot`), with the same prelude and the same `cineris` object. Its host calls go through step 28's `host::serve`, unchanged. So the manifest is asked first, exactly as at run time, and a call the manifest refuses is refused in the same words. Only the host behind `serve` is a stub (`checks::StubHost`, an implementation of the `Host` trait):
  - `exec`, `fs.*`, `http.fetch` and `ask` return the answer the test gave for that call, in turn. A call with no answer given is rejected: "not performed in a check: the test gave no answer for this call".
  - `notify`, `progress` and `log` are recorded.
  - `state` is a map of the test's own, empty at its start.
  - A path is resolved by its text alone, against the workspace's path as written: nothing on disk is looked at. A test's path checks are therefore by text, where at run time a link is followed; the dialog says so.
  
  Every call is recorded: the function, its arguments cut at 1 KiB, and whether the manifest refused it.
- **Its limits.**
  - Memory: the manifest's, within the cap of 64 MiB.
  - Time: the engine's interrupt at 2 s for the evaluation and at each test's own time, at most 5 s, under a deadline of 30 s for all the checks together.
  - Stack: 256 KiB.
  
  The core holds the deadline on the session's timer and kills the child's process (its tree, or its job) when it passes. A script stuck in a native function that ignores the interrupt ends with its process. **So the checks take no share of step 28's cap of four threads left running, and need no cap of their own** (call 2): nothing of a check outlives its process.
- **Nothing tells a check from a real call.** No global, no field of `cineris` and no error's form differs, and the stub's answers have the shapes the real host's have. This does not stop a script from guessing (the threat note); it stops a script from being told.

**The core trusts nothing in the report.** The report is JSON read strictly within 256 KiB, written by a process the model's code ran in, so it is a claim:

- **What it registered is checked again in the core,** by the code a live registration meets (`cineris_ext::registration`) and the registration cache's own checks: names, sizes, schemas, selectors, the hooks' events against the manifest. A report holds at most 192 KiB of registration: a script that registers more (the live limit is about 1.5 MiB) is refused at the check, with that reason, since the report could not carry it whole.
- **The test results are shown as the child's report,** labelled so; they decide only whether the person is asked.
- **A lie fails closed.** If the child reported a registration other than the script's, the session that loads the approved extension evaluates it and finds what it registered live unequal to the cached entry, which refuses the load (step 28's `LoadError::Mismatch`), and holds its gates. A test forges a report and shows it.
- **Every text from the report is made visible before it reaches the model or the screen:** every character that acts unseen, variation selectors included, written as its escape; cut at 2 KiB an item and 16 KiB for the whole tool result. What reaches the screen is drawn through the TUI's own `sanitize` besides.

**`cineris ext add` uses the same child** for its evaluation before the question, and so does the review of a hand edit (section 5): a folder the person names may be one the model wrote. A session's registration of an approved extension that the cache misses stays in the session's process, since that code is approved.

**What the checks cost:** one process start a proposal (a few milliseconds on Linux, 6 to 12 ms on a hosted Windows runner), and nothing at start-up.

**In tests of the harness itself,** the check runner (`cineris_ext::checks::run`) is a library function. Its limits and stub are tested in process with the engine's timer paused (rule 12). The core's tests reach it through a seam that runs it in process, built only with the test hooks. One system test per system runs the real child through the binary, and on each system a test shows the child refused what it sheds: a program, a socket, a write.

### 3. The review: what the person sees, and what is signed

**The question.** A proposal that passed its checks is put to a person as a new server-to-client request, `extension/review`. It is put only to the session's user clients that declare the new capability `reviews`, which means the client can sign an approval (it holds the signed approvals' statement builder, Argon2id and Ed25519). It goes through `clients::ask_people`, and only one of those clients may answer: a supervisor or an observer is refused `role_not_allowed`. It waits as a tool's approval waits, and is withdrawn by an interrupt. Where no client of the session can sign, the tool says so at once, before any check, and nothing is written.

**Nothing goes over RPC unsigned.** The request's answer must carry a signature: the schema requires one from the first version, and a yes without one is refused, the question staying open. The adapter below exists only to build against while the signed approvals are unmerged. This step's second pull request, which puts the request, merges after the signed approvals' first.

**The request carries:**

- **The proposal's files, whole,** and its hash. For a change, it also carries the approved version's files and their hash (section 5).
- **What a yes replaces,** as data the front end words: the destination folder, under `~`, and what is there now (nothing, a link, a file, a folder by its hash read unfollowed, or what could not be read), read again at each ask, so that a hand-made folder the user never approved is named before a yes replaces it.
- **The proposal to sign:** the user's pins with this extension pinned (`PinStore::propose`, `PinChange::Pin(Approved { definition, registration: Some(hash) })`). The registration's hash is known because the checks evaluated the script before the question, so it is signed with the pin (call 8).
- **What it registered.** Each tool and command comes with its author's description, quoted and escaped as its author's words. Each hook comes with what it lets the extension see.
- **The checks' results:** each test, passed, with the host calls it made and their answers. Above them, the sentence that the tests ran with the host's functions simulated, and show what the script asked for in those cases, not what it will do.

**What the front end works out itself from the files it shows,** and does not take from the request:

- the hash of the files;
- the manifest in the approval's words, step 28's `found::in_words_where`: its programs and their confinement here, "runs with your environment, including any tokens in it", "not confined on this system" where nothing confines programs, and `net = ["*"]` as any host on the internet;
- the broad capabilities (section 4);
- the section 7 text, whole, quoted and escaped as `ext add` shows it;
- for a change, the diff.

In the application these are the same functions the core would call. Under `attach` they are what keeps a taken-over socket from showing the right files with words that do not fit them. The signing is `cineris-cli`'s (`CoreApprovals::sign`, which has the core's functions), so the TUI only draws what it is given by its own side. What it registered is the server's report. If it is false, the load refuses (section 2).

**The dialog** (`cineris-tui`, a new `Asks::Review`):

- The flagged capabilities come first.
- Then the manifest in words, what it registered, the section 7 text and the tests.
- Then every file whole: the main module first, then the rest by path. For a change, each file's diff against the approved version comes first, and the whole new files after it.
- It opens in the viewer (step 25's), with its search.
- **Approving is offered only once every row of the review has been on screen,** the rewind dialog's `seen_whole` rule. A proposal cannot hide a line below a fold the person never scrolled to. A change of the window's width starts the reading again, since the rows change (`Viewer::saw`). The proposal's 256 KiB cap keeps this a reading of minutes at most.
- Every character that acts unseen in a file is shown as its escape. A file that holds one is flagged with how many, since such characters can make code read as something it is not.

**The choices:**

- **Approve:** written to `<config dir>/extensions/<name>` and pinned in `pins.toml`.
- **Reject, with a note:** the note goes back to the model, quoted as the person's words.

Not offered here:

- **"Approve for this project"** is left out of this step (call 6). A write into the workspace's `.cineris/extensions/` would need a writer through handles from the workspace down, which `ext add`'s writer is not (it writes the user's configuration directory, out of confined commands' reach). Without one, a link the model plants on the way would make the harness write the approved bytes outside the workspace. An item holds it.
- **"Edit"** is left out (call 3): the person asks the model for changes through a rejection's note. 12-extensions' list of choices is amended in the same change.

A proposal of the same hash as one the person rejected in this session is refused without asking.

**The yes is the password.** Approving opens the signed approvals' password row (`PasswordAsk::new(Purpose::Sign, lines)`), whose lines name what is approved and repeat the flagged capabilities. The front end rebuilds the statement from the structured proposal (`signed::statement_of`) and signs it. The core never holds a key.

**What happens on the signature, in this order** (`ext::approving`):

1. The approved copy and the registration cache's entry are written (section 5). Both are keyed by the hash, load nothing, and are pruned if no pin comes to name them.
2. The pin is committed (`PinStore::commit`). The store checks, under its lock, that the signature is the person's over that proposal (`NotSigned`) and that the unit has not moved since it was proposed (`Moved`, which asks again with the dialog shown afresh). A failure here writes no folder: an approved version on disk stays as it was.
3. The folder is written from the snapshot in memory, the one the front end hashed, through `ext add`'s writer (`ext::manage::write_folder`). That writer makes a new folder beside the name, creates each file new and syncs it, then puts the folder in place, setting aside and removing what was there and never writing through a link at the name. Its writes below the name are by path, which holds because the user's configuration directory is closed to confined commands. Where nothing confines commands, the stated residual of the stores applies to the folder as well: a command with the user's rights could write it, and the pin keeps what it wrote from running.
4. The session settles (section 5).

If the write fails after the pin, the extension stands approved with its folder not as pinned: it is held, failing closed, and the person is told why. A proposal approved again, or `ext add`, puts it right. The pin comes before the folder, where `ext add` writes the folder first, so that a refused commit leaves the version on disk alone.

**How the snapshot shown is the snapshot signed:**

- The front end hashes what it draws and signs only that hash (above).
- The core writes the snapshot it holds in memory, out of the model's reach, and nothing re-reads a source.
- What the model's commands can change between showing and signing is the destination and the stores. The dialog names what a yes replaces at the destination, as `ext add`'s question does. The write replaces whatever is there with the snapshot, and the store refuses a unit that moved.
- The loader runs only what hashes to the pin. Every later read of the folder (the session's finding, a runtime's start) is checked against the pinned hash, as since step 28. Whatever happens to the folder after the write, nothing but the approved bytes runs.

**Until the signed approvals' first pull request merges,** the work is built behind the adapter `ext::approving`, over today's `PinStore`. It is never merged unsigned (above). Switching it to the signed stores is the adapter's body and the front end's call to sign.

### 4. Broad capabilities

A capability is **broad** when it reaches far beyond what one tool needs. Each rule below is checked in code (`cineris_ext::broad`) and has a test on each side of its line:

| Flagged | When | Shown as |
|---|---|---|
| A program that runs other code | An `exec` entry whose file name, without `.exe` or a shim's extension and with a version after the name taken off, is one of a shell, a language runtime or interpreter, or a runner of other programs. The lists are those guard A reads lines by (`cineris_policy::approving`'s shells, interpreters and runners: `sh`, `bash`, `pwsh`, `cmd`, `python`, `node`, `env`, `sudo`, `xargs`, `ssh`, …), or Cineris's own names | "`bash` runs any program or code it is given: in effect, any program" |
| Programs on the network | `exec_network = true` | "the programs it runs may reach any host" |
| Any host | a `net` entry with a pattern (`*`, `*.example.com`) | `*` as step 28 words it, "any host on the internet, including addresses on your own network that have public addresses"; a pattern as "any host under `example.com`" |
| This machine or its network | a `net` entry that is `localhost` or a loopback or private address | "services on this machine or your local network" |
| The whole workspace | a `read` glob that matches every file of the workspace (`**`, `*`, `**/*`) | "any file in the workspace; reads of files that look like secrets are still asked about" |
| Writes anywhere | a `write` glob with no named folder before its first pattern, so that its programs' write root is the whole workspace | "anywhere in the workspace" |
| Everything you send or every call | a hook on `prompt.submit`, or on `tool.before` or `tool.after` with no filter of tools | "sees every prompt you send" / "sees every tool call's arguments" / "sees every tool's result" |

**A broad capability needs no second confirmation** (call 5): the password is the second act. The flags come first in the dialog and are repeated in the password row's lines, both worked out by the signing side. The same rule and words are used by `cineris ext add` and by the trust question for a project's extension, so that one extension is described one way wherever it is approved (a change to step 28's surfaces, in words only).

### 5. Changes, hand edits and hot-reload

**An approved copy of each approved version,** content-addressed (call 1):

- **Where:** `<state dir>/extensions/approved/<hash>`, one file per version, holding the bytes its hash is taken over (the domain line, then each path and content with its length). So it is checked by hashing it, and read strictly within the folder's caps.
- **When it is written:**
  - on every approval (a proposal, `ext add`);
  - by a session that finds an approved extension whose folder hashes to its pin and has no copy yet, on the blocking pool after the first frame.
  
  It is written owner-only and atomically, never through a link at its name.
- **When it is pruned:** with the registration cache, of the hashes that no pin names. Every pin counts: the user's, every project's in the trust store, and pins held unsigned. Nothing is pruned while a store cannot be read.
- **It can never be loaded as the extension.**
  - It is a file, not a folder, and no discovery root is in the state directory.
  - It is read only into a type of its own (`ApprovedCopy`), which has no way to become a `Snapshot` or a runtime's `Source`.
  
  A test holds each.
- **What it is for:** the base of a diff, and the files `propose_extension` shows the model (section 8). A copy that does not hash to its name is ignored, and the diff is then shown as "the approved version's files are not kept; the new version is shown whole".

**A change proposed by the model** is a proposal of the same name as a user's extension that stands approved in the session. It gives every file of the new version: whole files, not a patch, so that what is shown and signed is the arguments themselves.

- Until the yes, the approved version stays loaded and runs as before.
- On a rejection, nothing changes.
- On a yes, the new version is pinned and written (section 3), and the session reloads at once (below).

A proposal of the name of a user's extension that does not stand approved (a held one, or a folder never pinned) is a new proposal of that name. The dialog names what it replaces. A proposal of a project's extension's name is refused (section 2).

**A hand edit is told from an approved change by the pin's hash.** An approved change moves the pin to the hash of the folder written. Any other change leaves the folder's hash other than its pin's. That covers a person's editor, the model's shell where nothing confines it, and anything else. Step 28's finding already withdraws such an extension at the next turn's start and holds its `tool.before` and `prompt.submit` gates failing. What this step adds is the way back. 12-extensions' "ask for the same review" is read as this: the session tells the person, and the person opens the review.

- **In the application,** the session's notice names the extension, says its files changed since the person approved them, and says it is held until reviewed, with `/extensions`.
- **`/extensions`** lists the extensions with their standings (`extensions/status`), and offers to review a held one of the user's. Opening that review:
  - reads the folder once through handles that follow no link, its own name included (`Snapshot::read_unfollowed`, as `ext add` reads);
  - runs the checks on it in the child (parse and registration; a hand edit has no tests);
  - puts the same review to the person: a diff against the approved copy, every file whole, and "These files were changed outside a proposal: by you, or by a program, the model's commands included where nothing confines them".
  
  A yes pins that snapshot and puts the folder back as shown if it changed after the read, as `ext add` approves a folder in place. This needs one new client method, `extensions/review { name }`, which only a user client may call.
- **At a terminal,** `cineris ext add <folder>` shows the same diff against the approved copy where the name is pinned, beside what it shows today (call 7: no `ext review`).
- **A project's extension** that changed is reviewed through the trust question, as today. The trust question shows no diff yet, which is an item.

**Hot-reload, once a change is approved** (by a proposal in this session; or by any session or `ext add`, which this session sees at its next turn's start):

- **The finding settles again,** the same `settle` a turn's start runs after a change, under the same lock. A proposal's yes runs it at once, inside the call, so that what is loaded is exactly what the next turn's start would load. No second way of loading exists to drift from the first. A hand edit's yes (`extensions/review`, which belongs to no turn) commits at once as a proposal's does: the copy, the cache's entry, the pin and the folder. It settles the session at once only when no turn runs, holding turn starts off meanwhile, since a proposal's call is exclusive and a hand edit's review is not: an extension's tool may be running under a turn. While a turn runs, it is settled when a turn next starts with none running, which finds the pins changed (a turn queued behind the running one starts from the loop and does not look). Until then the session keeps what it had: the version loaded before, when the edit came during the turn and the session never looked at it, or the extension held, its gates failing, with no gap. The person is told which (the review of the fourth pull request, and its second round).
- **The old version is withdrawn** and the new one loaded:
  - its tools leave the registry and the new ones enter it (a source replaced whole);
  - its text is withdrawn from section 7 by a notice before the next request, and the new text waits for the next epoch (07, the epoch rule);
  - the index's notice at the next turn's start names the source.
- **No gate lapses.** `ScriptHooks` keeps the hooks of loaded extensions (`on`) and the held gates (`held`) under separate locks, and `withdraw` followed by `add` would leave a moment with neither. So:
  - a reload of a loaded extension calls `add`, which replaces an extension's hooks in place under `on`, and never `withdraw` first;
  - a held extension that becomes loaded (a hand edit approved) moves from `held` to `on` through a new operation, `ScriptHooks::release`, which takes `held` then `on`, in that fixed order. The readers (`wants`, `matching`) take them in the same order, so that no reader sees it in neither.
  
  A test holds a gate's check at each switch through a test hook point and finds a gate.
- **No old thread is left uncounted.** The old runtime is dropped and its thread told to stop, so it counts toward step 28's cap of four from then until it ends, and for good if its grace passes. The engine keys its wait by the snapshot's hash today (`start_watched`'s `settle`), and a new version has a new hash. So the engine's `Watched` gains the extension's identity (its source and name), and a start waits, within the grace, for a thread of the same extension being stopped, under any hash. `DISABLED` stays keyed by hash, so that a new version the person approves starts fresh. **What that leaves:** approved versions whose scripts spin past their grace can fill the process's cap, after which no extension starts until the harness restarts. That fails closed, and each version took the person's password.
- **Other sessions** of the same process keep the old version's runtime until their next turn's start. One that looks between the pin's commit and the folder's write sees the extension as changed, and holds it for that turn: a hold, never a widening.
- **A name that becomes an MCP server's** between the check and the yes (a server added meanwhile) has the extension written and pinned but not loaded, since the registry refuses the name (`RegistryError::NameTaken`), and the tool's result and the session say so.

### 6. The tool, the registry and the prompt

**`propose_extension` is a built-in tool,** declared in the sessions of a build with the script engine where a person may review: the application's and `serve`'s, not a headless run's, which has no person. Its definition is fixed text and depends on nothing registered.

**Its spec:**

- No effect, since it only proposes, and so no permission question of its own. The review is its one question.
- It runs alone (exclusive): no other call of the session runs beside a review, and no extension tool runs during a reload.
- A `deny` rule on `propose_extension` refuses it, as any deny rule does. No `allow` rule, level, lease or grant answers its review.

**Its input:**

- `action`: `propose` by default, or `source` (section 8);
- `name`;
- `files`: each with its `path` and `text`;
- `tests` (section 2).

Its arguments are at most 512 KiB.

**Its result,** besides the refusals and failures of section 2:

- **On approval,** where it was written and that its tools are callable now through `tool_call` under `name/`, each by its full name. Its commands are in the menu. Its hooks are on their events from now. Its text joins the system prompt from the next epoch.
- **On a rejection,** the person's note.
- On an interrupt, that nothing was written.

**The registry.** The new extension's tools enter the dynamic-tool registry through step 28's `ext::tools::register`, as any extension's. So the declared tool list and the request prefix do not change, and `tool_search` finds them at once. Step 30 adds source kinds to the registry and refuses a name of the other kind (`SourceKind`, `RegistryError::NameTaken`, on its registry branch). This step passes `SourceKind::Extension` once that merges. Its own check refuses a name an MCP server holds before the person is asked; a server added between the check and the yes is section 5's last case.

**`/extend <request>`** is a built-in command of the application that the core expands, as a custom command is expanded. It sends the request as the user's prompt, after a line of the harness's that asks for an extension proposed with `propose_extension`. `/extend <name> <request>`, where `<name>` is a user's extension that stands approved in the session, also marks that name in the turn's own state. The mark is the command's structured field (`turn/start`'s `command`, sent only by a user client), not text in the prompt. It is what lets `source` read that extension without a question in that turn (section 8). `/extend` and `/extensions` leave `NOT_YET`.

### 7. Who approves: the guards

`propose_extension`'s approval is a question to a person, signed with their password, and nothing else:

- **Never a rule or a level.** The tool has no effect for the permission engine to allow; its review is its own question.
- **Never a supervisor, an observer, or a client that cannot sign.** `extension/review` is put only to user clients that declare `reviews`, and refused to every other role. A yes without the person's signature over the proposal is refused, and the question stays open (the signed approvals).
- **Never a headless run.** The tool is not declared there, and a session with no client that can sign refuses it at once.
- **`extensions/review`**, the hand edit's review, may be called only by a user client.

**New subcommands:**

- **None that approves.** `ext add` gains the diff and the child's evaluation, and keeps its guards A, B and C.
- **One internal subcommand, `__ext-check`,** which approves nothing. Guard A's grammar has no catch-all (`approving.rs` classifies only `__sandbox` and `__tree-guard` among the internal ones), so it must be classified: it is refused as those two are, as the harness's own. It needs no B, since it reads no store and writes nothing.

**The application,** whose `/extend`, `/extensions` and review dialog these are, is already refused by A and does not start under B.

### 8. Reading an approved extension's own files

The configuration directory is closed to every tool by a built-in rule (`cineris_policy::rules::Protected`), so the model cannot read a user's extension to change it. A narrow read through the proposal flow (call 4):

- **What it reads:** `propose_extension` with `action: "source"` and a name gives the files of that extension as the person approved them. They are read from its approved copy, checked by its hash against its pin, and never from the folder as it now is.
- **What it can reach:**
  - only a user's extension that stands approved in this session, by its name (a project's is in the workspace, where `read` reaches it);
  - only its approved files, never a hand edit or a held version;
  - no other path, no store, nothing of the configuration;
  - at most the folder's caps, of text files.
- **It is asked of the person each time** as a question ("The agent asks to read the files of the extension `tracker` as you approved them: 3 files, 12 KiB, sent to the model's provider." Allow once, or deny): a person's own extension can hold what they would not send. It is not asked while the version read is one the model proposed and the person approved in this session, or when the person named it through `/extend <name> …` in this turn, from a `user` client (section 6). The exemption is that version's: a later version of the same name (the person's own edit, or one approved in another process) is asked.
- **Where no person can be asked,** it is refused.

### 9. Size, speed, and the pull requests

**Dependencies: none new.** The diff is `similar`, already a dependency of `cineris-tools`, and it is added to `cineris-cli`, where the signing side works out the diff; its row in [dependencies.md](../../dependencies.md) gains the crate. The seccomp filter of the child uses `seccompiler`, already behind `cineris-sandbox`'s backends.

**Start-up and the first frame are untouched.** Nothing of this step runs before a session's first turn, and no engine starts. The only new work on the open path is the approved copy's write for an approved extension that has none, which happens on the blocking pool after the first frame and once a version. The start-up test (`with_the_examples_approved_no_engine_starts_until_one_is_used`) is kept as it is.

**The request prefix** gains `propose_extension`'s definition in the sessions where it is declared, about 400 tokens, measured in the second pull request.

**Size:** estimated at 150 to 300 KB on Linux and 200 to 400 KB on Windows, mostly the dialog and the checks' runner, measured on both systems for each pull request. The first pull request alone came to about that (Linux +304 KB, Windows +417 KB; [parts/checks.md](parts/checks.md)), so the estimate for the whole step was raised, with the maintainers, to about 0.6 to 0.9 MB, still measured with each pull request. With the third pull request the step stood at about 676 KB on Linux and 912 KB on Windows (the second, +228 and +328 KB; the third, about +144 and +168 KB; [parts/dialog.md](parts/dialog.md)): past that range on Windows with the fourth still to come. So, as planned with the maintainers once the third was measured, it is raised again, to about 0.8 to 1.0 MB on Linux and 1.0 to 1.2 MB on Windows. Nothing was cut for it. On `main` with the signed approvals' second part, the second and third together came to +376 KiB on Linux and +497 KiB on Windows, and the binary to 19.32 MiB of 20 MiB on Linux and 23.70 MiB of 25 MiB on Windows. Linux is near its budget with other steps still to come, and the maintainers take it to the owner once this step and the signed approvals have merged. Meanwhile the fourth pull request takes the step's cheap savings where nothing it does changes.

**Windows tier 2:** each pull request keeps a tally against the 50 s margin. Tests that share a session are folded, and the checks' engine tests run in process, with one system test of the child per system.

**The pull requests, each with its own review:**

1. **The checks:**
   - the proposal's rules and their round trip (`cineris-ext`);
   - the stub host and the check runner (parse, registration, tests) as a library;
   - `__ext-check` and what it sheds (`cineris-cli`), its start bare from the core, and its Windows token and job (`cineris-sandbox`);
   - the core's checks of the report;
   - the broad-capability rules, and the approved copy's format;
   - `ext add`'s evaluation moved to the child;
   - guard A's classification of `__ext-check`.
   
   **The early focused review of the pre-review sandbox** reads this one.
2. **The tool and the approval** (`cineris-core`, `cineris-protocol`), merged after the signed approvals' first pull request:
   - `propose_extension`, `extension/review` and the `reviews` capability, and the regenerated schema;
   - the approval's order, the approved copy, and the reload in the session, with `ScriptHooks::release` and the engine's wait by extension;
   - the scripted end-to-end test: propose, checks, approve, then call the new tool in the same session through `tool_call`, against the scripted SSE server.
   
   **The early review of the path into the permission engine and the registry** reads this one.
3. **The dialog** (`cineris-tui`, `cineris-cli`):
   - the review in the viewer, the flags, the `seen_whole` rule, and signing;
   - the signing side's own words, flags, hash and diff;
   - `/extend` and `/extensions`;
   - pseudo-terminal tests with `send_key`.
   
   **The early review of the path from files to screen to signature** reads this one.
4. **Changes and hot-reload end to end:**
   - the diff flow for changes and hand edits, `/extensions`' review and `extensions/review`, and `ext add`'s diff;
   - the `source` read;
   - the reload's gate and thread rules, with their deterministic tests;
   - the pages (05, 06, 12, `security.md` §3) and the close.

Breaks are kept in `mutations/step-29.breaks` from the first pull request, one part's list each while a part is built.

### The calls for the maintainers

| # | Call | Recommended |
|---|---|---|
| 1 | Where a proposal lives | **In memory only;** an approved copy of each approved version, content-addressed in the state directory, never loadable, pruned against every pin (section 5) |
| 2 | How the checks run the model's code | **In a child process of the harness's own binary, started bare and shedding what it can** (section 2). An escape from the engine reaches no harness memory anywhere, and a stuck thread dies with its process, so the checks need no thread cap. The alternative, a thread in the harness's process under a cap of its own (the early leaning), leaves the model's unapproved code one engine bug from the provider's keys. The reviewer agrees, on the conditions now in section 2 |
| 3 | The dialog's "edit" | **Left out;** a rejection's note asks the model for changes; 12-extensions amended |
| 4 | How the model reads an approved extension to change it | **`propose_extension`'s `source`,** from the approved copy, asked of the person unless the model wrote it or the person named it through `/extend`'s structured field (section 8) |
| 5 | A second confirmation of a broad capability | **None;** the password is the second act, and the flags, worked out by the signing side, lead the dialog and the password row |
| 6 | Approve for this project | **Deferred to an item** (the reviewer's finding 2): it needs a writer into the workspace through handles that follow no link. The note first had it in this step |
| 7 | `cineris ext review` | **Not added;** `ext add` shows the diff against the approved copy and evaluates in the child |
| 8 | The registration's hash in the pin | **Signed from the first pin this step makes,** with its function (the hash of the registration cache's entry as written) fixed with the signed approvals' second pull request through the maintainers, before this step's second pull request |
| 9 | `propose_extension` in `serve`'s sessions | **Yes,** where a user client declares `reviews` (it can sign); otherwise refused at once. Nothing goes over RPC unsigned |

## The answers

Settled by the maintainers on 2026-12-03, each as recommended above, with the reviewer agreeing:

| # | Call | Answered |
|---|---|---|
| 1 | Where a proposal lives | In memory only, with an approved copy of each approved version, read only as `ApprovedCopy` and pruned against every pin |
| 2 | How the checks run the model's code | In a child process started bare (`cineris __ext-check`), not a thread in the harness's process under a cap of its own. Its start is per proposal and stays off the start-up path. The early review of the sandbox reads what the child sheds first |
| 3 | "Edit" | Left out |
| 4 | Reading an approved extension's files | `propose_extension`'s `source`, as section 8 has it |
| 5 | A second confirmation of a broad capability | None: the flags lead the dialog and the password row, and the password is the second act |
| 6 | Approve for this project | Deferred to an item |
| 7 | `cineris ext review` | Not added |
| 8 | The registration's hash in the pin | Signed in the pin, its function agreed with the signed approvals for their second pull request: `cineris_ext::cache::Entry::hash`, SHA-256 through `cineris_base::ContentHasher` with no label of its own (the statement labels the field), over the entry (name, `api`, registration, prompt) as its JSON value, written compact with every object's keys sorted by their UTF-8 bytes at every level, the tools' `input` schemas included. The sort is the function's own, not the JSON library's map order. It is not the bytes of `registered.json`. The core computes it from the entry evaluated before the question. Whichever of the two lands first adds it, with a golden test of one fixed entry's hash. `propose_extension`'s pins sign it from this step's second pull request; `cineris ext add`'s pin keeps none in this step, and the signed approvals' second pull request fills the registration's hash for every pin, `ext add`'s included, with this function, so that it lands once, in one place |
| 9 | `serve` | Declared in its sessions, used only where a user client declares `reviews`, and never over RPC unsigned |

Also agreed: `propose_extension` is refused at `read-only`, and is not declared in a headless run.

## Settled while building

Settled by the maintainers on 2026-12-04 (calls 10 to 13) and 2026-12-05 (call 14), each as recommended:

| # | Call | Answered |
|---|---|---|
| 10 | The person's key, in a session that opened before the approvals were | **Read at each look, never once at the session's start.** In the application the approvals open at the person's first signature, in the middle of a session. Only the open key counts, and no other is opened beside it. An extension that starts counting loads as one approved in another process: its held gates are kept until its hooks come in, its tools are callable at once, and its prompt text waits for the next epoch. A project's trust given again, and a build without the script engine, stay as the session opened (12-extensions, "The user's own pins, signed") |
| 11 | The MCP held tools' key | **Read at each look too, by the same means.** The signed approvals added the stores' key in that shape when they took step 30's stores |
| 12 | `propose_extension` while the approvals are locked | **Refused at once in the second pull request,** with nothing written, because `PinStore::propose` needs the open key. **The third pull request's dialog unlocks first:** the whole review is shown, the password is asked once, the approvals open in the process, the core proposes, and the front end signs the fresh proposal, refusing if its hash or files differ from what was shown. Over `serve` and `attach` nothing unlocks, so the refusal stands unless the core's approvals are already open. **Settled further in building the third pull request:** a locked review can show neither the diff of a change nor what else a yes would change in the pins, since neither is known until the key opens. So when the key opens and the approval turns out to be a change to a version the pins approve, or to change more than this one pin, nothing is signed: the review is put again, now with its diff and what it changes, and the person types their password a second time. A person sees the diff of a change they sign, which is worth the second ask ([parts/dialog.md](parts/dialog.md)) |
| 13 | The tool's definition, measured at 2,079 bytes (about 693 tokens by the harness's estimate of 3 bytes a token) against the 400 tokens estimated | **Kept as it is.** Most of it is the description, which teaches the manifest and the tests the checks hold a proposal to. It is in the prefix only of the sessions that declare the tool, and it does not change there |
| 14 | The `source` read's exemptions, from the independent review of the fourth pull request | **By version, and from a person alone.** The model's proposal spares the read only while the version read is the one it proposed and the person approved in this session, kept by its hash; a later version of the same name is asked. `/extend <name> …` marks its turn only when a `user` client sent it: `turn/start` admits a supervisor too, whose `/extend` is a plain request and marks nothing ([parts/source.md](parts/source.md)) |

## The review of the design

An independent reviewer read the first draft against the pages, the code on `main` at `9abe433e`, the signed approvals' branch and step 30's registry branch: 3 high, 6 medium and 5 low findings. Each is folded into the note above.

| # | Finding | Done |
|---|---|---|
| 1, high | The adapter's unsigned commit, and an optional signature field, would let any client that declared `reviews` approve until the signed approvals merged | A signature is required by the schema from the first version; the second pull request merges after the signed approvals' first; the adapter is for building only (section 3) |
| 2, high | "Approve for this project" would write through `write_folder`, by path, into a workspace where the model can plant links on the way | Deferred to an item (call 6) |
| 3, high | Non-ASCII paths (look-alikes, zero-width, bidirectional characters) and JavaScript's line terminators (a lone CR, U+2028, U+2029) would hide code from the person | Paths are plain ASCII names; those line terminators are refused in files (section 1) |
| 4, medium-high | The core would have trusted the child's report, and under `attach` the server's words and flags | The report is checked again in the core and a lie fails closed at load; the signing side works out the words, flags, hash and diff from the files it shows (sections 2 and 3) |
| 5, medium | The child's environment, handles, console and Windows rights were not said; invariant 1 claimed more than holds without Landlock | An empty environment, no handles, no console, seccomp on Linux, a low-integrity token and a one-process job on Windows; invariant 1 and section 2 say what an escape reaches on each system |
| 6, medium | `ext add` would still evaluate a folder the model may have written in its own process | `ext add` and the hand edit's review evaluate in the child (section 2) |
| 7, medium | The note gave both orders of the pin and the folder's write, and a refused commit after the write would leave the old version replaced | The copy and the cache, then the pin, then the folder; a refused commit writes no folder (section 3) |
| 8, medium | A session that cannot sign (approvals not open, a client that cannot sign) would run checks and a dialog it could not commit | Refused before any check; `reviews` means the client can sign (sections 2 and 3) |
| 9, medium-low | "The session's hooks' lock" does not exist: `ScriptHooks` has `on` and `held` apart, and `withdraw` then `add` leaves a gap | A reload calls `add` alone; `ScriptHooks::release` moves a held extension in a fixed order of locks (section 5) |
| 10, medium-low | The engine's wait is keyed by hash, so "the bound stays step 28's" needed an engine change the note did not name | `Watched` gains the extension's identity; what is left is stated (section 5) |
| 11, medium-low | Names: case, a user's change taking a project's name, an MCP server added between the check and the yes | Case folded as discovery folds it; a project's extension's name refused; the MCP case defined (sections 2 and 5) |
| 12, low-medium | 4 MiB proposals make reading every row impractical, and a resize starts the reading again | Proposals capped at 64 files and 256 KiB; the resize rule stated (sections 1 and 3) |
| 13, low | The snapshot's rules should be one round trip; Windows short names | Defined as a round trip with a property test; `~` is outside the ASCII names (section 1) |
| 14, low | `/extend`'s exemption as prompt text; `extensions/review`'s role; pruning against every pin; `Snapshot::read` follows a link at its own name; `read-only`; the reading of "ask for the same review" | Each settled in the note (sections 1, 2, 5, 6 and 8) |

## What step 29 built

Four pull requests, each with its part records; the close is [parts/close.md](parts/close.md).

- **#145, the checks** ([parts/checks.md](parts/checks.md)):
  - A proposal's rules and their round trip.
  - The checks as a library: a strict manifest and lint, every module parsed, one evaluation, and up to 32 tests against a stub host that asks the manifest first.
  - The core checks the child's report again.
  - The broad capabilities, the approved copy's format and `Entry::hash`.
  - The bare child, `cineris_sandbox::bare` and `cineris __ext-check`. On Linux it sheds to an allow-list seccomp filter. On Windows it drops to low integrity, in a job with every limit of the user interface. The checks run in it, and so does `cineris ext add`'s evaluation.
- **#156, the tool and the approval** ([parts/tool-and-approval.md](parts/tool-and-approval.md)):
  - `propose_extension`, its refusals before any check, `extension/review` and `ClientCapabilities.reviews`.
  - A signed yes goes through `SessionApprove` in order: the approved copy and the cache entry, then the pin, then the folder, then the session settled at once. So the new tool is callable in the same turn.
  - A reload leaves no moment without a gate. The person's key is read at each look, and only the signed registration is loaded.
- **#164, the dialog** ([parts/dialog.md](parts/dialog.md)):
  - The review in the application's viewer: flags first, then every file whole, each character that acts unseen escaped and counted, and diffs for a change.
  - The yes is the password, signed in one call (`Reviews::sign`).
  - The locked approvals' path through `Core::propose_review`.
  - `/extend <request>`.
  - The real binary's terminal tests.
- **The fourth pull request** ([parts/hand-edits.md](parts/hand-edits.md), [parts/source.md](parts/source.md), [parts/close.md](parts/close.md)):
  - **A hand edit's review,** from `/extensions` through `extensions/review`: the same review as a proposal's, marked `changed_outside`. A yes given while a turn runs is loaded when a turn next starts with none running. The review ends when its reviewers have gone.
  - **`propose_extension`'s `source` read** of an extension's approved copy. It is asked of the person unless it is the version the model proposed and the person approved in this session, or the extension a person's `/extend <name>` named for that turn.
  - **`ext add`'s diff** against the approved version, and a locked `ext add` of a change shown again with its diff.
  - **Two size cuts,** −36,288 bytes on Linux.
  - **The close:** the pages, the step's ten break lists put together into one, and this report.

## The done criteria

From the build plan ([build-plan.md](../../build-plan.md), "Step 29: Extensions II: self-written extensions", "Done when"). Every break named here is in [mutations/step-29.breaks](../../../mutations/step-29.breaks).

| Criterion | Evidence | Met |
|---|---|---|
| Scripted end to end: the agent proposes, the checks run, the user approves, and the new tool is callable in the same session | **Tests, in `cineris-core::it`:**<br>• `proposing::a_signed_proposal_is_written_pinned_and_called_in_the_same_turn`: the scripted model proposes, and the checks pass and the review is put. Nothing is on disk before the yes. The signed yes writes the folder as shown and pins it by the person's key at the hash shown. The model calls `probe/t` through `tool_call` in the same turn.<br>• `proposing::a_signed_yes_hands_the_approval_exactly_what_was_shown`<br>• `extensions_approving::an_approved_proposal_is_written_pinned_and_callable_at_once`<br>**At a terminal:** `cineris-cli::system review::sys_an_extension_the_model_wrote_is_approved_with_the_password`.<br>**Breaks:** `the-approval-is-handed-another-snapshot`, `no-settle-at-once` | Met |
| Without the declared tool list changing | **Tests:**<br>• the same end-to-end test: each of the turn's three requests declares the same tools as the first, with the same names, descriptions and schemas, and none of the extension's. The new tool is reached through `tool_call`.<br>• `extensions_approving::approvals_opened_mid_session_load_a_pinned_extension_at_the_next_turn_with_no_gap`: every request's `tools` and `system` equal the first's while an extension loads mid-session.<br>**Break:** `the-prompt-changes-mid-epoch` | Met |
| Nothing written or loaded before approval | **Tests, in `cineris-core::it`:**<br>• `proposing::nothing_is_written_or_loaded_before_a_signed_yes`: after a rejection, and after an interrupt at the review, nothing has changed: both roots of extensions, the stores, the cache, the approved copies and the registry's sources. A late yes is refused `request_not_open`.<br>• `proposing::a_failed_answer_is_not_the_persons_no`<br>• `proposing::while_the_approvals_are_locked_it_is_refused_before_any_check`<br>• `extensions_approving::a_refused_commit_writes_no_folder_and_leaves_the_approved_version_as_it_was`<br>**At a terminal:** `cineris-cli::system review::sys_an_extension_the_model_wrote_is_rejected_with_a_note_it_is_told`.<br>**Breaks:** `an-interrupt-does-not-withdraw-the-review`, `the-folder-is-written-before-the-commit`, `a-refused-commit-is-gone-on-with` | Met |
| A broad capability is flagged | **Tests:**<br>• `cineris-ext broad::tests`: `a_program_that_runs_other_code_is_broad`, `this_machine_or_its_network_is_broad`, `this_machine_in_another_form_is_broad`, `reading_the_whole_workspace_is_broad` and `a_hook_on_everything_is_broad`.<br>• `cineris-cli review::tests::the_flags_come_first_in_the_password_lines`<br>• `cineris-tui app::state::review::tests::the_flags_come_first_and_a_files_unseen_characters_are_counted`<br>**Breaks:** `a-shell-is-not-a-broad-program`, `a-private-address-is-not-broad`, `a-hook-on-every-tool-call-is-not-broad`, `every-file-with-a-dot-is-not-the-whole-workspace`, `localhost-with-the-roots-dot-is-not-local`, `the-flags-are-not-drawn-first` | Met |
| A hand edit disables the extension until reviewed | **Tests, in `cineris-core::it`:**<br>• `hand_edits::a_hand_edit_is_reviewed_approved_and_loaded_with_its_gates_never_absent`: the extension is held, its gate failing, and its notice names `/extensions` and `cineris ext add`. It is reviewed against the approved copy, marked `changed_outside`. The signed yes pins it and loads it, with the gate held throughout.<br>• `hand_edits::a_second_review_while_one_is_open_is_refused_and_a_rejection_leaves_it_held`<br>• `hand_edits::a_yes_while_a_turn_runs_loads_at_the_next_turns_start`<br>• `hand_edits::a_folder_changed_after_the_read_is_put_back_as_shown`<br>• `extensions_reload::an_extension_approved_and_changed_in_a_session_is_loaded_and_withdrawn_at_the_next_turns`: step 28's hot-reload.<br>• `extensions_approving::a_held_extension_approved_again_keeps_its_gate_across_the_switch`<br>**Breaks:** `a-hand-edits-review-is-not-marked`, `the-held-notice-does-not-say-it-is-held-until-reviewed`, `a-folder-changed-after-the-read-is-left-as-it-is`, `a-held-gate-goes-before-its-hooks-come`, `a-hand-edits-settle-lets-turns-start` | Met |
| A proposal with a syntax error comes back to the agent with the reason | **Tests:**<br>• `cineris-core::it proposing::a_proposal_that_fails_its_checks_comes_back_to_the_model_with_the_reason`: the tool's result is an error saying the proposal did not pass its checks, so the person was not asked. It names `main.js` and its line. No review is put, and nothing on disk changes.<br>• `cineris-core ext::checks::tests::a_syntax_error_and_a_failing_test_are_failed_checks`<br>• `cineris-ext::it checks::a_syntax_error_a_throw_and_a_refused_registration_are_said`: the file, line and column, and the parser's message. A module no import reaches is parsed too.<br>• `cineris-cli::system ext_check::sys_ext_check_runs_a_proposal_in_a_child_that_has_shed`: the same, in the real shed child.<br>**Break:** `a-module-no-import-reaches-is-not-parsed` | Met |
| A proposal with a failing test comes back to the agent with the reason | **Tests:**<br>• the same test, `proposing::a_proposal_that_fails_its_checks_comes_back_to_the_model_with_the_reason`: a test expecting 2 fails, and the result says what it got.<br>• `cineris-ext::it checks::the_words_for_the_model_are_visible_and_bounded`: a failing test's words read `failed: <name>` with its error, escaped and cut.<br>• `cineris-ext::it checks::a_test_that_loops_for_ever_is_stopped_at_five_seconds`<br>• `sys_ext_check_runs_a_proposal_in_a_child_that_has_shed`: a failing test is reported from the shed child | Met |

## What must not change

**The script runtime's host functions,** and they did not: `cineris-ext`'s `host.rs` and the engine's prelude are as step 28 left them. The engine itself gained four things:
- an observer of host calls and their answers, which the checks record;
- a shorter evaluation limit, for the checks alone;
- the wait for a stopping runtime, keyed by the extension's identity as well as its hash (section 5);
- the parse context and the report of a limit that stops a module.

None of these changes what a script can call, or what any call does.

## The budgets

| Budget | What step 29 measured | Where | Against it |
|---|---|---|---|
| **Start-up** | Nothing of the step runs before a headless request or the first frame. The checks' child starts once for each proposal, never at start-up. #164 measured start-up against `main` on one runner: within noise on Windows and for a headless run on Linux. Three of Linux's headless breakdowns were 0.09 to 0.17 ms slower, read as the larger binary | [parts/dialog.md](parts/dialog.md) | Within |
| **The application's first frame** | Within noise on both systems, about 2.9 ms on Linux and 10 to 16 ms on Windows on both sides | [parts/dialog.md](parts/dialog.md) | Within |
| **A frame of the review** (one frame at 60 a second) | At the proposal's cap, the first frame is 5.6 ms on Linux and 4.5 ms on Windows. Every other frame is under 0.2 ms at the 99th percentile. The rows are made on the review's own thread, as the maintainers settled | [parts/dialog.md](parts/dialog.md) | Within |
| **The request prefix** | `propose_extension`'s definition is 2,079 bytes (about 693 tokens), against the 400 tokens estimated. It is kept, as the maintainers settled (call 13). It sits only in the prefix of sessions that declare the tool, and does not change there | [parts/tool-and-approval.md](parts/tool-and-approval.md) | Over the estimate, settled |
| **The binary:** 20 MiB on Linux musl, 25 MiB on Windows | At the close the step's three open pull requests, together against `main` (`6c04fe4`), make the Linux `dist` build (`x86_64-unknown-linux-musl`) 20,315,480 bytes (19.37 MiB). That is +442,400 bytes (432.0 KiB), with 656,040 bytes (640.7 KiB) left. The crates that grew most: `cineris_core` +122.4 KiB, the standard library +41.7 KiB, `cineris` +40.9 KiB. With #145's +304 KiB, the step added about 736 KiB on Linux, below section 9's raised estimate of 0.8 to 1.0 MB. Windows: at the rebased head on `a121a16` (`try` 47524697256), 24,975,360 bytes (23.82 MiB), +629,760 bytes (615.0 KiB), with 1,239,040 bytes (1.18 MiB) left. With #145's +417 KiB, the step added about 1,032 KiB on Windows, within section 9's raised estimate of 1.0 to 1.2 MB | [ci.md](ci.md) | Within, and within the step's estimate |
| **Windows' tiers:** 25, 40 and 90 s | **Tier 2 is a conflict with its budget** (rule 11). The step's three open pull requests together, against `main`, both trees on one runner at 8 ms a process start (`try --final` 47519649104, the median of five rounds):<br>• tier 1: 23.8 s, +0.7 s<br>• tier 2: 64.2 s, +4.2 s<br>• tier 3: 116.7 s, +1.0 s<br>Of tier 2's +4.2 s, `cineris-core` is +4.28 s: the step's integration tests of proposing, approving, hand edits and the `source` read, about 0.1 s each on Windows. The refusal tests were then folded, one core and world for several refusals ([parts/close.md](parts/close.md), "Windows' tier 2 brought down"). `cineris-core`'s share, both trees on one runner, went from +4.84 s to +3.89 s (`try` 47525712939 and 47527632199). `main`'s tier 2 is already at 150% on this runner, the line where CI fails ([the-windows-integration-tier-is-over-its-budget-on-main](../../outstanding/the-windows-integration-tier-is-over-its-budget-on-main.md)). The step adds about a tenth of the budget to it. Tier 3 is over on `main` as well on runners this slow (`main-windows-tiers-over-budget-on-slow-runners`, now in [the-windows-integration-tier-is-over-its-budget-on-main](../../outstanding/the-windows-integration-tier-is-over-its-budget-on-main.md)). Each pull request's share is in [ci.md](ci.md) | [ci.md](ci.md) | Tier 2: a conflict, recorded with the maintainers (rule 11). Tiers 1 and 3: under their line of failure |
| **Linux's tiers:** 20, 40 and 60 s | In the same run, on Linux 22.04, a slow runner (5 ms a process start, which reads about 1.8 times a usual runner): 101%, 97% and 101% of the budgets, the first and third as warnings | [ci.md](ci.md) | Under the line of failure |

## What later steps inherit

- **Nothing of the model's is written or loaded before the person's signed yes.** The order of a yes is the approved copy and the cache entry, then the pin, then the folder, then the session ([12-extensions.md](../../architecture/12-extensions.md)). A later change to approving keeps that order: a refused commit writes no folder.
- **The checks run the model's code in a bare child with no host.** It is held by seccomp on Linux, and on Windows by its integrity and its job alone, until step 49 ([the-checks-child-on-windows-is-held-by-its-integrity-and-its-job-alone](../../outstanding/the-checks-child-on-windows-is-held-by-its-integrity-and-its-job-alone.md)).
- **A review is put only to a `user` client that declared `reviews`, and only a person answers it.** Approvals being open is not a person being present. A supervisor never approves an extension, and `/extend <name>`'s mark comes only from a `user` client ([06-permissions-and-sandbox.md](../../architecture/06-permissions-and-sandbox.md)).
- **The `source` read is asked of the person** unless it is the version the model proposed and the person approved in this session, kept by its hash, or the extension a person's `/extend <name>` named for that turn ([06-permissions-and-sandbox.md](../../architecture/06-permissions-and-sandbox.md), "A read of an extension's approved files").
- **A hand edit's yes settles the session only when no turn runs.** Until then the session keeps what it had. A turn queued behind a running one does not look again ([12-extensions.md](../../architecture/12-extensions.md)).
- **Script hooks are kept by an extension's name alone** ([script-hooks-keyed-by-an-extensions-name-alone](../../outstanding/script-hooks-keyed-by-an-extensions-name-alone.md), step 32).
- **The protocol gained:**
  - `extension/review` and `extensions/review`;
  - `ClientCapabilities.reviews`;
  - the review's `changed_outside`, `failed` and diff fields;
  - the error code `review_refused`.
  
  The golden transcript covers each ([11-rpc-protocol.md](../../architecture/11-rpc-protocol.md)).
- **The binary:** 19.37 MiB on Linux, with 640.7 KiB left, and 23.82 MiB on Windows, with 1.18 MiB left. The reserves are [the-binary-near-its-size-budget](../../outstanding/the-binary-near-its-size-budget.md)'s (step 34).

## The open items the step leaves

The items in [outstanding/](../../outstanding/README.md) whose text names step 29, each with the owner its file names.

- **Step 32 (hardening pass):**
  - [a-changed-extension-that-holds-a-gate-is-told-twice](../../outstanding/a-changed-extension-that-holds-a-gate-is-told-twice.md): a user's extension changed by hand that holds a gate is told about twice as a session finds it.
  - [script-hooks-keyed-by-an-extensions-name-alone](../../outstanding/script-hooks-keyed-by-an-extensions-name-alone.md): script hooks are kept by name, not by source and name.
- **Step 34:** [the-binary-near-its-size-budget](../../outstanding/the-binary-near-its-size-budget.md).
- **Step 49:** [the-checks-child-on-windows-is-held-by-its-integrity-and-its-job-alone](../../outstanding/the-checks-child-on-windows-is-held-by-its-integrity-and-its-job-alone.md).
- **The maintainers:**
  - [approving-a-self-written-extension-for-a-project](../../outstanding/approving-a-self-written-extension-for-a-project.md): "Approve for this project" (call 6).
  - [the-trust-question-shows-no-diff-of-a-projects-changed-extension](../../outstanding/the-trust-question-shows-no-diff-of-a-projects-changed-extension.md).
  - [the-built-in-tools-schemas-are-built-with-code](../../outstanding/the-built-in-tools-schemas-are-built-with-code.md): about 40 KiB, for a small-fix session.
  - [the-found-pipelines-project-trust-read-is-never-reached](../../outstanding/the-found-pipelines-project-trust-read-is-never-reached.md): for a small-fix session.
- **The signed approvals step's third pull request:** [approvals-signed-with-a-key-that-needs-a-person](../../outstanding/approvals-signed-with-a-key-that-needs-a-person.md), which names step 29's merge in its table and is not this step's to settle.

## The close's runs

All of these ran on hosted runners at `ef69e3a`, before the rebase onto `main` at `a121a16` (#169, which changed `xtask` and the break lists only), unless a line says otherwise.

- **`mutate step-29`, the whole list of 254 breaks,** shared out among eight runners on each system (47519660843):
  - **Linux:** 247 of its 248 breaks did what the list expects.
  - **Windows:** 233 of its 234.
  - **Left to the other system:** the 6 breaks of Windows-only code and the 20 of Linux-only code.
  - **The one exception on both,** `moved-does-not-ask-again`, did not build, since the fourth pull request's ask ends with a result of its own. Its `replace` was corrected (`a1ce68d`), and run alone locally it is caught by three tests, the one its list names among them.

  So every break is caught on the system that builds its code, and none is expected to survive.
- **Stress,** every test passing every time on both systems:
  - the core's tests of proposing, approving, hand edits, the `source` read, asking and verify: 300 rounds of 123 tests on Windows and 133 on Linux (47519628943);
  - the program's review and `ext` tests: 20 rounds of 35 (47519639125);
  - `cineris-tui`: 150 rounds of 900 to 906 tests, at `81e7767` (47511735659). The review's fixes after that changed nothing in the crate.
- **`try --final`** (47519649104): nothing failed. Its sizes and tiers are in "The budgets" above.
- **`cargo xtask ci`,** locally at `ef69e3a`: everything that blocks passed. Tier 3 warned over its budget during a stall of the machine's disk.
- **After the rebase onto `a121a16`:** `cargo xtask check` and every test pass locally. That includes #169's check that each break names what it needs: two of the bare child's breaks carry its `needs: landlock>=3`.
- **The pull request's own CI:** [ci.md](ci.md).
