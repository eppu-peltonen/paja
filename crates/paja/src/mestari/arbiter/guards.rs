//! The files and rules that judge a change ("guards"), and which of a change's edits to them
//! have a second arbiter read the first one's answer (`second.rs`). Who may land a change to
//! them is the safety boundary's rule (`.paja/boundary`), not this one's.

use std::path::Path;

use anyhow::Result;

use crate::mestari::vcs::git;
use leima::kaava::{File, Folder};

use crate::mestari::MODELS_FILE;

/// Files whose change would weaken the checks that judge a change: Vasara's commands and
/// structure rules, the high-risk and safety-boundary paths, the model and the programs each
/// agent gets, the files agents may never write, and the deny-list hook. A path
/// that ends in `/` covers everything under it, such as the CI workflows a branch's own pull
/// request runs.
const GUARDS: [&str; 3] = [
    MODELS_FILE,
    "crates/leima/src/hook.rs",
    ".github/workflows/",
];

/// The high-risk file in either folder the standard may be in.
fn high_risk_files() -> [String; 2] {
    Folder::ALL.map(|folder| File::HighRisk.path_in(folder))
}

/// Whether the diff path `path` is one of [`GUARDS`] or a file of the standard, Kaava.
fn is_guard(path: &str) -> bool {
    let path = path.to_lowercase();
    GUARDS.iter().any(|g| match g.strip_suffix('/') {
        Some(dir) => path.starts_with(&format!("{dir}/")),
        None => path == *g,
    }) || File::paths().contains(&path)
}

/// The guard the change on `dir`'s branch edits against `base` so that an answer about it gets
/// a second arbiter; see [`touched_guard`]. Without the diff no guard can be ruled out, so a
/// failing `git` is an error, never "no guard".
pub(super) fn guard_touched(dir: &Path, base: &str) -> Result<Option<String>> {
    let range = format!("{base}...HEAD");
    let all = git(dir, &["diff", "--numstat", "--no-renames", "-z", &range])?;
    // Line ends don't count in `.paja/high-risk`, whose lines are read trimmed: a Windows
    // checkout may commit it back with CRLF ones, which changes no path in it.
    let cr = "--ignore-cr-at-eol";
    let [leima_file, paja_file] = high_risk_files();
    let args = [
        "diff",
        "--numstat",
        "--no-renames",
        cr,
        "-z",
        &range,
        "--",
        &leima_file,
        &paja_file,
    ];
    let high_risk = git(dir, &args)?;
    Ok(touched_guard(&all, &high_risk).map(str::to_string))
}

/// The guard a change edits so that an answer about it gets a second arbiter, from the change's
/// `git diff --numstat -z` against the default branch (`numstat`) and the same diff of
/// `.paja/high-risk` alone with line ends ignored (`high_risk`): any change to a guard, line
/// ends alone included, except lines only added to `.paja/high-risk`. Its lines are path
/// prefixes, so a line added there only makes more of the code need two reviewers, which
/// weakens no check; a removed or changed line can.
fn touched_guard<'a>(numstat: &'a str, high_risk: &str) -> Option<&'a str> {
    let only_added = !entries(high_risk).any(|(deleted, _)| deleted != "0");
    entries(numstat)
        .find(|&(_, path)| {
            is_guard(path) && !(high_risk_files().iter().any(|h| path == h) && only_added)
        })
        .map(|(_, path)| path)
}

/// Each `(deleted, path)` of a `git diff --numstat -z`.
fn entries(numstat: &str) -> impl Iterator<Item = (&str, &str)> {
    numstat.split('\0').filter_map(|entry| {
        let mut fields = entry.splitn(3, '\t');
        let (_added, deleted, path) = (fields.next()?, fields.next()?, fields.next()?);
        Some((deleted, path))
    })
}

/// Besides the standard's files, the rules that judge a change, named in Paja's own words of
/// the question or in the answer: an answer about them gets a second arbiter. What reviewers or
/// a check wrote (`context`, and the part of the question that quotes them) is not searched for
/// them, because it names them only to say what the change is about or where a test failed;
/// touching them is caught from the diff. `.paja/models` is left out: Paja's own turn-limit
/// question names it as the place to raise a limit, which weakens no check.
const GUARD_NAMES: [&str; 3] = ["deny-list", "hook.rs", ".github/workflows"];

/// The guard file or rule `text` names, if any: a file of the standard, in either folder
/// ([`File::paths`]), or one of [`GUARD_NAMES`].
pub(super) fn names_a_guard(text: &str) -> Option<String> {
    let text = text.to_lowercase();
    File::paths()
        .into_iter()
        .find(|path| text.contains(path.as_str()))
        .or_else(|| {
            GUARD_NAMES
                .iter()
                .find(|g| text.contains(*g))
                .map(|g| (*g).to_string())
        })
}

#[cfg(test)]
mod tests {
    use super::{is_guard, names_a_guard, touched_guard};

    #[test]
    fn guard_names_are_found_in_any_case() {
        assert!(names_a_guard("Edit .PAJA/Checks to drop clippy").is_some());
        assert!(names_a_guard("Change the rule in crates/leima/src/hook.rs").is_some());
        assert!(names_a_guard("Edit .github/workflows/ci.yml").is_some());
        assert!(names_a_guard("Raise the forbid count in .paja/structure").is_some());
        assert!(names_a_guard("Use `Part of` for a bundle issue").is_none());
    }

    #[test]
    fn a_guard_in_the_diff_is_the_file_or_anything_in_its_folder() {
        for path in [
            ".paja/checks",
            ".paja/structure",
            ".paja/boundary",
            ".paja/protected",
            ".paja/models",
            ".paja/commands",
            "crates/leima/src/hook.rs",
            ".github/workflows/ci.yml",
            ".GitHub/Workflows/x.yml",
        ] {
            assert!(is_guard(path), "{path}");
        }
        for path in [
            ".paja/checks.bak",
            ".github/workflows",
            ".github/dependabot.yml",
            "src/hook.rs",
        ] {
            assert!(!is_guard(path), "{path}");
        }
    }

    #[test]
    fn only_lines_added_to_the_high_risk_paths_leave_the_arbiter_free_to_answer() {
        let stat = |entries: &[&str]| entries.join("\0") + "\0";
        // The high-risk diff of a branch with no line-end changes: its row of the whole diff.
        let touched = |entries: &[&str]| {
            let high_risk: Vec<&str> = entries
                .iter()
                .copied()
                .filter(|e| e.ends_with("\t.paja/high-risk"))
                .collect();
            touched_guard(&stat(entries), &stat(&high_risk)).map(str::to_string)
        };
        // Code, and paths added to `.paja/high-risk`: no second arbiter.
        assert_eq!(
            touched(&["12\t3\tsrc/lib.rs", "2\t0\t.paja/high-risk"]),
            None
        );
        // A path removed or changed there, any edit to another guard, or a binary one, is.
        for (entries, guard) in [
            (vec!["1\t1\t.paja/high-risk"], ".paja/high-risk"),
            (vec!["0\t4\t.paja/high-risk"], ".paja/high-risk"),
            (vec!["-\t-\t.paja/high-risk"], ".paja/high-risk"),
            (
                vec!["2\t0\t.paja/high-risk", "1\t0\t.paja/checks"],
                ".paja/checks",
            ),
            (
                vec!["9\t0\t.github/workflows/ci.yml"],
                ".github/workflows/ci.yml",
            ),
            (
                vec!["3\t0\tcrates/leima/src/hook.rs"],
                "crates/leima/src/hook.rs",
            ),
        ] {
            assert_eq!(touched(&entries).as_deref(), Some(guard), "{entries:?}");
        }
        assert_eq!(touched_guard("", ""), None);
    }

    #[test]
    fn line_ends_are_ignored_in_the_high_risk_paths_only() {
        let stat = |entry: &str| format!("{entry}\0");
        // Turned to CRLF with a path added: the diff without line ends shows only the addition.
        let (all, ignoring) = (stat("2\t1\t.paja/high-risk"), stat("1\t0\t.paja/high-risk"));
        assert_eq!(touched_guard(&all, &ignoring), None);
        // Line ends alone: no row at all once they are ignored.
        assert_eq!(touched_guard(&stat("3\t3\t.paja/high-risk"), ""), None);
        // Turned to CRLF with a path removed: still a removed line.
        let ignoring = stat("1\t2\t.paja/high-risk");
        assert_eq!(touched_guard(&all, &ignoring), Some(".paja/high-risk"));
        // Line ends alone in another guard are still a change to it.
        let checks = stat("2\t2\t.paja/checks");
        assert_eq!(touched_guard(&checks, ""), Some(".paja/checks"));
    }
}
