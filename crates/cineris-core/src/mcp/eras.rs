//! Which era of MCP each server spoke, kept in the state directory
//! (`mcp/eras.json`) by the hash of its entry: a cache, never an approval.
//! The next start of the same entry skips the probe
//! (`cineris_mcp::StdioClient::connect_known`). A start with a kept era
//! that fails forgets it and probes at once: a wrong era costs only a
//! probe. A file past 64 KiB is not read.

#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "the cache is read when a session is put together and written on the blocking pool"
)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Mutex, PoisonError};

use cineris_base::SharedClock;
use cineris_mcp::Era;

/// The most entries kept: past it the cache starts again from the entry
/// just learned. A cache, so losing it costs only a probe.
pub(crate) const MOST: usize = 256;

/// The largest file read, in bytes: well above what [`MOST`] entries take.
/// A larger one is not this module's, and is an empty cache.
const LARGEST: u64 = 64 * 1024;

/// The eras the state directory keeps, as one session read them.
#[derive(Debug)]
pub(crate) struct Eras {
    /// `mcp/eras.json`; `None` with no state directory, and then nothing
    /// is kept past the session.
    file: Option<PathBuf>,
    known: Mutex<BTreeMap<String, Era>>,
}

fn word(era: Era) -> &'static str {
    match era {
        Era::Modern => "modern",
        Era::Legacy => "legacy",
    }
}

impl Eras {
    /// The cache in `file`, read now. A file that cannot be read, or is not
    /// what this module writes, is an empty cache. Blocks.
    pub(crate) fn read(file: Option<PathBuf>) -> Self {
        let known = file
            .as_ref()
            .and_then(|file| {
                // Past its size it is not this module's, and is not read
                // further.
                let mut bytes = Vec::new();
                std::io::Read::read_to_end(
                    &mut std::io::Read::take(std::fs::File::open(file).ok()?, LARGEST + 1),
                    &mut bytes,
                )
                .ok()?;
                (u64::try_from(bytes.len()).ok()? <= LARGEST).then_some(bytes)
            })
            .and_then(|bytes| serde_json::from_slice::<BTreeMap<String, String>>(&bytes).ok())
            .map(|map| {
                map.into_iter()
                    .filter_map(|(key, era)| match era.as_str() {
                        "modern" => Some((key, Era::Modern)),
                        "legacy" => Some((key, Era::Legacy)),
                        _ => None,
                    })
                    .take(MOST)
                    .collect()
            })
            .unwrap_or_default();
        Self {
            file,
            known: Mutex::new(known),
        }
    }

    /// The era last spoken by the entry whose hash is `key`.
    pub(crate) fn of(&self, key: &str) -> Option<Era> {
        self.known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(key)
            .copied()
    }

    /// Notes that the entry `key` spoke `era`: whether that is news, which
    /// the caller then writes ([`Eras::write`]).
    pub(crate) fn note(&self, key: &str, era: Era) -> bool {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        if known.get(key) == Some(&era) {
            return false;
        }
        if known.len() >= MOST && !known.contains_key(key) {
            known.clear();
        }
        known.insert(key.to_owned(), era);
        true
    }

    /// Forgets the era of the entry `key`, which a start with it found
    /// wrong: whether there was one, which the caller then writes.
    pub(crate) fn forget(&self, key: &str) -> bool {
        self.known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(key)
            .is_some()
    }

    /// Writes the cache, private to the user. A failure is only a probe
    /// more at the next start. Blocks.
    pub(crate) fn write(&self, clock: &SharedClock) {
        let Some(file) = &self.file else {
            return;
        };
        let map: BTreeMap<String, &str> = self
            .known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|(key, era)| (key.clone(), word(*era)))
            .collect();
        let Ok(text) = serde_json::to_vec(&map) else {
            return;
        };
        if let Err(failure) = cineris_config::state::write_private(file, &text, clock.as_ref()) {
            tracing::warn!(%failure, "the cache of MCP servers' eras was not written");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cache written is read back; one of another shape is empty; past
    /// its size it starts again.
    #[test]
    fn eras_are_kept_by_entry_and_bounded() {
        let scratch = cineris_testkit::Scratch::outside(
            "cineris-core-unit",
            "eras_are_kept_by_entry_and_bounded",
        );
        let file = scratch.path().join("mcp").join("eras.json");
        let clock: SharedClock = std::sync::Arc::new(cineris_base::FakeClock::default());
        let eras = Eras::read(Some(file.clone()));
        assert_eq!(eras.of("a"), None);
        assert!(eras.note("a", Era::Modern));
        assert!(!eras.note("a", Era::Modern), "no news");
        assert!(eras.note("b", Era::Legacy));
        eras.write(&clock);
        let again = Eras::read(Some(file.clone()));
        assert_eq!(again.of("a"), Some(Era::Modern));
        assert_eq!(again.of("b"), Some(Era::Legacy));
        assert!(again.forget("a") && !again.forget("a"));
        assert_eq!(again.of("a"), None);
        // Past its size the file is not read.
        let padding = "x".repeat(usize::try_from(LARGEST).unwrap());
        std::fs::write(
            &file,
            serde_json::json!({"a": "modern", "pad": padding}).to_string(),
        )
        .unwrap();
        assert_eq!(Eras::read(Some(file.clone())).of("a"), None);
        std::fs::write(&file, b"[1, 2]").unwrap();
        assert_eq!(Eras::read(Some(file)).of("a"), None);
        let full = Eras::read(None);
        for n in 0..MOST {
            full.note(&n.to_string(), Era::Legacy);
        }
        full.note("one more", Era::Modern);
        assert_eq!(full.of("0"), None);
        assert_eq!(full.of("one more"), Some(Era::Modern));
    }
}
