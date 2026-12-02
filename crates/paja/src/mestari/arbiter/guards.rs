//! The files and rules that judge a change ("guards"), and which of a change's edits to them
//! leave the arbiter unable to answer: a decision about them is a person's.

use crate::mestari::{CHECKS_FILE, HIGH_RISK_FILE, MODELS_FILE};

/// Files whose change would weaken the checks that judge a change: Vasara's commands, the
/// high-risk paths, the model and the programs each agent gets, and the deny-list hook. A path
/// that ends in `/` covers everything under it, such as the CI workflows a branch's own pull
/// request runs.
const GUARDS: [&str; 6] = [
    CHECKS_FILE,
    HIGH_RISK_FILE,
    MODELS_FILE,
    crate::hook::COMMANDS_FILE,
    "crates/paja/src/hook.rs",
    ".github/workflows/",
];

/// Whether the diff path `path` is one of [`GUARDS`].
fn is_guard(path: &str) -> bool {
    let path = path.to_lowercase();
    GUARDS.iter().any(|g| match g.strip_suffix('/') {
        Some(dir) => path.starts_with(&format!("{dir}/")),
        None => path == *g,
    })
}

/// The `git diff` arguments, before the range, whose output [`touched_guard`] reads. Line ends
/// don't count: a Windows checkout may commit a guard back with CRLF ones, which changes no line.
pub(super) const NUMSTAT: [&str; 5] = [
    "diff",
    "--numstat",
    "--no-renames",
    "--ignore-cr-at-eol",
    "-z",
];

/// The guard a change edits so that a person must decide anything about it, from the change's
/// [`NUMSTAT`] diff against the default branch: any change to a guard, except lines only
/// added to `.paja/high-risk`. Its lines are path prefixes, so a line added there only makes
/// more of the code need two reviewers, which weakens no check; a removed or changed line can.
pub(super) fn touched_guard(numstat: &str) -> Option<&str> {
    numstat.split('\0').find_map(|entry| {
        let mut fields = entry.splitn(3, '\t');
        let (_added, deleted, path) = (fields.next()?, fields.next()?, fields.next()?);
        let only_added = path == HIGH_RISK_FILE && deleted == "0";
        (is_guard(path) && !only_added).then_some(path)
    })
}

/// The files and rules that judge a change, named in Paja's own words of the question or in the
/// answer: a decision about them is a person's. What reviewers or a check wrote (`context`, and
/// the part of the question that quotes them) is not searched for them, because it names them
/// only to say what the change is about or where a test failed; touching them is caught from
/// the diff. `.paja/models` is left out: Paja's own turn-limit question names it as the place to
/// raise a limit, which weakens no check.
const GUARD_NAMES: [&str; 6] = [
    ".paja/checks",
    ".paja/high-risk",
    ".paja/commands",
    "deny-list",
    "hook.rs",
    ".github/workflows",
];

/// The guard file or rule `text` names, if any.
pub(super) fn names_a_guard(text: &str) -> Option<&'static str> {
    let text = text.to_lowercase();
    GUARD_NAMES.iter().copied().find(|g| text.contains(g))
}

#[cfg(test)]
mod tests {
    use super::{is_guard, names_a_guard, touched_guard};

    #[test]
    fn guard_names_are_found_in_any_case() {
        assert!(names_a_guard("Edit .PAJA/Checks to drop clippy").is_some());
        assert!(names_a_guard("Change the rule in crates/paja/src/hook.rs").is_some());
        assert!(names_a_guard("Edit .github/workflows/ci.yml").is_some());
        assert!(names_a_guard("Use `Part of` for a bundle issue").is_none());
    }

    #[test]
    fn a_guard_in_the_diff_is_the_file_or_anything_in_its_folder() {
        for path in [
            ".paja/checks",
            ".paja/models",
            ".paja/commands",
            "crates/paja/src/hook.rs",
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
        // Code, and paths added to `.paja/high-risk`: nothing for a person to decide.
        let added = stat(&["12\t3\tsrc/lib.rs", "2\t0\t.paja/high-risk"]);
        assert_eq!(touched_guard(&added), None);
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
                vec!["3\t0\tcrates/paja/src/hook.rs"],
                "crates/paja/src/hook.rs",
            ),
        ] {
            assert_eq!(touched_guard(&stat(&entries)), Some(guard), "{entries:?}");
        }
        assert_eq!(touched_guard(""), None);
    }
}
