# Signed approvals, part: the administrator's anchor, its check, its type and where it holds

The first part of the fourth pull request, which builds the administrator's anchor designed in [admin-anchor.md](admin-anchor.md) (the calls C1 to C5 in [third-pr-calls.md](third-pr-calls.md), "C"). This part builds C1, C3 and the type-level part of C4; a second part wires them into the core and the command line (set-up, status, the open, the fallback and the yes), and writes the rest of the docs.

## What was built

- **The managed file's check moved to `cineris-base`** (C1): `cineris_base::admin_file`. It is the check of [08-configuration.md](../../../architecture/08-configuration.md), "The managed file is an administrator's", moved whole: the walk and `unix_refusal` on Linux, the owners and Windows's own access check on Windows, the old rule that any group's write refuses ([a-managed-file-writable-by-a-group-the-user-is-not-in-is-not-used](../../../outstanding/a-managed-file-writable-by-a-group-the-user-is-not-in-is-not-used.md)). `cineris-config`'s load calls `admin_file::check` where it called `managed::check`, and nothing in its behaviour changed; its test convenience (a test's own managed file read unchecked, `Dirs::check_managed_config`) stays in `cineris-config`. New beside it: `admin_file::read`, which gives a file's bytes only when the check passes, at most 64 KiB. No crate edge was added.
- **What a Windows token says of the account** (C3): `private::windows` reads the process's token's elevation type, `TokenIsElevated`, whether it holds the Administrators group enabled or for deny only, and which of `SeBackupPrivilege`, `SeRestorePrivilege`, `SeTakeOwnershipPrivilege` and `SeDebugPrivilege` it holds, enabled or not, as plain values (`admin_file::WindowsToken`). It is the module of `cineris-base` that already reads tokens and access lists; no module was added to those that may use `unsafe`, and no feature of `windows-sys` and no dependency.
- **`cineris_policy::signed::Anchor`** (C1): `Anchor::read(path)` is its only constructor, built on `admin_file::read`. The file is the public key in hexadecimal and a `made_at` line, read strictly (unknown keys, a key that is not 64 hexadecimal digits, a `made_at` that is not a time in UTC, a file that is not text: each refuses). `anchor_text` gives the text set-up prints, never an `Anchor`. `anchor_path()` finds the user's file: `/etc/cineris/anchors/<euid>.pub` on Linux (the effective user id from `/proc/self/status`), `<program data>\cineris\anchors\<SID>.pub` on Windows (the folder the system records, the SID from the token); `anchor_path_at` builds it from its facts.
- **Where it holds** (C3): `holds_here()` reads the facts and `holding(&PlaceFacts)` judges them; each condition is a pure function of its own, with a real reader:
  - `namespace_refusal`: `/proc/self/uid_map` must be one line of the numbers 0, 0 and 4294967295, read as numbers; unreadable refuses.
  - `wsl_refusal`: on WSL (`osrelease` naming Microsoft, or `WSL_DISTRO_NAME` or `WSL_INTEROP` set), `WSLInterop` or `WSLInterop-late` reading `enabled` refuses, and so does either that cannot be read or reads something else, and `binfmt_misc`'s own `status` that cannot be read.
  - `group_refusal`: a user holding (the `Gid:` and `Groups:` lines of `/proc/self/status`) or listed in (`/etc/group`'s members, or the primary group of `/etc/passwd`) `docker`, `lxd`, `incus-admin`, `libvirt` or `disk` is refused; any of the three that cannot be read refuses.
  - `token_refusal`: only a standard user, not elevated: `TokenElevationTypeDefault`, not elevated, the Administrators group neither enabled nor deny-only, and none of the four privileges.
  - `sudo_warning(nopasswd)`: the warning for `sudo -n true` succeeding. Asking it starts a process, so it is for the command line, never the open.
- **C4, in a commit of its own that can be dropped** ("C4 is the owner's: …"): `Verifier::from_anchor(&Anchor)`, documented as the one exception to the review's finding 10, safe only because an `Anchor` is made only by the check; `opening_verifier(anchor, typed)`, which takes no key file; and `Anchor::is_made_by(&PersonKey)`, for the core to refuse a yes with another key.

## The interfaces the second part uses

```rust
// cineris-base
pub mod admin_file {
    pub enum Verdict { Missing, Administrators, NotAdministrators(String), Unreadable(io::Error) }
    pub fn check(file: &Path) -> Verdict;
    pub const MAX_BYTES: u64; // 64 KiB
    pub enum AdminFileError { Missing { path }, NotAdministrators { path, why }, Unreadable { path, source }, TooLarge { path, bytes } }
    pub fn read(path: &Path) -> Result<Vec<u8>, AdminFileError>;
    pub enum ElevationType { Default, Full, Limited, Other(i32) }
    pub struct WindowsToken { elevation_type, elevated, administrators_enabled, administrators_deny_only, privileges: Vec<&'static str> }
    pub const WRITE_PAST_A_LIST: [&str; 4];
    #[cfg(windows)] pub fn windows_token() -> io::Result<WindowsToken>;
    // and, as before in cineris-config: Kind, UnixEntry, unix_refusal, Role, WindowsEntry, rights, windows_refusal
}

// cineris-policy, signed (Anchor and AnchorError re-exported there)
pub mod anchor {
    pub struct Anchor; // no public constructor but read
    impl Anchor {
        pub fn read(path: &Path) -> Result<Option<Anchor>, AnchorError>; // None: no file
        pub fn fingerprint(&self) -> String;
        pub fn made_at(&self) -> &Timestamp;
        pub fn is_made_by(&self, key: &PersonKey) -> bool;              // C4
    }
    pub enum AnchorError { NotAdministrators { path, why }, Unreadable { path, problem }, NotUnderstood { path, problem } }
    pub fn anchor_text(key: &Verifier, made_at: &Timestamp) -> String;
    pub const LINUX_FOLDER: &str; // "/etc/cineris/anchors"
    pub enum Place<'a> { Linux { euid: u32 }, Windows { program_data: &'a Path, sid: &'a str } }
    pub fn anchor_path_at(place: Place<'_>) -> Option<PathBuf>;
    pub fn anchor_path() -> io::Result<PathBuf>;
    pub fn effective_uid(status: &str) -> Option<u32>;
    pub struct Holding { pub refusal: Option<String>, pub warnings: Vec<String> } // holds()
    pub enum PlaceFacts { Linux(LinuxFacts), Windows(Result<WindowsToken, String>) } // read()
    pub fn holding(facts: &PlaceFacts) -> Holding;
    pub fn holds_here() -> Holding;
    pub fn sudo_warning(nopasswd: bool) -> Option<String>;
    pub fn opening_verifier(anchor: Option<&Anchor>, typed: Option<&PersonKey>) -> Option<Verifier>; // C4
    // the pure parts: namespace_refusal, wsl_refusal, group_refusal, token_refusal,
    // held_groups, passwd_user, Interop::from_read, LinuxFacts, WslFacts, GroupFacts
}
impl Verifier { pub fn from_anchor(anchor: &Anchor) -> Verifier; } // C4
```

`AnchorError::NotAdministrators`'s `why` is the managed file's sentence; its message ends "It must be a file only an administrator can change", for the warning the session gives once.

## The constructor rule

The design asks that the rules check fail on any other constructor of `Anchor` or `Verifier`. It is a test in `cineris-policy` rather than a rule of `xtask`, which this part does not touch: `signed::anchor::tests::nothing_else_makes_an_anchor_or_a_verifier` reads every `.rs` file under a crate's `src` and fails on a struct literal or a `Self` constructor of either in any function of their modules but `PersonKey::verifier`, `Verifier::from_anchor` and `anchor_from_text`; on a call of `anchor_from_text` from anywhere but `Anchor::read`; on a field of either made public; on a `Deserialize` or `Default` derive on either; and on a literal of either in any other crate's sources. The fields' privacy already keeps every other module from writing one; the test holds the two modules themselves. It is line-based, not a parser: a constructor written across lines in a shape it does not read (a macro that expands to one) would pass it, and moving it to `cargo xtask rules`, which reads by token, would close that.

## Tests

| Test | What it shows |
|---|---|
| `cineris-base admin_file::tests::on_linux_*`, `on_windows_*` (seven, moved from `cineris-config`'s `managed::tests`) | Each system's rule from its facts, on every system; the Linux walk on the real file system |
| `cineris-base admin_file::tests::on_linux_a_file_of_the_users_is_refused_and_one_of_roots_passes` | A file of the test user's is refused by `check` and by `read`; `/etc/passwd` passes and is read; a missing file is `Missing` |
| `cineris-policy signed::anchor::tests::an_anchors_text_is_read_back_strictly` | The format, and each malformed variant refused |
| `…::an_anchor_the_user_could_change_is_refused` | A file of the user's at the anchor's place is refused by the check; none is no anchor |
| `…::a_file_of_an_administrators_that_is_no_anchor_is_not_understood` (Linux) | A file passing the check that is no anchor (`/etc/passwd`) is refused as not understood |
| `…::the_anchors_place_is_the_users_own_under_the_managed_folder` | Both systems' paths from their facts; a SID that is not `S`, digits and hyphens has none; the effective uid from `/proc/self/status` |
| `…::only_the_initial_user_map_holds` | The initial map, padded or not; another map, two lines, other numbers; none |
| `…::wsl_is_told_by_its_release_or_either_variable`, `…::wsl_refuses_interop_on_under_either_name_or_unknown`, `…::an_interop_files_first_line_is_its_state` | WSL told three ways; both interop names, enabled, disabled, missing and unreadable; `binfmt_misc` unreadable |
| `…::a_group_that_gives_root_refuses_held_or_listed`, `…::the_held_groups_and_the_user_are_read_from_their_files` | Each of the five groups held, listed as a member and as the primary group; another user, a longer name; what cannot be read |
| `…::on_windows_only_a_standard_user_not_elevated_holds` | A standard user; a filtered administrator (deny-only); an administrator with UAC off (enabled, not elevated); an elevated harness; each privilege alone; a token not read |
| `…::the_place_holds_only_when_every_fact_allows_it`, `…::the_facts_where_this_runs_are_read` | The conditions together; the real readers run |
| `…::what_the_anchors_key_signed_verifies_with_the_anchor_alone` (C4) | What the anchor's key signed verifies with `from_anchor`; another key's does not; `is_made_by`; `opening_verifier`'s three cases |
| `…::a_key_file_rewritten_to_an_old_anchors_key_changes_nothing` (C4) | The key file names an old key: the session opens with the anchor installed, and the old key's signatures do not verify |
| `…::nothing_else_makes_an_anchor_or_a_verifier` | The constructor rule, above |

A test cannot make a file of root's, so `Anchor::read` of a real anchor that passes the check is the second part's `sys_` test with `sudo` on the Linux runners ([admin-anchor.md](admin-anchor.md), "Tests").

## Breaks

`mutations/signed-approvals-admin-anchor-base.breaks`, a part list for the session to merge: the administrator's file read unchecked; the anchor read unchecked; the namespace not checked; the initial map not required; one interop name dropped; an unknown interop state taken as off; the UAC-style linked-token test put back in place of the standard-user test; the privileges not asked; one group (`disk`) dropped; a listed group not asked; another `Verifier` constructor; and, in the C4 commit, the anchor not used at the open and another key taken for the anchor's. The managed file's own breaks (`signed-approvals-managed-config`) were repointed to `cineris-base`'s file and tests.

**"The key file compared" is not a break here:** `opening_verifier` takes no key file, so there is no comparison in this part's code to put back. The guarantee is in its signature; the break belongs to the second part, where the core holds the key file beside the anchor.

## Left open

- **Root.** A harness run as root (euid 0) passes every condition, and its programs can write `/etc/cineris/anchors/0.pub`. The design names no refusal for it; refusing the anchor for euid 0, as Windows refuses an elevated harness, is recommended.
- **Groups from other sources.** Membership is read from `/etc/group`, `/etc/passwd` and the process's own groups; a group an NSS source (sssd, LDAP) gives that is not held now is not seen. The process's held groups are seen whatever their source.
- **WSL's interop socket.** The refusal follows the design: `binfmt_misc`'s entries. A program could also reach Windows through the socket `WSL_INTEROP` names with interop's `binfmt` entries off; whether `wsl.exe -u root` is then reachable was not measured.
