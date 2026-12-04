//! A test extension's folder, the user's folder it goes in, and the
//! project's key: what the extensions' tests and the MCP servers' tests
//! both use, kept out of `extensions_found` so that the core's tests
//! build without the script engine (`--no-default-features`, the
//! nightly's `no-engine` job).

use std::path::{Path, PathBuf};

use cineris_base::{PathOptions, PathResolver};
use cineris_protocol::ProjectKey;

use crate::World;

/// The name of every extension here.
pub(crate) const NAME: &str = "probe";

/// Writes the extension `probe` in `folder`, with these capabilities and a
/// tool `echo` described as `said`, which gives its arguments back.
pub(crate) fn write_extension(folder: &Path, capabilities: &str, said: &str) {
    write_described(folder, "A test extension", capabilities, said);
}

/// [`write_extension`], with the manifest's description as TOML text.
pub(crate) fn write_described(folder: &Path, description: &str, capabilities: &str, said: &str) {
    std::fs::create_dir_all(folder).unwrap();
    std::fs::write(
        folder.join("extension.toml"),
        format!(
            "api = 1\nname = \"{NAME}\"\nversion = \"1\"\ndescription = \"{description}\"\nmain = \
             \"main.js\"\n[capabilities]\n{capabilities}\n"
        ),
    )
    .unwrap();
    std::fs::write(
        folder.join("main.js"),
        format!(
            "cineris.tool({{ name: 'echo', description: '{said}', input: {{ type: 'object' }}, \
             run: (args) => ({{ got: args }}) }});"
        ),
    )
    .unwrap();
}

/// The user's `probe`: in the folder of extensions of the world's
/// configuration directory.
pub(crate) fn users(world: &World) -> PathBuf {
    world.dirs().config.unwrap().join("extensions").join(NAME)
}

/// The project's key, as a session in the world's workspace has it.
pub(crate) fn project_key(world: &World) -> ProjectKey {
    PathResolver::new(&world.workspace, PathOptions::new())
        .unwrap()
        .root()
        .project_key()
}
