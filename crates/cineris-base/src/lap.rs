//! Timing points for an experiment: never merged.

#![allow(missing_docs, clippy::disallowed_methods, clippy::disallowed_types)]

use std::sync::Mutex;
use std::time::Instant;

static LAPS: Mutex<Vec<(&'static str, Instant, String)>> = Mutex::new(Vec::new());

pub fn lap(what: &'static str) {
    let thread = format!("{:?}", std::thread::current().id());
    if let Ok(mut laps) = LAPS.lock() {
        laps.push((what, Instant::now(), thread));
    }
}

pub fn take() -> Vec<(&'static str, Instant, String)> {
    LAPS.lock().map(|mut laps| std::mem::take(&mut *laps)).unwrap_or_default()
}
