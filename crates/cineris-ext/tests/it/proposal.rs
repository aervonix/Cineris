//! A proposal's rules are a round trip (step 29, section 1): a proposal
//! that passes, written as files and read back through handles, has the
//! same hash. Held over proposals generated at the rules' edges, from the
//! test's seed.

use std::collections::BTreeMap;
use std::fs;

use cineris_base::{Rng, SeededRng};
use cineris_ext::folder::Snapshot;
use cineris_ext::proposal::{self, MAX_DEPTH, MAX_FILES, MAX_TOTAL_BYTES};
use cineris_testkit::scratch;

/// Names near the rules' edges: case twins, dots, a device's name, a name
/// a Windows file system takes a dot off, and plain ones.
const NAMES: [&str; 16] = [
    "a", "A", "b", "B", "a.js", "A.JS", ".x", "x.", "..", ".", "con", "lpt1", "a-b_c", "a..b",
    "aux.txt", "m",
];

/// Plain names.
/// Short, so that a path sixteen names deep stays within what Windows
/// takes without a long path's prefix.
const PLAIN: [&str; 8] = ["a", "b", "lib", "src", "main.js", "x1", "R_m.md", "t-t"];

/// Characters near the line rules' edges.
const CHARACTERS: [&str; 14] = [
    "a", " ", "\t", "\n", "\r\n", "\r", "\u{2028}", "\u{2029}", "\u{1}", "\u{7f}", "é", "\u{fe0f}",
    "\u{200b}", "€",
];

fn pick<'a, T>(rng: &mut SeededRng, items: &'a [T]) -> &'a T {
    &items[usize::try_from(rng.below(items.len() as u64)).unwrap()]
}

fn path(rng: &mut SeededRng) -> String {
    let depth = match rng.below(8) {
        0 => MAX_DEPTH,
        1 => MAX_DEPTH + 1,
        other => usize::try_from(other).unwrap() % 3 + 1,
    };
    // Mostly plain names, so that many pass; now and then one at an edge.
    (0..depth)
        .map(|_| {
            if rng.below(8) == 0 {
                *pick(rng, &NAMES)
            } else {
                *pick(rng, &PLAIN)
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn content(rng: &mut SeededRng) -> String {
    let length = rng.below(40);
    let mut text = String::new();
    for _ in 0..length {
        // Mostly plain, so that many pass.
        if rng.below(40) == 0 {
            text.push_str(pick(rng, &CHARACTERS));
        } else {
            text.push('x');
        }
    }
    text
}

fn proposal(rng: &mut SeededRng) -> BTreeMap<String, String> {
    let count = match rng.below(10) {
        0 => MAX_FILES,
        1 => MAX_FILES + 1,
        other => usize::try_from(other).unwrap() / 2,
    };
    let mut files = BTreeMap::new();
    for _ in 0..count {
        files.insert(path(rng), content(rng));
    }
    // Now and then a file that takes the whole to its cap, or one past it.
    match rng.below(10) {
        0 => {
            let used: usize = files.values().map(String::len).sum();
            files.insert(
                "big.txt".to_owned(),
                "y".repeat(MAX_TOTAL_BYTES.saturating_sub(used)),
            );
        }
        1 => {
            let used: usize = files.values().map(String::len).sum();
            files.insert(
                "big.txt".to_owned(),
                "y".repeat(MAX_TOTAL_BYTES + 1 - used.min(MAX_TOTAL_BYTES)),
            );
        }
        _ => {}
    }
    files
}

#[test]
fn a_proposal_that_passes_reads_back_from_disk_with_its_hash() {
    let scratch = scratch!("round_trip");
    let mut rng = SeededRng::new(cineris_testkit::seed::for_this_test());
    let (mut passed, mut refused) = (0, 0);
    for round in 0..150 {
        let files = proposal(&mut rng);
        let Ok(snapshot) = proposal::snapshot(&files) else {
            refused += 1;
            continue;
        };
        passed += 1;
        let folder = scratch.join(format!("p{round}"));
        for (path, text) in &files {
            let file = folder.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, text).unwrap();
        }
        let (read, _) = Snapshot::read_unfollowed(&folder);
        let read = read.unwrap_or_else(|error| panic!("{files:?}: {error}"));
        assert_eq!(read.hash(), snapshot.hash(), "{:?}", files.keys());
        assert_eq!(
            read.paths().collect::<Vec<_>>(),
            snapshot.paths().collect::<Vec<_>>()
        );
    }
    // Both sides of the rules were reached.
    assert!(
        passed >= 20 && refused >= 20,
        "{passed} passed, {refused} refused"
    );
}
