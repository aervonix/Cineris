//! The shipped build's optimisation levels are the ones decision 0036 lists:
//! `[profile.release]` is at `opt-level = "z"`, and each package kept at
//! `"s"` has both an override in the root `Cargo.toml` and a row in the
//! decision's table, which says what showed it hot. An override with no row
//! is a level nobody measured, and a row with no override is a hot path
//! running at `"z"`, so each fails.
//!
//! `dist` inherits `release`, package overrides included, and every
//! measurement is made on `release` or `dist`: a level set in `dist` alone
//! would ship code no measurement ran, so it fails too, and so does a `dist`
//! that inherits anything else. Cargo's own configuration can set a
//! profile over the manifest's, so the tracked one ([`CONFIG`]) sets none,
//! names no other file and no level, and is the only one.
//!
//! The profile tables are read as the root manifest writes them, one
//! `key = value` a line under a `[profile.…]` header. What this cannot read
//! (an inline table, a key with an escape in it, a level at a place it does
//! not know, a value given twice) fails rather than pass unread. `xtask` has no TOML reader, and
//! this needs none.
//!
//! **It is there to catch a mistake, not someone who means to get past it.**
//! It reads the root `Cargo.toml` and [`CONFIG`], and looks for the name of
//! any other cargo configuration among the tracked files. It does not see
//! what is set outside them: a configuration in a folder above the
//! repository, a `CARGO_PROFILE_…` variable, or what the command that builds
//! passes. A change of size shows in each pull request's `pr-size`, and one
//! of speed in the measurements the decision names.

use std::collections::{BTreeMap, BTreeSet};

use super::Violation;
use super::kept_inline::{PAGE, cells, code, table_rows};

/// The manifest that holds the profiles.
pub(super) const MANIFEST: &str = "Cargo.toml";

/// Cargo's configuration for the repository, whose profiles would count over
/// the manifest's.
pub(super) const CONFIG: &str = ".cargo/config.toml";

/// The name cargo's configuration had before, which it still reads, and
/// before [`CONFIG`] when both are there.
const OLD_CONFIG: &str = ".cargo/config";

/// The lockfile, which names every package there is.
pub(super) const LOCK: &str = "Cargo.lock";

/// The heading of the table's section.
const SECTION: &str = "## Kept at \"s\"";

/// Cargo's name, in an override, for every package that is not one of the
/// workspace's own: the third-party crates as one exception.
const THIRD_PARTY: &str = "*";

/// The level of the whole profile, and the one its exceptions are at.
const WHOLE: &str = "z";
const KEPT: &str = "s";

/// The levels `[profile.release]` sets, as the manifest writes them.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Levels {
    /// The profile's own level, with its line.
    whole: Option<(String, usize)>,
    /// Each package override's level, with its line.
    packages: BTreeMap<String, (String, usize)>,
    /// What `[profile.dist]` inherits, with its line.
    inherits: Option<(String, usize)>,
    /// Lines that set a level in a way this does not read, or where the
    /// shipped build must have none, each with what is wrong.
    refused: Vec<(usize, String)>,
}

impl Levels {
    /// Whether `package`, one of the workspace's own, is built at `"s"`:
    /// the third-party crates' override does not reach it.
    pub(super) fn at_s(&self, package: &str) -> bool {
        self.packages
            .get(package)
            .or(self.whole.as_ref())
            .is_some_and(|(level, _)| level == KEPT)
    }
}

/// A line without its comment. A `#` inside a string is no comment; no
/// profile's value has an escaped quote.
fn without_comment(line: &str) -> &str {
    let mut quoted = None;
    for (at, c) in line.char_indices() {
        match (quoted, c) {
            (None, '#') => return line[..at].trim(),
            (None, '"' | '\'') => quoted = Some(c),
            (Some(open), _) if open == c => quoted = None,
            _ => {}
        }
    }
    line.trim()
}

/// The parts of a table's header or a dotted key: `a.b."c.d"` is three.
fn parts(path: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut part = String::new();
    let mut quoted = None;
    for c in path.chars() {
        match (quoted, c) {
            (None, '.') => parts.push(std::mem::take(&mut part)),
            (None, '"' | '\'') => quoted = Some(c),
            (None, c) if c.is_whitespace() => {}
            (Some(open), _) if open == c => quoted = None,
            (_, c) => part.push(c),
        }
    }
    parts.push(part);
    parts
}

/// The levels of `release` in `manifest`, and what `dist` must not set.
pub(super) fn levels(manifest: &str) -> Levels {
    let mut levels = Levels::default();
    let mut table: Vec<String> = Vec::new();
    for (index, line) in manifest.lines().enumerate() {
        let number = index + 1;
        let line = without_comment(line);
        let header = line.strip_prefix('[');
        let entry = line.split_once('=');
        // An escape can spell any name: no table or key here needs one.
        if header
            .or(entry.map(|(key, _)| key))
            .is_some_and(|name| name.contains('\\'))
        {
            levels.refused.push((
                number,
                "a name with an escape in it, which this rule does not read: write it out."
                    .to_owned(),
            ));
            if header.is_some() {
                table.clear();
            }
            continue;
        }
        if let Some(header) = header {
            table = parts(header.trim_matches(['[', ']']));
            continue;
        }
        let Some((key, value)) = entry else {
            continue;
        };
        // The key's whole path, wherever the header ends and the key begins.
        let path: Vec<String> = table.iter().cloned().chain(parts(key)).collect();
        let path: Vec<&str> = path.iter().map(String::as_str).collect();
        let value = value.trim();
        let level = value.trim_matches(['"', '\'']);
        let read = (level.to_owned(), number);
        // A value given twice is no TOML: one of the two is text in a string
        // of several lines, and this cannot tell which.
        let twice = match path.as_slice() {
            // First, or a level inside one would be read as the profile's.
            ["profile"] | ["profile", "release" | "dist", ..] if value.starts_with('{') => {
                levels.refused.push((
                    number,
                    "an inline table in a profile, which this rule does not read, a level in it \
                     included: give it a table of its own, `[profile.release.package.NAME]`."
                        .to_owned(),
                ));
                None
            }
            ["profile", "release", "opt-level"] => levels.whole.replace(read),
            ["profile", "release", "package", package, "opt-level"] => {
                levels.packages.insert((*package).to_owned(), read)
            }
            ["profile", "dist", "inherits"] => levels.inherits.replace(read),
            // A build script's level is no part of the binary.
            ["profile", _, "build-override", ..] => None,
            ["profile", "dist", .., "opt-level"] => {
                levels.refused.push((
                    number,
                    "`dist` sets an optimisation level of its own. It ships what `release` \
                     measures: set the level in `[profile.release]`, or in an override of it."
                        .to_owned(),
                ));
                None
            }
            ["profile", "release", .., "opt-level"] => {
                levels.refused.push((
                    number,
                    "an optimisation level where this rule does not know one: the profile's own \
                     is in `[profile.release]`, and a package's in \
                     `[profile.release.package.NAME]`."
                        .to_owned(),
                ));
                None
            }
            _ => None,
        };
        if let Some((_, first)) = twice {
            levels.refused.push((
                number,
                format!(
                    "this was given on line {first} already: the rule cannot tell which counts."
                ),
            ));
        }
    }
    levels
}

/// The packages the lockfile names.
fn locked(lock: &str) -> BTreeSet<&str> {
    lock.lines()
        .filter_map(|line| line.strip_prefix("name = \"")?.strip_suffix('"'))
        .collect()
}

/// The lines of cargo's configuration that set a profile or could: one that
/// names a file to read with it, and one that gives a level, as flags do.
fn profiles_in(config: &str) -> Vec<usize> {
    let mut lines = Vec::new();
    let mut table = String::new();
    for (index, line) in config.lines().enumerate() {
        let line = without_comment(line);
        if line.contains("opt-level") {
            lines.push(index + 1);
            continue;
        }
        let name = if let Some(header) = line.strip_prefix('[') {
            table = parts(header.trim_matches(['[', ']'])).swap_remove(0);
            table.clone()
        } else if let (true, Some((key, _))) = (table.is_empty(), line.split_once('=')) {
            parts(key).swap_remove(0)
        } else {
            continue;
        };
        if name == "profile" || name == "include" || name.contains('\\') {
            lines.push(index + 1);
        }
    }
    lines
}

/// Checks that cargo's configuration sets no profile, and that no other of
/// the tracked `files` is a configuration cargo would read in its place, or
/// for a folder below.
pub(super) fn check_config(config: &str, files: &[String]) -> Vec<Violation> {
    let others = files
        .iter()
        .filter(|file| {
            let name = file.to_ascii_lowercase();
            [CONFIG, OLD_CONFIG]
                .iter()
                .any(|config| name == *config || name.ends_with(&format!("/{config}")))
                && file.as_str() != CONFIG
        })
        .map(|file| {
            Violation::new(
                file,
                None,
                format!(
                    "a second configuration of cargo's, whose profiles would count over \
                     {MANIFEST}'s and which nothing checks: put what it sets in {CONFIG}."
                ),
            )
        });
    profiles_in(config)
        .into_iter()
        .map(|line| {
            Violation::new(
                CONFIG,
                Some(line),
                format!(
                    "a profile or a level set here, or in a file this names, counts over \
                     {MANIFEST}'s, whose levels are checked against {PAGE}: set it in {MANIFEST}."
                ),
            )
        })
        .chain(others)
        .collect()
}

/// Checks the manifest's levels against the page's table, both ways.
pub(super) fn check(manifest: &str, lock: &str, page: Option<&str>) -> Vec<Violation> {
    let levels = levels(manifest);
    let mut violations: Vec<Violation> = levels
        .refused
        .iter()
        .map(|(line, what)| Violation::new(MANIFEST, Some(*line), what.clone()))
        .collect();
    if levels.whole.as_ref().map(|(level, _)| level.as_str()) != Some(WHOLE) {
        violations.push(Violation::new(
            MANIFEST,
            levels.whole.as_ref().map(|(_, line)| *line),
            format!(
                "`[profile.release]` is not at `opt-level = \"{WHOLE}\"`, the shipped build's \
                 level ({PAGE}). Changing it is a decision: change the page, and this rule, \
                 with the measurements it asks for."
            ),
        ));
    }
    if levels.inherits.as_ref().map(|(from, _)| from.as_str()) != Some("release") {
        violations.push(Violation::new(
            MANIFEST,
            levels.inherits.as_ref().map(|(_, line)| *line),
            "`[profile.dist]` does not inherit `release`, so the shipped build has levels that \
             no measurement ran and this rule does not read. Put `inherits = \"release\"` back."
                .to_owned(),
        ));
    }

    let Some(rows) = page.and_then(|page| table_rows(page, SECTION)) else {
        violations.push(Violation::new(
            PAGE,
            None,
            format!(
                "the section `{SECTION}` is not here: its table names each package the shipped \
                 build keeps at `opt-level = \"{KEPT}\"`, which this rule checks {MANIFEST} \
                 against."
            ),
        ));
        return violations;
    };
    let packages = locked(lock);
    let mut listed = BTreeSet::new();
    for (line, row) in rows {
        let Some(package) = cells(row).and_then(|cells| code(cells.first()?)) else {
            violations.push(Violation::new(
                PAGE,
                Some(line),
                format!(
                    "a row of `{SECTION}` that the rule cannot read: its first cell is the \
                     package, in backquotes."
                ),
            ));
            continue;
        };
        if !levels.packages.contains_key(&package) {
            violations.push(Violation::new(
                PAGE,
                Some(line),
                format!(
                    "`{package}` is listed as kept at \"{KEPT}\", and {MANIFEST} has no \
                     `[profile.release.package.{package}]` that sets its `opt-level`, so its hot \
                     path is built at \"{WHOLE}\". Put the override back, or take the row out \
                     with a measurement that shows the path is not slower."
                ),
            ));
        }
        if !listed.insert(package.clone()) {
            violations.push(Violation::new(
                PAGE,
                Some(line),
                format!("`{package}` has two rows in `{SECTION}`."),
            ));
        }
    }
    for (package, (level, line)) in &levels.packages {
        let what = if level != KEPT {
            format!(
                "`{package}` is built at `opt-level = \"{level}\"`: an exception to the shipped \
                 build's \"{WHOLE}\" is at \"{KEPT}\" ({PAGE})."
            )
        } else if !listed.contains(package) {
            format!(
                "`{package}` is kept at \"{KEPT}\", and the table of `{SECTION}` in {PAGE} has \
                 no row for it. Add one with the measurement that showed it hot, or take the \
                 override out."
            )
        } else if package != THIRD_PARTY && !packages.contains(package.as_str()) {
            format!(
                "`{package}` is no package of {LOCK}, so its override changes nothing. Name the \
                 package its hot code is in now."
            )
        } else {
            continue;
        };
        violations.push(Violation::new(MANIFEST, Some(*line), what));
    }
    violations
}

#[cfg(test)]
mod tests {
    use super::{check, check_config, levels};

    const LOCK: &str = "[[package]]\nname = \"hot\"\n\n[[package]]\nname = \"warm\"\n";
    const PAGE: &str = "# 0036\n\n## Kept at \"s\"\n\n| Package | What showed it hot |\n|---|---|\n\
                        | `hot` | a profile |\n\n## Why\n\n| `cold` | not read |\n";
    const GOOD: &str = "[profile.ci.package.warm]\nopt-level = 2\n\n[profile.release]\n\
                        opt-level = \"z\" # small\nlto = \"thin\"\n\n\
                        [profile.release.package.hot]\nopt-level = \"s\"\n\n\
                        [profile.release.build-override]\nopt-level = 0\n\n\
                        [profile.dist]\ninherits = \"release\"\nstrip = true\n";

    fn found(manifest: &str, page: Option<&str>) -> Vec<String> {
        check(manifest, LOCK, page)
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    /// The one violation of a manifest and a page.
    fn only(manifest: &str, page: &str) -> String {
        let found = found(manifest, Some(page));
        assert_eq!(found.len(), 1, "{found:#?}");
        found.into_iter().next().unwrap()
    }

    /// The manifest and the page agree: other profiles' levels, a build
    /// script's and a table of another section are not read.
    #[test]
    fn levels_that_match_the_table_pass() {
        assert_eq!(found(GOOD, Some(PAGE)), Vec::<String>::new());
        let quoted = GOOD.replace("package.hot]", "package.\"hot\"]");
        assert_eq!(found(&quoted, Some(PAGE)), Vec::<String>::new());
        let dotted = GOOD.replace(
            "[profile.release.package.hot]\nopt-level",
            "[profile.release.package]\nhot.opt-level",
        );
        assert_eq!(found(&dotted, Some(PAGE)), Vec::<String>::new());
    }

    /// The whole profile is at "z": another level, or none, fails.
    #[test]
    fn a_profile_not_at_z_fails() {
        let at_s = only(&GOOD.replace("\"z\"", "\"s\""), PAGE);
        assert!(
            at_s.starts_with("Cargo.toml:5: `[profile.release]` is not at"),
            "{at_s}"
        );
        let none = only(&GOOD.replace("opt-level = \"z\" # small\n", ""), PAGE);
        assert!(
            none.starts_with("Cargo.toml: `[profile.release]` is not at"),
            "{none}"
        );
    }

    /// The third-party crates are one exception, by cargo's name for them,
    /// with a row like any other; a crate of the workspace is not among them.
    #[test]
    fn the_third_party_crates_are_one_exception() {
        let every = format!("{GOOD}\n[profile.release.package.\"*\"]\nopt-level = \"s\"\n");
        let row = PAGE.replace("| `hot` | a profile |\n", "| `hot` | a |\n| `*` | b |\n");
        assert_eq!(found(&every, Some(&row)), Vec::<String>::new());
        assert!(!levels(&every).at_s("warm"));
    }

    /// An override with no row fails at its line, the third-party crates'
    /// among them; a row with no override fails at the row.
    #[test]
    fn an_exception_on_one_side_only_fails() {
        let extra = format!("{GOOD}\n[profile.release.package.warm]\nopt-level = \"s\"\n");
        let extra = only(&extra, PAGE);
        assert!(
            extra.starts_with("Cargo.toml:19: `warm` is kept at \"s\"") && extra.contains("no row"),
            "{extra}"
        );
        let every = format!("{GOOD}\n[profile.release.package.\"*\"]\nopt-level = \"s\"\n");
        assert!(only(&every, PAGE).contains("`*` is kept at \"s\""));
        let row = PAGE.replace("| `hot` | a profile |\n", "| `hot` | a |\n| `warm` | b |\n");
        let row = only(GOOD, &row);
        assert!(
            row.starts_with(
                "docs/decisions/0036-the-shipped-binary-is-optimised-for-size.md:8: `warm` is \
                 listed as kept"
            ),
            "{row}"
        );
    }

    /// An exception is at "s", of a package there is, and has one row.
    #[test]
    fn an_exception_at_another_level_or_of_no_package_fails() {
        let fast = GOOD.replace("opt-level = \"s\"", "opt-level = 3");
        assert!(only(&fast, PAGE).contains("`hot` is built at `opt-level = \"3\"`"));
        let gone = GOOD.replace("package.hot]", "package.renamed]");
        let gone = only(&gone, &PAGE.replace("`hot`", "`renamed`"));
        assert!(
            gone.contains("`renamed` is no package of Cargo.lock"),
            "{gone}"
        );
        let twice = PAGE.replace("| `hot` | a profile |\n", "| `hot` | a |\n| `hot` | b |\n");
        assert!(only(GOOD, &twice).contains("two rows"));
    }

    /// `dist` ships what `release` measures: it sets no level, for itself
    /// or for a package.
    #[test]
    fn a_level_of_dists_own_fails() {
        for table in [
            "strip = true\nopt-level = \"s\"\n",
            "[profile.dist.package.hot]\nopt-level = \"z\"\n",
        ] {
            let found = only(&GOOD.replace("strip = true\n", table), PAGE);
            assert!(
                found.contains("`dist` sets an optimisation level"),
                "{found}"
            );
        }
    }

    /// A level the rule cannot read fails, as it would otherwise go
    /// unchecked: an inline table on either side of `package`, or one that
    /// goes on over lines, whose first says nothing of a level.
    #[test]
    fn a_level_in_an_inline_table_fails() {
        for table in [
            "[profile.release.package]\nwarm = { opt-level = \"s\" }\n",
            "[profile.release]\npackage = { warm = { opt-level = \"s\" } }\n",
            "[profile.dist]\npackage.warm = { opt-level = \"s\" }\n",
        ] {
            let found = only(&format!("{GOOD}\n{table}"), PAGE);
            assert!(found.contains("does not read"), "{table}: {found}");
        }
        let over_lines =
            format!("{GOOD}\n[profile.release.package]\nwarm = {{\n  opt-level = 3,\n}}\n");
        let found = found(&over_lines, Some(PAGE));
        assert_eq!(found.len(), 2, "{found:#?}");
        assert!(found[0].contains("does not read"), "{found:#?}");
        assert!(found[1].contains("does not know one"), "{found:#?}");
    }

    /// A name with an escape in it, which could spell any table, fails, as a
    /// header and as a key.
    #[test]
    fn a_name_with_an_escape_fails() {
        for table in [
            "[profile.\"rele\\u0061se\".package.warm]\nopt-level = 3\n",
            "[profile.release.package.warm]\n\"opt\\u002dlevel\" = 3\n",
        ] {
            let found = only(&format!("{GOOD}\n{table}"), PAGE);
            assert!(found.contains("an escape"), "{table}: {found}");
        }
    }

    /// `dist` inherits `release` and nothing else: a profile between the two
    /// can have levels of its own, and another profile has none of these.
    #[test]
    fn a_dist_that_inherits_another_profile_fails() {
        let middle = GOOD.replace("inherits = \"release\"", "inherits = \"middle\"")
            + "\n[profile.middle]\ninherits = \"release\"\nopt-level = 3\n";
        let middle = only(&middle, PAGE);
        assert!(
            middle.starts_with("Cargo.toml:15: `[profile.dist]` does not inherit `release`"),
            "{middle}"
        );
        let none = only(&GOOD.replace("inherits = \"release\"\n", ""), PAGE);
        assert!(none.contains("does not inherit"), "{none}");
    }

    /// Cargo's configuration sets no profile, which would count over the
    /// manifest's: as a table, or as a dotted key above every table.
    #[test]
    fn a_profile_in_cargos_configuration_fails() {
        let plain = "# profile.release\n[alias]\nxtask = \"run\"\nprofile = \"x\"\n";
        let only_this = [".cargo/config.toml".to_owned(), "a.cargo/config".to_owned()];
        assert_eq!(check_config(plain, &only_this), Vec::new());
        for (config, line) in [
            (
                "[alias]\nx = \"y\"\n[profile.release.package.warm]\nopt-level = 2\n",
                3,
            ),
            ("profile.release.opt-level = 3\n", 1),
            ("[\"pro\\u0066ile\".release]\nlto = false\n", 1),
            ("include = [\"more.toml\"]\n", 1),
            ("[build]\nrustflags = [\"-Copt-level=3\"]\n", 2),
        ] {
            let config = &config.replace("\nopt-level = 2", "\nlto = false");
            let found = check_config(config, &[]);
            assert_eq!(found.len(), 1, "{config}: {found:#?}");
            assert_eq!(found[0].line, Some(line), "{config}");
        }
    }

    /// Another configuration of cargo's fails wherever it is: under the old
    /// name, which cargo reads first, or in a folder below.
    #[test]
    fn a_second_configuration_of_cargos_fails() {
        for file in [
            ".cargo/config",
            "crates/a/.cargo/config.toml",
            "xtask/.cargo/config",
        ] {
            let found = check_config("", &[".cargo/config.toml".to_owned(), file.to_owned()]);
            assert_eq!(found.len(), 1, "{file}: {found:#?}");
            assert_eq!(found[0].file, file);
        }
    }

    /// A build script's level in an inline table over lines is not taken for
    /// the profile's own: it would hide that the profile has none.
    #[test]
    fn a_build_scripts_level_is_not_the_profiles() {
        let without = GOOD.replacen("opt-level = \"z\" # small\n", "", 1);
        assert_ne!(without, GOOD);
        let table = "\n[profile.release]\nbuild-override = {\n  opt-level = \"z\"\n}\n";
        let found = found(&(without + table), Some(PAGE));
        assert!(found[0].contains("does not read"), "{found:#?}");
    }

    /// A value given a second time fails: the second may be text in a string.
    #[test]
    fn a_value_given_twice_fails() {
        for table in [
            "[profile.release]\nopt-level = \"z\"\n",
            "[profile.release.package.hot]\nopt-level = \"s\"\n",
            "[profile.dist]\ninherits = \"release\"\n",
        ] {
            let found = only(&format!("{GOOD}\n{table}"), PAGE);
            assert!(found.contains("already"), "{table}: {found}");
        }
    }

    /// A table inside a code fence is an example on the page, not the
    /// table: its rows count for nothing.
    #[test]
    fn a_table_in_a_code_fence_is_not_the_table() {
        for (open, close) in [("```text", "```"), ("~~~", "~~~"), ("<!--", "-->")] {
            let hidden = PAGE
                .replace("| Package |", &format!("{open}\n| Package |"))
                .replace(
                    "| `hot` | a profile |\n",
                    &format!("| `hot` | a profile |\n{close}\n"),
                );
            assert!(
                only(GOOD, &hidden).contains("`hot` is kept at \"s\""),
                "{open}"
            );
        }
    }

    /// A page with no section, and a row whose package is out of
    /// backquotes, each fail.
    #[test]
    fn a_table_the_rule_cannot_read_fails() {
        assert!(only(GOOD, "# 0036\n").contains("is not here"));
        assert_eq!(found(GOOD, None).len(), 1);
        let found = found(GOOD, Some(&PAGE.replace("| `hot` |", "| hot |")));
        assert_eq!(found.len(), 2, "{found:#?}");
        assert!(found[0].contains("cannot read"), "{found:#?}");
        assert!(found[1].contains("`hot` is kept at \"s\""), "{found:#?}");
    }

    /// Which packages are at "s": an override's level counts before the
    /// profile's.
    #[test]
    fn a_packages_level_is_its_overrides_or_the_profiles() {
        let mixed = levels(GOOD);
        assert!(mixed.at_s("hot") && !mixed.at_s("warm"));
        let turned = levels(&GOOD.replace("\"s\"", "\"q\"").replace("\"z\"", "\"s\""));
        assert!(!turned.at_s("hot") && turned.at_s("warm"));
        assert!(!levels("").at_s("hot"));
    }
}
