//! Broad capabilities: what an extension's manifest and registration allow
//! that reaches far beyond what one tool needs (step 29's design,
//! section 4). They are flagged, not refused: the flags lead the review and
//! the password row, and the same words are used wherever an extension is
//! approved.
//!
//! | Flagged | When |
//! |---|---|
//! | A program that runs other code | an `exec` entry whose program is a shell, an interpreter or a runner of other programs, as guard A reads lines by them (`cineris_policy::approving::runs_other_code`), or Cineris's own names |
//! | Programs on the network | `exec_network = true` |
//! | Any host | a `net` entry that is a pattern (`*`, `*.example.com`) |
//! | This machine or its network | a `net` entry that is `localhost` or a loopback, private or link-local address, in IPv4's form or IPv6's |
//! | The whole workspace | a `read` glob that matches every file of the workspace, or every one with a `.` in its name (`**`, `*`, `**/*`, `**/*.*`) |
//! | Writes anywhere | a `write` glob whose programs' write root is the whole workspace |
//! | Everything you send or every call | a hook on `prompt.submit`, or on `tool.before` or `tool.after` with no filter of tools |

use std::net::IpAddr;

use cineris_base::path::{AbsPath, PathStyle};
use cineris_base::{in_code, visible};
use cineris_policy::approving::{program_name, runs_other_code};

use crate::capability::write_roots;
use crate::event::Event;
use crate::manifest::{HostPattern, Manifest};
use crate::registration::Registration;

/// What a broad capability is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Kind {
    /// A program that runs any program or code it is given.
    RunsOtherCode,
    /// The programs it runs may reach the network.
    ProgramsOnTheNetwork,
    /// Any host, or any host under a domain.
    AnyHost,
    /// This machine or its local network.
    LocalNetwork,
    /// Every file of the workspace, to read.
    WholeWorkspace,
    /// Writes anywhere in the workspace.
    WritesAnywhere,
    /// Every prompt, every tool call's arguments, or every tool's result.
    SeesEverything,
}

/// One broad capability, in the review's words.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Flag {
    /// What it is.
    pub kind: Kind,
    /// What it means, for the person: every text of the extension's in it
    /// shown as code and escaped.
    pub words: String,
}

/// The names Cineris runs under.
const OWN_NAMES: [&str; 2] = ["cineris", "cin"];

/// The broad capabilities of an extension with `manifest`, whose script
/// registered `registration`, in the table's order.
#[must_use]
pub fn flags(manifest: &Manifest, registration: &Registration) -> Vec<Flag> {
    let declared = &manifest.capabilities;
    let mut flags = Vec::new();
    let mut push = |kind: Kind, words: String| {
        if !flags
            .iter()
            .any(|flag: &Flag| flag.kind == kind && flag.words == words)
        {
            flags.push(Flag { kind, words });
        }
    };
    for program in &declared.exec {
        let name = program_name(program.as_str());
        if runs_other_code(&name) || OWN_NAMES.contains(&name.as_str()) {
            push(
                Kind::RunsOtherCode,
                format!(
                    "`{}` runs any program or code it is given: in effect, any program",
                    in_code(program.as_str())
                ),
            );
        }
    }
    if declared.exec_network {
        push(
            Kind::ProgramsOnTheNetwork,
            "the programs it runs may reach any host".to_owned(),
        );
    }
    for host in &declared.net {
        match host {
            HostPattern::Any => push(
                Kind::AnyHost,
                "any host on the internet, including addresses on your own network that have \
                 public addresses"
                    .to_owned(),
            ),
            HostPattern::Under(domain) => push(
                Kind::AnyHost,
                format!(
                    "any host under `{}`",
                    in_code(domain.trim_start_matches('.'))
                ),
            ),
            HostPattern::Exact(host) if is_local(host) => push(
                Kind::LocalNetwork,
                "services on this machine or your local network".to_owned(),
            ),
            HostPattern::Exact(_) => {}
        }
    }
    if declared.read.iter().any(|glob| matches_everything(glob)) {
        push(
            Kind::WholeWorkspace,
            "any file in the workspace; reads of files that look like secrets are still asked \
             about"
                .to_owned(),
        );
    }
    if declared.write.iter().any(|glob| writes_anywhere(glob)) {
        push(Kind::WritesAnywhere, "anywhere in the workspace".to_owned());
    }
    for hook in &registration.hooks {
        let every_tool = hook.tools.is_empty()
            || hook
                .tools
                .iter()
                .any(|entry| entry.strip_suffix('*') == Some(""));
        let words = match Event::parse(&hook.event) {
            Some(Event::PromptSubmit) => "sees every prompt you send",
            Some(Event::ToolBefore) if every_tool => "sees every tool call's arguments",
            Some(Event::ToolAfter) if every_tool => "sees every tool's result",
            _ => continue,
        };
        push(Kind::SeesEverything, words.to_owned());
    }
    // A hook allowed on `prompt.submit` is flagged even if none was
    // registered: the manifest lets the script add one.
    if declared.hooks.contains(&Event::PromptSubmit) {
        push(
            Kind::SeesEverything,
            "sees every prompt you send".to_owned(),
        );
    }
    flags
}

/// The flags' words, one a line, as the review and the password row show
/// them: each escaped once more, so that nothing in them acts unseen.
#[must_use]
pub fn shown(flags: &[Flag]) -> Vec<String> {
    flags
        .iter()
        .map(|flag| visible(&flag.words).into_owned())
        .collect()
}

/// Whether a `net` entry names this machine or a local network: `localhost`
/// or a name under it, a `.local` name, or a loopback, private, link-local,
/// unique-local or unspecified address. A name may end in the root's `.`,
/// and an IPv6 address may be an IPv4 one in IPv6's form
/// (`::ffff:127.0.0.1`), which is read as that IPv4 address. An IPv4
/// address in a short or other form (`127.1`, `0x7f.1`) is no host a fetch
/// reaches: [`crate::host::url_host`] refuses it.
fn is_local(host: &str) -> bool {
    let host = host.strip_suffix('.').unwrap_or(host);
    if host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") {
        return true;
    }
    match host.parse::<IpAddr>().map(|address| address.to_canonical()) {
        Ok(IpAddr::V4(address)) => {
            address.is_loopback()
                || address.is_private()
                || address.is_link_local()
                || address.is_unspecified()
                || address.octets()[0] == 0
                || (address.octets()[0] == 100 && address.octets()[1] & 0xc0 == 64)
        }
        Ok(IpAddr::V6(address)) => {
            let first = address.segments()[0];
            address.is_loopback()
                || address.is_unspecified()
                || first & 0xfe00 == 0xfc00
                || first & 0xffc0 == 0xfe80
        }
        Err(_) => false,
    }
}

/// Whether a `read` glob matches every file of the workspace, or all but
/// those with no `.` in their names: every name of it made of `*` and `.`
/// alone and starting with a `*` (`**`, `*`, `**/*`, `**/*.*`), a `./` at
/// its start aside.
fn matches_everything(glob: &str) -> bool {
    let names: Vec<&str> = glob
        .split(['/', '\\'])
        .filter(|name| !name.is_empty() && *name != ".")
        .collect();
    !names.is_empty()
        && names.iter().all(|name| {
            name.starts_with('*')
                && name
                    .chars()
                    .all(|character| character == '*' || character == '.')
        })
}

/// Whether a `write` glob's write root is the whole workspace: no named
/// folder before its first pattern.
fn writes_anywhere(glob: &str) -> bool {
    let Ok(workspace) = AbsPath::parse("/workspace", PathStyle::Posix) else {
        return true;
    };
    write_roots(&workspace, &[glob.to_owned()])
        .first()
        .is_none_or(|root| *root == workspace)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registration::HookDef;

    fn manifest(capabilities: &str) -> Manifest {
        Manifest::parse(&format!(
            "api = 1\nname = \"probe\"\nversion = \"1\"\nmain = \"main.js\"\n\n[capabilities]\n{capabilities}\n"
        ))
        .unwrap()
    }

    fn kinds(capabilities: &str) -> Vec<Kind> {
        flags(&manifest(capabilities), &Registration::default())
            .into_iter()
            .map(|flag| flag.kind)
            .collect()
    }

    fn hooks(event: &str, tools: &[&str]) -> Vec<Kind> {
        let registration = Registration {
            hooks: vec![HookDef {
                event: event.to_owned(),
                tools: tools.iter().map(|tool| (*tool).to_owned()).collect(),
                observe: false,
                timeout_ms: None,
            }],
            ..Registration::default()
        };
        flags(&manifest(&format!("hooks = [\"{event}\"]")), &registration)
            .into_iter()
            .map(|flag| flag.kind)
            .collect()
    }

    #[test]
    fn a_program_that_runs_other_code_is_broad() {
        for broad in [
            "bash",
            "sh",
            "/usr/bin/zsh",
            "python3.12",
            "python",
            "node",
            "nodejs",
            "pwsh",
            "cmd.exe",
            "C:\\Windows\\System32\\cmd.exe",
            "powershell.exe",
            "env",
            "sudo",
            "xargs",
            "ssh",
            "npx",
            "find",
            "awk",
            "cineris",
            "cin.exe",
            "Bash.EXE",
        ] {
            let flagged = flags(&running(broad), &Registration::default());
            assert_eq!(
                flagged.iter().map(|flag| flag.kind).collect::<Vec<_>>(),
                [Kind::RunsOtherCode],
                "{broad}"
            );
            assert!(flagged[0].words.contains("in effect, any program"));
        }
        for narrow in [
            "gh",
            "git",
            "rg",
            "/usr/bin/jq",
            "cargo",
            "bashful",
            "nodes",
        ] {
            assert!(
                flags(&running(narrow), &Registration::default()).is_empty(),
                "{narrow}"
            );
        }
    }

    /// A manifest that lists `program` to run, as written.
    fn running(program: &str) -> Manifest {
        let mut manifest = manifest("");
        manifest.capabilities.exec = vec![crate::manifest::Program::Name(program.to_owned())];
        manifest
    }

    #[test]
    fn programs_on_the_network_are_broad() {
        assert_eq!(
            kinds("exec = [\"gh\"]\nexec_network = true"),
            [Kind::ProgramsOnTheNetwork]
        );
        assert!(kinds("exec = [\"gh\"]\nexec_network = false").is_empty());
    }

    #[test]
    fn a_host_pattern_is_broad_and_a_named_host_is_not() {
        let any = flags(&manifest("net = [\"*\"]"), &Registration::default());
        assert_eq!(any[0].kind, Kind::AnyHost);
        assert!(any[0].words.starts_with("any host on the internet"));
        let under = flags(
            &manifest("net = [\"*.example.com\"]"),
            &Registration::default(),
        );
        assert_eq!(under[0].words, "any host under `example.com`");
        assert!(kinds("net = [\"api.example.com\", \"93.184.216.34\"]").is_empty());
    }

    #[test]
    fn this_machine_or_its_network_is_broad() {
        for local in [
            "localhost",
            "127.0.0.1",
            "10.1.2.3",
            "192.168.0.1",
            "172.16.0.9",
            "169.254.1.1",
            "100.64.0.1",
            "::1",
            "fd00::1",
            "fe80::1",
            "printer.local",
        ] {
            assert_eq!(
                kinds(&format!("net = [{local:?}]")),
                [Kind::LocalNetwork],
                "{local}"
            );
        }
        for public in [
            "8.8.8.8",
            "172.32.0.1",
            "100.128.0.1",
            "2001:db8::1",
            "local.example.com",
        ] {
            assert!(kinds(&format!("net = [{public:?}]")).is_empty(), "{public}");
        }
    }

    /// The forms of this machine's addresses a fetch could reach, or a
    /// pattern could hold, are local; the same forms of a public address
    /// are not. A short form is refused by the fetch, so it reaches
    /// nothing.
    #[test]
    fn this_machine_in_another_form_is_broad() {
        for local in [
            "::ffff:127.0.0.1",
            "[::ffff:10.0.0.1]",
            "::ffff:192.168.1.1",
        ] {
            assert_eq!(
                kinds(&format!("net = [{local:?}]")),
                [Kind::LocalNetwork],
                "{local}"
            );
        }
        for local in [
            "localhost.",
            "printer.local.",
            "::ffff:127.0.0.1",
            "::ffff:7f00:1",
        ] {
            assert!(is_local(local), "{local}");
        }
        for public in ["::ffff:8.8.8.8", "example.com.", "localhost.example.com."] {
            assert!(!is_local(public), "{public}");
        }
        assert!(kinds("net = [\"::ffff:8.8.8.8\"]").is_empty());
        for short in ["http://127.1/", "http://0x7f.1/", "http://2130706433/"] {
            assert!(crate::host::url_host(short).is_err(), "{short}");
        }
    }

    #[test]
    fn reading_the_whole_workspace_is_broad() {
        for every in ["**", "*", "**/*", "**/**", "**/*.*", "*.*"] {
            assert_eq!(
                kinds(&format!("read = [{every:?}]")),
                [Kind::WholeWorkspace],
                "{every}"
            );
        }
        for some in ["src/**", "**/*.rs", "*.md", "docs/*", "src/*.*", "**/.*"] {
            assert!(kinds(&format!("read = [{some:?}]")).is_empty(), "{some}");
        }
    }

    #[test]
    fn writing_anywhere_is_broad() {
        for anywhere in ["**", "**/*.rs", "*.lock", "out"] {
            assert_eq!(
                kinds(&format!("write = [{anywhere:?}]")),
                [Kind::WritesAnywhere],
                "{anywhere}"
            );
        }
        for named in ["out/**", "out/", "src/gen/*.rs", "notes/today.md"] {
            assert!(kinds(&format!("write = [{named:?}]")).is_empty(), "{named}");
        }
    }

    #[test]
    fn a_hook_on_everything_is_broad() {
        assert_eq!(hooks("prompt.submit", &[]), [Kind::SeesEverything]);
        assert_eq!(hooks("tool.before", &[]), [Kind::SeesEverything]);
        assert_eq!(hooks("tool.after", &[]), [Kind::SeesEverything]);
        assert_eq!(hooks("tool.after", &["*"]), [Kind::SeesEverything]);
        assert!(hooks("tool.before", &["edit"]).is_empty());
        assert!(hooks("tool.after", &["tracker/*"]).is_empty());
        assert!(hooks("turn.end", &[]).is_empty());
        assert!(hooks("session.start", &[]).is_empty());
    }

    /// What an extension writes is shown as code it cannot end, escaped.
    #[test]
    fn the_words_show_the_manifests_text_escaped() {
        let flagged = flags(&running("/opt/b`a\u{202e}r/bash"), &Registration::default());
        let shown = shown(&flagged);
        assert!(!shown[0].contains('\u{202e}'), "{shown:?}");
        assert!(shown[0].contains("\\u{202e}"), "{shown:?}");
    }
}
