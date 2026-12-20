//! `leima land` in a checkout: find the facts about the pull request's head (git, the stamp,
//! the verdicts, the forge), run `leima check` when the stamp is missing or names another
//! standard, then [`decide`], [`merge`] and keep the record.

use std::path::Path;

use anyhow::{bail, Context, Result};
use serde::Serialize;

use super::record::{self, Record};
use super::{decide, merge, Base, Ci, Decision, Facts, NotLanded};
use crate::forge::{Checks, Forge, Pull};
use crate::git;
use crate::review::{status, Judged};

/// What `leima land` did, as `--json` prints it.
#[derive(Debug, Serialize)]
pub struct Outcome {
    pub pr: String,
    pub head: String,
    pub standard: String,
    #[serde(flatten)]
    pub decision: Decision,
    /// How it merged, when it did (`squash`).
    pub merged: Option<String>,
    /// The record comment's id, when one was written.
    pub record: Option<u64>,
    /// What went wrong writing the record; the merge or refusal stands without it.
    pub record_error: Option<String>,
}

impl Outcome {
    /// Whether the change merged.
    pub fn landed(&self) -> bool {
        self.merged.is_some()
    }
}

/// `leima land` for pull request `pr` (its number), else the checked-out branch's, in the
/// checkout `repo`, through `forge`, at `now` (seconds since the Unix epoch).
pub fn land(repo: &Path, forge: &dyn Forge, pr: Option<u64>, now: u64) -> Result<Outcome> {
    let which = match pr {
        Some(number) => number.to_string(),
        None => git::stdout_of(repo, &["symbolic-ref", "-q", "--short", "HEAD"]).context(
            "HEAD is detached, so there is no branch to land; check out the pull request's \
             branch, or name it with `--pr <number>`",
        )?,
    };
    let pull = forge.pull_request(&which)?;
    // The default branch's tip and the remote branch as origin has them now.
    git::stdout_of(repo, &["fetch", "-q", "origin"])
        .context("fetching origin, to judge the branch against its default branch")?;
    let (mut facts, verdicts, checks) = facts(repo, forge, &pull)?;
    if facts.stamp.as_deref() != Some(facts.standard.as_str()) && facts.local == facts.head {
        let report = crate::check::check(repo, None, false)?;
        if report.passed {
            crate::check::stamp(repo, &report, now)?;
            facts.stamp = Some(report.standard);
        }
    }
    let decision = decide(&facts);
    let repo_name = forge.repo_name()?;
    let result = merge(
        forge,
        &repo_name,
        (&pull.url, pull.number),
        &facts.head,
        decision.clone(),
    );
    let landed = match result {
        Ok(landed) => Some(landed),
        Err(NotLanded::Refused(_)) => None,
        Err(NotLanded::NoMethod) => bail!(crate::forge::no_merge_method(&repo_name)),
        Err(NotLanded::Forge(unmerged)) => {
            return Err(unmerged.error).context(format!(
                "merging {}: the forge refused it, so nothing merged; run `leima land` again \
                 once what it says is fixed",
                pull.url
            ))
        }
    };
    let owner = matches!(decision, Decision::Refuse { owner: true, .. });
    let (record, record_error) = if landed.is_some() || owner {
        let text = record::body(
            &Record {
                facts: &facts,
                checks: &checks,
                verdicts: &verdicts,
                decision: &decision,
                landed,
            },
            repo,
        );
        match record::keep(forge, pull.number, &text) {
            Ok(id) => (id, None),
            Err(err) => (None, Some(format!("{err:#}"))),
        }
    } else {
        (None, None)
    };
    Ok(Outcome {
        pr: pull.url,
        head: facts.head,
        standard: facts.standard,
        decision,
        merged: landed.map(|l| record::by(l.method).trim_start_matches("by ").to_string()),
        record,
        record_error,
    })
}

/// The facts about `pull`'s head in the checkout `repo`, the verdicts on its branch, and the
/// standard's check commands.
fn facts(repo: &Path, forge: &dyn Forge, pull: &Pull) -> Result<(Facts, Vec<Judged>, Vec<String>)> {
    let Some((base, on)) = git::default_branch(repo, None)? else {
        bail!(
            "{} has no default branch (no origin/HEAD, origin/main or main); fetch it (`git \
             fetch origin`)",
            repo.display()
        );
    };
    let standard = git::commit_of(repo, &base)?;
    let local = git::commit_of(repo, "HEAD")?;
    let remote = git::stdout_of(
        repo,
        &[
            "ls-remote",
            "origin",
            &format!("refs/heads/{}", pull.branch),
        ],
    )?
    .split_whitespace()
    .next()
    .unwrap_or_default()
    .to_string();
    let head = pull.head.clone();
    let kaava = crate::kaava::read(repo, &standard, &on)?;
    let status = status(repo)?;
    let facts = Facts {
        base: base_of(repo, &standard, &head),
        stamp: crate::check::stamped(repo, &head)?,
        need: status.need,
        given: status.given,
        ci: ci(forge, &pull.url)?,
        head,
        local,
        remote,
        standard,
    };
    Ok((facts, status.verdicts, kaava.checks))
}

/// How `head` stands to the default branch's tip `tip`.
fn base_of(repo: &Path, tip: &str, head: &str) -> Base {
    if git::stdout_of(repo, &["merge-base", "--is-ancestor", tip, head]).is_ok() {
        Base::Contains
    } else if git::stdout_of(repo, &["merge-tree", "--write-tree", tip, head]).is_ok() {
        Base::Clean { passed: false }
    } else {
        Base::Conflicts
    }
}

/// CI on pull request `pr`, or [`Ci::None`] when the repository has no workflow.
fn ci(forge: &dyn Forge, pr: &str) -> Result<Ci> {
    if !forge.has_workflow()? {
        return Ok(Ci::None);
    }
    Ok(match forge.checks_now(pr)? {
        Checks::Passed => Ci::Passed,
        Checks::NoneYet | Checks::Running(_) => Ci::Running,
        Checks::Failed { checks, .. } | Checks::Cancelled { checks } => Ci::Failed(checks),
    })
}
