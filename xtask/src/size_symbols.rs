//! `cargo xtask size --symbols --against REF`: what differs between two
//! builds of the shipped binary, symbol by symbol
//! (`docs/testing-and-ci.md`, "Two binaries' symbols compared").
//!
//! `--breakdown` says which crates a binary is made of, and two of them side
//! by side say which crate grew. Which function did is what a person who
//! must make it smaller asks next. This builds both trees with their symbols
//! kept, each with its own manifest, and compares them by name.
//!
//! **Names are matched without what the compiler adds to tell copies
//! apart** ([`plain_name`]): a function's hash changes with nearly any edit of
//! its crate, and matched whole, every symbol would read as one gone and one
//! new. Symbols of one name are one row, their bytes added up (the copies of
//! generic code, one for each type it is used with, often share one).
//!
//! **The rows add up:** every symbol that is not shown is in a row that says
//! how many there are, and what no symbol holds (headers, unwind tables,
//! padding) has a row of its own, so that the total is the difference of the
//! two files.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::Result;
use crate::nonblocking::{
    ANONYMOUS, Archive, Symbol, binary_in, commit_name, crate_of, host_target, parse_nm,
    strip_variable,
};
use crate::{shipped, steps, workspace};

pub(crate) const USAGE: &str = "\
usage: cargo xtask size --symbols --against REF [--at COMMIT] [--target TRIPLE] [--top N]

What differs between the shipped binaries of two commits, symbol by symbol: what
grew, shrank, appeared and went, the largest change first, each with its crate,
and a total that is the difference of the two files. Linux targets only, as
--breakdown is: a Windows binary keeps its symbols in a PDB, which this does not
read. It builds both trees, with their symbols kept.

  --against REF    the commit to compare with (read from this repository, so it
                   needs a .git, and REF must be fetched)
  --at COMMIT      the commit measured, in place of this tree
  --target TRIPLE  the target to build for (the host's when not given)
  --top N          how many symbols are listed (40 when not given); the rest are
                   added up in one row";

/// What `try` says of it.
pub(crate) const NOT_ON_A_RUNNER: &str = "`size --symbols --against REF` reads another commit \
    from the repository's history, which a runner's checkout (one commit deep) does not have: run \
    it in a git checkout on Linux";

/// How many symbols are listed when not told.
const TOP: usize = 40;

/// How many characters of a symbol's name are shown.
const SHOWN: usize = 140;

#[derive(Debug, PartialEq, Eq)]
struct Request {
    against: String,
    at: Option<String>,
    target: Option<String>,
    top: usize,
}

/// Whether `arguments`, of `cargo xtask size`, ask for a comparison of
/// symbols.
pub(crate) fn asked(arguments: &[String]) -> bool {
    arguments.iter().any(|word| word == "--symbols")
}

impl Request {
    fn parse(arguments: &[String]) -> Result<Self> {
        let mut against = None;
        let mut request = Self {
            against: String::new(),
            at: None,
            target: None,
            top: TOP,
        };
        let mut words = arguments.iter();
        while let Some(word) = words.next() {
            let mut value = |what: &str| {
                words
                    .next()
                    .ok_or_else(|| format!("`{word}` needs {what}\n\n{USAGE}"))
            };
            let commit = |text: &String| {
                if commit_name(text) {
                    Ok(text.clone())
                } else {
                    Err(format!("`{word} {text}` is not a commit's name"))
                }
            };
            match word.as_str() {
                "--symbols" => {}
                "--against" => against = Some(commit(value("a commit")?)?),
                "--at" => request.at = Some(commit(value("a commit")?)?),
                "--target" => request.target = Some(value("a target triple")?.clone()),
                "--top" => {
                    let text = value("a number")?;
                    request.top = text
                        .parse()
                        .ok()
                        .filter(|top| *top > 0)
                        .ok_or_else(|| format!("`--top {text}` is not a number above zero"))?;
                }
                "--help" | "-h" => return Err(USAGE.to_owned()),
                other => {
                    return Err(format!(
                        "`{other}` does not go with `--symbols`, which compares the shipped \
                         builds of two commits\n\n{USAGE}"
                    ));
                }
            }
        }
        request.against = against
            .ok_or_else(|| format!("say what to compare with: `--against REF`\n\n{USAGE}"))?;
        Ok(request)
    }
}

/// A demangled symbol's name without what the compiler adds to tell copies
/// of it apart: the hash that ends an older name (`::h0123456789abcdef`), the
/// hash of each crate in a newer one (`core[0123456789abcdef]::`), and the
/// number LLVM gives a copy (`.llvm.123`). Data with no name of its own is
/// all one name: which string is which is not in it.
fn plain_name(name: &str) -> String {
    if name.starts_with("anon.") || name.starts_with(".L") || name.starts_with("str.") {
        return ANONYMOUS.to_owned();
    }
    let hex = |text: &str| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_hexdigit());
    let mut plain = match name.split_once(".llvm.") {
        Some((before, number)) if number.bytes().all(|byte| byte.is_ascii_digit()) => before,
        _ => name,
    };
    if let Some((before, hash)) = plain.rsplit_once("::h")
        && hash.len() == 16
        && hex(hash)
    {
        plain = before;
    }
    let mut without = String::with_capacity(plain.len());
    let mut rest = plain;
    while let Some(open) = rest.find('[') {
        let (before, after) = rest.split_at(open);
        without.push_str(before);
        // A crate's hash follows its name; `[u8; 4]` and `[T]` do not look
        // like one.
        match after[1..].split_once(']') {
            Some((hash, next)) if (8..=16).contains(&hash.len()) && hex(hash) => rest = next,
            _ => {
                without.push('[');
                rest = &after[1..];
            }
        }
    }
    without.push_str(rest);
    without
}

/// The bytes of each name, and how many symbols have it.
fn by_name(symbols: &[Symbol]) -> BTreeMap<String, (u64, usize)> {
    let mut names: BTreeMap<String, (u64, usize)> = BTreeMap::new();
    for symbol in symbols {
        let entry = names.entry(plain_name(&symbol.name)).or_default();
        entry.0 += symbol.size;
        entry.1 += 1;
    }
    names
}

/// One name whose bytes are not the same in the two builds.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Moved {
    name: String,
    /// The bytes and the count of symbols before; `None` when it is new.
    old: Option<(u64, usize)>,
    /// The same now; `None` when it went.
    new: Option<(u64, usize)>,
}

impl Moved {
    fn change(&self) -> i128 {
        let bytes = |side: Option<(u64, usize)>| i128::from(side.map_or(0, |(bytes, _)| bytes));
        bytes(self.new) - bytes(self.old)
    }

    fn what(&self) -> &'static str {
        match (self.old, self.new) {
            (None, _) => "new",
            (_, None) => "gone",
            _ if self.change() > 0 => "grew",
            _ => "shrank",
        }
    }
}

/// The names whose bytes differ, the largest change first and then by name.
fn moved(old: &[Symbol], new: &[Symbol]) -> Vec<Moved> {
    let (old, new) = (by_name(old), by_name(new));
    let mut names: Vec<&String> = old.keys().chain(new.keys()).collect();
    names.sort();
    names.dedup();
    let mut moved: Vec<Moved> = names
        .into_iter()
        .map(|name| Moved {
            name: name.clone(),
            old: old.get(name).copied(),
            new: new.get(name).copied(),
        })
        .filter(|one| one.change() != 0)
        .collect();
    moved.sort_by(|one, other| {
        other
            .change()
            .abs()
            .cmp(&one.change().abs())
            .then_with(|| one.name.cmp(&other.name))
    });
    moved
}

/// The crate a name counts for, as `--breakdown` counts it; data with no name
/// is no crate's.
fn owner(name: &str) -> String {
    if name == ANONYMOUS {
        "data".to_owned()
    } else {
        crate_of(name)
    }
}

/// The comparison as text: the `top` largest changes, the rest in one row for
/// each kind, what no symbol holds, and the total, which is the two files'
/// difference.
fn table(old: (&[Symbol], u64), new: (&[Symbol], u64), top: usize) -> String {
    let moved = moved(old.0, new.0);
    let mut text = format!(
        "{:>10}  {:>10}  {:>10}  {:<6}  crate and symbol\n",
        "change", "before", "after", "what"
    );
    let bytes = |side: Option<(u64, usize)>| {
        side.map_or_else(|| "-".to_owned(), |(bytes, _)| bytes.to_string())
    };
    for one in moved.iter().take(top) {
        let copies = match (one.old, one.new) {
            (Some((_, old)), Some((_, new))) if old.max(new) > 1 => {
                format!(" ({old} copies, now {new})")
            }
            (None, Some((_, count))) | (Some((_, count)), None) if count > 1 => {
                format!(" ({count} copies)")
            }
            _ => String::new(),
        };
        let mut name: String = one.name.chars().take(SHOWN).collect();
        if name.len() < one.name.len() {
            name.push('…');
        }
        text.push_str(&format!(
            "{:>+10}  {:>10}  {:>10}  {:<6}  [{}] {name}{copies}\n",
            one.change(),
            bytes(one.old),
            bytes(one.new),
            one.what(),
            owner(&one.name)
        ));
    }
    let rest = &moved[moved.len().min(top)..];
    for what in ["grew", "new", "shrank", "gone"] {
        let of: Vec<&Moved> = rest.iter().filter(|one| one.what() == what).collect();
        if !of.is_empty() {
            text.push_str(&format!(
                "{:>+10}  {:>10}  {:>10}  {what:<6}  {} more symbol(s)\n",
                of.iter().map(|one| one.change()).sum::<i128>(),
                "",
                "",
                of.len()
            ));
        }
    }
    let sum = |symbols: &[Symbol]| symbols.iter().map(|one| one.size).sum::<u64>();
    let outside = |(symbols, file): (&[Symbol], u64)| i128::from(file) - i128::from(sum(symbols));
    text.push_str(&format!(
        "{:>+10}  {:>10}  {:>10}  {:<6}  [in no symbol: headers, unwind tables, padding]\n",
        outside(new) - outside(old),
        outside(old),
        outside(new),
        ""
    ));
    text.push_str(&format!(
        "{:>+10}  {:>10}  {:>10}  total, the two files' difference\n",
        i128::from(new.1) - i128::from(old.1),
        old.1,
        new.1
    ));
    text
}

/// `cargo xtask size --symbols --against REF`
pub(crate) fn run(arguments: &[String]) -> Result<()> {
    let request = Request::parse(arguments)?;
    let target = match &request.target {
        Some(target) => target.clone(),
        None => host_target()?,
    };
    if !target.contains("linux") {
        return Err(format!(
            "`--symbols` reads the symbols of an unstripped ELF binary with `nm`, and is for the \
             Linux targets: the `{target}` binary keeps its symbols in a separate file (a PDB). \
             Nothing was built"
        ));
    }
    let root = workspace::root();
    let folder = workspace::metadata(&root)?
        .target_directory
        .join("size-symbols");
    let before = Archive::make(&request.against)
        .map_err(|error| error.replacen("`--at ", "`--against ", 1))?;
    let after = request.at.as_deref().map(Archive::make).transpose()?;
    let said = |at: Option<&str>| {
        crate::measured::gather(
            &root,
            at,
            None,
            std::env::var("GITHUB_SHA").ok().as_deref(),
            std::time::SystemTime::now(),
        )
    };
    let (of_old, of_new) = (
        said(Some(&before.hash)),
        said(after.as_ref().map(|archive| archive.hash.as_str())),
    );
    let old = build(&before.tree, &folder, &target, "before")?;
    let new = build(
        after
            .as_ref()
            .map_or(root.as_path(), |archive| &archive.tree),
        &folder,
        &target,
        new_side(after.is_some()),
    )?;

    let mut text = format!(
        "{target}, `{}` profile, each tree built with its own `Cargo.toml`\n",
        shipped::PROFILE
    );
    for (what, measured) in [("before", &of_old), ("after", &of_new)] {
        text.push_str(&format!(
            "{what}: {}\n",
            crate::measured::header(measured, None).join("\n")
        ));
    }
    text.push('\n');
    text.push_str(&table(
        (&old.symbols, old.bytes),
        (&new.symbols, new.bytes),
        request.top,
    ));
    println!("\n{text}");
    steps::append_job_summary(&format!(
        "### Two binaries' symbols compared\n\n```text\n{text}```\n"
    ));
    Ok(())
}

/// One side's build: its symbols, and the file's size without them.
struct Built {
    symbols: Vec<Symbol>,
    bytes: u64,
}

/// Where a side is built: a folder of its own. The two trees' crates have
/// the same names from their roots, so that in one folder cargo would take
/// the second tree's for the first's: it judges a build script by its file's
/// date alone, and both trees' files are there before the first build. This
/// checkout has one too, apart from a commit's (`--at`): its files may be
/// older than the last commit's build.
fn build_folder(folder: &Path, side: &str) -> PathBuf {
    folder.join(side).join("target")
}

/// The name of the new side's folder: a commit's, or this checkout's.
fn new_side(of_a_commit: bool) -> &'static str {
    if of_a_commit { "after" } else { "checkout" }
}

/// Builds the tree at `tree` with its symbols kept, reads them, and measures
/// the binary with its symbols taken out.
fn build(tree: &Path, folder: &Path, target: &str, side: &str) -> Result<Built> {
    let build = build_folder(folder, side);
    let variable = strip_variable(shipped::PROFILE);
    shipped::build_with(&shipped::Options {
        profile: shipped::PROFILE,
        target: Some(target),
        tree: Some(tree),
        target_dir: Some(&build),
        variables: &[(variable.as_str(), "none")],
        features: &[],
    })?;
    let binary = binary_in(&build, target, shipped::PROFILE);
    let listed = tool(
        "nm",
        &["--print-size", "--demangle", "--radix=d", "--defined-only"],
        &[&binary],
    )?;
    let symbols = parse_nm(&listed);
    if symbols.is_empty() {
        return Err(format!("nm found no symbol in {}", binary.display()));
    }
    let stripped: PathBuf = folder.join(format!("{side}-stripped"));
    tool("strip", &["--strip-all", "-o"], &[&stripped, &binary])?;
    let bytes = std::fs::metadata(&stripped)
        .map_err(|error| format!("could not read {}: {error}", stripped.display()))?
        .len();
    Ok(Built { symbols, bytes })
}

/// What a tool of binutils prints.
fn tool(name: &str, arguments: &[&str], files: &[&PathBuf]) -> Result<String> {
    let output = Command::new(name)
        .args(arguments)
        .args(files)
        .output()
        .map_err(|error| format!("could not run {name}, which is in binutils: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "{name} failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn symbol(size: u64, name: &str) -> Symbol {
        Symbol {
            size,
            name: name.to_owned(),
        }
    }

    #[test]
    fn a_name_is_matched_without_what_the_compiler_adds() {
        for (name, plain) in [
            (
                "cineris_core::open::h0123456789abcdef",
                "cineris_core::open",
            ),
            (
                "<core[846817f741e54dfd]::fmt::X as cineris_tui[1a2b3c4d5e6f]::Y>::z",
                "<core::fmt::X as cineris_tui::Y>::z",
            ),
            (
                "cineris_core::open::h0123456789abcdef.llvm.1234",
                "cineris_core::open",
            ),
            ("memcpy", "memcpy"),
            // Not hashes.
            ("a::hello", "a::hello"),
            ("a::h0123", "a::h0123"),
            ("<[u8; 4] as a::B>::c", "<[u8; 4] as a::B>::c"),
            ("<[T] as a::B>::c", "<[T] as a::B>::c"),
            ("a::b[0]", "a::b[0]"),
            ("a.llvm.b", "a.llvm.b"),
            ("anon.0123456789abcdef.7", ANONYMOUS),
            (".Lanon.0123.7", ANONYMOUS),
        ] {
            assert_eq!(plain_name(name), plain, "{name}");
        }
    }

    /// Two builds of one crate: every hash differs, one function grew, one
    /// went, one is new, and two copies of generic code became three.
    fn builds() -> (Vec<Symbol>, Vec<Symbol>) {
        (
            vec![
                symbol(100, "a::same::h1111111111111111"),
                symbol(200, "a::grows::h1111111111111111"),
                symbol(70, "b::goes::h1111111111111111"),
                symbol(10, "core::drop::h1111111111111111"),
                symbol(20, "core::drop::h2222222222222222"),
                symbol(5, "anon.1111.0"),
            ],
            vec![
                symbol(100, "a::same::h3333333333333333"),
                symbol(260, "a::grows::h3333333333333333"),
                symbol(40, "c::comes::h3333333333333333"),
                symbol(10, "core::drop::h3333333333333333"),
                symbol(20, "core::drop::h4444444444444444"),
                symbol(15, "core::drop::h5555555555555555"),
                symbol(8, "anon.3333.0"),
            ],
        )
    }

    #[test]
    fn a_symbol_whose_hash_changed_alone_is_not_a_change() {
        let (old, new) = builds();
        let moved = moved(&old, &new);
        let read: Vec<(&str, i128, &str)> = moved
            .iter()
            .map(|one| (one.name.as_str(), one.change(), one.what()))
            .collect();
        assert_eq!(
            read,
            [
                ("b::goes", -70, "gone"),
                ("a::grows", 60, "grew"),
                ("c::comes", 40, "new"),
                ("core::drop", 15, "grew"),
                (ANONYMOUS, 3, "grew"),
            ]
        );
    }

    #[test]
    fn the_rows_add_up_to_the_two_files_difference() {
        let (old, new) = builds();
        let whole = table((&old, 1000), (&new, 1100), 10);
        assert_eq!(
            whole,
            "    change      before       after  what    crate and symbol
       -70          70           -  gone    [b] b::goes
       +60         200         260  grew    [a] a::grows
       +40           -          40  new     [c] c::comes
       +15          30          45  grew    [std (core, alloc, std)] core::drop (2 copies, now 3)
        +3           5           8  grew    [data] [strings and tables with no name]
       +52         595         647          [in no symbol: headers, unwind tables, padding]
      +100        1000        1100  total, the two files' difference
"
        );
        // However few are listed.
        for top in 1..6 {
            let text = table((&old, 1000), (&new, 1100), top);
            let changes: Vec<i128> = text
                .lines()
                .skip(1)
                .map(|line| line.split_whitespace().next().unwrap().parse().unwrap())
                .collect();
            let (total, rows) = changes.split_last().unwrap();
            assert_eq!(rows.iter().sum::<i128>(), *total, "{top}: {text}");
            assert_eq!(*total, 100);
        }
        let short = table((&old, 1000), (&new, 1100), 2);
        assert!(
            short.contains("       +18                          grew    2 more symbol(s)"),
            "{short}"
        );
    }

    #[test]
    fn a_request_names_what_to_compare_with() {
        let parse = |words: &[&str]| {
            Request::parse(
                &words
                    .iter()
                    .map(|word| (*word).to_owned())
                    .collect::<Vec<_>>(),
            )
        };
        assert_eq!(
            parse(&[
                "--symbols",
                "--against",
                "main~1",
                "--at",
                "abc",
                "--top",
                "3"
            ]),
            Ok(Request {
                against: "main~1".to_owned(),
                at: Some("abc".to_owned()),
                target: None,
                top: 3,
            })
        );
        for (words, said) in [
            (&["--symbols"][..], "say what to compare with"),
            (
                &["--symbols", "--against", "--at"],
                "is not a commit's name",
            ),
            (&["--symbols", "--against", "a b"], "is not a commit's name"),
            (
                &["--symbols", "--against", "main", "--check"],
                "`--check` does not go",
            ),
            (
                &["--symbols", "--against", "main", "--top", "0"],
                "above zero",
            ),
        ] {
            let error = parse(words).unwrap_err();
            assert!(error.contains(said), "{words:?}: {error}");
        }
    }

    #[test]
    fn each_side_is_built_in_a_folder_of_its_own() {
        let folder = Path::new("target/size-symbols");
        let of: std::collections::BTreeSet<_> = ["before", new_side(true), new_side(false)]
            .iter()
            .map(|side| build_folder(folder, side))
            .collect();
        assert_eq!(of.len(), 3, "{of:?}");
    }

    #[test]
    fn a_target_it_cannot_read_is_refused_before_anything_is_built() {
        let words = [
            "--symbols",
            "--against",
            "HEAD",
            "--target",
            "x86_64-pc-windows-msvc",
        ]
        .map(str::to_owned);
        let error = run(&words).unwrap_err();
        assert!(error.contains("Nothing was built"), "{error}");
        // And `try` refuses it on any runner.
        for linux in [true, false] {
            let error = crate::nonblocking::check_arguments(&words, linux).unwrap_err();
            assert!(error.contains("one commit deep"), "{error}");
        }
    }
}
