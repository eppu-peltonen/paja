//! The edge of `leima check`: the checkout it runs in, its git state, the commands run directly
//! there, and the stamp a passing commit gets.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use super::{Ended, Report, Shell};
use crate::git;

/// The most uncommitted paths the refusal names.
const DIRTY_SHOWN: usize = 5;

/// `leima check` in the checkout at `repo`: the commit checked out, or with `quick` the worktree
/// as it stands, judged by the standard on `base` (a ref), else on the default branch as last
/// fetched. Commands run directly in the checkout. A full check refuses uncommitted changes.
pub fn check(repo: &Path, base: Option<&str>, quick: bool) -> Result<Report> {
    let top = PathBuf::from(git::stdout_of(repo, &["rev-parse", "--show-toplevel"])?);
    let (commit, on) = match base {
        Some(rev) => (git::commit_of(&top, rev)?, rev.to_string()),
        None => git::default_branch(&top, None)?.with_context(|| {
            format!(
                "{} has no default branch to judge against (no origin/HEAD, origin/main or \
                 main); fetch it (`git fetch origin`), or name it with `--base <ref>`",
                top.display()
            )
        })?,
    };
    let kaava = crate::kaava::read(&top, &commit, &on)?;
    let head = git::commit_of(&top, "HEAD")?;
    let mut shell = Direct { dir: top.clone() };
    if quick {
        return super::quick(&top, &head, (&kaava, &on), &mut shell);
    }
    let dirty = status(&top)?;
    if !dirty.is_empty() {
        let shown: Vec<&str> = dirty.iter().take(DIRTY_SHOWN).map(String::as_str).collect();
        let more = dirty.len().saturating_sub(DIRTY_SHOWN);
        let more = if more > 0 {
            format!(" and {more} more")
        } else {
            String::new()
        };
        bail!(
            "{} has uncommitted changes ({}{more}), and `leima check` judges the commit, not \
             the worktree; commit or stash them, or run `leima check --quick` to judge the \
             worktree as it stands",
            top.display(),
            shown.join(", ")
        );
    }
    super::commit(&top, &head, (&kaava, &on), &mut shell, || {
        let changed = status(&top)?;
        let moved = !changed.is_empty() || git::commit_of(&top, "HEAD")? != head;
        Ok(moved.then_some(changed))
    })
}

/// `git status --porcelain` in `top`, a line each; git-ignored files don't count.
fn status(top: &Path) -> Result<Vec<String>> {
    let text = git::stdout_of(top, &["status", "--porcelain"])?;
    Ok(text.lines().map(str::to_string).collect())
}

/// Runs each command directly in the checkout `dir`, with a POSIX shell and no time limit.
struct Direct {
    dir: PathBuf,
}

impl Shell for Direct {
    fn run(&mut self, command: &str) -> Result<Ended> {
        eprintln!("leima: running `{command}`");
        let mut cmd = crate::platform::shell(command)?;
        cmd.current_dir(&self.dir)
            .stdin(std::process::Stdio::null());
        let output = crate::platform::output_until_stopped(&mut cmd)?;
        Ok(Ended::Exited(output))
    }
}

/// What a passing full check leaves in the repository's git directory: this commit passed,
/// under the standard on this commit of the default branch, at this time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Stamp {
    commit: String,
    standard: String,
    on: String,
    /// When it passed, in seconds since the Unix epoch.
    at: u64,
}

/// Write `report`'s stamp, it having passed at `at` (seconds since the Unix epoch), in the git
/// directory the checkout at `repo` shares with its repository's every worktree:
/// `leima/passed/<commit>`. Its path.
pub fn stamp(repo: &Path, report: &Report, at: u64) -> Result<PathBuf> {
    if !report.passed || report.quick {
        bail!("only a full `leima check` that passed is stamped");
    }
    let common = git::stdout_of(
        repo,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    let dir = Path::new(&common).join("leima").join("passed");
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let stamp = Stamp {
        commit: report.commit.clone(),
        standard: report.standard.clone(),
        on: report.on.clone(),
        at,
    };
    let path = dir.join(&report.commit);
    let text = serde_json::to_string(&stamp)?;
    std::fs::write(&path, text).with_context(|| {
        format!(
            "writing the stamp {}; check that the git directory is writable",
            path.display()
        )
    })?;
    Ok(path)
}

/// The standard's commit the stamp of `commit` names, when a full `leima check` passed on it in
/// the repository of the checkout `repo`; None when it has no stamp or one that can't be read,
/// which is the same as none: run the check again.
pub fn stamped(repo: &Path, commit: &str) -> Result<Option<String>> {
    let path = git::common_dir(repo)?
        .join("leima")
        .join("passed")
        .join(commit);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(None);
    };
    Ok(serde_json::from_str::<Stamp>(&text)
        .ok()
        .filter(|stamp| stamp.commit == commit)
        .map(|stamp| stamp.standard))
}
