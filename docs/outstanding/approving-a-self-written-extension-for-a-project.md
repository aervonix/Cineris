A self-written extension can be approved for the user only: "Approve for this project", which would write it into the workspace's `.cineris/extensions/`, is left out of step 29.

- Area: cineris-core
- Owner: the maintainers

| Item | Who | When |
|---|---|---|
| **What is open.** Step 29's review offers "Approve" (the user's configuration directory, pinned in `pins.toml`) and "Reject", not "Approve for this project" (the maintainers' call 6, on the independent review of step 29's design, finding 2). The folder writer `ext add` uses (`ext::manage::write_folder`) makes each name by its path: that holds in the user's configuration directory, which confined commands cannot reach, and not in a workspace, where the model's commands can plant a link at `.cineris`, at `.cineris/extensions`, or inside the new folder between its creation and its files' writes, so that the harness, unconfined, would write the approved bytes wherever the link leads. **What would close it:** a writer through handles from the workspace down, following no link (`cineris_sandbox::unfollowed`'s held folders): each name created relative to its parent's handle, exclusively and without following a link (`FILE_OPEN_REPARSE_POINT` on Windows), and a link met on the way refused; then the approval's commit through the trust store (`TrustChange::Approve`) and the same order as the user's (the pin, then the folder). A change offered only in its own scope, never a user's folder taking a project's extension's name. | The maintainers | When a person asks for it |
