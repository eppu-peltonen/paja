//! Vasara's files on the default branch: the check commands, the structure rules, the safety
//! boundary, the quick checks, and the names of the files that configure the checks, which the
//! hook keeps agents from writing.

use std::path::Path;

use super::{failed, lines, ok, show, warning, Check, Name, Part};
use crate::hook::PROTECTED_FILE;
use crate::mestari::{
    boundary_list, is_high_risk, quick_commands, BOUNDARY_FILE, CHECKS_FILE, HIGH_RISK_FILE,
    QUICK_FILE,
};
use crate::structure::STRUCTURE_FILE;

const CHECKS: Name = (Part::Vasara, "checks");
const STRUCTURE: Name = (Part::Vasara, "structure");
const BOUNDARY: Name = (Part::Vasara, "boundary");
pub(super) const SETUP: Name = (Part::Vasara, "setup");
const CI: Name = (Part::Vasara, "ci");

/// Whether Paja is set up for the repository: `commit` (the default branch, `rev` by name) has
/// `.paja/checks`. None when it is; else the warning that says a run sets it up first.
pub(super) fn set_up(repo: &Path, commit: &str, rev: &str) -> Option<Check> {
    let file = crate::mestari::CHECKS_FILE;
    if !matches!(show(repo, commit, file), Ok(None)) {
        return None;
    }
    Some(warning(
        SETUP,
        format!("Paja isn't set up for this repository yet: {file} isn't on {rev}"),
        "press Start in Paja Desk, or run `paja run`: the run sets the repository up first, \
         opening Paja's setup pull request as `paja init` does and merging it once its CI \
         passes (`paja init` alone only opens it)",
    ))
}

/// How the repository's CI is set (`.paja/ci` as `commit` has it), and whether the workflow it
/// needs is there, asked through `gh_in_repo`.
pub(super) fn ci(
    repo: &Path,
    commit: &str,
    rev: &str,
    gh_in_repo: &dyn Fn(&[&str]) -> Result<String, String>,
) -> Check {
    let ci_file = crate::mestari::CI_FILE;
    let mode =
        show(repo, commit, ci_file).map(|t| crate::mestari::parse_ci(&t.unwrap_or_default()));
    let required = || match gh_in_repo(&["workflow", "list"]) {
        Ok(list) if !list.is_empty() => ok(CI, "a GitHub Actions workflow is set up"),
        Ok(_) => failed(
            CI,
            "the repository has no GitHub Actions workflow, so Paja would wait for CI that \
             never comes",
            format!(
                "add a workflow that runs the checks on pull requests, or put `none` in \
                 {ci_file} on the default branch"
            ),
        ),
        Err(err) => failed(
            CI,
            err,
            "check `gh auth status` and that `origin` is a GitHub repository you can reach",
        ),
    };
    match mode {
        Err(err) => failed(
            CI,
            format!("reading {ci_file} on {rev}: {err}"),
            "check that the repository is intact (`git status`)",
        ),
        Ok(Ok((crate::mestari::CiMode::None, _))) => ok(CI, format!("{ci_file} says none")),
        Ok(Ok((crate::mestari::CiMode::Required, _))) => required(),
        Ok(Err(why)) => failed(
            CI,
            format!("{ci_file} on {rev} {why}"),
            format!("fix {ci_file} on the default branch"),
        ),
    }
}

/// Each of Vasara's files as `commit` (the default branch, `rev` by name) has it.
pub(super) fn files(repo: &Path, commit: &str, rev: &str) -> [Check; 5] {
    [checks, structure, boundary, protected, quick].map(|check| check(repo, commit, rev))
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

const PROTECTED: Name = (Part::Vasara, "protected");

/// `.paja/protected` as `commit` has it: one Paja can't read stops every agent, and each name in
/// it must be high risk too, since in a sandbox, where the hook doesn't run, the reviewers are
/// the only guard of those files.
fn protected(repo: &Path, commit: &str, rev: &str) -> Check {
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

const QUICK: Name = (Part::Vasara, "quick");

/// `.paja/quick` as `commit` has it: a warning for each command that isn't in `.paja/checks`
/// too, since the stop hook would hold builders to a check Vasara never runs.
fn quick(repo: &Path, commit: &str, rev: &str) -> Check {
    let read = show(repo, commit, QUICK_FILE).and_then(|quick| {
        let checks = lines(&show(repo, commit, CHECKS_FILE)?.unwrap_or_default());
        Ok((quick, checks))
    });
    let (quick, checks) = match read {
        Ok(read) => read,
        Err(err) => {
            return failed(
                QUICK,
                format!("reading {QUICK_FILE} on {rev}: {err}"),
                "check that the repository is intact (`git status`)",
            )
        }
    };
    let Some(quick) = quick else {
        return ok(
            QUICK,
            format!("no {QUICK_FILE} on {rev}, so builders stop without the quick checks"),
        );
    };
    let commands = quick_commands(&quick);
    let extra: Vec<String> = commands
        .iter()
        .filter(|command| !checks.contains(command))
        .map(|command| format!("`{command}`"))
        .collect();
    if extra.is_empty() {
        return ok(
            QUICK,
            format!(
                "{} command(s) in {QUICK_FILE} on {rev} run when a builder stops",
                commands.len()
            ),
        );
    }
    warning(
        QUICK,
        format!(
            "{} in {QUICK_FILE} on {rev} {} not in {CHECKS_FILE}, so builders are held to a check \
             Vasara doesn't run",
            extra.join(", "),
            if extra.len() == 1 { "is" } else { "are" }
        ),
        format!("add each to {CHECKS_FILE}, or take it out of {QUICK_FILE}, on {rev}"),
    )
}

/// `.paja/checks` as `commit` (the default branch, `rev` by name) has it: a run needs a command.
fn checks(repo: &Path, commit: &str, rev: &str) -> Check {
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
        // Only asked of a repository Paja is set up for ([`set_up`]).
        Ok(None) => failed(
            CHECKS,
            format!("Paja isn't set up for this repository yet: {file} isn't on {rev}"),
            "press Start in Paja Desk, or run `paja run`, which sets it up first",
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
                 adds {STRUCTURE_FILE} and takes the rules an older `paja init` wrote out of \
                 CLAUDE.md), or write it by hand as \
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
