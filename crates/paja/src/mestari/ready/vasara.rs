//! Vasara's files on the default branch: the check commands, the structure rules, the safety
//! boundary, the quick checks, and the names of the files that configure the checks, which the
//! hook keeps agents from writing.

use std::path::Path;

use leima::doctor::judge;
use leima::kaava::{is_high_risk, names_part, File, Folder, Kaava};

use super::{failed, ok, show, warning, Check, Name, Part, Status};

/// The standard parses on the default branch: `leima doctor`'s `standard` part.
const STANDARD: Name = (Part::Vasara, "standard");
/// The settings and workflows are high risk or protected: `leima doctor`'s `guarded` part.
const GUARDED: Name = (Part::Vasara, "guarded");
const CHECKS: Name = (Part::Vasara, "checks");
const STRUCTURE: Name = (Part::Vasara, "structure");
const BOUNDARY: Name = (Part::Vasara, "boundary");
pub(super) const SETUP: Name = (Part::Vasara, "setup");
const CI: Name = (Part::Vasara, "ci");

/// Whether Paja is set up for the repository: `commit` (the default branch, `rev` by name) has
/// `.paja/checks`. None when it is; else the warning that says a run sets it up first.
pub(super) fn set_up(repo: &Path, commit: &str, rev: &str) -> Option<Check> {
    let file = File::Checks.path_in(Folder::Paja);
    if !matches!(show(repo, commit, &file), Ok(None))
        || !matches!(
            show(repo, commit, &File::Checks.path_in(Folder::Leima)),
            Ok(None)
        )
    {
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

/// The standard as `commit` (the default branch, `rev` by name) has it, read once
/// ([`leima::kaava::read`]): whether it parses and whether the settings and workflows are
/// guarded, as `leima doctor` judges them ([`judge`]), then each of Vasara's files. A standard
/// that can't be read fails every file's check too.
pub(super) fn files(repo: &Path, commit: &str, rev: &str) -> Vec<Check> {
    let read = leima::kaava::read(repo, commit, rev);
    let standard = from_leima(STANDARD, judge::standard(rev, &read));
    let mut found = vec![standard.clone()];
    match read {
        Ok(kaava) => {
            found.push(guarded(repo, commit, &kaava));
            found.extend(
                [checks, structure, boundary, protected, quick].map(|check| check(&kaava, rev)),
            );
        }
        Err(_) => found.extend(
            [CHECKS, STRUCTURE, BOUNDARY, PROTECTED, QUICK].map(|name| Check {
                part: name.0,
                name: name.1.into(),
                ..standard.clone()
            }),
        ),
    }
    found
}

#[cfg(test)]
mod tests;

/// `leima doctor`'s finding as the check `name`: the decision stays Leima's, and Paja reports
/// it (a note is a warning).
fn from_leima(name: Name, finding: judge::Finding) -> Check {
    let status = match finding.status {
        judge::Status::Ok => Status::Ok,
        judge::Status::Note => Status::Warning,
        judge::Status::Failed => Status::Failed,
    };
    Check {
        part: name.0,
        name: name.1.into(),
        status,
        detail: finding.detail,
        fix: finding.fix,
    }
}

/// Whether the settings and the workflows on `commit` are high risk or protected, as `leima
/// doctor` judges it.
fn guarded(repo: &Path, commit: &str, kaava: &Kaava) -> Check {
    match leima::doctor::guarded_paths(repo, commit) {
        Ok(paths) => from_leima(GUARDED, judge::guarded(kaava, &paths)),
        Err(err) => failed(
            GUARDED,
            format!("{err:#}"),
            "check that the repository is intact (`git fsck`)",
        ),
    }
}

/// The boundary list: none means no change waits for the person, and every entry it has must
/// be high risk too, so two reviewers read a change to it before the person does.
fn boundary(kaava: &Kaava, rev: &str) -> Check {
    let (file, high) = (kaava.path(File::Boundary), kaava.path(File::HighRisk));
    let list = &kaava.boundary;
    if list.is_empty() {
        return ok(
            BOUNDARY,
            format!("no paths in {file} on {rev}, so no change waits for the person"),
        );
    }
    let open: Vec<&str> = list
        .iter()
        .filter(|entry| !is_high_risk(entry, &kaava.high_risk))
        .map(String::as_str)
        .collect();
    if open.is_empty() {
        return ok(
            BOUNDARY,
            format!(
                "{} path(s) in {file} on {rev} land only once the person approves",
                list.len()
            ),
        );
    }
    failed(
        BOUNDARY,
        format!(
            "{} in {file} on {rev} {} not high risk in {high}",
            open.join(", "),
            if open.len() == 1 { "is" } else { "are" }
        ),
        format!("add each to {high} on {rev}, commit and push"),
    )
}

const PROTECTED: Name = (Part::Vasara, "protected");

/// The protected names: each must be high risk too, since in a sandbox, where the hook doesn't
/// run, the reviewers are the only guard of those files.
fn protected(kaava: &Kaava, rev: &str) -> Check {
    let (file, high) = (kaava.path(File::Protected), kaava.path(File::HighRisk));
    let names = &kaava.protected;
    if !kaava.has(File::Protected) {
        return ok(
            PROTECTED,
            format!(
                "no {file} on {rev}: agents never write Rust's check configuration ({})",
                names.join(", ")
            ),
        );
    }
    let uncovered: Vec<&str> = names
        .iter()
        .filter(|name| !kaava.high_risk.iter().any(|p| names_part(p, name)))
        .map(String::as_str)
        .collect();
    if uncovered.is_empty() {
        return ok(
            PROTECTED,
            format!("{} name(s) in {file} on {rev}, each high risk", names.len()),
        );
    }
    warning(
        PROTECTED,
        format!(
            "{file} on {rev} names {}, which {high} doesn't cover, so in a sandbox, where the \
             hook doesn't run, a change to it gets one reviewer",
            uncovered.join(", ")
        ),
        format!("add each name as a line of its own to {high} on the default branch"),
    )
}

const QUICK: Name = (Part::Vasara, "quick");

/// The quick checks: a warning for each command that isn't a check too, since the stop hook
/// would hold builders to a check Vasara never runs.
fn quick(kaava: &Kaava, rev: &str) -> Check {
    let (file, checks) = (kaava.path(File::Quick), kaava.path(File::Checks));
    if !kaava.has(File::Quick) {
        return ok(
            QUICK,
            format!("no {file} on {rev}, so builders stop without the quick checks"),
        );
    }
    let commands = &kaava.quick;
    let extra: Vec<String> = commands
        .iter()
        .filter(|command| !kaava.checks.contains(command))
        .map(|command| format!("`{command}`"))
        .collect();
    if extra.is_empty() {
        return ok(
            QUICK,
            format!(
                "{} command(s) in {file} on {rev} run when a builder stops",
                commands.len()
            ),
        );
    }
    warning(
        QUICK,
        format!(
            "{} in {file} on {rev} {} not in {checks}, so builders are held to a check Vasara \
             doesn't run",
            extra.join(", "),
            if extra.len() == 1 { "is" } else { "are" }
        ),
        format!("add each to {checks}, or take it out of {file}, on {rev}"),
    )
}

/// The checks: a run needs a command.
fn checks(kaava: &Kaava, rev: &str) -> Check {
    let file = kaava.path(File::Checks);
    if !kaava.has(File::Checks) {
        // Only asked of a repository Paja is set up for ([`set_up`]).
        return failed(
            CHECKS,
            format!("Paja isn't set up for this repository yet: {file} isn't on {rev}"),
            "press Start in Paja Desk, or run `paja run`, which sets it up first",
        );
    }
    if kaava.checks.is_empty() {
        return failed(
            CHECKS,
            format!("{file} on {rev} has no commands"),
            "put one check command per line in it (for example `cargo test`), commit and push",
        );
    }
    ok(
        CHECKS,
        format!("{} command(s) in {file} on {rev}", kaava.checks.len()),
    )
}

/// The structure rules: none is a warning, since Paja then builds with no budgets.
fn structure(kaava: &Kaava, rev: &str) -> Check {
    let file = kaava.path(File::Structure);
    if kaava.has(File::Structure) {
        return ok(
            STRUCTURE,
            format!("{} rule(s) in {file} on {rev}", kaava.structure.len()),
        );
    }
    warning(
        STRUCTURE,
        format!(
            "no {file} on {rev}, so no change is held to file budgets or kept from adding \
             suppression comments"
        ),
        format!(
            "run `paja init --force` to propose one in a pull request (on an older setup it adds \
             {file} and takes the rules an older `paja init` wrote out of CLAUDE.md), or write it \
             by hand as docs/setup.md describes"
        ),
    )
}
