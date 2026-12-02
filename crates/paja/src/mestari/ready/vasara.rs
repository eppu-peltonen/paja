//! Vasara's files on the default branch: the check commands, the structure rules and the safety
//! boundary.

use std::path::Path;

use super::{failed, lines, ok, show, warning, Check, Name, Part};
use crate::mestari::{boundary_list, is_high_risk, BOUNDARY_FILE, HIGH_RISK_FILE};
use crate::structure::STRUCTURE_FILE;

const CHECKS: Name = (Part::Vasara, "checks");
const STRUCTURE: Name = (Part::Vasara, "structure");
const BOUNDARY: Name = (Part::Vasara, "boundary");

/// The rules on the default branch beside the check commands: `.paja/structure`'s, then the
/// safety boundary's.
pub(super) fn rules(repo: &Path, commit: &str, rev: &str) -> [Check; 2] {
    [structure(repo, commit, rev), boundary(repo, commit, rev)]
}

/// `.paja/boundary` as `commit` has it: none means no change waits for the person, and every
/// entry it has must be high risk in `.paja/high-risk` there, so two reviewers read a change to
/// it before the person does.
fn boundary(repo: &Path, commit: &str, rev: &str) -> Check {
    let unreadable = |file: &str, err: String| {
        failed(
            BOUNDARY,
            format!("reading {file} on {rev}: {err}"),
            "check that the repository is intact (`git status`)",
        )
    };
    let list = match show(repo, commit, BOUNDARY_FILE) {
        Ok(file) => boundary_list(file.as_deref()),
        Err(err) => return unreadable(BOUNDARY_FILE, err),
    };
    if list.is_empty() {
        return ok(
            BOUNDARY,
            format!("no paths in {BOUNDARY_FILE} on {rev}, so no change waits for the person"),
        );
    }
    let high_risk = match show(repo, commit, HIGH_RISK_FILE) {
        Ok(file) => lines(&file.unwrap_or_default()),
        Err(err) => return unreadable(HIGH_RISK_FILE, err),
    };
    let open: Vec<&str> = list
        .iter()
        .filter(|entry| !is_high_risk(entry, &high_risk))
        .map(String::as_str)
        .collect();
    if open.is_empty() {
        return ok(
            BOUNDARY,
            format!(
                "{} path(s) in {BOUNDARY_FILE} on {rev} land only once the person approves",
                list.len()
            ),
        );
    }
    failed(
        BOUNDARY,
        format!(
            "{} in {BOUNDARY_FILE} on {rev} {} not high risk in {HIGH_RISK_FILE}",
            open.join(", "),
            if open.len() == 1 { "is" } else { "are" }
        ),
        format!("add each to {HIGH_RISK_FILE} on {rev}, commit and push"),
    )
}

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
fn structure(repo: &Path, commit: &str, rev: &str) -> Check {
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
