//! Portti in a session the person started (open mode): the bounds `leima hook` judges a call by
//! when no harness passed any. The root is the git worktree the session works in; the programs
//! and protected names come from the standard on the default branch ([`crate::kaava`]), which
//! the hook module can't read since it is below the reader.
//!
//! The hook runs on every tool call, so what it needs of the standard is kept in the git
//! directory, by the default branch's commit (`leima/standard/<commit>`), and read again only
//! when that commit changes.

use std::path::Path;

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

use crate::git;
use crate::hook::{Bounds, Open};

/// The bounds for a session whose working directory is `cwd`, an absolute path in a worktree.
pub fn bounds(cwd: &Path) -> Result<Bounds> {
    let setup = "start the session in a git worktree, or pass --root, --home and --programs as \
                 Mestari does";
    if !cwd.is_absolute() {
        bail!(
            "the session's working directory {} is not absolute; {setup}",
            cwd.display()
        );
    }
    let found = git::stdout_of(
        cwd,
        &[
            "rev-parse",
            "--path-format=absolute",
            "--show-toplevel",
            "--git-common-dir",
            "--symbolic-full-name",
            "HEAD",
        ],
    )
    .with_context(|| format!("finding the git worktree at {}; {setup}", cwd.display()))?;
    let found: Vec<&str> = found.lines().collect();
    let [top, common, head] = found[..] else {
        bail!(
            "git rev-parse printed {found:?} for the worktree at {}; {setup}",
            cwd.display()
        );
    };
    let top = Path::new(top);
    let Some((commit, on)) = git::default_branch(top, None)? else {
        bail!(
            "{} has no default branch (no origin/HEAD, origin/main or main), so the hook can't \
             read the standard; fetch it (`git fetch origin`)",
            top.display()
        );
    };
    if reads_own_branch(head, &on) {
        bail!(
            "the session is on {on}, the branch the hook reads its rules from, so a commit there \
             would change them; check out a branch of your own (`git switch -c <name>`) before \
             the session starts"
        );
    }
    let open = Open {
        branch: head.strip_prefix("refs/heads/").map(str::to_string),
        default_branch: git::default_branch_name(top)?,
    };
    let kept = standard(top, Path::new(common), &commit, &on)?;
    Bounds::open(top, kept.programs, kept.protected, open)
}

/// Whether the standard, read from the default branch found as `on` (a short name of
/// [`git::DEFAULT_REFS`]), comes from `head`, the branch checked out (`refs/heads/main` when
/// there is no remote-tracking ref): the session's own commits would then change its rules.
fn reads_own_branch(head: &str, on: &str) -> bool {
    git::DEFAULT_REFS
        .iter()
        .any(|(full, short)| *short == on && *full == head)
}

/// What the hook needs of the standard at one commit of the default branch.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Kept {
    /// The builder's programs, from the commands file.
    programs: Vec<String>,
    protected: Vec<String>,
}

/// [`Kept`] at `commit` (named `on` in errors), from the copy in the git directory `common` if
/// there is one, else read and kept there. A copy that can't be kept is read again next time.
fn standard(top: &Path, common: &Path, commit: &str, on: &str) -> Result<Kept> {
    let path = common.join("leima").join("standard").join(commit);
    let copy = std::fs::read_to_string(&path).ok();
    if let Some(kept) = copy.and_then(|text| serde_json::from_str(&text).ok()) {
        return Ok(kept);
    }
    let kaava = crate::kaava::read(top, commit, on)?;
    let kept = Kept {
        programs: kaava.commands.builder,
        protected: kaava.protected,
    };
    if let Some(dir) = path.parent() {
        let text = serde_json::to_string(&kept)?;
        let _ = std::fs::create_dir_all(dir).and_then(|()| std::fs::write(&path, text));
    }
    Ok(kept)
}

#[cfg(all(test, unix))]
mod tests;
