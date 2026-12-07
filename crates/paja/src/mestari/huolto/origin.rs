//! Where a Huolto problem came from: the commit of the default branch that brought in the line
//! its locus names, and the Paja run that landed that commit, so a kind of problem that keeps
//! coming in through Paja's own reviews can be prevented rather than fixed again. Finding the
//! commit is git's, at the edge ([`introduced`], best effort: a locus with no line, or a blame
//! that fails, gives none rather than a guess); which run landed it is a pure reading of the
//! log's `run.pushed` and `run.landed` events ([`Landings`]).

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use super::record::Listed;
use crate::events::Event;
use crate::mestari::vcs::git;
use crate::run::RunEvent;

/// The commit that brought a problem in, as `huolto.found` carries it: `{commit}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Commit {
    pub(super) commit: String,
}

/// A recorded problem's introducing commit, and the Paja run that landed it, when one did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Introduced {
    pub commit: String,
    pub run: Option<Landing>,
}

/// A Paja run that landed a change: its item, its pull request and how many review rounds the
/// change passed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Landing {
    pub number: u64,
    pub pr: Option<String>,
    pub rounds: u32,
}

/// The commits Paja's runs landed in one repository, replayed from the log: each item's merge
/// commit and the branch heads it pushed to land.
#[derive(Debug, Default)]
pub(super) struct Landings {
    /// The branch heads pushed by items that haven't landed yet, by item.
    pushed: Vec<(u64, String)>,
    /// Each landed commit and the run that landed it, oldest first.
    landed: Vec<(String, Landing)>,
}

impl Landings {
    /// Take in `event` of `repo`'s log.
    pub(super) fn apply(&mut self, repo: &str, event: &Event) {
        match RunEvent::read(event) {
            Some(RunEvent::Pushed(pushed)) if pushed.repo.as_deref() == Some(repo) => {
                self.pushed.push((pushed.number, pushed.commit));
            }
            Some(RunEvent::Landed(landed)) if landed.repo.as_deref() == Some(repo) => {
                let landing = Landing {
                    number: landed.number,
                    pr: landed.pr,
                    rounds: landed.rounds,
                };
                let (heads, rest) = std::mem::take(&mut self.pushed)
                    .into_iter()
                    .partition(|(number, _)| *number == landing.number);
                self.pushed = rest;
                let heads = heads.into_iter().map(|(_, commit)| commit);
                for commit in heads.chain(landed.merge_commit) {
                    self.landed.push((commit, landing.clone()));
                }
            }
            _ => {}
        }
    }

    /// `commit`, with the run that landed it when Paja's log has one.
    pub(super) fn introduced(&self, commit: String) -> Introduced {
        let landed = self.landed.iter().rev().find(|(c, _)| *c == commit);
        Introduced {
            run: landed.map(|(_, landing)| landing.clone()),
            commit,
        }
    }
}

/// The file and line a locus names, when it names one: `src/run.rs:412`, or the first line of
/// `src/run.rs:412-420`.
fn line_of(locus: &str) -> Option<(&str, u32)> {
    let (file, line) = locus.trim().rsplit_once(':')?;
    let line = line.split('-').next()?.trim().parse::<u32>().ok()?;
    (!file.is_empty() && line > 0).then_some((file, line))
}

/// The commit of the default branch's history at `base` that brought in each of `listed`'s
/// lines, by locus, read with `git blame --first-parent` in the checkout at `repo`, so a merged
/// branch's line is the merge's. A locus with no line, or one git can't blame, has none.
pub(super) fn introduced(repo: &Path, base: &str, listed: &[Listed]) -> HashMap<String, String> {
    let mut found = HashMap::new();
    for l in listed {
        let Some((file, line)) = line_of(&l.locus) else {
            continue;
        };
        if found.contains_key(&l.locus) {
            continue;
        }
        let range = format!("{line},{line}");
        let args = [
            "blame",
            "--first-parent",
            "--porcelain",
            "-L",
            &range,
            base,
            "--",
            file,
        ];
        let Ok(blamed) = git(repo, &args) else {
            continue;
        };
        let commit = blamed.split_whitespace().next().unwrap_or_default();
        if commit.len() >= 7 && commit.bytes().all(|b| b.is_ascii_hexdigit()) {
            found.insert(l.locus.clone(), commit.to_string());
        }
    }
    found
}

#[cfg(test)]
mod tests;
