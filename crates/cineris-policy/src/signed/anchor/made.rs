//! The administrator's [`Anchor`], in a module of its own with no module
//! below it, so that the compiler keeps its key and its time to this file:
//! nowhere else can build one or change one. The one way to one is
//! `anchor_from_text`, which only the private `read` that [`Anchor::read`]
//! goes through calls, after the check that no one but an administrator can
//! change its file. The repository's rules hold this file, and that call,
//! to that (`cargo xtask rules`, `xtask/src/rules/makers.rs`).

use std::fmt;

use cineris_protocol::ids::Timestamp;

use super::OnDisk;
use crate::signed::{Verifier, from_hex, to_hex};

/// The person's public key, read from a file only an administrator can
/// change: see the [module documentation](super). Made only by
/// [`Anchor::read`].
#[derive(Clone, PartialEq, Eq)]
pub struct Anchor {
    key: [u8; Verifier::LEN],
    made_at: Timestamp,
}

impl Anchor {
    /// The first eight bytes of the key, in hexadecimal, as
    /// [`Verifier::fingerprint`] gives a key's.
    #[must_use]
    pub fn fingerprint(&self) -> String {
        to_hex(&self.key[..8])
    }

    /// When set-up wrote it.
    #[must_use]
    pub fn made_at(&self) -> &Timestamp {
        &self.made_at
    }
}

/// The anchor's key, for `Verifier::from_anchor` and
/// [`Anchor::is_made_by`].
pub(super) fn anchor_key(anchor: &Anchor) -> [u8; Verifier::LEN] {
    anchor.key
}

impl fmt::Debug for Anchor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Anchor({}, made {})",
            self.fingerprint(),
            self.made_at.as_str()
        )
    }
}

/// An anchor's text, from its file's bytes: the only place an [`Anchor`]
/// is put together, and called only by the private `read` that
/// [`Anchor::read`] goes through, after the file's check.
pub(super) fn anchor_from_text(bytes: &[u8]) -> Result<Anchor, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "it is not text".to_owned())?;
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let disk: OnDisk = toml::from_str(text).map_err(|error| error.message().to_owned())?;
    let key = from_hex::<{ Verifier::LEN }>(&disk.public_key)
        .ok_or_else(|| "its public key is not 64 hexadecimal digits".to_owned())?;
    // Printed to the person, so a time and nothing else.
    cineris_base::UtcTime::parse(disk.made_at.as_str())
        .map_err(|_| "its `made_at` is not a time in UTC (`2026-12-05T10:15:02Z`)".to_owned())?;
    Ok(Anchor {
        key,
        made_at: disk.made_at,
    })
}
