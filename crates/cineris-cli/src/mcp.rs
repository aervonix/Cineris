//! `cineris mcp …`: the MCP servers a session of this project is offered,
//! the user's and the project's (since step 30's seventh part;
//! `docs/architecture/13-mcp.md`, "Managing servers").
//!
//! The core decides; this prints and asks, by the hash shown
//! (`crate::by_hash`, shared with `cineris ext`). **`approve` asks two
//! questions:** the entry first, and nothing is started before its yes;
//! then the server is started once, confined as a session would start it,
//! its tools are shown whole, and the yes to them pins the server and
//! every tool shown. With no terminal to ask at, each question is answered
//! by a `--hash`, in order: `--hash E` starts the server and shows its
//! tools' hash, and `--hash E --hash T` pins. A server pinned as it is
//! already is not asked about again: its first `--hash` is the tools'.
//!
//! **Under a session's command** every subcommand but `list` is refused
//! before anything is read (`cineris_sandbox::session`): `inspect` starts
//! a server, and the rest approve or write.
//!
//! **In a build without the MCP client** (this crate's `mcp` feature off;
//! decision 0010), each says so and changes nothing.

use crate::args::McpCommand;
#[cfg(not(feature = "mcp"))]
use crate::exit;

/// A finished subcommand: its exit code.
type Done = u8;

fn say(name: &str, text: &str) {
    eprintln!("{name}: {}", crate::visible(text));
}

/// `cineris mcp …`
pub(crate) fn mcp(command: McpCommand, name: &'static str) -> Done {
    if let Some(what) = refused_under_a_session(&command)
        && let Err(code) = crate::not_under_a_session(name, what)
    {
        return code;
    }
    run(command, name)
}

/// The words a subcommand is refused by under a session's command; `None`
/// for one that runs there.
fn refused_under_a_session(command: &McpCommand) -> Option<&'static str> {
    match command {
        McpCommand::List => None,
        McpCommand::Inspect { .. } => Some("mcp inspect"),
        McpCommand::Approve { .. } => Some("mcp approve"),
        McpCommand::Remove { .. } => Some("mcp remove"),
        McpCommand::Add { .. } => Some("mcp add"),
        McpCommand::Import { .. } => Some("mcp import"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every subcommand but `list` is refused under a session's command:
    /// `inspect` starts a server, and the rest approve or write (the full
    /// review of part 7, its break b2).
    #[test]
    fn every_subcommand_but_list_is_refused_under_a_session() {
        let add = McpCommand::Add {
            name: "x".to_owned(),
            command: Vec::new(),
            url: None,
            headers: Vec::new(),
            env: Vec::new(),
            network: false,
            hashes: Vec::new(),
        };
        for (command, refused) in [
            (McpCommand::List, None),
            (
                McpCommand::Inspect {
                    name: "x".to_owned(),
                },
                Some("mcp inspect"),
            ),
            (
                McpCommand::Approve {
                    name: "x".to_owned(),
                    hashes: Vec::new(),
                },
                Some("mcp approve"),
            ),
            (
                McpCommand::Remove {
                    name: "x".to_owned(),
                    hash: None,
                },
                Some("mcp remove"),
            ),
            (add, Some("mcp add")),
            (
                McpCommand::Import {
                    names: Vec::new(),
                    hash: None,
                },
                Some("mcp import"),
            ),
        ] {
            assert_eq!(refused_under_a_session(&command), refused, "{command:?}");
        }
    }
}

#[cfg(not(feature = "mcp"))]
fn run(_command: McpCommand, name: &'static str) -> Done {
    say(
        name,
        "this build of Cineris has no MCP client, so it starts, approves and imports no MCP \
         server",
    );
    exit::USAGE
}

#[cfg(feature = "mcp")]
fn run(command: McpCommand, name: &'static str) -> Done {
    match with_mcp::run(command, name) {
        Ok(code) | Err(code) => code,
    }
}

#[cfg(feature = "mcp")]
mod with_mcp {
    use std::sync::Arc;

    use cineris_base::in_code;
    use cineris_config::Env;
    use cineris_core::mcp::{McpEntry, McpImport, McpListed, McpProbed, McpRemoval, McpWhose};
    use cineris_core::{Core, CoreOptions, OpError, Project, TokioTimer};
    use cineris_protocol::ErrorKind;

    use super::{Done, say};
    use crate::args::McpCommand;
    use crate::by_hash::{Answer, asked, not_done};
    use crate::exit;

    fn out(text: &str) {
        crate::print_out(&crate::visible(text));
    }

    fn fail(name: &str, error: &OpError) -> Done {
        say(name, &error.message);
        match error.kind {
            ErrorKind::Usage | ErrorKind::Config => exit::USAGE,
            _ => exit::INTERNAL,
        }
    }

    /// A core as `cineris ext` starts one, with the launcher a session is
    /// given: a server is started confined as a session would start it.
    fn core(name: &str) -> Result<Core, Done> {
        let mut options = CoreOptions::new(Env::from_process(), Arc::new(TokioTimer));
        options.launcher = std::env::current_exe()
            .ok()
            .map(|exe| (exe, vec![std::ffi::OsString::from(crate::args::SANDBOX)]));
        Core::start(options).map_err(|error| fail(name, &error))
    }

    fn project(name: &str, core: &Core) -> Result<Project, Done> {
        let here = crate::workspace::Here::now().map_err(|error| {
            say(
                name,
                &format!("the working directory could not be read: {error}"),
            );
            exit::USAGE
        })?;
        for said in here.passed_over_said() {
            say(name, &said);
        }
        core.project(&here.root).map_err(|error| fail(name, &error))
    }

    fn runtime(name: &str) -> Result<tokio::runtime::Runtime, Done> {
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .map_err(|error| {
                say(name, &format!("the runtime did not start: {error}"));
                exit::INTERNAL
            })
    }

    fn whose(whose: McpWhose) -> &'static str {
        match whose {
            McpWhose::User => "yours",
            McpWhose::ProjectConfig => "the project's .cineris/config.toml",
            McpWhose::ProjectMcpJson => "the project's .mcp.json",
        }
    }

    fn listing_text(listed: &[McpListed], project: &str) -> String {
        if listed.is_empty() {
            return format!(
                "No MCP server is configured for {project}: `cineris mcp add` adds one of yours.\n"
            );
        }
        let mut text = format!("MCP servers for {project}:\n");
        for one in listed {
            text.push_str(&format!(
                "  `{}`  {}, {}\n",
                in_code(&one.name),
                one.standing,
                whose(one.whose)
            ));
        }
        let waiting: Vec<&McpListed> = listed
            .iter()
            .filter(|one| !one.approved && one.hash.is_some())
            .collect();
        if !waiting.is_empty() {
            text.push_str(
                "\n`cineris mcp approve NAME` shows one and its tools, to approve it; a \
                 project's needs the project trusted first (`cineris permissions trust`).\n",
            );
        }
        text
    }

    fn entry_text(one: &McpListed) -> String {
        let hash = one
            .hash
            .map(|hash| format!("\nIts entry's hash: {hash}"))
            .unwrap_or_default();
        format!("{}\nIt stands: {}.{hash}\n", one.shown, one.standing)
    }

    fn tools_text(probed: &McpProbed) -> String {
        let mut text = format!(
            "`{}` started, and listed {} tool{}:\n",
            in_code(&probed.name),
            probed.tools.len(),
            if probed.tools.len() == 1 { "" } else { "s" }
        );
        for tool in &probed.tools {
            text.push_str(&format!(
                "\n{}{}\n{}\n",
                in_code(&tool.name),
                if tool.approved { " (approved)" } else { "" },
                tool.shown
            ));
        }
        for left in &probed.left_out {
            text.push_str(&format!("\nLeft out: {left}\n"));
        }
        let stderr = probed.stderr.trim();
        if !stderr.is_empty() {
            text.push_str(&format!(
                "\nThe end of what it wrote to its standard error:\n{stderr}\n"
            ));
        }
        text.push_str(&format!("\nIts tools' hash: {}\n", probed.hash));
        text
    }

    fn the_one<'a>(
        name: &str,
        listed: &'a [McpListed],
        wanted: &str,
    ) -> Result<&'a McpListed, Done> {
        listed.iter().find(|one| one.name == wanted).ok_or_else(|| {
            say(
                name,
                &format!(
                    "no MCP server is named `{}`: `{name} mcp list` lists them",
                    in_code(wanted)
                ),
            );
            exit::USAGE
        })
    }

    /// Asks `question` of what has the hash `shown`, the `--hash` given
    /// being `given`; says what was not done on anything but a yes.
    fn yes(
        name: &str,
        question: &str,
        given: Option<&str>,
        shown: &str,
        what: &str,
    ) -> Result<(), Done> {
        let (answer, at_terminal) = asked(question, given, Some(shown));
        if answer == Answer::Yes {
            return Ok(());
        }
        say(
            name,
            &not_done(answer, at_terminal, given, Some(shown), what),
        );
        Err(exit::USAGE)
    }

    /// `approve`'s two questions, the hashes given taken in order.
    fn approve(
        name: &str,
        core: &Core,
        project: &Project,
        wanted: &str,
        hashes: &[String],
    ) -> Result<Done, Done> {
        let listed = core
            .mcp_servers(project)
            .map_err(|error| fail(name, &error))?;
        let one = the_one(name, &listed, wanted)?;
        out(&entry_text(one));
        let Some(entry) = one.hash else {
            say(
                name,
                &format!("`{}` cannot be approved as it is", in_code(wanted)),
            );
            return Err(exit::USAGE);
        };
        let mut given = hashes.iter().map(String::as_str);
        // A server approved as it is already is not asked about again.
        if !one.approved {
            yes(
                name,
                &format!("Start `{}` to list its tools?", in_code(wanted)),
                given.next(),
                &entry.to_string(),
                &format!(
                    "`{}` was not started, and nothing was pinned",
                    in_code(wanted)
                ),
            )?;
        }
        let probed = runtime(name)?
            .block_on(core.mcp_probe(project, wanted, &entry))
            .map_err(|error| fail(name, &error))?;
        out(&tools_text(&probed));
        if probed.approved {
            out(&format!(
                "`{}` and every tool it listed are approved as they are: nothing to do.\n",
                in_code(wanted)
            ));
            return Ok(exit::COMPLETED);
        }
        yes(
            name,
            &format!(
                "Approve `{}` and every tool shown{}?",
                in_code(wanted),
                if probed.whose.is_project() {
                    ", with this project's trust"
                } else {
                    ""
                }
            ),
            given.next(),
            &probed.hash.to_string(),
            &format!(
                "`{}` was not approved, and nothing was pinned",
                in_code(wanted)
            ),
        )?;
        let written = core
            .approve_mcp(project, &probed)
            .map_err(|error| fail(name, &error))?;
        out(&format!("{}\n", written.join("\n")));
        Ok(exit::COMPLETED)
    }

    fn removal_text(removal: &McpRemoval) -> String {
        let mut text = format!("Removing `{}` would:\n", in_code(&removal.name));
        for line in &removal.summary {
            text.push_str(&format!("  {line}\n"));
        }
        text.push_str(&format!("Its hash: {}\n", removal.hash));
        text
    }

    fn import_text(import: &McpImport) -> String {
        let mut text = String::new();
        for one in &import.found {
            let why = match (one.server.refused, one.present, &one.offered) {
                (Some(refusal), _, _) => format!(
                    ": not imported, it {}",
                    crate::setup::refusal_words(refusal)
                ),
                (None, true, _) => {
                    ": not imported, your configuration has a server of its name".to_owned()
                }
                (None, false, Some(kept)) => {
                    format!(": not imported, the server of its name from `{kept}` is")
                }
                (None, false, None) => String::new(),
            };
            let mut given: Vec<String> = one
                .server
                .env
                .iter()
                .map(|variable| format!("the variable `{}`", in_code(variable)))
                .collect();
            given.extend(one.server.headers.iter().map(|header| {
                format!(
                    "the header `{}` from your variable `{}`",
                    in_code(&header.name),
                    in_code(&header.variable)
                )
            }));
            let given = if given.is_empty() {
                String::new()
            } else {
                format!("; given {}", given.join(", "))
            };
            let folder = one
                .folder
                .as_ref()
                .map(|folder| format!(", its entry for `{folder}`"))
                .unwrap_or_default();
            text.push_str(&format!(
                "  `{}` from `{}`{folder}: {}{given}{why}\n",
                in_code(&one.server.name),
                one.from,
                one.server.shown()
            ));
        }
        for unread in &import.unread {
            text.push_str(&format!("  {unread}\n"));
        }
        for (from, count) in &import.elsewhere {
            text.push_str(&format!(
                "  `{from}` has {count} server{} of other folders: {}, as they were added for \
                 those folders alone\n",
                if *count == 1 { "" } else { "s" },
                if *count == 1 {
                    "it is not offered here"
                } else {
                    "they are not offered here"
                }
            ));
        }
        if text.is_empty() {
            return "No other client's MCP servers were found in your own files.\n".to_owned();
        }
        format!(
            "MCP servers in other clients' files of yours:\n{text}Their hash: {}\n",
            import.hash
        )
    }

    pub(super) fn run(command: McpCommand, name: &'static str) -> Result<Done, Done> {
        let core = core(name)?;
        let project = project(name, &core)?;
        let fail = |error: OpError| fail(name, &error);
        match command {
            McpCommand::List => {
                let listed = core.mcp_servers(&project).map_err(fail)?;
                out(&listing_text(&listed, &project.shown));
                Ok(exit::COMPLETED)
            }
            McpCommand::Inspect { name: wanted } => {
                let listed = core.mcp_servers(&project).map_err(fail)?;
                let one = the_one(name, &listed, &wanted)?;
                out(&entry_text(one));
                // Only an approved server is started to be looked at.
                let Some(entry) = one.hash.filter(|_| one.approved) else {
                    out(&format!(
                        "It is not started until it is approved: `{name} mcp approve {}`.\n",
                        wanted
                    ));
                    return Ok(exit::COMPLETED);
                };
                let probed = runtime(name)?
                    .block_on(core.mcp_inspect(&project, &wanted, &entry))
                    .map_err(fail)?;
                out(&tools_text(&probed));
                Ok(exit::COMPLETED)
            }
            McpCommand::Approve {
                name: wanted,
                hashes,
            } => approve(name, &core, &project, &wanted, &hashes),
            McpCommand::Remove { name: wanted, hash } => {
                let removal = core.mcp_removal(&project, &wanted).map_err(fail)?;
                out(&removal_text(&removal));
                yes(
                    name,
                    &format!("Remove `{}`?", in_code(&wanted)),
                    hash.as_deref(),
                    &removal.hash.to_string(),
                    &format!(
                        "`{}` was not removed, and nothing was changed",
                        in_code(&wanted)
                    ),
                )?;
                core.remove_mcp(&project, &removal).map_err(fail)?;
                out(&format!("`{}` was removed.\n", in_code(&wanted)));
                Ok(exit::COMPLETED)
            }
            McpCommand::Add {
                name: wanted,
                command,
                url,
                headers,
                env,
                network,
                hashes,
            } => {
                let entry = McpEntry {
                    command,
                    url,
                    headers,
                    env,
                    network,
                };
                let file = core.add_mcp(&project, &wanted, &entry).map_err(fail)?;
                out(&format!(
                    "`{}` was added to `{file}`, not approved: a session does not start it until \
                     it is.\n",
                    in_code(&wanted)
                ));
                let approved = approve(name, &core, &project, &wanted, &hashes);
                if approved.is_err() {
                    say(
                        name,
                        &format!(
                            "`{}` stays in your configuration, not approved: it grants nothing, \
                             and no session starts it. `{name} mcp approve {}` shows it again, \
                             to approve it",
                            in_code(&wanted),
                            wanted
                        ),
                    );
                }
                approved
            }
            McpCommand::Import { names, hash } => {
                let import = core.mcp_import(&project, &names).map_err(fail)?;
                out(&import_text(&import));
                if import.added().next().is_none() {
                    return Ok(exit::COMPLETED);
                }
                yes(
                    name,
                    "Add these to your configuration, none approved?",
                    hash.as_deref(),
                    &import.hash.to_string(),
                    "nothing was imported",
                )?;
                let written = core.import_mcp(&import).map_err(fail)?;
                out(&format!(
                    "Added, not approved: {}. `{name} mcp approve NAME` approves each.\n",
                    written
                        .iter()
                        .map(|one| format!("`{}`", in_code(one)))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
                Ok(exit::COMPLETED)
            }
        }
    }
}
