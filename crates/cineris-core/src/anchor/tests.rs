use std::path::PathBuf;

use cineris_config::{Env, Platform};

use super::{FALLBACK, TEST_ANCHORS, moved};

/// The test variable's name, which a shipped binary may not hold: only a
/// build with `test-hooks` reads it.
#[test]
fn the_test_variables_name_is_the_one_a_shipped_binary_may_not_hold() {
    assert_eq!(TEST_ANCHORS, "CINERIS_TEST_ANCHORS");
}

/// Only a build with `test-hooks` moves the anchors' folder, and only to
/// the folder the variable names, keeping the file's name; the shipped
/// build takes the managed folder's file whatever the variable says.
///
/// Every build of the tests has `test-hooks` (the crate's own too, since
/// step 29's second pull request made it a dev-dependency of itself), so
/// the shipped build's branch below runs in none of them. What holds it is
/// the size job: `cargo xtask size --check` fails a shipped binary that
/// holds the variable's name (`xtask/src/shipped.rs`, `TEST_HOOK_MARKS`),
/// which a `moved` that read it outside `test-hooks` would put there.
#[test]
fn the_anchors_folder_moves_only_in_a_build_for_tests() {
    let place = PathBuf::from("/etc/cineris/anchors/1000.pub");
    let folder = std::env::temp_dir().join("cineris-anchors-of-a-test");
    let env = Env::empty(Platform::CURRENT).with(TEST_ANCHORS, folder.to_str().unwrap());
    let got = moved(&env, place.clone());
    if cfg!(feature = "test-hooks") {
        assert_eq!(got, folder.join("1000.pub"));
    } else {
        assert_eq!(got, place, "the shipped build moved the anchors' folder");
    }
    // An empty variable is no variable.
    let empty = Env::empty(Platform::CURRENT).with(TEST_ANCHORS, "");
    assert_eq!(moved(&empty, place.clone()), place);
    assert_eq!(moved(&Env::empty(Platform::CURRENT), place.clone()), place);
}

// ------------------------------------------------- a core opened by an anchor

use std::sync::Arc;

use cineris_config::{Dirs, StateDir};
use cineris_policy::UserConfigStore;
use cineris_policy::signed::{Cost, KEY_FILE, KeyFile, Salt, Verifier};
use cineris_policy::test_support::{PASSWORD, Person};

use crate::{Core, CoreOptions, KeyRefusal};

/// A home of the test's own, and its state directory.
struct Home {
    _scratch: cineris_testkit::Scratch,
    env: Env,
    dirs: Dirs,
}

impl Home {
    fn new(test: &str) -> Self {
        let scratch = cineris_testkit::Scratch::outside("cineris-core-anchor", test);
        let env = Env::empty(Platform::CURRENT).with(
            if cfg!(windows) { "USERPROFILE" } else { "HOME" },
            scratch.join("home").to_str().unwrap(),
        );
        let mut dirs = Dirs::from_env(&env);
        dirs.config = Some(scratch.join("config"));
        dirs.state = Some(scratch.join("state"));
        dirs.managed_config = Some(scratch.join("managed.toml"));
        Self {
            _scratch: scratch,
            env,
            dirs,
        }
    }

    #[allow(
        clippy::disallowed_methods,
        reason = "a test's set-up, on its own thread"
    )]
    fn state(&self) -> StateDir {
        let state = StateDir::from_dirs(&self.dirs).unwrap();
        std::fs::create_dir_all(state.root()).unwrap();
        state
    }

    /// `person`'s key file, as set-up writes it.
    fn key_of(&self, person: &Person) {
        person.put_key_file(&self.state().root().join(KEY_FILE));
    }

    /// The approval of the user's own file, signed by `person`.
    fn user_config_signed_by(&self, person: &Person) {
        let store = UserConfigStore::new(self.state().user_config_file(), clock());
        let proposal = store
            .propose("[tui]\ntheme = \"dark\"\n", &person.verifier())
            .unwrap()
            .unwrap();
        store
            .commit(
                &proposal,
                &person.key().sign(proposal.statement()),
                &person.verifier(),
            )
            .unwrap();
    }

    /// A core on the home, started where an anchor of `anchor`'s key holds.
    fn core(&self, anchor: Option<Verifier>) -> Core {
        let mut options = CoreOptions::new(
            self.env.clone(),
            Arc::new(cineris_testkit::timer::FakeTimer::manual(
                &cineris_base::FakeClock::starting_at(cineris_policy::test_support::START).unwrap(),
            )),
        );
        options.dirs = Some(self.dirs.clone());
        options.clock = clock();
        options.anchor_opening = anchor;
        Core::start(options).unwrap()
    }
}

fn clock() -> cineris_base::SharedClock {
    Arc::new(cineris_base::FakeClock::starting_at(cineris_policy::test_support::START).unwrap())
}

/// Where the anchor holds and every store checks with its key, the core's
/// approvals are open from its start, with no password, and the stores are
/// checked with the anchor's key; a yes with the anchor's key is taken.
#[test]
fn an_anchor_opens_the_approvals_without_a_password_and_checks_the_stores() {
    let home = Home::new("opens");
    let person = Person::new();
    home.key_of(&person);
    home.user_config_signed_by(&person);
    let core = home.core(Some(person.verifier()));
    assert!(core.approvals_open(), "opened by the anchor");
    assert_eq!(core.verifier(), Some(person.verifier()));
    assert_eq!(core.anchor_fallback(), None);
    assert_eq!(core.anchor_warning(), None);
    assert!(
        UserConfigStore::new(home.state().user_config_file(), clock())
            .verified(core.verifier().as_ref())
            .is_ok(),
        "the person's own file's pin checks"
    );
    assert!(
        core.person_key(PASSWORD.as_bytes()).is_ok(),
        "a yes with the anchor's key"
    );

    // With no anchor, nothing opens.
    let core = home.core(None);
    assert!(!core.approvals_open());
    assert_eq!(core.anchor_fallback(), None);
}

/// A store signed by another key than the anchor's (here after a reset
/// the anchor was not replaced for): the approvals do not open, the
/// password is asked saying why, and the key it makes opens them alone, so
/// that every store is checked with it and none with the anchor's. A yes
/// with it is still refused.
#[test]
fn a_store_another_key_signed_falls_back_to_the_password_with_its_reason() {
    let home = Home::new("falls-back");
    let old = Person::with_password("the password of before the reset");
    let person = Person::new();
    home.key_of(&person);
    home.user_config_signed_by(&person);
    let core = home.core(Some(old.verifier()));
    assert!(
        !core.approvals_open(),
        "a store does not check with the anchor's key"
    );
    assert_eq!(core.anchor_fallback(), Some(FALLBACK));
    assert_eq!(
        FALLBACK,
        "a store does not check with the administrator's key: type your approvals' password"
    );

    let key = core.key_to_open(PASSWORD.as_bytes()).unwrap();
    core.open_approvals(&key).unwrap();
    assert_eq!(
        core.verifier(),
        Some(person.verifier()),
        "the typed key alone"
    );
    let store = UserConfigStore::new(home.state().user_config_file(), clock());
    assert!(store.verified(core.verifier().as_ref()).is_ok());
    // What the anchor's key signed does not check after the fallback.
    home.user_config_signed_by(&old);
    assert!(matches!(
        store.verified(core.verifier().as_ref()),
        Err(cineris_policy::NoPin::NotTheirs)
    ));
    assert!(matches!(
        core.person_key(PASSWORD.as_bytes()),
        Err(KeyRefusal::NotTheAnchors { .. })
    ));
}

/// Where an anchor holds, a yes whose password makes another key than the
/// anchor's is refused, saying why and what an administrator must do,
/// before the key it would open with is compared.
#[test]
fn a_yes_with_another_key_than_the_anchors_is_refused() {
    let home = Home::new("another-key");
    let old = Person::with_password("the password of before the reset");
    let person = Person::new();
    home.key_of(&person);
    let core = home.core(Some(old.verifier()));
    assert!(
        core.approvals_open(),
        "nothing signed: the anchor opens them"
    );
    let refused = core.person_key(PASSWORD.as_bytes()).unwrap_err();
    assert_eq!(
        refused,
        KeyRefusal::NotTheAnchors {
            fingerprint: old.verifier().fingerprint()
        }
    );
    let said = refused.to_string();
    for words in [
        "not the one the administrator's anchor names",
        "reset since the anchor was installed",
        "key file was changed",
        "An administrator must replace the anchor",
        "`cineris approvals reset`",
        "fresh salt",
    ] {
        assert!(said.contains(words), "{said}");
    }
    assert!(core.anchor_refuses(person.key()).is_err());
    assert!(core.anchor_refuses(old.key()).is_ok());
}

/// The model's code rewrites the user's key file to an old anchor's key:
/// the core still opens with the anchor installed now, and the old key's
/// password signs nothing. The key file takes no part in the choice.
#[test]
fn a_key_file_rewritten_to_an_old_anchors_key_changes_nothing() {
    let home = Home::new("rewritten");
    let old = Person::with_password("an old password, leaked");
    let person = Person::new();
    home.key_of(&old);
    let core = home.core(Some(person.verifier()));
    assert!(core.approvals_open());
    assert_eq!(
        core.verifier(),
        Some(person.verifier()),
        "the anchor's, not the file's"
    );
    assert!(matches!(
        core.person_key(b"an old password, leaked"),
        Err(KeyRefusal::NotTheAnchors { .. })
    ));
    // A store the old key signed does not check: it falls back.
    home.user_config_signed_by(&old);
    let core = home.core(Some(person.verifier()));
    assert!(!core.approvals_open());
    assert_eq!(core.anchor_fallback(), Some(FALLBACK));
}

/// After a yes was refused for another key, nothing reuses the key file's
/// salt or cost, which the model could have changed: a reset makes a fresh
/// salt and takes the cost it is given, the standard one in the product,
/// never the file's; and the anchor still refuses the new key.
#[test]
fn a_reset_takes_a_fresh_salt_and_its_own_cost_never_the_key_files() {
    let home = Home::new("reset");
    let anchor = Person::new();
    // A key file of the same password, its salt and cost chosen by
    // another program.
    let planted_cost = Cost::new(128, 2, 1).unwrap();
    let (planted, planted_key) = KeyFile::make(
        PASSWORD.as_bytes(),
        Salt::from_bytes([9; Salt::LEN]),
        planted_cost,
        cineris_protocol::ids::Timestamp::new(cineris_policy::test_support::START),
    )
    .unwrap();
    planted
        .write(
            &home.state().root().join(KEY_FILE),
            &cineris_base::SystemClock::new(),
        )
        .unwrap();
    let core = home.core(Some(anchor.verifier()));
    assert!(matches!(
        core.person_key(PASSWORD.as_bytes()),
        Err(KeyRefusal::NotTheAnchors { .. })
    ));
    assert_eq!(Core::reset_cost(), Cost::STANDARD);
    let (key, _) = core
        .reset_approvals_at(PASSWORD.as_bytes(), Person::cost())
        .unwrap();
    let written = KeyFile::read(&home.state().root().join(KEY_FILE))
        .unwrap()
        .unwrap();
    assert_eq!(
        written.cost(),
        Person::cost(),
        "the reset's cost, not the file's"
    );
    assert_ne!(key.verifier(), planted_key.verifier());
    // The same password at the same cost makes another key: a fresh salt.
    let (_, same_salt) = KeyFile::make(
        PASSWORD.as_bytes(),
        Salt::from_bytes([9; Salt::LEN]),
        Person::cost(),
        cineris_protocol::ids::Timestamp::new(cineris_policy::test_support::START),
    )
    .unwrap();
    assert_ne!(
        key.verifier(),
        same_salt.verifier(),
        "the file's salt was reused"
    );
    assert!(matches!(
        core.person_key(PASSWORD.as_bytes()),
        Err(KeyRefusal::NotTheAnchors { .. })
    ));
}
