//! Vasara's files on the default branch: the check commands, the structure rules, and the
//! names of the files that configure the checks, which the hook keeps agents from writing.

use std::path::Path;

use super::{failed, lines, ok, show, warning, Check, Name, Part};
use crate::hook::PROTECTED_FILE;
use crate::mestari::HIGH_RISK_FILE;
use crate::structure::STRUCTURE_FILE;

const CHECKS: Name = (Part::Vasara, "checks");
const STRUCTURE: Name = (Part::Vasara, "structure");
const PROTECTED: Name = (Part::Vasara, "protected");

/// `.paja/protected` as `commit` has it: one Paja can't read stops every agent, and each name in
/// it must be high risk too, since in a sandbox, where the hook doesn't run, the reviewers are
/// the only guard of those files.
pub(super) fn protected(repo: &Path, commit: &str, rev: &str) -> Check {
    let read = show(repo, commit, PROTECTED_FILE).and_then(|text| {
        let missing = text.is_none();
        let names = crate::hook::parse_protected(text.as_deref()).map_err(|e| format!("{e:#}"))?;
        let high_risk = lines(&show(repo, commit, HIGH_RISK_FILE)?.unwrap_or_default());
        Ok((missing, names, high_risk))
    });
    let (missing, names, high_risk) = match read {
        Ok(read) => read,
        Err(err) => return failed(PROTECTED, err, format!("fix {PROTECTED_FILE} on {rev}")),
    };
    if missing {
        return ok(
            PROTECTED,
            format!(
                "no {PROTECTED_FILE} on {rev}: agents never write Rust's check configuration ({})",
                names.join(", ")
            ),
        );
    }
    let uncovered: Vec<&str> = names
        .iter()
        .filter(|name| {
            !high_risk
                .iter()
                .any(|p| crate::mestari::names_part(p, name))
        })
        .map(String::as_str)
        .collect();
    if uncovered.is_empty() {
        return ok(
            PROTECTED,
            format!(
                "{} name(s) in {PROTECTED_FILE} on {rev}, each high risk",
                names.len()
            ),
        );
    }
    warning(
        PROTECTED,
        format!(
            "{PROTECTED_FILE} on {rev} names {}, which {HIGH_RISK_FILE} doesn't cover, so in a \
             sandbox, where the hook doesn't run, a change to it gets one reviewer",
            uncovered.join(", ")
        ),
        format!("add each name as a line of its own to {HIGH_RISK_FILE} on the default branch"),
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
