# A managed file written by a group the user is not in

Part of the signed approvals step's third pull request. It settles the open item "a managed file writable by a group the user is not in is not used", from the OS layer's review of the step (finding F5). The maintainers settled the rule on 2026-12-05, as the item recommended.

## What was wrong

On Linux the check that the managed file is an administrator's (`cineris-config`'s `managed::unix_refusal`, [08-configuration.md](../../../architecture/08-configuration.md), "The managed file is an administrator's") refused a file or a folder on the way that its group could write, whatever the group. An administrator who keeps `/etc/cineris` at `2775 root:cfgadmins`, or a file a service account's group may write, had the file refused for every user, the administrator's locks lifted, with only a warning. That failed open on policy, for a file the model's code cannot write. Windows judges with the process's own token and did not have the gap.

## What changed

A group's write refuses the file only when the process holds that group.

- **The groups held** are the four ids on the `Gid:` line of `/proc/self/status` (real, effective, saved and file system, any of which the process may act as) and every supplementary group on its `Groups:` line (`managed::groups_in`). They are read once, at the first load: a process gains no group while it runs without the privilege to set its own. The crate has no `unsafe`, so they are read from the file, as the effective user is for the workspace root.
- **Where they cannot be read,** because the file is missing, a line is missing, or a number on it cannot be read, every group counts as held, and any group's write is refused, as before.
- **The setgid bit changes nothing.** It gives new files the folder's group; it gives the user no way to write.
- **Others' write is refused** whatever the groups, and the owner rule (root's, or the user's own refused) stays as it was. The sticky bit's guard is unchanged: a folder written by others or by a group held passes over a name of root's.
- **The refusal names the group:** `` `/etc/cineris` can be written by its group, 990, which this process is in ``. Where the groups could not be read, it says that: `` …by its group, 990, and which groups this process is in could not be read ``.

## Tests

| Test | What it shows |
|---|---|
| `managed::tests::on_linux_a_groups_write_counts_only_for_a_group_the_process_holds` | `2775 root:cfgadmins` with a group-writable file passes for a user outside the group and with no supplementary groups; it is refused to a user in it, and when the groups are unknown; others' write and the owner rule still refuse |
| `managed::tests::the_groups_held_are_read_from_the_status_text` | Every `Gid:` id and every supplementary group; an empty `Groups:` line; a missing line, a `Gid:` line of three or five ids, and a number that cannot be read give none |
| `managed::tests::on_linux_the_groups_held_are_this_processs` | The real `/proc/self/status` is read, holds the group of a file the test makes, and the walk gives an entry the group the system reports |
| The check's earlier tests | Run with a set of held groups; a group's write that refuses is given a held group; the Nix store (`root:nixbld 1775`) is judged for a build user and for a user outside `nixbld` |

## Breaks

`mutations/signed-approvals-managed-group.breaks`, five: a group's write counting whatever the group; unknown groups counting as none held; the supplementary groups not read; a `Gid:` line of another length read; and the walk giving every entry root's group.
