# Step 29, part 4: the `source` read, `/extend <name>` and `ext add`'s diff

Half of step 29's fourth pull request ([../answered.md](../answered.md), "The pull requests"). The model reads the files of one of the person's own extensions as they approved them, to change it; the person can name that extension with `/extend`; and `cineris ext add` of a new version shows what changed against the version they approved. The protocol, `/extensions` and the held notice are the other half's.

## The design, as built on

The design is the step's ([../answered.md](../answered.md), sections 5, 6 and 8). What this part settles in building it:

- **`source` is an action of `propose_extension`, not a tool of its own.** `action: "source"` with the extension's `name` alone; `files` or `tests` given with it are refused. The tool's plan for it is an `ext` effect, as a proposal's is, so a `deny` rule on the tool refuses both.
- **It reads the approved copy, never the folder.** The extension must be the person's own and loaded in this session. The version read is the one the session loaded and the one the person's pins approve now, read with their open key; its copy (`ApprovedCopy`) must hash to that version. Otherwise nothing is read, and the result says why. A project's extension is pointed at `read` in the workspace.
- **A person is asked each time**, with only "allow once" and "deny", whatever the rules or the level: "The agent asks to read the files of the extension `tracker` as you approved them: 3 files, 12 KiB, sent to the model's provider." The question goes to the session's `user` clients that declared `approvals`, the people-only path the held tool's question takes. Where there is none, it is refused, whether or not the approvals are open. A "deny" carries the person's note to the model as their words.
- **It is not asked** when the model proposed that extension and the person approved it in this session, or when the person named it with `/extend <name>` in the turn the read is made in. The mark is the turn's alone: a read in the next turn is asked again.
- **What the model is given** is headed as the files of the version the person approved, by its hash, with their count and size, "not from its folder as it is now". Each file follows under its path. Each character that acts unseen is written as its escape, a variation selector included wherever it stands; a line's breaks and tabs are kept. A file that is not text is named with its size, and none of it is given.
- **`/extend <name> <request>`** marks the turn only when the command's own structured field carries it (`turn/start`'s `command`), and only when its first word names a person's own extension loaded in the session. The expansion's line then names it and says to read it with `source` and propose the whole changed version under the same name. Any other first word is the request's first word, and the expansion is as it was. The mark is set as the prompt is handed to the loop, under the same lock, so the turn it marks is the one the prompt starts.
- **`ext add`'s diff.** When the pins approve the name at another version, `ext add` shows each changed file's diff against that version's approved copy, with the diff of the review (`similar`, three lines of context), each character that acts unseen written as its escape and counted. When the copy is not kept, it says "The approved version's files are not kept; the new version is shown whole." and shows every file whole, the main module first. Guards A, B and C are as they were.

## What was built

- **In the core.**
  - `ext/propose.rs`: the `source` action (`Call::Source`, `SourceRead`); the read from the copy; the exemptions (`ProposeTool::proposed`, the names approved in this session; `ReviewSlot::named`, the last eight turns' marks); the heading and the escaped text.
  - `policy.rs`: `put_to_a_person`, a question of a person with "allow once" and "deny" only, built as the held tool's.
  - `commands.rs`: `/extend <name>`'s expansion and its mark (`handed`), and `extend_change_line`.
  - `ext/manage.rs`: `ToAdd::approved_before`, the approved version's files, or that they are not kept.
- **In the program.** `ext.rs` shows the diff (`diff_text`) after what `ext add` registers, before the question; `review.rs` lends it `diffs` and `in_order`.
- **How it is tested:**
  - unit tests in `ext::propose::tests` (the arguments, the counts, the escapes, the heading);
  - ten integration tests in `cineris-core`'s `proposing_source`: asked and once allowed (the folder changed while the question is open, and the approved files given); denied; not asked after the model's approved proposal; not asked after `/extend <name>` in its turn and asked in the next; the mark set from the command's field only and for a name the session holds; refused unasked for an unknown, a held and a project's extension; a copy that does not hash; a pin moved since the session loaded it; and no person to ask, with a client that reviews but does not answer approvals;
  - `ext::tests::ext_add_shows_the_diff_against_the_approved_copy` in `cineris-cli`.
  - Eighteen breaks in `mutations/step-29-source.breaks`, each caught. That an approved copy is read only when it hashes is `step-29-checks-lib`'s break `an-approved-copy-is-read-whatever-it-hashes-to`, which `a_copy_that_does_not_hash_is_refused` also catches.

## Measured

- **`propose_extension`'s definition, as the model is sent it:** 2,079 bytes before this part, 2,245 after (+166, about 55 tokens by the harness's estimate of 3 bytes a token). The description went from 1,241 to 1,393 bytes (one paragraph on `source`), and the schema from 821 to 835 (`action`'s two values; `files` no longer required, since `source` takes none, and a proposal without it is refused by the tool as before).

## Left open

- **`ext add`'s diff needs the approvals open.** `ext add` reads the pins with the key the session has, and without it no pin counts, so at a terminal whose approvals are not open when the folder is read, no earlier version is found and no diff is shown. The approvals open at the start once the signed approvals' fourth part lands; until then the diff shows only where they are already open.
- **A refused `/extend <name>` keeps its mark.** A prompt a hook refuses after it was handed to the loop leaves the mark on the turn it was steered into. A read in that turn is then not asked. The window is one turn, and the person named the extension.
