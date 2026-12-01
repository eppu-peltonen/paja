//! Vasara's files on the default branch: the check commands and the structure rules.

use std::path::Path;

use super::{failed, lines, ok, show, warning, Check, Name, Part};
use crate::structure::STRUCTURE_FILE;

const CHECKS: Name = (Part::Vasara, "checks");
const STRUCTURE: Name = (Part::Vasara, "structure");

/// `.paja/checks` as `commit` (the default branch, `rev` by name) has it: a run needs a command.
pub(super) fn checks(repo: &Path, commit: &str, rev: &str) -> Check {
    let file = crate::mestari::CHECKS_FILE;
    match show(repo, commit, file) {
        Ok(Some(t)) if !lines(&t).is_empty() => ok(
            CHECKS,
            format!("{} command(s) in {file} on {rev}", lines(&t).len()),
        ),
        Ok(Some(_)) => failed(
            CHECKS,
            format!("{file} on {rev} has no commands"),
            "put one check command per line in it (for example `cargo test`), commit and push",
        ),
        Ok(None) => failed(
            CHECKS,
            format!("{file} is missing on {rev}"),
            "add it with one check command per line (for example `cargo test`), commit and push \
             it to the default branch",
        ),
        Err(err) => failed(
            CHECKS,
            format!("reading {file} on {rev}: {err}"),
            "check that the repository is intact (`git status`)",
        ),
    }
}

/// `.paja/structure` as `commit` has it: none is a warning, since Paja then builds with no
/// budgets; one Paja can't read stops every run.
pub(super) fn structure(repo: &Path, commit: &str, rev: &str) -> Check {
    match show(repo, commit, STRUCTURE_FILE) {
        Ok(None) => warning(
            STRUCTURE,
            format!(
                "no {STRUCTURE_FILE} on {rev}, so no change is held to file budgets or kept \
                 from adding suppression comments"
            ),
            format!(
                "run `paja init --force` to propose one in a pull request (on an older setup it \
                 adds {STRUCTURE_FILE} and the design rules), or write it by hand as \
                 docs/setup.md describes"
            ),
        ),
        Ok(Some(text)) => match crate::structure::parse(&text, rev) {
            Ok(rules) => ok(
                STRUCTURE,
                format!("{} rule(s) in {STRUCTURE_FILE} on {rev}", rules.len()),
            ),
            Err(err) => failed(
                STRUCTURE,
                format!("{err:#}"),
                format!("fix {STRUCTURE_FILE} on {rev}"),
            ),
        },
        Err(err) => failed(
            STRUCTURE,
            format!("reading {STRUCTURE_FILE} on {rev}: {err}"),
            "check that the repository is intact (`git status`)",
        ),
    }
}
