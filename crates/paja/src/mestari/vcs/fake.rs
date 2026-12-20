//! An in-memory branch for the round tests: a list of commits, each with the paths it changed
//! (and, for Vasara's structure rules, how many lines the files it wrote hold), the default
//! branch's tip on the remote, and whether merging that tip in conflicts. It models
//! only what the round loop reads; it is not a git, and a test that needs real merge behaviour
//! stays a smoke test.

use std::cell::RefCell;
use std::collections::BTreeMap;

use anyhow::{bail, Result};

use super::{Index, Since, Vcs, Watch};
use crate::mestari::decide::CatchUp;
use crate::structure::{Judgement, Rule};

/// One commit on the branch.
#[derive(Debug, Clone)]
struct Commit {
    id: String,
    /// The paths it changed; none for a merge.
    paths: Vec<String>,
    /// The default branch's tip a merge commit brought in.
    merged: Option<String>,
    /// The files it wrote, by how many lines each holds, for Vasara's structure rules.
    sizes: Vec<(String, usize)>,
}

#[derive(Debug, Default)]
struct Branch {
    /// Oldest first; the first is the default branch's commit the branch started from.
    commits: Vec<Commit>,
    /// The default branch's tip on the remote.
    tip: String,
    /// The files merging the tip in conflicts on; none when it merges cleanly.
    conflicts: Vec<String>,
    /// A merge under way, with the files still in conflict.
    merging: Option<Vec<String>>,
    /// Paths changed in the worktree and not committed.
    uncommitted: Vec<String>,
    /// What was pushed, as (commit, branch).
    pushed: Vec<(String, String)>,
    /// How many commits were made, for the next one's id.
    made: usize,
}

impl Branch {
    fn head(&self) -> &str {
        &self.commits.last().expect("a branch has its base").id
    }

    /// Where `commit` entered the branch's history: the commit itself, or the merge that
    /// brought it in as the default branch's tip. None when the branch doesn't hold it.
    fn at(&self, commit: &str) -> Option<usize> {
        let commit = if commit == "HEAD" {
            self.head()
        } else {
            commit
        };
        self.commits
            .iter()
            .position(|c| c.id == commit || c.merged.as_deref() == Some(commit))
    }

    fn since(&self, commit: &str) -> Result<&[Commit]> {
        match self.at(commit) {
            Some(at) => Ok(&self.commits[at + 1..]),
            None => bail!("the fake branch doesn't hold {commit}"),
        }
    }

    fn add(&mut self, paths: Vec<String>, merged: Option<String>) -> String {
        self.made += 1;
        let id = format!("c{}", self.made);
        self.commits.push(Commit {
            id: id.clone(),
            paths,
            merged,
            sizes: Vec::new(),
        });
        id
    }

    /// The files `commit` holds (path to text), as the commits up to it wrote them.
    fn files_at(&self, commit: &str) -> Result<BTreeMap<String, String>> {
        let Some(at) = self.at(commit) else {
            bail!("the fake branch doesn't hold {commit}");
        };
        let written = self.commits[..=at].iter().flat_map(|c| c.sizes.iter());
        Ok(written
            .map(|(path, lines)| (path.clone(), "line\n".repeat(*lines)))
            .collect())
    }
}

/// The in-memory branch, started from the default branch's commit `base`.
#[derive(Debug, Default)]
pub(in crate::mestari) struct FakeVcs {
    branch: RefCell<Branch>,
    /// The owner's approvals kept: each commit, and whether of its boundary change too.
    owner: RefCell<Vec<(String, bool)>>,
}

impl FakeVcs {
    pub(in crate::mestari) fn new(base: &str) -> Self {
        Self::with_files(base, &[])
    }

    /// [`FakeVcs::new`], with the default branch's commit `base` holding `files`, each a path
    /// and how many lines it has.
    pub(in crate::mestari) fn with_files(base: &str, files: &[(&str, usize)]) -> Self {
        let base = Commit {
            id: base.to_string(),
            paths: Vec::new(),
            merged: None,
            sizes: sized(files),
        };
        FakeVcs {
            branch: RefCell::new(Branch {
                commits: vec![base.clone()],
                tip: base.id,
                ..Branch::default()
            }),
            owner: RefCell::default(),
        }
    }

    /// The owner's approvals kept, as [`Vcs::approve_as_owner`] got them.
    pub(in crate::mestari) fn owner_approvals(&self) -> Vec<(String, bool)> {
        self.owner.borrow().clone()
    }

    /// The builder commits a change to `paths`; its id.
    pub(in crate::mestari) fn commit(&self, paths: &[&str]) -> String {
        let paths = paths.iter().map(|p| p.to_string()).collect();
        self.branch.borrow_mut().add(paths, None)
    }

    /// The builder commits `files`, each a path and how many lines it has now; its id.
    pub(in crate::mestari) fn commit_sized(&self, files: &[(&str, usize)]) -> String {
        let paths: Vec<&str> = files.iter().map(|(path, _)| *path).collect();
        let id = self.commit(&paths);
        let mut branch = self.branch.borrow_mut();
        branch.commits.last_mut().expect("just committed").sizes = sized(files);
        id
    }

    /// Something writes `path` in the worktree and doesn't commit it.
    pub(in crate::mestari) fn write(&self, path: &str) {
        self.branch.borrow_mut().uncommitted.push(path.to_string());
    }

    /// The default branch moved on to `tip`, and merging it in conflicts on `conflicts`.
    pub(in crate::mestari) fn move_default_branch(&self, tip: &str, conflicts: &[&str]) {
        let mut branch = self.branch.borrow_mut();
        branch.tip = tip.to_string();
        branch.conflicts = conflicts.iter().map(|c| c.to_string()).collect();
    }

    /// The builder resolves the merge under way and commits it.
    pub(in crate::mestari) fn resolve(&self) {
        let mut branch = self.branch.borrow_mut();
        if branch.merging.take().is_some() {
            branch.conflicts.clear();
            let tip = branch.tip.clone();
            branch.add(Vec::new(), Some(tip));
        }
    }

    /// What was pushed, as (commit, branch), oldest first.
    pub(in crate::mestari) fn pushed(&self) -> Vec<(String, String)> {
        self.branch.borrow().pushed.clone()
    }
}

fn sized(files: &[(&str, usize)]) -> Vec<(String, usize)> {
    let sized = files.iter().map(|(path, lines)| (path.to_string(), *lines));
    sized.collect()
}

/// A watch that never sees a change.
struct Unwatched;

impl Watch for Unwatched {
    fn check(&self, _what: &str) -> Result<()> {
        Ok(())
    }
}

impl Vcs for FakeVcs {
    fn head(&self) -> Result<String> {
        Ok(self.branch.borrow().head().to_string())
    }

    fn has_commits_since(&self, base: &str) -> Result<bool> {
        Ok(!self.branch.borrow().since(base)?.is_empty())
    }

    // A merge is already one commit of the branch here, as `--first-parent` gives.
    fn commits_since(&self, from: &str) -> Result<Vec<String>> {
        let branch = self.branch.borrow();
        Ok(branch.since(from)?.iter().map(|c| c.id.clone()).collect())
    }

    fn plain_since(&self, from: &str) -> Result<bool> {
        let branch = self.branch.borrow();
        Ok(branch.at(from).is_some() && branch.since(from)?.iter().all(|c| c.merged.is_none()))
    }

    fn approve_as_owner(&self, commit: &str, boundary: bool) -> Result<()> {
        self.owner.borrow_mut().push((commit.to_string(), boundary));
        Ok(())
    }

    fn changed(&self) -> Result<Vec<String>> {
        let branch = self.branch.borrow();
        Ok(branch
            .uncommitted
            .iter()
            .map(|p| format!("?? {p}"))
            .collect())
    }

    fn index(&self) -> Result<Index> {
        Ok(Index::default())
    }

    fn merging(&self) -> bool {
        self.branch.borrow().merging.is_some()
    }

    fn conflicted(&self) -> Result<Vec<String>> {
        Ok(self.branch.borrow().merging.clone().unwrap_or_default())
    }

    fn touched(&self, base: &str) -> Result<Vec<String>> {
        let branch = self.branch.borrow();
        let mut paths: Vec<String> = branch
            .since(base)?
            .iter()
            .flat_map(|c| c.paths.clone())
            .collect();
        paths.sort();
        paths.dedup();
        Ok(paths)
    }

    fn outside_cone(&self, _index: &Index, _base: &str, _commit: &str) -> Result<Vec<String>> {
        Ok(Vec::new())
    }

    fn review_diff(&self, since: Since, _cap: usize) -> Result<String> {
        let from = match since {
            Since::Base(commit) | Since::Reviewed(commit) => commit,
        };
        let paths = self.touched(from)?;
        Ok(format!("The diff since {from}: {}", paths.join(", ")))
    }

    fn structure(&self, rules: &[Rule], base: &str, commit: &str) -> Result<Judgement> {
        if rules.is_empty() {
            return Ok(Judgement::default());
        }
        let branch = self.branch.borrow();
        let (before, now) = (branch.files_at(base)?, branch.files_at(commit)?);
        Ok(crate::structure::judge(rules, &before, &now))
    }

    fn remote_tip(&self, branch: &str) -> Result<Option<String>> {
        let pushed = &self.branch.borrow().pushed;
        Ok(pushed
            .iter()
            .rev()
            .find(|(_, b)| b == branch)
            .map(|(c, _)| c.clone()))
    }

    // The fake holds no file contents, so any move counts as one the branch conflicts with.
    fn conflicts_past(&self, _branch: &str, judged: &str) -> bool {
        let branch = self.branch.borrow();
        let held = branch.at(judged).zip(branch.at(&branch.tip));
        !held.is_some_and(|(judged, tip)| tip <= judged)
    }

    fn is_ancestor(&self, ancestor: &str, commit: &str) -> bool {
        let branch = self.branch.borrow();
        let held = branch.at(ancestor).zip(branch.at(commit));
        held.is_some_and(|(ancestor, commit)| ancestor <= commit)
    }

    fn catch_up(&self, _branch: &str) -> Result<CatchUp> {
        let mut branch = self.branch.borrow_mut();
        branch.merging = None;
        let tip = branch.tip.clone();
        if branch.at(&tip).is_some() {
            return Ok(CatchUp::Current(tip));
        }
        if !branch.conflicts.is_empty() {
            let files = branch.conflicts.clone();
            branch.merging = Some(files.clone());
            return Ok(CatchUp::Conflict(files));
        }
        branch.add(Vec::new(), Some(tip.clone()));
        Ok(CatchUp::Merged(tip))
    }

    fn abort_merge(&self) -> Result<()> {
        self.branch.borrow_mut().merging = None;
        Ok(())
    }

    fn commit_all(&self, _message: &str) -> Result<()> {
        let mut branch = self.branch.borrow_mut();
        let paths = std::mem::take(&mut branch.uncommitted);
        branch.add(paths, None);
        Ok(())
    }

    fn put_back(&self, commit: &str) -> Result<()> {
        let mut branch = self.branch.borrow_mut();
        let Some(at) = branch.at(commit) else {
            bail!("the fake branch doesn't hold {commit}");
        };
        branch.commits.truncate(at + 1);
        branch.uncommitted.clear();
        Ok(())
    }

    fn watch(&self) -> Result<Box<dyn Watch>> {
        Ok(Box::new(Unwatched))
    }

    fn push(&self, commit: &str, branch: &str, _lease: &str) -> Result<()> {
        let pushed = (commit.to_string(), branch.to_string());
        self.branch.borrow_mut().pushed.push(pushed);
        Ok(())
    }
}
