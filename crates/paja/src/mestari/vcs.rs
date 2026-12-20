//! What the round loop asks of the item's branch, in the loop's terms: the [`Vcs`] trait.
//! [`GitVcs`] (`vcs/git.rs`) answers it with git, and is the only code of the round loop that
//! knows a git argument or reads git's output; `vcs/fetch.rs` fetches the default branch's tip.
//! The round tests use an in-memory branch (`vcs/fake.rs`), so a round runs with no process.
//!
//! Used by: `mod`, `environment`, `land`, `resume`, `world`, and the steps outside the loop that
//! fetch the default branch or read a file from it.

use anyhow::Result;

use super::agent::{has_index_flags, hidden_by_flags};
use super::decide::CatchUp;
use crate::structure::{Judgement, Rule};

#[cfg(test)]
pub(super) mod fake;
mod fetch;
mod git;

pub(super) use fetch::{fetch_tip, read_from_base};
pub(super) use git::{
    branch_exists, checked_out_in_a_worktree, choose_lease, git, git_command, on_branch,
    rename_branch, GitVcs,
};
#[cfg(test)]
pub(super) use git::{review_diff, section_names};

/// The item's branch as the round loop sees it: its worktree, the commits on it, the default
/// branch it is judged against and the remote it lands on.
pub(super) trait Vcs {
    // What the branch is.

    /// The commit the branch is at.
    fn head(&self) -> Result<String>;
    /// Whether the branch has commits of its own since `base`.
    fn has_commits_since(&self, base: &str) -> Result<bool>;
    /// The commits the branch made since `from` along its own line (a merge is one entry, never
    /// the commits it brought in), oldest first, each as `<short id> <subject>`: the session's
    /// own commits on its branch (first parent only), so a merge it committed is one line and
    /// the default branch's commits it brought in are not listed.
    fn commits_since(&self, from: &str) -> Result<Vec<String>>;
    /// Whether the branch went on from `from` by plain commits: `from` is in its history and
    /// no merge commit came after it.
    fn plain_since(&self, from: &str) -> Result<bool>;
    /// Keep the owner's approval of `commit` where Leima counts it (`leima/approvals/`), and
    /// of its boundary change too with `boundary`.
    fn approve_as_owner(&self, commit: &str, boundary: bool) -> Result<()>;
    /// What in the worktree is changed or untracked, as `git status --porcelain` lines (each
    /// untracked file by name), with no leading space.
    fn changed(&self) -> Result<Vec<String>>;
    /// Whether nothing in the worktree is changed or untracked.
    fn clean(&self) -> Result<bool> {
        Ok(self.changed()?.is_empty())
    }
    /// The index with the flags it holds on each file.
    fn index(&self) -> Result<Index>;
    /// Whether a merge is under way in the worktree.
    fn merging(&self) -> bool;
    /// The files with unresolved merge conflicts.
    fn conflicted(&self) -> Result<Vec<String>>;
    /// The paths the change touches against `base` (from where the branch left it), both sides
    /// of a rename listed.
    fn touched(&self, base: &str) -> Result<Vec<String>>;
    /// The paths that differ between `base` and `commit` that `index` keeps outside a sparse
    /// checkout's cone.
    fn outside_cone(&self, index: &Index, base: &str, commit: &str) -> Result<Vec<String>>;
    /// The diff's summary and the diff `since` a commit, as a review prompt shows them, cut to
    /// whole files under `cap` characters with the rest named.
    fn review_diff(&self, since: Since, cap: usize) -> Result<String>;
    /// Vasara's structure rules judged on `commit`'s tracked files against `base`'s.
    fn structure(&self, rules: &[Rule], base: &str, commit: &str) -> Result<Judgement>;
    /// The commit the remote holds as `branch` (a full `refs/heads/` name), if it has one.
    fn remote_tip(&self, branch: &str) -> Result<Option<String>>;
    /// Whether the default branch `branch` on the remote has moved past what `judged` holds in
    /// a way `judged` can't merge with, so GitHub runs no CI on its pull request. A move that
    /// merges cleanly counts as not moved, and so does a fetch that fails.
    fn conflicts_past(&self, branch: &str, judged: &str) -> bool;
    /// Whether `ancestor` is in `commit`'s history.
    fn is_ancestor(&self, ancestor: &str, commit: &str) -> bool;

    // What the round does to it.

    /// Bring the latest tip of the default branch `branch` in: the branch already holds it,
    /// merged it, or the merge stopped on conflicts in the files named, left under way.
    fn catch_up(&self, branch: &str) -> Result<CatchUp>;
    /// Abort the merge under way.
    fn abort_merge(&self) -> Result<()>;
    /// Commit everything in the worktree with `message`.
    fn commit_all(&self, message: &str) -> Result<()>;
    /// Put the branch, the index and the worktree back at `commit`, the index rebuilt so no
    /// flag hides a file.
    fn put_back(&self, commit: &str) -> Result<()>;
    /// Start watching the repository's configuration while the branch's code runs.
    fn watch(&self) -> Result<Box<dyn Watch>>;
    /// Push `commit` to the remote as `branch` (a full `refs/heads/` name), with `lease` from
    /// [`choose_lease`].
    fn push(&self, commit: &str, branch: &str, lease: &str) -> Result<()>;
}

/// A watch on the repository's configuration ([`Vcs::watch`]).
pub(super) trait Watch {
    /// Fail when something changed the configuration since the watch began, naming `what` ran.
    fn check(&self, what: &str) -> Result<()>;
}

/// Where a reviewed diff starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Since<'a> {
    /// Where the branch left the default branch at `base`: the whole change.
    Base(&'a str),
    /// The commit a review read: only what came after it.
    Reviewed(&'a str),
}

/// The index of the worktree with each file's flags, compared whole: a change in any flag is a
/// change in the index.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct Index(String);

impl Index {
    /// Whether any file is marked assume-unchanged or skip-worktree.
    pub(super) fn has_flags(&self) -> bool {
        has_index_flags(&self.0)
    }

    /// The paths this index (taken before a rebuild) hid behind a flag that `rebuilt` doesn't
    /// put back: edits behind them were dropped by the rebuild.
    pub(super) fn hidden_beside(&self, rebuilt: &Index) -> Vec<String> {
        hidden_by_flags(&self.0, &rebuilt.0)
    }
}
