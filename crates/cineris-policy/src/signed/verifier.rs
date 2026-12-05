//! The person's public key, [`Verifier`], in a module of its own with no
//! module below it, so that the compiler keeps its bytes to this file:
//! nowhere else can build one, name it as a function, or change one. The
//! one way from bytes to one is `Verifier::from_key_bytes`, seen only in
//! the `signed` module and called only by
//! [`PersonKey::verifier`](super::PersonKey::verifier) and
//! [`Verifier::from_anchor`]. The repository's rules hold this file, and
//! those calls, to that (`cargo xtask rules`, `xtask/src/rules/makers.rs`).

use std::fmt;

use super::{Signature, Statement, to_hex};

/// The person's public key: what a session checks signatures with. It
/// signs nothing.
///
/// **It can be made only from a [`PersonKey`](super::PersonKey)**
/// ([`PersonKey::verifier`](super::PersonKey::verifier)), which only a
/// typed password makes: there is no way to read one from a file, from
/// bytes or from text, so that no call can take what a session checks with
/// from something another program wrote (the review of the design, finding
/// 10). The key file's record of the key is kept apart, and can only say
/// whether a typed password is the chosen one
/// ([`KeyFile::opens`](super::KeyFile::opens)). **The one exception** (the
/// fourth pull request, pending the owner): [`Verifier::from_anchor`],
/// from an [`Anchor`](super::Anchor), which only the check that its file is
/// an administrator's makes.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Verifier([u8; Self::LEN]);

impl Verifier {
    /// Its length in bytes.
    pub const LEN: usize = 32;

    /// The verifier of the public key `bytes`: the one way from bytes to a
    /// `Verifier`. Seen only in the `signed` module, and called only by
    /// `PersonKey::verifier`, with the key a typed password makes, and
    /// `Verifier::from_anchor`, with an administrator's anchor
    /// (`xtask/src/rules/makers.rs`).
    pub(super) fn from_key_bytes(bytes: [u8; Self::LEN]) -> Self {
        Self(bytes)
    }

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

    /// Its bytes, to write it out or to compare it.
    pub(super) fn as_bytes(&self) -> &[u8; Self::LEN] {
        &self.0
    }
}

impl fmt::Debug for Verifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Verifier({})", self.fingerprint())
    }
}
