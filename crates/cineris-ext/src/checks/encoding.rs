//! How an [`Input`] is written to the checks' child, and read back there.

use std::collections::BTreeMap;

use cineris_base::in_code;

use super::{Input, Kind};
use crate::folder::{self, Snapshot};

/// The most bytes an input may be, written: a folder's files at the
/// folder's caps, each with its path and lengths, and the JSON before them,
/// with room to spare; a proposal's JSON, its text escaped, well inside it.
pub const MAX_INPUT_BYTES: usize = 8 * 1024 * 1024;

/// The longest path of a folder's file the input carries, in bytes.
const MAX_PATH_BYTES: usize = 1024;

impl Input {
    /// The input as the child reads it from its standard input:
    ///
    /// 1. The input as JSON, on one line: compact JSON writes no line feed,
    ///    and every one in a text is escaped. Then a line feed.
    /// 2. For a proposal, nothing more.
    /// 3. For a folder ([`Kind::Folder`]), its files, as a snapshot's hash
    ///    is taken over them: the line `cineris extension folder, version
    ///    1`, then each file in the order of its path's bytes, as its path's
    ///    length in eight bytes, little-endian, its path (UTF-8, its names
    ///    joined by `/`), its content's length the same way, and its
    ///    content; nothing after the last.
    ///
    /// The whole is at most [`MAX_INPUT_BYTES`].
    ///
    /// # Errors
    ///
    /// When a folder's input carries no folder, or a path the child would
    /// refuse (longer than 1024 bytes, too deep, a name Windows cannot
    /// hold), or the input is longer than [`MAX_INPUT_BYTES`].
    pub fn to_bytes(&self) -> Result<Vec<u8>, String> {
        let mut bytes = serde_json::to_vec(self)
            .map_err(|error| format!("the checks' input could not be written: {error}"))?;
        bytes.push(b'\n');
        match (self.kind, &self.folder) {
            (Kind::Proposal, _) => {}
            (Kind::Folder, Some(snapshot)) => {
                // What the child would refuse is refused here, before a
                // process is started, in words of its own.
                for path in snapshot.files().keys() {
                    if path.len() > MAX_PATH_BYTES {
                        return Err(format!(
                            "the folder has a file whose path is longer than the \
                             {MAX_PATH_BYTES} bytes the checks take: `{}`",
                            in_code(&super::cut(path, 128))
                        ));
                    }
                    check_path(path)?;
                }
                folder::hash_input(snapshot.files(), |piece| bytes.extend_from_slice(piece));
            }
            (Kind::Folder, None) => {
                return Err("a folder's input carries no folder".to_owned());
            }
        }
        if bytes.len() > MAX_INPUT_BYTES {
            return Err(format!(
                "the checks' input is {} bytes, more than the {} MiB it may be",
                bytes.len(),
                MAX_INPUT_BYTES / (1024 * 1024)
            ));
        }
        Ok(bytes)
    }

    /// Reads an input written by [`to_bytes`](Self::to_bytes), strictly:
    /// every field of the JSON known; for a proposal nothing after its
    /// line; for a folder no files or tests in the JSON, and after it a
    /// folder's files within the folder's caps, in strictly ascending order
    /// of their paths, each path of names that are not empty, `.` or `..`
    /// and that Windows can hold ([`folder::unportable`]).
    ///
    /// # Errors
    ///
    /// Why the bytes are not an input this build reads, in words.
    pub fn read(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_INPUT_BYTES {
            return Err(format!(
                "the checks' input is more than the {} MiB it may be",
                MAX_INPUT_BYTES / (1024 * 1024)
            ));
        }
        let end = bytes
            .iter()
            .position(|byte| *byte == b'\n')
            .ok_or("the checks' input has no line feed after its JSON")?;
        let (line, rest) = (&bytes[..end], &bytes[end + 1..]);
        let mut input: Self =
            serde_json::from_slice(line).map_err(|error| super::where_it_stops("input", &error))?;
        match input.kind {
            Kind::Proposal if rest.is_empty() => {}
            Kind::Proposal => {
                return Err("a proposal's input has bytes after its JSON".to_owned());
            }
            Kind::Folder => {
                if !input.files.is_empty() || !input.tests.is_empty() {
                    return Err(
                        "a folder's input carries its files after its JSON, and no tests"
                            .to_owned(),
                    );
                }
                input.folder = Some(folder_of(rest)?);
            }
        }
        Ok(input)
    }
}

/// A folder's files, as [`Input::to_bytes`] writes them, made into the
/// snapshot they are.
fn folder_of(bytes: &[u8]) -> Result<Snapshot, String> {
    let mut rest = bytes
        .strip_prefix(folder::domain())
        .ok_or("a folder's files do not start with the folder's line")?;
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut total: u64 = 0;
    while !rest.is_empty() {
        if files.len() >= folder::MAX_FILES {
            return Err(format!(
                "a folder holds at most {} files",
                folder::MAX_FILES
            ));
        }
        let length = take_length(&mut rest)?;
        if length > MAX_PATH_BYTES as u64 {
            return Err(format!(
                "a path of a folder's is longer than {MAX_PATH_BYTES} bytes"
            ));
        }
        let path = std::str::from_utf8(take(&mut rest, length)?)
            .map_err(|_| "a path of a folder's is not UTF-8".to_owned())?
            .to_owned();
        check_path(&path)?;
        if files
            .last_key_value()
            .is_some_and(|(last, _)| last.as_str() >= path.as_str())
        {
            return Err(format!(
                "`{}` is out of order, or given twice",
                in_code(&path)
            ));
        }
        let length = take_length(&mut rest)?;
        if length > folder::MAX_FILE_BYTES {
            return Err(format!("`{}` is larger than 1 MiB", in_code(&path)));
        }
        total += length;
        if total > folder::MAX_TOTAL_BYTES {
            return Err("the folder holds more than 4 MiB".to_owned());
        }
        let content = take(&mut rest, length)?.to_vec();
        files.insert(path, content);
    }
    Ok(Snapshot::from_files(files))
}

/// Whether `path` is a path a folder's file can have.
fn check_path(path: &str) -> Result<(), String> {
    let names: Vec<&str> = path.split('/').collect();
    if names.len() > folder::MAX_DEPTH {
        return Err(format!(
            "`{}` is more than {} folders deep",
            in_code(path),
            folder::MAX_DEPTH
        ));
    }
    for name in names {
        if name.is_empty() || name == "." || name == ".." {
            return Err(format!("`{}` is not a path in a folder", in_code(path)));
        }
        if let Some(why) = folder::unportable(name) {
            return Err(format!(
                "`{}` is a name Windows cannot hold: {why}",
                in_code(path)
            ));
        }
    }
    Ok(())
}

/// The next length: eight bytes, little-endian.
fn take_length(rest: &mut &[u8]) -> Result<u64, String> {
    let bytes = take(rest, 8)?;
    let mut length = [0_u8; 8];
    length.copy_from_slice(bytes);
    Ok(u64::from_le_bytes(length))
}

/// The next `length` bytes.
fn take<'a>(rest: &mut &'a [u8], length: u64) -> Result<&'a [u8], String> {
    let length = usize::try_from(length)
        .ok()
        .filter(|length| *length <= rest.len())
        .ok_or("a folder's files end before a file does")?;
    let (taken, after) = rest.split_at(length);
    *rest = after;
    Ok(taken)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::super::{Input, Kind, Test, TestTarget};
    use super::MAX_INPUT_BYTES;
    use crate::folder::Snapshot;

    fn folder() -> Snapshot {
        Snapshot::from_files(BTreeMap::from([
            (
                "extension.toml".to_owned(),
                b"api = 1\nname = \"probe\"\n".to_vec(),
            ),
            ("lib/a.js".to_owned(), vec![0, 1, 2, 255]),
            ("main.js".to_owned(), b"export {};\n".to_vec()),
        ]))
    }

    /// A proposal and a folder are read back as they were written, the
    /// folder's files as bytes, whatever they hold.
    #[test]
    fn an_input_is_read_back_as_it_was_written() {
        let proposal = Input::proposal(
            "probe",
            BTreeMap::from([("main.js".to_owned(), "a\nb\u{2028}".to_owned())]),
            vec![Test {
                name: "t".to_owned(),
                target: TestTarget::Tool("t".to_owned()),
                input: serde_json::json!({}),
                answers: Vec::new(),
                expect: None,
            }],
            "/work",
        );
        let bytes = proposal.to_bytes().unwrap();
        assert_eq!(bytes.iter().filter(|byte| **byte == b'\n').count(), 1);
        assert_eq!(Input::read(&bytes).unwrap(), proposal);
        let snapshot = folder();
        let input = Input::folder("probe", snapshot.clone(), "/work");
        let read = Input::read(&input.to_bytes().unwrap()).unwrap();
        assert_eq!(read.kind, Kind::Folder);
        assert_eq!(
            read.folder.as_ref().map(Snapshot::hash),
            Some(snapshot.hash())
        );
        assert_eq!(read, input);
    }

    /// Anything but what was written is refused: a field not known, bytes
    /// after a proposal, files or tests in a folder's JSON, files out of
    /// order, a path that cannot be a folder's, a file that ends early, and
    /// an input over the cap.
    #[test]
    fn an_input_is_read_strictly() {
        let good = Input::folder("probe", folder(), "/work")
            .to_bytes()
            .unwrap();
        let line = good.iter().position(|byte| *byte == b'\n').unwrap() + 1;
        let (json, files) = good.split_at(line);
        let with = |json: &[u8], files: &[u8]| [json, files].concat();
        let entry = |path: &str, content: &[u8]| {
            let mut bytes = (path.len() as u64).to_le_bytes().to_vec();
            bytes.extend_from_slice(path.as_bytes());
            bytes.extend_from_slice(&(content.len() as u64).to_le_bytes());
            bytes.extend_from_slice(content);
            bytes
        };
        let domain = crate::folder::domain();
        for (bad, why) in [
            (
                br#"{"name":"p","workspace":"/w","extra":1}"#.to_vec(),
                "a field not known",
            ),
            (b"{\"name\":\"p\",\"workspace\":\"/w\"}".to_vec(), "no line feed"),
            (
                b"{\"name\":\"p\",\"workspace\":\"/w\"}\nmore".to_vec(),
                "bytes after a proposal",
            ),
            (
                with(
                    b"{\"name\":\"p\",\"kind\":\"folder\",\"files\":{\"a\":\"b\"},\"workspace\":\"/w\"}\n",
                    files,
                ),
                "files in a folder's JSON",
            ),
            (with(json, b"not the domain"), "no domain line"),
            (
                with(json, &[domain, &entry("b", b"x"), &entry("a", b"y")].concat()),
                "out of order",
            ),
            (
                with(json, &[domain, &entry("a", b"x"), &entry("a", b"y")].concat()),
                "given twice",
            ),
            (
                with(json, &[domain, &entry("a/../b", b"x")].concat()),
                "a name `..`",
            ),
            (
                with(json, &[domain, &entry("a//b", b"x")].concat()),
                "an empty name",
            ),
            (with(json, &[domain, &entry("con.js", b"x")].concat()), "a device"),
            (
                with(json, &[domain, &entry("a", b"xyz")[..19]].concat()),
                "a file that ends early",
            ),
            (vec![b' '; MAX_INPUT_BYTES + 1], "over the cap"),
        ] {
            assert!(Input::read(&bad).is_err(), "{why}");
        }
        assert!(Input::read(&good).is_ok());
        let mut folder_less = Input::folder("probe", folder(), "/work");
        folder_less.folder = None;
        assert!(folder_less.to_bytes().is_err());
    }

    /// What the child would refuse of a folder is refused when the input
    /// is written, before any process: a path longer than the child takes,
    /// one at the most it takes passing; and the refusal of a field quotes
    /// none of what it was given.
    #[test]
    fn a_path_the_child_would_refuse_is_refused_when_written() {
        let with = |path: String| {
            let mut files = BTreeMap::from([(
                "extension.toml".to_owned(),
                b"api = 1\nname = \"probe\"\n".to_vec(),
            )]);
            files.insert(path, b"x".to_vec());
            Input::folder("probe", Snapshot::from_files(files), "/work").to_bytes()
        };
        let longest = format!("a/{}", "b".repeat(super::MAX_PATH_BYTES - 2));
        assert!(with(longest).is_ok());
        let why = with(format!("a/{}", "b".repeat(super::MAX_PATH_BYTES - 1))).unwrap_err();
        assert!(why.contains("longer than the 1024 bytes"), "{why}");
        assert!(with("a/../b".to_owned()).is_err());
        let why = Input::read(b"{\"name\":\"p\",\"workspace\":\"/w\",\"\xe2\x80\xaeforged\":1}\n")
            .unwrap_err();
        assert!(!why.contains("forged"), "{why}");
    }

    /// A folder's main module is given the engine's own time, as when a
    /// session loads it; a proposal's, the checks' shorter one.
    #[test]
    fn a_folder_is_given_the_engines_time_to_evaluate() {
        use super::super::{EVALUATION_TIME, FOLDER_EVALUATION_TIME};
        let folder = Input::folder("probe", folder(), "/work");
        assert_eq!(
            folder.limits.evaluation(folder.kind),
            FOLDER_EVALUATION_TIME
        );
        let proposal = Input::proposal("probe", BTreeMap::new(), Vec::new(), "/work");
        assert_eq!(proposal.limits.evaluation(proposal.kind), EVALUATION_TIME);
        // A proposal's input that asks for the folder's time is held to its
        // own.
        assert_eq!(folder.limits.evaluation(Kind::Proposal), EVALUATION_TIME);
    }
}
