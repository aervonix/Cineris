#![allow(
    clippy::disallowed_methods,
    reason = "a test's own files, on the test's own thread"
)]

use std::sync::Arc;

use cineris_base::FakeClock;

use super::*;
use crate::signed::{Unit, statement_of};
use crate::store_lock::tests::{Scratch, is_held};
use crate::test_support::Person;

/// What `cineris-config` would pin, as opaque text here.
const CONTENT: &str = "[permissions]\nmode = \"supervised\"\n";

/// A wider content, approved later.
const WIDER: &str = "[permissions]\nmode = \"unrestricted\"\n";

fn store(scratch: &Scratch) -> UserConfigStore {
    let clock: SharedClock = Arc::new(FakeClock::starting_at("2026-12-05T10:00:00Z").unwrap());
    UserConfigStore::new(scratch.0.join("user-config.toml"), clock)
}

/// Pins `content` as the person's yes does: proposed, signed, committed.
fn approve(store: &UserConfigStore, person: &Person, content: &str) -> ApprovedConfig {
    let proposal = store
        .propose(content, &person.verifier())
        .unwrap()
        .expect("a change to propose");
    store
        .commit(
            &proposal,
            &person.sign(proposal.statement()),
            &person.verifier(),
        )
        .unwrap()
}

/// Writes the store's file as another program would.
fn put(store: &UserConfigStore, text: &str) {
    std::fs::create_dir_all(store.path().parent().unwrap()).unwrap();
    std::fs::write(store.path(), text).unwrap();
}

/// A file of `version`, `revision` and `content`, signed with `signature`.
fn file_text(version: u32, revision: u64, content: &str, signature: Option<&Signature>) -> String {
    toml::to_string(&File {
        version,
        revision,
        content: content.to_owned(),
        signature: signature.copied(),
    })
    .unwrap()
}

#[test]
fn a_signed_pin_is_read_back_with_its_key_and_again_at_every_look() {
    let scratch = Scratch::new();
    let store = store(&scratch);
    let person = Person::new();
    let first = approve(&store, &person, CONTENT);
    assert_eq!((first.revision(), first.content()), (1, CONTENT));
    let verified = store.verified(Some(&person.verifier())).unwrap();
    assert_eq!(verified, first);
    // Read with no key, to show it: what it holds, approving nothing.
    assert_eq!(
        store.unchecked().unwrap(),
        Some(UncheckedConfig {
            revision: 1,
            content: CONTENT.to_owned(),
            signed: true,
        })
    );
    assert!(matches!(store.verified(None), Err(NoPin::NoKey)));
    // The same content again asks nothing.
    assert!(
        store
            .propose(CONTENT, &person.verifier())
            .unwrap()
            .is_none()
    );
    // Approved again, wider: the next revision, read at the next look by
    // the same store, which kept nothing of the first.
    let second = approve(&store, &person, WIDER);
    assert_eq!((second.revision(), second.content()), (2, WIDER));
    assert_eq!(store.verified(Some(&person.verifier())).unwrap(), second);
    // Rewritten by another program mid-session: the next look sees it, and
    // it is no pin.
    put(
        &store,
        &file_text(
            1,
            2,
            CONTENT,
            Some(&person.sign(&user_config_statement(2, WIDER))),
        ),
    );
    assert!(matches!(
        store.verified(Some(&person.verifier())),
        Err(NoPin::NotTheirs)
    ));
    // Written owner-only, and the lock let go.
    assert!(!is_held(store.path()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(store.path())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "{mode:o}");
    }
}

#[test]
fn no_file_is_no_pin_and_the_first_yes_is_revision_one() {
    let scratch = Scratch::new();
    let store = store(&scratch);
    let person = Person::new();
    assert!(matches!(
        store.verified(Some(&person.verifier())),
        Err(NoPin::Missing)
    ));
    assert_eq!(store.unchecked().unwrap(), None);
    let proposal = store.propose(CONTENT, &person.verifier()).unwrap().unwrap();
    assert_eq!(proposal.revision(), 1);
    assert_eq!(proposal.content(), CONTENT);
    assert!(!store.path().exists(), "a proposal writes nothing");
}

#[test]
fn an_unsigned_store_is_no_pin() {
    let scratch = Scratch::new();
    let store = store(&scratch);
    let person = Person::new();
    put(&store, &file_text(1, 4, WIDER, None));
    let why = store.verified(Some(&person.verifier())).unwrap_err();
    assert!(matches!(why, NoPin::Unsigned), "{why:?}");
    assert!(why.to_string().contains("not signed"), "{why}");
    // Shown as what it holds, unsigned.
    assert!(!store.unchecked().unwrap().unwrap().signed);
    // A yes over it is past its revision, and pins only what is proposed.
    let proposal = store.propose(CONTENT, &person.verifier()).unwrap().unwrap();
    assert_eq!(proposal.revision(), 5);
}

#[test]
fn another_keys_store_is_no_pin() {
    let scratch = Scratch::new();
    let store = store(&scratch);
    let person = Person::new();
    let stranger = Person::with_password("someone else's password");
    approve(&store, &stranger, WIDER);
    let why = store.verified(Some(&person.verifier())).unwrap_err();
    assert!(matches!(why, NoPin::NotTheirs), "{why:?}");
    assert!(why.to_string().contains("not signed by your key"), "{why}");
    // The stranger's own key reads it: it is the key that decides.
    assert!(store.verified(Some(&stranger.verifier())).is_ok());
    // The person's yes over it is past its revision.
    let proposal = store.propose(WIDER, &person.verifier()).unwrap().unwrap();
    assert_eq!(proposal.revision(), 2);
}

#[test]
fn a_signature_over_another_units_statement_is_no_pin() {
    let scratch = Scratch::new();
    let store = store(&scratch);
    let person = Person::new();
    // The person's own signature, over the same fields as another unit:
    // the user's pins with the revision and the same text.
    for unit in [
        Unit::UserPins,
        Unit::Project,
        Unit::StoredApprovals,
        Unit::Knowledge,
    ] {
        let other = Statement::build(unit).number(1).text(CONTENT).finish();
        put(
            &store,
            &file_text(1, 1, CONTENT, Some(&person.sign(&other))),
        );
        assert!(
            matches!(
                store.verified(Some(&person.verifier())),
                Err(NoPin::NotTheirs)
            ),
            "{unit:?}"
        );
    }
    // And this unit's, over another revision or content, is no pin either.
    for (revision, content) in [(2, CONTENT), (1, WIDER)] {
        let signed = person.sign(&user_config_statement(revision, content));
        put(&store, &file_text(1, 1, CONTENT, Some(&signed)));
        assert!(matches!(
            store.verified(Some(&person.verifier())),
            Err(NoPin::NotTheirs)
        ));
    }
}

/// The stated residual: an older signed store put back verifies, and
/// brings back what was approved then. Nothing here tries to prevent it
/// (`docs/security.md`, section 3).
#[test]
fn an_older_signed_store_put_back_verifies_the_stated_rollback() {
    let scratch = Scratch::new();
    let store = store(&scratch);
    let person = Person::new();
    approve(&store, &person, WIDER);
    let older = std::fs::read(store.path()).unwrap();
    approve(&store, &person, CONTENT);
    assert_eq!(
        store.verified(Some(&person.verifier())).unwrap().content(),
        CONTENT
    );
    std::fs::write(store.path(), older).unwrap();
    let back = store.verified(Some(&person.verifier())).unwrap();
    assert_eq!((back.revision(), back.content()), (1, WIDER));
}

#[test]
fn an_unreadable_or_truncated_store_is_no_pin_and_says_why() {
    let scratch = Scratch::new();
    let store = store(&scratch);
    let person = Person::new();
    approve(&store, &person, CONTENT);
    let whole = std::fs::read_to_string(store.path()).unwrap();
    let cut = &whole[..whole.find("signature").unwrap() + 15];
    for text in [cut, "not toml at all [", "version = 1\nrevision = 1\n", ""] {
        put(&store, text);
        let why = store.verified(Some(&person.verifier())).unwrap_err();
        assert!(
            matches!(why, NoPin::NotRead(UserConfigError::NotUnderstood { .. })),
            "{text:?}: {why:?}"
        );
        assert!(why.to_string().contains("not understood"), "{why}");
        // The keyless read fails the same way, and the file is left as it
        // is: a proposal is worked out over it, at a fresh revision, and
        // nothing is written until the yes.
        assert!(store.unchecked().is_err());
        let proposal = store
            .propose(CONTENT, &person.verifier())
            .unwrap()
            .expect("a yes over a file not understood");
        assert_eq!(proposal.revision(), 1);
        assert_eq!(std::fs::read_to_string(store.path()).unwrap(), text);
    }
    // A key this build does not know refuses the whole file.
    put(&store, &format!("{whole}held = []\n"));
    assert!(matches!(
        store.verified(Some(&person.verifier())),
        Err(NoPin::NotRead(UserConfigError::NotUnderstood { .. }))
    ));
    // A folder at its name is not read, and no yes is worked out over it.
    std::fs::remove_file(store.path()).unwrap();
    std::fs::create_dir(store.path()).unwrap();
    assert!(matches!(
        store.verified(Some(&person.verifier())),
        Err(NoPin::NotRead(UserConfigError::Read { .. }))
    ));
    assert!(matches!(
        store.propose(CONTENT, &person.verifier()),
        Err(UserConfigError::Read { .. })
    ));
}

/// A store that is not the person's never stops an approval: one this
/// build does not understand, and one unsigned at the last revision a file
/// may hold, are each overwritten by the person's yes at a fresh revision.
/// The person's own pin at the last revision is full.
#[test]
fn a_store_that_is_not_the_persons_is_overwritten_by_a_yes() {
    let scratch = Scratch::new();
    let store = store(&scratch);
    let person = Person::new();
    let other = Person::with_password("another program's own password");
    let last = MAX_REVISION;
    for text in [
        "version = 2\n".to_owned(),
        "\u{0} not text \u{7f}".to_owned(),
        file_text(1, last, "{}", None),
        file_text(
            1,
            last,
            CONTENT,
            Some(&other.sign(&user_config_statement(last, CONTENT))),
        ),
    ] {
        put(&store, &text);
        let approved = approve(&store, &person, CONTENT);
        assert_eq!(
            (approved.revision(), approved.content()),
            (1, CONTENT),
            "{text:?}"
        );
        assert_eq!(store.verified(Some(&person.verifier())).unwrap(), approved);
    }
    // Unsigned, below the last: past its revision, as before.
    put(&store, &file_text(1, 7, "{}", None));
    assert_eq!(approve(&store, &person, CONTENT).revision(), 8);
    // The person's own, at the last: full, and nothing is written.
    put(
        &store,
        &file_text(
            1,
            last,
            CONTENT,
            Some(&person.sign(&user_config_statement(last, CONTENT))),
        ),
    );
    assert!(matches!(
        store.propose(WIDER, &person.verifier()),
        Err(UserConfigError::Full { .. })
    ));
}

#[test]
fn a_newer_version_is_no_pin() {
    let scratch = Scratch::new();
    let store = store(&scratch);
    let person = Person::new();
    let signed = person.sign(&user_config_statement(1, CONTENT));
    for version in [0, 2] {
        put(&store, &file_text(version, 1, CONTENT, Some(&signed)));
        let why = store.verified(Some(&person.verifier())).unwrap_err();
        assert!(why.to_string().contains("its version is"), "{why}");
    }
    // Version 1, the same otherwise, is the pin.
    put(&store, &file_text(1, 1, CONTENT, Some(&signed)));
    assert!(store.verified(Some(&person.verifier())).is_ok());
}

#[test]
fn a_commit_after_the_store_changed_or_with_another_signature_writes_nothing() {
    let scratch = Scratch::new();
    let store = store(&scratch);
    let person = Person::new();
    approve(&store, &person, CONTENT);
    let proposal = store.propose(WIDER, &person.verifier()).unwrap().unwrap();
    let signature = person.sign(proposal.statement());
    // Another change lands between the question and the answer.
    let between = file_text(1, 7, CONTENT, None);
    put(&store, &between);
    let moved = store.commit(&proposal, &signature, &person.verifier());
    assert!(
        matches!(moved, Err(UserConfigError::Moved { .. })),
        "{moved:?}"
    );
    assert_eq!(std::fs::read_to_string(store.path()).unwrap(), between);
    assert!(!is_held(store.path()));
    // Deleted in between is a change too.
    let proposal = store.propose(WIDER, &person.verifier()).unwrap().unwrap();
    std::fs::remove_file(store.path()).unwrap();
    assert!(matches!(
        store.commit(
            &proposal,
            &person.sign(proposal.statement()),
            &person.verifier()
        ),
        Err(UserConfigError::Moved { .. })
    ));
    assert!(!store.path().exists());
    // A signature by another key, or over another statement, writes nothing.
    let proposal = store.propose(WIDER, &person.verifier()).unwrap().unwrap();
    let stranger = Person::with_password("someone else's password");
    for signature in [
        stranger.sign(proposal.statement()),
        person.sign(&user_config_statement(proposal.revision(), CONTENT)),
        person.sign(&Statement::build(Unit::UserPins).finish()),
    ] {
        assert!(matches!(
            store.commit(&proposal, &signature, &person.verifier()),
            Err(UserConfigError::NotSigned { .. })
        ));
    }
    assert!(!store.path().exists(), "nothing was written");
}

#[test]
fn a_front_end_signs_exactly_the_stores_statement() {
    let scratch = Scratch::new();
    let store = store(&scratch);
    let person = Person::new();
    approve(&store, &person, CONTENT);
    let proposal = store.propose(WIDER, &person.verifier()).unwrap().unwrap();
    let view = proposal.view();
    assert_eq!(
        view,
        ApprovalProposal::UserConfig {
            revision: 2,
            content: WIDER.to_owned(),
        }
    );
    // What a front end makes from the protocol's proposal is the store's
    // statement, byte for byte, and its signature commits.
    let theirs = statement_of(&view).unwrap();
    assert_eq!(theirs, *proposal.statement());
    let committed = store
        .commit(&proposal, &person.sign(&theirs), &person.verifier())
        .unwrap();
    assert_eq!(committed.content(), WIDER);
    // Through the protocol's JSON and back, the same.
    let carried: ApprovalProposal =
        serde_json::from_str(&serde_json::to_string(&view).unwrap()).unwrap();
    assert_eq!(statement_of(&carried).unwrap(), theirs);
}

/// The statement's bytes are fixed: a change of them makes every signed
/// pin stop counting, so it is a new unit's label, never a quiet change.
#[test]
fn the_statement_is_golden() {
    let content = "[permissions]\nmode = \"auto\"\n";
    let statement = user_config_statement(3, content);
    // The domain, then each field with its length (eight bytes, little
    // endian) before it: the unit's label, the revision, the content.
    let field = |bytes: &[u8]| {
        let mut out = (bytes.len() as u64).to_le_bytes().to_vec();
        out.extend_from_slice(bytes);
        out
    };
    let mut expected = b"cineris approval v1\0".to_vec();
    expected.extend(field(b"user config"));
    expected.extend(field(&3u64.to_le_bytes()));
    expected.extend(field(content.as_bytes()));
    assert_eq!(statement.bytes(), &expected[..]);
    assert_eq!(
        cineris_base::ContentHash::of(statement.bytes()).to_hex(),
        "36230a8314684abe165d19529949d65b4d6261ddd3cca65bea04c6009bc92aff"
    );
    // Each part is signed.
    assert_ne!(
        statement,
        user_config_statement(4, "[permissions]\nmode = \"auto\"\n")
    );
    assert_ne!(
        statement,
        user_config_statement(3, "[permissions]\nmode = \"ask\"\n")
    );
    // A content that would read as more fields is not other fields: the
    // text is one field, with its length.
    assert_ne!(
        user_config_statement(1, "ab"),
        user_config_statement(1, "a")
    );
}

#[test]
fn a_store_round_trips_any_text() {
    let scratch = Scratch::new();
    let store = store(&scratch);
    let person = Person::new();
    let odd = "line\r\n\t\"quoted\" '''\u{7f}\u{1b}[31m ünïcode \\ \0 end";
    approve(&store, &person, odd);
    assert_eq!(
        store.verified(Some(&person.verifier())).unwrap().content(),
        odd
    );
}

/// A reset takes the pin's signature off and keeps its content, to show
/// what was approved: the store is then no pin. With no file, or one with
/// no signature, it writes nothing and says so.
#[test]
fn a_reset_strips_the_signature_and_keeps_the_content() {
    let scratch = Scratch::new();
    let store = store(&scratch);
    let person = Person::new();
    assert!(
        !store.strip_signature().unwrap(),
        "no file: nothing taken off"
    );
    approve(&store, &person, CONTENT);
    assert!(store.strip_signature().unwrap());
    assert!(
        matches!(
            store.verified(Some(&person.verifier())),
            Err(NoPin::Unsigned)
        ),
        "{:?}",
        store.verified(Some(&person.verifier()))
    );
    let unchecked = store.unchecked().unwrap().expect("the file is kept");
    assert_eq!(unchecked.content, CONTENT);
    assert!(!unchecked.signed);
    assert!(
        !store.strip_signature().unwrap(),
        "nothing left to take off"
    );
}
