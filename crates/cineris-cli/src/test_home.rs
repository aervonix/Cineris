//! A home of a unit test's own, and a core in this process that reads
//! nothing of the machine's: what the subcommands and the application's
//! approvals do is tested here, as the binary does it, with no start of
//! the binary (the signed approvals' cost of the tests).

use std::path::PathBuf;
use std::sync::Arc;

use cineris_config::{Dirs, Env, Platform};
use cineris_core::signed::{Cost, KeyFile, PersonKey, Salt};
use cineris_core::{Core, CoreOptions};

/// The person's password in every test that has one set up.
pub(crate) const PASSWORD: &str = "the person's own password";

/// The person's key, and the key file it is of: [`PASSWORD`] and one salt,
/// at a test's cost.
pub(crate) fn person_key() -> (KeyFile, PersonKey) {
    KeyFile::make(
        PASSWORD.as_bytes(),
        Salt::from_bytes([7; Salt::LEN]),
        Cost::new(64, 1, 1).unwrap(),
        cineris_protocol::ids::Timestamp::new("2026-11-25T10:00:00Z"),
    )
    .unwrap()
}

/// A home of the test's own, a workspace in it, and a core started on it.
pub(crate) struct Home {
    pub(crate) _scratch: cineris_testkit::Scratch,
    /// The test's folder, the home in it.
    pub(crate) dir: PathBuf,
    pub(crate) dirs: Dirs,
    /// `work` in the home.
    pub(crate) workspace: PathBuf,
    pub(crate) core: Core,
    env: Env,
}

impl Home {
    pub(crate) fn new(test: &str) -> Self {
        let scratch = cineris_testkit::Scratch::outside("cineris-cli-unit", test);
        let dir = scratch.path().to_path_buf();
        let home = dir.join("home");
        let workspace = home.join("work");
        std::fs::create_dir_all(&workspace).unwrap();
        let variable = match Platform::CURRENT {
            Platform::Unix => "HOME",
            Platform::Windows => "USERPROFILE",
        };
        let env = Env::empty(Platform::CURRENT).with(variable, home.to_str().unwrap());
        let mut dirs = Dirs::from_env(&env);
        dirs.managed_config = Some(dir.join("managed.toml"));
        let core = start(&env, &dirs);
        Self {
            _scratch: scratch,
            dir,
            dirs,
            workspace,
            core,
            env,
        }
    }

    /// Another core on the same home, as the next start of the binary
    /// makes one: nothing of the first one's approvals is open in it.
    pub(crate) fn another_core(&self) -> Core {
        start(&self.env, &self.dirs)
    }

    /// Another core on the same home, started where an administrator's
    /// anchor of `anchor`'s key holds (the core's test seam: no test can
    /// make a file of root's).
    pub(crate) fn core_with_anchor(&self, anchor: cineris_core::signed::Verifier) -> Core {
        start_with(&self.env, &self.dirs, Some(anchor))
    }

    /// The key file the person's set-up writes, put in place of whatever
    /// is there: the key [`PASSWORD`] makes, which this returns, opens it.
    /// The approvals are not opened.
    pub(crate) fn put_key(&self) -> PersonKey {
        let (file, key) = person_key();
        file.write(&self.key_file(), &cineris_base::SystemClock::new())
            .unwrap();
        key
    }

    /// Where the key file is.
    pub(crate) fn key_file(&self) -> PathBuf {
        let state = cineris_config::StateDir::from_dirs(&self.dirs).unwrap();
        std::fs::create_dir_all(state.root()).unwrap();
        state.root().join(cineris_core::signed::KEY_FILE)
    }
}

/// A core on `dirs`, with a fake clock and timer.
fn start(env: &Env, dirs: &Dirs) -> Core {
    start_with(env, dirs, None)
}

/// [`start`], with the administrator's anchor's key `anchor`, where one is
/// given.
fn start_with(env: &Env, dirs: &Dirs, anchor: Option<cineris_core::signed::Verifier>) -> Core {
    let clock = cineris_base::FakeClock::starting_at("2026-11-25T10:00:00Z").unwrap();
    let timer = Arc::new(cineris_testkit::timer::FakeTimer::manual(&clock));
    let mut options = CoreOptions::new(env.clone(), timer);
    options.dirs = Some(dirs.clone());
    options.clock = Arc::new(clock);
    options.anchor_opening = anchor;
    Core::start(options).unwrap()
}
