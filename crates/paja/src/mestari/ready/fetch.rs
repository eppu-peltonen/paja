//! The default branch as GitHub has it now: the check reads Paja's files from it, and a pull
//! request merged on GitHub (`paja init`'s, say) reaches this checkout only with a fetch.

use anyhow::Result;

use crate::ahjo::{self, Untampered};
use crate::mestari::vcs::fetch_tip;

/// [`ahjo::default_branch`] after fetching that branch from origin, so `origin/<branch>` is
/// GitHub's tip rather than whatever the last fetch left. GitHub is asked for the branch's name
/// once. When no `origin/...` names it yet (a renamed or never fetched default branch), all of
/// origin is fetched and the branch looked for again. A failed fetch (offline, say) leaves the
/// local copy, which the check goes on with.
pub(super) fn default_branch(proof: &Untampered) -> Result<Option<(String, String)>> {
    let found = match ahjo::default_branch(proof) {
        Ok(Some(found)) => found,
        missing => {
            if !fetch_all(proof) {
                return missing;
            }
            return ahjo::default_branch(proof);
        }
    };
    let Some(branch) = remote_branch(proof, &found.1) else {
        return Ok(Some(found));
    };
    if fetch_tip(proof.path(), &branch).is_err() {
        return Ok(Some(found));
    }
    // The ref just moved; `origin/HEAD` follows the branch it points at.
    let full = format!("refs/remotes/{}", found.1);
    Ok(Some(match ahjo::ref_commit(proof.path(), &full)? {
        Some(commit) => (commit, found.1),
        None => found,
    }))
}

/// `git fetch origin`; whether it succeeded.
fn fetch_all(proof: &Untampered) -> bool {
    ahjo::git_command()
        .arg("-C")
        .arg(proof.path())
        .args(["fetch", "-q", "origin"])
        .stdin(std::process::Stdio::null())
        .output()
        .is_ok_and(|out| out.status.success())
}

/// The branch on origin that `rev` (`origin/main`, or `origin/HEAD` and what it points at)
/// names; None for a local branch, which nothing fetches.
fn remote_branch(proof: &Untampered, rev: &str) -> Option<String> {
    let branch = rev.strip_prefix("origin/")?;
    if branch != "HEAD" {
        return Some(branch.to_string());
    }
    let out = ahjo::git_command()
        .arg("-C")
        .arg(proof.path())
        .args(["symbolic-ref", "--short", "refs/remotes/origin/HEAD"])
        .output()
        .ok()?;
    let target = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success())
        .then(|| target.strip_prefix("origin/").map(str::to_string))
        .flatten()
}
