//! Approvals signed with a key only the person's password makes (the
//! signed approvals step; `docs/architecture/06-permissions-and-sandbox.md`,
//! "Signed approvals", and `docs/security.md`, section 3).
//!
//! Where nothing confines the model's commands, a program with the user's
//! rights can write every store that approves for the person. From this
//! step an approval counts only with a signature that checks against the
//! person's key, and that key is made, each time it is needed, from the
//! password the person types: Argon2id of the password and a salt, then
//! HKDF-SHA-256, gives an Ed25519 seed ([`PersonKey::derive`]). Nothing a
//! session trusts is stored: it checks with the key the typed password
//! makes ([`Verifier`]), so a key file replaced by another program opens
//! nothing.
//!
//! # What is signed
//!
//! A [`Statement`]: the bytes of one unit of a store as it is to be written
//! (a project's trust, the user's pins), with a domain label, the unit's
//! kind, and each field with its length before it, so that no two
//! statements of different content, or of different kinds, have the same
//! bytes. Each store builds its own statements from what it writes
//! ([`Statement::build`]), and checks a [`Signature`] against them with the
//! session's [`Verifier`].
//!
//! # What is not here
//!
//! - **Asking the person.** The front end asks for the password and makes
//!   the [`PersonKey`]; nothing here reads a terminal.
//! - **Keeping a key.** A [`PersonKey`] is made at a yes, signs, and is
//!   dropped. A session keeps only its [`Verifier`], which signs nothing.
//! - **The stores.** Each store says what of it is signed and how
//!   ([`crate::trust`], [`crate::approvals`]).

use std::fmt;

use serde::{Deserialize, Serialize};

pub mod anchor;
mod key;

pub use anchor::{Anchor, AnchorError};
pub use key::{
    Cost, KEY_FILE, KeyError, KeyFile, MIN_PASSWORD_CHARS, PersonKey, Salt, fresh_salt,
    password_chars,
};

/// The label every statement starts with: what these bytes are, and which
/// version of the form they are in.
const DOMAIN: &[u8] = b"cineris approval v1\0";

/// What a statement is of: which unit of which store. The kind is part of
/// the signed bytes, so a signature over one kind is never taken for
/// another.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Unit {
    /// The user's own pins (`pins.toml`), all of them.
    UserPins,
    /// One project's trust and everything pinned with it (`trust.toml`).
    Project,
    /// One project's stored approvals (`approvals/<key>.toml`).
    StoredApprovals,
    /// One project's accepted entries of what was learned
    /// (`projects/<key>/knowledge.toml`).
    Knowledge,
    /// What an approved extension registered, beside its pin.
    Registration,
    /// The user's own configuration file, pinned whole
    /// (`user-config.toml`; [`crate::user_config`]).
    UserConfig,
}

impl Unit {
    /// The unit's label in the signed bytes. Never changed once released:
    /// a change makes every signature of the unit fail. It changes with the
    /// unit's form, so that a statement of one form is never read as
    /// another: the user's pins and a project's entry sign their held list
    /// since the second review of the signed approvals, before any release.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::UserPins => "user pins, held signed",
            Self::Project => "project, held signed",
            Self::StoredApprovals => "stored approvals",
            Self::Knowledge => "knowledge",
            Self::Registration => "registration",
            Self::UserConfig => "user config",
        }
    }
}

/// The bytes a signature is made over: see the [module
/// documentation](self). Made only by [`Statement::build`], so that every
/// statement has the domain label and its unit first.
#[derive(Clone, PartialEq, Eq)]
pub struct Statement {
    bytes: Vec<u8>,
}

impl Statement {
    /// A statement of `unit`, to which fields are added in a fixed order.
    #[must_use]
    pub fn build(unit: Unit) -> StatementBuilder {
        let mut fields = Fields::default();
        fields.bytes.extend_from_slice(DOMAIN);
        fields.text(unit.label());
        StatementBuilder { fields }
    }

    /// The bytes signed.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

impl fmt::Debug for Statement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Statement({} bytes, {})",
            self.bytes.len(),
            cineris_base::ContentHash::of(&self.bytes)
        )
    }
}

/// Fields written with their lengths: what [`StatementBuilder`] and an
/// entry of it share.
#[derive(Debug, Default)]
pub struct Fields {
    bytes: Vec<u8>,
}

impl Fields {
    /// A field of bytes.
    pub fn bytes(&mut self, value: &[u8]) -> &mut Self {
        self.bytes
            .extend_from_slice(&(value.len() as u64).to_le_bytes());
        self.bytes.extend_from_slice(value);
        self
    }

    /// A field of text.
    pub fn text(&mut self, value: &str) -> &mut Self {
        self.bytes(value.as_bytes())
    }

    /// A field that is a number.
    pub fn number(&mut self, value: u64) -> &mut Self {
        self.bytes(&value.to_le_bytes())
    }

    /// A field that is a yes or a no.
    pub fn flag(&mut self, value: bool) -> &mut Self {
        self.bytes(&[u8::from(value)])
    }
}

/// A [`Statement`] being built: [`Statement::build`].
#[derive(Debug)]
pub struct StatementBuilder {
    fields: Fields,
}

impl StatementBuilder {
    /// Adds a field of bytes.
    #[must_use]
    pub fn bytes(mut self, value: &[u8]) -> Self {
        self.fields.bytes(value);
        self
    }

    /// Adds a field of text.
    #[must_use]
    pub fn text(mut self, value: &str) -> Self {
        self.fields.text(value);
        self
    }

    /// Adds a field that is a number.
    #[must_use]
    pub fn number(mut self, value: u64) -> Self {
        self.fields.number(value);
        self
    }

    /// Adds a field that is a yes or a no.
    #[must_use]
    pub fn flag(mut self, value: bool) -> Self {
        self.fields.flag(value);
        self
    }

    /// Adds a set of entries: how many there are, then each entry's fields,
    /// as one field each. The caller gives them in the set's own order
    /// (sorted), so that one set is always the same bytes.
    #[must_use]
    pub fn entries<T>(mut self, entries: &[T], write: impl Fn(&T, &mut Fields)) -> Self {
        self.fields.number(entries.len() as u64);
        for entry in entries {
            let mut fields = Fields::default();
            write(entry, &mut fields);
            self.fields.bytes(&fields.bytes);
        }
        self
    }

    /// The statement.
    #[must_use]
    pub fn finish(self) -> Statement {
        Statement {
            bytes: self.fields.bytes,
        }
    }
}

/// An Ed25519 signature over a [`Statement`]: 64 bytes, written as 128
/// lowercase hexadecimal digits.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Signature([u8; Self::LEN]);

impl Signature {
    /// Its length in bytes.
    pub const LEN: usize = 64;

    /// A signature of these bytes.
    #[must_use]
    pub fn from_bytes(bytes: [u8; Self::LEN]) -> Self {
        Self(bytes)
    }

    /// Its bytes.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8; Self::LEN] {
        &self.0
    }

    /// Reads the form [`Display`](fmt::Display) writes. `None` for
    /// anything else, upper case included.
    #[must_use]
    pub fn from_hex(text: &str) -> Option<Self> {
        from_hex(text).map(Self)
    }
}

impl fmt::Display for Signature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&to_hex(&self.0))
    }
}

impl fmt::Debug for Signature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Signature({}…)", to_hex(&self.0[..4]))
    }
}

impl Serialize for Signature {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for Signature {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Self::from_hex(&text).ok_or_else(|| {
            serde::de::Error::custom("a signature is 128 lowercase hexadecimal digits")
        })
    }
}

/// The person's public key: what a session checks signatures with. It
/// signs nothing.
///
/// **It can be made only from a [`PersonKey`]** ([`PersonKey::verifier`]),
/// which only a typed password makes: there is no way to read one from a
/// file, from bytes or from text, so that no call can take what a session
/// checks with from something another program wrote (the review of the
/// design, finding 10). The key file's record of the key is kept apart, and
/// can only say whether a typed password is the chosen one
/// ([`KeyFile::opens`]). **The one exception** (the fourth pull request,
/// pending the owner): [`Verifier::from_anchor`], from an [`Anchor`],
/// which only the check that its file is an administrator's makes.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Verifier([u8; Self::LEN]);

impl Verifier {
    /// Its length in bytes.
    pub const LEN: usize = 32;

    /// Whether `signature` is this key's, over exactly `statement`.
    #[must_use]
    pub fn verify(&self, statement: &Statement, signature: &Signature) -> bool {
        ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, &self.0)
            .verify(&statement.bytes, &signature.0)
            .is_ok()
    }

    /// The first eight bytes, in hexadecimal: enough for a person to tell
    /// two keys apart.
    #[must_use]
    pub fn fingerprint(&self) -> String {
        to_hex(&self.0[..8])
    }
}

impl fmt::Debug for Verifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Verifier({})", self.fingerprint())
    }
}

/// One pin of a unit, as it is signed: its kind, its name, the hash of
/// what was approved, and the hash of what it registered, if known.
pub(crate) struct SignedPin<'a> {
    pub(crate) kind: &'a str,
    pub(crate) name: &'a str,
    pub(crate) hash: [u8; 32],
    pub(crate) registration: Option<[u8; 32]>,
}

/// The statement of a project's entry: its key, revision, root, whether git
/// is trusted, its pins, and its held list, each list in the order of kind
/// and name. The store and [`statement_of`] both make it here, so that they
/// cannot differ.
///
/// The held list is signed (the second review of the signed approvals,
/// agreed by the maintainers): it approves nothing, but a held entry taken
/// out of a unit that still counted would lift its gate. Signed, an entry
/// added to the list or taken out of it makes the unit stop counting, and a
/// unit that does not count holds the gates of every pin it names.
pub(crate) fn project_statement(
    key: &str,
    revision: u64,
    root: &str,
    git_trusted: bool,
    pins: &mut [SignedPin<'_>],
    held: &mut [SignedPin<'_>],
) -> Statement {
    sort(pins);
    sort(held);
    Statement::build(Unit::Project)
        .text(key)
        .number(revision)
        .text(root)
        .flag(git_trusted)
        .entries(pins, write_pin)
        .entries(held, write_pin)
        .finish()
}

/// The statement of the user's pins: the revision, the pins and the held
/// list, each in the order of kind and name (the held list signed as a
/// project's is: [`project_statement`]).
pub(crate) fn user_pins_statement(
    revision: u64,
    pins: &mut [SignedPin<'_>],
    held: &mut [SignedPin<'_>],
) -> Statement {
    sort(pins);
    sort(held);
    Statement::build(Unit::UserPins)
        .number(revision)
        .entries(pins, write_pin)
        .entries(held, write_pin)
        .finish()
}

/// One stored approval as it is signed: its id and its whole rule.
pub(crate) struct SignedApproval<'a> {
    pub(crate) id: &'a str,
    pub(crate) rule: &'a cineris_protocol::lease::Rule,
}

/// The statement of a project's stored approvals: the project's key, the
/// revision, and each approval's id and whole rule (effect, match, action),
/// in the order of id. When each was given is not signed. The key is the
/// one the session computes for its own project, never one a file names:
/// a file copied from another project's place is signed over another key,
/// and checks against nothing here. The store and [`statement_of`] both
/// make it here, so that they cannot differ.
pub(crate) fn stored_approvals_statement(
    key: &str,
    revision: u64,
    approvals: &mut [SignedApproval<'_>],
) -> Statement {
    approvals.sort_by(|a, b| a.id.cmp(b.id));
    Statement::build(Unit::StoredApprovals)
        .text(key)
        .number(revision)
        .entries(approvals, |approval, fields| {
            fields.text(approval.id);
            write_rule(approval.rule, fields);
        })
        .finish()
}

/// A rule's parts as they are signed: its effect, its match and its action.
fn write_rule(rule: &cineris_protocol::lease::Rule, fields: &mut Fields) {
    fields
        .text(rule.effect.as_str())
        .text(&rule.pattern)
        .text(rule.action.as_str());
}

/// The hash of a rule as it is signed: what a withdrawal of a stored
/// approval names beside its id, so that it takes away only that approval
/// as it was signed.
pub(crate) fn rule_hash(rule: &cineris_protocol::lease::Rule) -> cineris_base::ContentHash {
    let mut fields = Fields::default();
    write_rule(rule, &mut fields);
    cineris_base::ContentHash::of(&fields.bytes)
}

/// The statement of a project's accepted entries of what was learned (the
/// ledger of `projects/<key>/knowledge.toml`): the project's key, the
/// revision, each accepted entry of the private store by its id and content
/// hash in the order of id, and each accepted entry of the shared file by
/// its content hash in order. What an entry says beyond its hash, and when
/// it expires, is not signed (the calls of the second pull request, call
/// 4). The key is the one the session computes for its own project, never
/// one the file names. The store's reader in the core and [`statement_of`]
/// both make it here, so that they cannot differ.
pub(crate) fn knowledge_statement(
    key: &str,
    revision: u64,
    accepted: &mut [(&str, [u8; 32])],
    decisions: &mut [[u8; 32]],
) -> Statement {
    accepted.sort_by(|a, b| a.0.cmp(b.0));
    decisions.sort_unstable();
    Statement::build(Unit::Knowledge)
        .text(key)
        .number(revision)
        .entries(accepted, |(id, hash), fields| {
            fields.text(id).bytes(hash);
        })
        .entries(decisions, |hash, fields| {
            fields.bytes(hash);
        })
        .finish()
}

/// The statement of the user's own configuration, pinned whole: the
/// revision, then the pinned content's canonical text, as it is. The
/// content is `cineris-config`'s to make canonical; here it is opaque text.
/// The store and [`statement_of`] both make it here, so that they cannot
/// differ.
pub(crate) fn user_config_statement(revision: u64, content: &str) -> Statement {
    Statement::build(Unit::UserConfig)
        .number(revision)
        .text(content)
        .finish()
}

fn sort(pins: &mut [SignedPin<'_>]) {
    pins.sort_by(|a, b| (a.kind, a.name).cmp(&(b.kind, b.name)));
}

fn write_pin(pin: &SignedPin<'_>, fields: &mut Fields) {
    fields
        .text(pin.kind)
        .text(pin.name)
        .bytes(&pin.hash)
        .bytes(pin.registration.as_ref().map_or(&[][..], |hash| &hash[..]));
}

/// The statement a proposal of the protocol is signed as: the bytes a front
/// end signs at the person's yes, made exactly as the store makes them.
///
/// # Errors
///
/// When a hash is not one (64 lowercase hexadecimal digits), or two pins
/// have one kind and name, signed or held.
pub fn statement_of(
    proposal: &cineris_protocol::methods::ApprovalProposal,
) -> Result<Statement, String> {
    use cineris_protocol::methods::{ApprovalProposal, ProposedPin};
    // A function, not a closure: the pins it gives borrow from what it is
    // given, which a closure's signature cannot say. Gives the pins and the
    // held list apart; a kind and name in both is refused, as the stores
    // refuse it.
    type Read<'a> = (Vec<SignedPin<'a>>, Vec<SignedPin<'a>>);
    fn read<'a>(pins: &'a [ProposedPin], held: &'a [ProposedPin]) -> Result<Read<'a>, String> {
        let mut read: Vec<SignedPin<'a>> = Vec::with_capacity(pins.len() + held.len());
        for pin in pins.iter().chain(held) {
            let hash = from_hex::<32>(&pin.hash)
                .ok_or_else(|| format!("the hash of `{}` is not one", pin.name.escape_debug()))?;
            let registration = match &pin.registration {
                Some(text) => Some(from_hex::<32>(text).ok_or_else(|| {
                    format!(
                        "the registration of `{}` is not a hash",
                        pin.name.escape_debug()
                    )
                })?),
                None => None,
            };
            if read.iter().any(|other: &SignedPin<'_>| {
                other.kind == pin.kind.as_str() && other.name == pin.name
            }) {
                return Err(format!(
                    "the {} `{}` is pinned twice",
                    pin.kind,
                    pin.name.escape_debug()
                ));
            }
            read.push(SignedPin {
                kind: pin.kind.as_str(),
                name: &pin.name,
                hash,
                registration,
            });
        }
        let kept = read.split_off(pins.len());
        Ok((read, kept))
    }
    Ok(match proposal {
        ApprovalProposal::Project {
            key,
            revision,
            root,
            git_trusted,
            pins,
            held,
        } => {
            let (mut pins, mut held) = read(pins, held)?;
            project_statement(
                key.as_str(),
                *revision,
                root,
                *git_trusted,
                &mut pins,
                &mut held,
            )
        }
        ApprovalProposal::UserPins {
            revision,
            pins,
            held,
        } => {
            let (mut pins, mut held) = read(pins, held)?;
            user_pins_statement(*revision, &mut pins, &mut held)
        }
        ApprovalProposal::StoredApprovals {
            key,
            revision,
            approvals,
        } => {
            let mut signed: Vec<SignedApproval<'_>> = Vec::with_capacity(approvals.len());
            for approval in approvals {
                // As the store refuses them: an approval only ever allows,
                // and one id is one approval.
                if approval.rule.action != cineris_protocol::lease::RuleAction::Allow {
                    return Err(format!(
                        "the approval `{}` does not allow",
                        approval.id.as_str().escape_debug()
                    ));
                }
                if signed.iter().any(|other| other.id == approval.id.as_str()) {
                    return Err(format!(
                        "the approval `{}` is listed twice",
                        approval.id.as_str().escape_debug()
                    ));
                }
                signed.push(SignedApproval {
                    id: approval.id.as_str(),
                    rule: &approval.rule,
                });
            }
            stored_approvals_statement(key.as_str(), *revision, &mut signed)
        }
        ApprovalProposal::Knowledge {
            key,
            revision,
            accepted,
            decisions,
        } => {
            let mut entries: Vec<(&str, [u8; 32])> = Vec::with_capacity(accepted.len());
            for entry in accepted {
                let hash = from_hex::<32>(&entry.hash).ok_or_else(|| {
                    format!(
                        "the hash of the entry `{}` is not one",
                        entry.id.as_str().escape_debug()
                    )
                })?;
                // As the store refuses it: one id is one entry.
                if entries.iter().any(|(id, _)| *id == entry.id.as_str()) {
                    return Err(format!(
                        "the entry `{}` is listed twice",
                        entry.id.as_str().escape_debug()
                    ));
                }
                entries.push((entry.id.as_str(), hash));
            }
            let mut shared: Vec<[u8; 32]> = Vec::with_capacity(decisions.len());
            for decision in decisions {
                let hash = from_hex::<32>(&decision.hash)
                    .ok_or_else(|| "the hash of a shared entry is not one".to_owned())?;
                if shared.contains(&hash) {
                    return Err(format!(
                        "the shared entry {} is listed twice",
                        decision.hash
                    ));
                }
                shared.push(hash);
            }
            knowledge_statement(key.as_str(), *revision, &mut entries, &mut shared)
        }
        ApprovalProposal::UserConfig { revision, content } => {
            user_config_statement(*revision, content)
        }
    })
}

fn to_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    text
}

fn from_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let digits = text.as_bytes();
    if digits.len() != N * 2 {
        return None;
    }
    let value = |digit: u8| match digit {
        b'0'..=b'9' => Some(digit - b'0'),
        b'a'..=b'f' => Some(digit - b'a' + 10),
        _ => None,
    };
    let mut bytes = [0; N];
    for (byte, pair) in bytes.iter_mut().zip(digits.as_chunks::<2>().0) {
        *byte = (value(pair[0])? << 4) | value(pair[1])?;
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cheap() -> Cost {
        Cost::new(64, 1, 1).unwrap()
    }

    fn key(password: &str, salt: u8) -> (KeyFile, PersonKey) {
        KeyFile::make(
            password.as_bytes(),
            Salt::from_bytes([salt; Salt::LEN]),
            cheap(),
            cineris_protocol::ids::Timestamp::new("2026-11-27T10:00:00Z"),
        )
        .unwrap()
    }

    #[test]
    fn a_statements_fields_cannot_run_into_each_other() {
        let of = |a: &str, b: &str| Statement::build(Unit::Project).text(a).text(b).finish();
        assert_eq!(of("ab", "c"), of("ab", "c"));
        assert_ne!(of("ab", "c"), of("a", "bc"));
        assert_ne!(of("", "abc"), of("abc", ""));
        // The unit is signed: the same fields of another unit are other bytes.
        assert_ne!(
            Statement::build(Unit::Project).text("x").finish(),
            Statement::build(Unit::UserPins).text("x").finish()
        );
        // So are an entry's bounds: two entries are not one entry of both.
        let set = |entries: &[(&str, &str)]| {
            Statement::build(Unit::UserPins)
                .entries(entries, |(a, b), fields| {
                    fields.text(a).text(b);
                })
                .finish()
        };
        assert_ne!(set(&[("a", "b"), ("c", "d")]), set(&[("a", "b")]));
        assert_ne!(set(&[("a", "b")]), set(&[("a", "b"), ("", "")]));
        assert_ne!(set(&[("ab", ""), ("c", "")]), set(&[("a", "b"), ("c", "")]));
        assert!(
            set(&[]).bytes().starts_with(DOMAIN),
            "every statement starts with the domain"
        );
    }

    #[test]
    fn a_signature_checks_only_with_its_key_and_its_statement() {
        let (file, person) = key("correct horse", 1);
        let verifier = person.verifier();
        assert!(file.opens(&person));
        let statement = Statement::build(Unit::Project).text("k").number(1).finish();
        let signature = person.sign(&statement);
        assert!(verifier.verify(&statement, &signature));
        // Another statement.
        let other = Statement::build(Unit::Project).text("k").number(2).finish();
        assert!(!verifier.verify(&other, &signature));
        // Another key: another password, or the same one with another salt.
        let (_, stranger) = key("another password", 1);
        assert!(!stranger.verifier().verify(&statement, &signature));
        let (_, salted) = key("correct horse", 2);
        assert_ne!(salted.verifier(), verifier);
        assert!(!salted.verifier().verify(&statement, &signature));
        // A signature with one bit changed.
        let mut bytes = *signature.as_bytes();
        bytes[10] ^= 1;
        assert!(!verifier.verify(&statement, &Signature::from_bytes(bytes)));
        // A key that is not a point of the curve checks nothing.
        assert!(!Verifier([0xff; 32]).verify(&statement, &signature));
    }

    #[test]
    fn the_same_password_and_salt_make_the_same_key_again() {
        let (file, first) = key("correct horse", 7);
        let again = PersonKey::derive(b"correct horse", &file).unwrap();
        assert_eq!(again.verifier(), first.verifier());
        assert!(file.opens(&again));
        let wrong = PersonKey::derive(b"correct horsf", &file).unwrap();
        assert!(!file.opens(&wrong));
    }

    /// The stored approvals' statement covers the project's key, the
    /// revision, and each approval's id and whole rule, in one order however
    /// they are listed; and a proposal of them is signed as the store makes
    /// it, refusing what the store refuses.
    #[test]
    fn stored_approvals_are_signed_over_the_key_the_revision_and_each_whole_rule() {
        use cineris_protocol::ids::{ApprovalId, ProjectKey};
        use cineris_protocol::lease::{Effect, Rule, RuleAction};
        use cineris_protocol::methods::{ApprovalProposal, ProposedApproval};

        let rule = |effect: Effect, pattern: &str, action: RuleAction| Rule {
            effect,
            pattern: pattern.to_owned(),
            action,
        };
        let proposal = |key: &str, revision: u64, approvals: &[(&str, Rule)]| {
            ApprovalProposal::StoredApprovals {
                key: ProjectKey::new(key),
                revision,
                approvals: approvals
                    .iter()
                    .map(|(id, rule)| ProposedApproval {
                        id: ApprovalId::new(*id),
                        rule: rule.clone(),
                    })
                    .collect(),
            }
        };
        let of = |key: &str, revision: u64, approvals: &[(&str, Rule)]| {
            statement_of(&proposal(key, revision, approvals)).unwrap()
        };
        let make = rule(Effect::Exec, "make *", RuleAction::Allow);
        let hosts = rule(Effect::Read, "/etc/hosts", RuleAction::Allow);
        let base = of(
            "pk_a",
            2,
            &[("ap_1", make.clone()), ("ap_2", hosts.clone())],
        );
        // One set, whatever its order.
        assert_eq!(
            base,
            of(
                "pk_a",
                2,
                &[("ap_2", hosts.clone()), ("ap_1", make.clone())]
            )
        );
        // Each part is signed: the key, the revision, an id, and each part
        // of a rule.
        for other in [
            of(
                "pk_b",
                2,
                &[("ap_1", make.clone()), ("ap_2", hosts.clone())],
            ),
            of(
                "pk_a",
                3,
                &[("ap_1", make.clone()), ("ap_2", hosts.clone())],
            ),
            of(
                "pk_a",
                2,
                &[("ap_1", make.clone()), ("ap_3", hosts.clone())],
            ),
            of(
                "pk_a",
                2,
                &[
                    ("ap_1", rule(Effect::Write, "make *", RuleAction::Allow)),
                    ("ap_2", hosts.clone()),
                ],
            ),
            of(
                "pk_a",
                2,
                &[
                    ("ap_1", rule(Effect::Exec, "make all", RuleAction::Allow)),
                    ("ap_2", hosts.clone()),
                ],
            ),
            of("pk_a", 2, &[("ap_1", make.clone())]),
        ] {
            assert_ne!(other, base);
        }
        // The builder the store uses makes the same bytes.
        assert_eq!(
            base.bytes(),
            stored_approvals_statement(
                "pk_a",
                2,
                &mut [
                    SignedApproval {
                        id: "ap_1",
                        rule: &make
                    },
                    SignedApproval {
                        id: "ap_2",
                        rule: &hosts
                    },
                ]
            )
            .bytes()
        );
        // What the store refuses is refused here: an approval that does
        // not allow, and one id twice.
        let denies = statement_of(&proposal(
            "pk_a",
            1,
            &[("ap_1", rule(Effect::Exec, "rm *", RuleAction::Deny))],
        ))
        .unwrap_err();
        assert!(denies.contains("does not allow"), "{denies}");
        let twice = statement_of(&proposal(
            "pk_a",
            1,
            &[("ap_1", make.clone()), ("ap_1", hosts.clone())],
        ))
        .unwrap_err();
        assert!(twice.contains("twice"), "{twice}");
        // A signature over one project's set checks for no other project.
        let (_, person) = key("correct horse", 4);
        let signature = person.sign(&base);
        assert!(person.verifier().verify(&base, &signature));
        assert!(!person.verifier().verify(
            &of(
                "pk_b",
                2,
                &[("ap_1", make.clone()), ("ap_2", hosts.clone())]
            ),
            &signature
        ));
    }

    /// The ledger of what was learned covers the project's key, the
    /// revision, each private entry's id and hash and each shared entry's
    /// hash, in one order however they are listed; and a proposal of it is
    /// signed as the store makes it, refusing what the store refuses.
    #[test]
    fn a_knowledge_ledger_is_signed_over_the_key_the_revision_and_each_entrys_hash() {
        use cineris_protocol::ids::{EntryId, ProjectKey};
        use cineris_protocol::methods::{ApprovalProposal, ProposedDecision, ProposedEntry};

        let hash = |byte: u8| to_hex(&[byte; 32]);
        let proposal = |key: &str, revision: u64, accepted: &[(&str, u8)], decisions: &[u8]| {
            ApprovalProposal::Knowledge {
                key: ProjectKey::new(key),
                revision,
                accepted: accepted
                    .iter()
                    .map(|(id, byte)| ProposedEntry {
                        id: EntryId::new(*id),
                        hash: hash(*byte),
                    })
                    .collect(),
                decisions: decisions
                    .iter()
                    .map(|byte| ProposedDecision { hash: hash(*byte) })
                    .collect(),
            }
        };
        let of = |key: &str, revision: u64, accepted: &[(&str, u8)], decisions: &[u8]| {
            statement_of(&proposal(key, revision, accepted, decisions)).unwrap()
        };
        let base = of("pk_a", 3, &[("k_1", 1), ("k_2", 2)], &[7, 8]);
        // One set, whatever its order.
        assert_eq!(base, of("pk_a", 3, &[("k_2", 2), ("k_1", 1)], &[8, 7]));
        // Each part is signed.
        for other in [
            of("pk_b", 3, &[("k_1", 1), ("k_2", 2)], &[7, 8]),
            of("pk_a", 4, &[("k_1", 1), ("k_2", 2)], &[7, 8]),
            of("pk_a", 3, &[("k_1", 1), ("k_3", 2)], &[7, 8]),
            of("pk_a", 3, &[("k_1", 1), ("k_2", 9)], &[7, 8]),
            of("pk_a", 3, &[("k_1", 1)], &[7, 8]),
            of("pk_a", 3, &[("k_1", 1), ("k_2", 2)], &[7]),
            of("pk_a", 3, &[("k_1", 1), ("k_2", 2)], &[7, 9]),
            // Not the other unit's bytes either: an entry is not a decision.
            of("pk_a", 3, &[("k_1", 1)], &[2, 7, 8]),
        ] {
            assert_ne!(other, base);
        }
        // The builder the store's reader uses makes the same bytes.
        assert_eq!(
            base.bytes(),
            knowledge_statement(
                "pk_a",
                3,
                &mut [("k_2", [2; 32]), ("k_1", [1; 32])],
                &mut [[8; 32], [7; 32]]
            )
            .bytes()
        );
        // What the store refuses is refused here.
        let twice = statement_of(&proposal("pk_a", 1, &[("k_1", 1), ("k_1", 2)], &[])).unwrap_err();
        assert!(twice.contains("twice"), "{twice}");
        let shared_twice = statement_of(&proposal("pk_a", 1, &[], &[3, 3])).unwrap_err();
        assert!(shared_twice.contains("twice"), "{shared_twice}");
        let mut bad = proposal("pk_a", 1, &[("k_1", 1)], &[]);
        if let ApprovalProposal::Knowledge { accepted, .. } = &mut bad {
            accepted[0].hash = "ab".to_owned();
        }
        assert!(statement_of(&bad).is_err());
        // Another unit with the same fields is other bytes.
        assert_ne!(
            base,
            Statement::build(Unit::StoredApprovals)
                .text("pk_a")
                .number(3)
                .finish()
        );
    }

    #[test]
    fn signatures_and_keys_are_written_as_hex_and_read_back_strictly() {
        let (_, person) = key("correct horse", 3);
        let signature = person.sign(&Statement::build(Unit::UserPins).finish());
        let text = signature.to_string();
        assert_eq!(text.len(), 128);
        assert_eq!(Signature::from_hex(&text), Some(signature));
        assert_eq!(Signature::from_hex(&text.to_uppercase()), None);
        assert_eq!(Signature::from_hex(&text[1..]), None);
        assert_eq!(Signature::from_hex(&format!("{text}0")), None);
        let verifier = person.verifier();
        // What is printed for a person names neither whole.
        assert!(!format!("{signature:?}").contains(&text[..16]));
        assert!(format!("{verifier:?}").contains(&verifier.fingerprint()));
    }
}
