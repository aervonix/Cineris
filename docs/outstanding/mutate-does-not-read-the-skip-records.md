`mutate` does not yet read the test kit's skip records, so a break whose every caught-by test skipped on the machine is still reported NOT CAUGHT there, not "not judged here".

- Area: tooling
- Owner: a later tooling step

| Item | Who | When |
|---|---|---|
| **`mutate` reading the skip records.** The thirteenth tooling step's part G records each test that skips on a machine (`cineris_testkit::skip`, under `CINERIS_TESTKIT_SKIPS`), and holds a record to meaning the whole test did not run ([steps/tooling-13/parts/g-counted-skips.md](../steps/tooling-13/parts/g-counted-skips.md)); part F's `needs:` covers only the skips a probe can foresee ([steps/tooling-13/parts/f-needs.md](../steps/tooling-13/parts/f-needs.md)). To settle: have `mutate` set the variable for a break's run and its baseline, and report a break as "not judged here", with the reasons recorded, when every test its `caught-by` names recorded a skip in the baseline; a break with some of its tests skipped is judged on the rest, and says which skipped. Counted apart, failing nothing, and refused as a run that judged nothing when every break is so, as part F does. The tests that skip on Windows' right to make links, on root, on a second user, on `ptrace`, or for want of `git` or `setsid`, which no need covers, are the cases it is for. | A later tooling step | Before the next step whose breaks are judged on a machine where their tests skip |
