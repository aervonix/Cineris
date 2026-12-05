use std::path::PathBuf;

use cineris_config::{Env, Platform};

use super::{TEST_ANCHORS, moved};

/// The test variable's name, which a shipped binary may not hold: only a
/// build with `test-hooks` reads it.
#[test]
fn the_test_variables_name_is_the_one_a_shipped_binary_may_not_hold() {
    assert_eq!(TEST_ANCHORS, "CINERIS_TEST_ANCHORS");
}

/// Only a build with `test-hooks` moves the anchors' folder, and only to
/// the folder the variable names, keeping the file's name; the shipped
/// build takes the managed folder's file whatever the variable says.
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
