//! [`GitVcs`]: the item's branch answered with git, and the git the steps around the round
//! loop run on a checkout (its branches, and what a push expects to find on origin).

use std::path::Path;
use std::process::Command;

use anyhow::{bail, Context, Result};

use super::fetch::fetch_tip;
use super::{Index, Since, Vcs, Watch};
use crate::ahjo::{self, Env};
use crate::mestari::agent::{outside_the_cone, put_back, GitGuard};
use crate::mestari::decide::CatchUp;
use crate::mestari::lines;
use crate::structure::{Judgement, Rule};

/// Git as Mestari runs it, with Mestari's own credentials. Code run in a worktree could plant
/// hooks or a file-system monitor for it to run, so those are always off; [`GitGuard`] catches
/// the rest of a planted configuration.
pub(in crate::mestari) fn git_command() -> Command {
    ahjo::git_command()
}

/// Run git in `dir` and give back what it printed, trimmed; an error names the command, the
/// directory and what git said.
pub(in crate::mestari) fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let output = git_command()
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .context("running git (is it installed?)")?;
    if !output.status.success() {
        bail!(
            "git {} failed in {}: {}",
            args.join(" "),
            dir.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// The item's environment `env` in the checkout `repo`, as the round loop asks it.
pub(in crate::mestari) struct GitVcs<'a> {
    repo: &'a Path,
    env: &'a Env,
}

impl<'a> GitVcs<'a> {
    pub(in crate::mestari) fn new(repo: &'a Path, env: &'a Env) -> Self {
        GitVcs { repo, env }
    }

    fn git(&self, args: &[&str]) -> Result<String> {
        git(&self.env.path, args)
    }
}

impl Watch for GitGuard {
    fn check(&self, what: &str) -> Result<()> {
        GitGuard::check(self, what)
    }
}

impl Vcs for GitVcs<'_> {
    fn head(&self) -> Result<String> {
        self.git(&["rev-parse", "HEAD"])
    }

    fn has_commits_since(&self, base: &str) -> Result<bool> {
        Ok(self.git(&["rev-list", "--count", &format!("{base}..HEAD")])? != "0")
    }

    fn commits_since(&self, from: &str) -> Result<Vec<String>> {
        commits_since(&self.env.path, from)
    }

    fn plain_since(&self, from: &str) -> Result<bool> {
        Ok(self.is_ancestor(from, "HEAD")
            && self
                .git(&["rev-list", "--merges", &format!("{from}..HEAD")])?
                .is_empty())
    }

    fn approve_as_owner(&self, commit: &str, boundary: bool) -> Result<()> {
        let at = crate::events::now_ms() / 1000;
        leima::review::approve(self.repo, commit, false, at)?;
        if boundary {
            leima::review::approve(self.repo, commit, true, at)?;
        }
        Ok(())
    }

    fn changed(&self) -> Result<Vec<String>> {
        // Each untracked file by name, not its folder; `git` trims the output, so every line is.
        let out = self.git(&["status", "--porcelain", "--untracked-files=all"])?;
        Ok(out.lines().map(|l| l.trim_start().to_string()).collect())
    }

    fn index(&self) -> Result<Index> {
        self.git(&["ls-files", "-v"]).map(Index)
    }

    fn merging(&self) -> bool {
        self.git(&["rev-parse", "-q", "--verify", "MERGE_HEAD"])
            .is_ok()
    }

    fn conflicted(&self) -> Result<Vec<String>> {
        Ok(lines(&self.git(&[
            "diff",
            "--name-only",
            "--diff-filter=U",
        ])?))
    }

    fn touched(&self, base: &str) -> Result<Vec<String>> {
        // --no-renames lists both sides of a rename, so moving a high-risk file keeps it high risk.
        let changed = self.git(&[
            "diff",
            "--name-only",
            "--no-renames",
            // NUL-separated paths are never quoted, whatever characters they hold.
            "-z",
            &format!("{base}...HEAD"),
        ])?;
        Ok(changed
            .split('\0')
            .filter(|path| !path.is_empty())
            .map(str::to_string)
            .collect())
    }

    fn outside_cone(&self, index: &Index, base: &str, commit: &str) -> Result<Vec<String>> {
        let changed = self.git(&["diff", "--name-only", base, commit])?;
        Ok(outside_the_cone(&index.0, &changed))
    }

    fn review_diff(&self, since: Since, cap: usize) -> Result<String> {
        let range = match since {
            Since::Base(base) => format!("{base}...HEAD"),
            Since::Reviewed(commit) => format!("{commit}..HEAD"),
        };
        review_diff(&self.env.path, &range, cap)
    }

    fn structure(&self, rules: &[Rule], base: &str, commit: &str) -> Result<Judgement> {
        // Judged by the commit's tracked files, read from git, so no code of the branch runs.
        crate::structure::check_commit(&self.env.path, rules, base, commit)
    }

    fn remote_tip(&self, branch: &str) -> Result<Option<String>> {
        let listed = self.git(&["ls-remote", "--heads", "origin", branch])?;
        // `ls-remote` matches patterns by trailing path parts, so only the exact refname counts.
        Ok(listed.lines().find_map(|line| {
            let (sha, name) = line.split_once('\t')?;
            (name.trim() == branch).then(|| sha.trim().to_string())
        }))
    }

    fn conflicts_past(&self, branch: &str, judged: &str) -> bool {
        let Ok(tip) = fetch_tip(self.repo, branch) else {
            return false;
        };
        conflicts_past(self.repo, &tip, judged)
    }

    fn is_ancestor(&self, ancestor: &str, commit: &str) -> bool {
        self.git(&["merge-base", "--is-ancestor", ancestor, commit])
            .is_ok()
    }

    fn catch_up(&self, branch: &str) -> Result<CatchUp> {
        catch_up(self, branch)
    }

    fn abort_merge(&self) -> Result<()> {
        self.git(&["merge", "--abort"]).map(drop)
    }

    fn commit_all(&self, message: &str) -> Result<()> {
        self.git(&["add", "-A"])?;
        self.git(&["commit", "-q", "-m", message]).map(drop)
    }

    fn put_back(&self, commit: &str) -> Result<()> {
        put_back(self.env, commit)
    }

    fn watch(&self) -> Result<Box<dyn Watch>> {
        Ok(Box::new(GitGuard::new(&self.env.path)?))
    }

    fn push(&self, commit: &str, branch: &str, lease: &str) -> Result<()> {
        self.git(&[
            "push",
            "-q",
            // No `-u`: that would write the branch into the shared git configuration, which
            // other runs' guards watch.
            "origin",
            &format!("{commit}:{branch}"),
            lease,
        ])
        .map(drop)
    }
}

/// Merge the latest `branch` into the environment's branch, so Vasara's checks, the
/// reviewers and CI judge the change as it would land, and a stale branch never reaches the
/// pull request.
fn catch_up(vcs: &GitVcs, branch: &str) -> Result<CatchUp> {
    let env = vcs.env;
    // A merge an earlier round left unfinished starts over.
    if vcs.merging() {
        vcs.abort_merge()?;
    }
    let tip = fetch_tip(vcs.repo, branch).with_context(|| {
        format!("fetching origin/{branch}; check the network and that `origin` is the GitHub repository")
    })?;
    if vcs.is_ancestor(&tip, "HEAD") {
        return Ok(CatchUp::Current(tip));
    }
    // The person's identity when git has one, so the merge commit is theirs like the build.
    let mut args: Vec<&str> = Vec::new();
    if vcs.git(&["config", "user.email"]).is_err() {
        args.extend([
            "-c",
            "user.name=Paja",
            "-c",
            "user.email=paja@example.invalid",
        ]);
    }
    let message = format!("Merge {branch} into {}", env.branch);
    args.extend(["merge", "-q", "--no-edit", "-m", &message, &tip]);
    match vcs.git(&args) {
        Ok(_) => Ok(CatchUp::Merged(tip)),
        Err(err) => {
            let files = vcs.conflicted()?;
            if files.is_empty() {
                if vcs.merging() {
                    let _ = vcs.abort_merge();
                }
                return Err(err.context(format!("merging origin/{branch} into {}", env.branch)));
            }
            Ok(CatchUp::Conflict(files))
        }
    }
}

/// `git diff --stat` and the diff for `range`, as the review prompt shows them. Above `cap`
/// characters, whole files are included in order until the next would pass it, and the rest
/// are named for the reviewer to read itself.
pub(in crate::mestari) fn review_diff(dir: &Path, range: &str, cap: usize) -> Result<String> {
    // Renames pinned on, so the names and the sections below agree whatever the machine's git
    // configuration says.
    let flags = [
        "-c",
        "diff.renames=true",
        "diff",
        "--no-ext-diff",
        "--no-textconv",
    ];
    let run = |extra: &[&str]| {
        let mut args = flags.to_vec();
        args.extend_from_slice(extra);
        args.push(range);
        git(dir, &args)
    };
    let stat = run(&["--stat"])?;
    let full = run(&[])?;
    let mut text = format!("Diff stat for `{range}`:\n\n{stat}\n\n");
    if full.chars().count() <= cap {
        text.push_str(&format!("The diff:\n\n{full}"));
        return Ok(text);
    }
    // The names come from git itself (`-z`: no quoting, any character in a path), in the order
    // the diff lists its files.
    let names = run(&["--name-only", "-z"])?;
    let names: Vec<&str> = names.split('\0').filter(|n| !n.is_empty()).collect();
    let mut shown = String::new();
    let mut used = 0usize;
    let mut skipped = Vec::new();
    let mut cut = None;
    let mut files: Vec<String> = Vec::new();
    for line in full.lines() {
        if line.starts_with("diff --git ") || files.is_empty() {
            files.push(String::new());
        }
        let last = files.last_mut().expect("a file was just pushed");
        last.push_str(line);
        last.push('\n');
    }
    let labels = section_names(&names, &files);
    let mut full_so_far = false;
    for (index, file) in files.iter().enumerate() {
        let name = labels[index];
        let size = file.chars().count();
        if !full_so_far && used + size <= cap {
            shown.push_str(file);
            used += size;
        } else {
            // Once one file doesn't fit, the later ones are left out too, so the diff shown
            // is a prefix of the whole.
            if !full_so_far && shown.is_empty() {
                // The first file alone is over the cap: show its head, cut at the cap.
                shown = file.chars().take(cap).collect();
                cut = Some(name);
            }
            full_so_far = true;
            skipped.push(format!("{name} ({} lines)", file.lines().count()));
        }
    }
    let note = match cut {
        Some(name) => format!(
            "The first file, {name}, is over the cap by itself, so only its first {cap} \
             characters are here. "
        ),
        None => String::new(),
    };
    text.push_str(&format!(
        "The diff is over {cap} characters, so only its first files are here. {note}\n\n{shown}\n\
         Not shown (or cut), because of the size cap; you must read these files yourself (`git \
         diff {range} -- <file>`): {}\n",
        skipped.join(", ")
    ));
    Ok(text)
}

/// The name of each of the diff's `files` (one section per file): `names`, from `git diff
/// --name-only -z`, matched by position. Should git ever list a different number of them, each
/// section is named by its own `diff --git` line instead, which may be quoted or ambiguous for
/// odd paths but never names another file.
pub(in crate::mestari) fn section_names<'a>(
    names: &[&'a str],
    files: &'a [String],
) -> Vec<&'a str> {
    if names.len() == files.len() {
        return names.to_vec();
    }
    files
        .iter()
        .map(|file| {
            file.lines()
                .next()
                .and_then(|l| l.strip_prefix("diff --git "))
                .unwrap_or("(unknown file)")
        })
        .collect()
}

/// The `--force-with-lease` for pushing `judged` to `refname`, decided from what origin has
/// right now (`remote`), never from the local remote-tracking ref, which can be stale (GitHub
/// deleted the branch when an earlier run of this item landed), missing (another checkout
/// pushed it) or moved by any `git fetch`:
///
/// - no such branch: expect none;
/// - a commit `judged` already holds (`holds`; an earlier round's push the change builds on),
///   or the commit Paja itself last pushed for this item (`pushed`, its latest `run.pushed`; a
///   round that rewrote it):
///   expect that commit, since overwriting it loses nothing of anyone else's;
/// - anything else, a commit this repository may not even have: `None`, and nothing is pushed.
///
/// The remote checks the expected value during the push, so a branch that moves after this look
/// is refused too.
pub(in crate::mestari) fn choose_lease(
    refname: &str,
    remote: Option<&str>,
    holds: bool,
    pushed: Option<&str>,
) -> Option<String> {
    match remote {
        None => Some(format!("--force-with-lease={refname}:")),
        Some(sha) if holds || pushed == Some(sha) => {
            Some(format!("--force-with-lease={refname}:{sha}"))
        }
        Some(_) => None,
    }
}

/// Whether the worktree `dir` has `branch` checked out.
pub(in crate::mestari) fn on_branch(dir: &Path, branch: &str) -> bool {
    let head = git(dir, &["symbolic-ref", "-q", "HEAD"]);
    let wanted = format!("refs/heads/{branch}");
    head.as_deref().is_ok_and(|head| head.trim() == wanted)
}

/// Whether the checkout `repo` has a local branch `branch`.
pub(in crate::mestari) fn branch_exists(repo: &Path, branch: &str) -> bool {
    git(
        repo,
        &[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("refs/heads/{branch}"),
        ],
    )
    .is_ok()
}

/// Rename the branch `from` of the checkout `repo` to `to`.
pub(in crate::mestari) fn rename_branch(repo: &Path, from: &str, to: &str) -> Result<()> {
    git(repo, &["branch", "-m", from, to]).map(drop)
}

/// Whether a worktree of the checkout `repo` has `branch` checked out.
pub(in crate::mestari) fn checked_out_in_a_worktree(repo: &Path, branch: &str) -> Result<bool> {
    let worktrees = git(repo, &["worktree", "list", "--porcelain"])?;
    let wanted = format!("branch refs/heads/{branch}");
    Ok(worktrees.lines().any(|line| line.trim() == wanted))
}

/// The commits the branch checked out in `dir` made since `from` along its own line (first
/// parent only: a merge is one entry, never the commits it brought in), oldest first, each as
/// `<short id> <subject>`.
fn commits_since(dir: &Path, from: &str) -> Result<Vec<String>> {
    let range = format!("{from}..HEAD");
    let out = git(
        dir,
        &[
            "log",
            "--first-parent",
            "--reverse",
            "--format=%h %s",
            &range,
        ],
    )?;
    Ok(out.lines().map(str::to_string).collect())
}

/// Whether the default branch's `tip` has moved past `judged` in a way `judged` can't merge
/// with (`git merge-tree --write-tree`). A git too old for `--write-tree` counts any move.
fn conflicts_past(repo: &Path, tip: &str, judged: &str) -> bool {
    if git(repo, &["merge-base", "--is-ancestor", tip, judged]).is_ok() {
        return false;
    }
    let merged = git_command()
        .arg("-C")
        .arg(repo)
        .args(["merge-tree", "--write-tree", tip, judged])
        .output();
    // 0: merges cleanly; 1: conflicts; anything else: no answer, so the move counts.
    !matches!(merged.map(|out| out.status.code()), Ok(Some(0)))
}

#[cfg(test)]
mod tests {
    /// Only a move of the default branch that the change can't merge with counts: GitHub runs
    /// CI on a pull request whose base merely moved on, so missing checks there are only late.
    #[test]
    fn only_a_default_branch_the_change_conflicts_with_counts_as_moved_past_it() {
        use std::process::Command;
        // A git older than 2.38 has no `merge-tree --write-tree`, and counts any move.
        let usage = Command::new("git")
            .args(["merge-tree", "-h"])
            .output()
            .unwrap();
        if !String::from_utf8_lossy(&usage.stdout).contains("--write-tree") {
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path();
        let run = |args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(repo)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {out:?}");
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        let commit = |file: &str, text: &str| {
            std::fs::write(repo.join(file), text).unwrap();
            run(&["add", file]);
            run(&["commit", "-qm", file]);
            run(&["rev-parse", "HEAD"])
        };
        run(&["init", "-q", "-b", "main"]);
        let base = commit("a.txt", "base\n");
        let judged = commit("a.txt", "change\n");
        assert!(!super::conflicts_past(repo, &base, &judged));
        run(&["checkout", "-q", "-b", "moved", &base]);
        let clean = commit("b.txt", "elsewhere\n");
        assert!(!super::conflicts_past(repo, &clean, &judged));
        let conflicting = commit("a.txt", "conflicting\n");
        assert!(super::conflicts_past(repo, &conflicting, &judged));
    }

    /// A merge of the default branch the builder committed is one of its commits; the commits
    /// the merge brought in are not, so the next session is never told it made them.
    #[test]
    fn the_commits_since_a_round_began_follow_the_branchs_own_line() {
        use std::process::Command;
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path();
        let run = |args: &[&str]| {
            let out = Command::new("git")
                .arg("-C")
                .arg(repo)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {out:?}");
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        let commit = |subject: &str| {
            std::fs::write(repo.join(format!("{subject}.txt")), subject).unwrap();
            run(&["add", "."]);
            run(&["commit", "-qm", subject]);
            run(&["rev-parse", "HEAD"])
        };
        run(&["init", "-q", "-b", "main"]);
        let base = commit("base");
        run(&["checkout", "-q", "-b", "work"]);
        commit("b1");
        run(&["checkout", "-q", "main"]);
        commit("m1");
        commit("m2");
        run(&["checkout", "-q", "work"]);
        run(&["merge", "-q", "--no-ff", "main", "-m", "merge"]);
        commit("b2");
        let commits = super::commits_since(repo, &base).unwrap();
        let subjects: Vec<&str> = commits
            .iter()
            .map(|c| c.split_once(' ').unwrap().1)
            .collect();
        assert_eq!(subjects, ["b1", "merge", "b2"], "{commits:?}");
        assert!(
            !commits.iter().any(|c| c.contains("m1") || c.contains("m2")),
            "{commits:?}"
        );
    }
}
