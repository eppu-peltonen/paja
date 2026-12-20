//! `leima status`: for the branch checked out, what its head commit has (each verdict on the
//! branch's commits, whether it counts and why not, the owner's approvals) and what it still
//! needs. [`status`] reads the repository; [`judge`] decides on what it read.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result};
use serde::Serialize;

use super::store::{self, Approval};
use super::{counts, missing, need, short, Evidence, Given, Need, Said, Verdict};
use crate::git;

/// One verdict as the head's status shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Judged {
    #[serde(flatten)]
    pub verdict: Verdict,
    pub counts: bool,
    /// Why it doesn't count, when it doesn't.
    pub reason: Option<String>,
}

/// What the branch checked out has and needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Status {
    /// The branch, None when HEAD is detached.
    pub branch: Option<String>,
    pub head: String,
    /// The default branch it is judged against (`origin/main`).
    pub default_branch: String,
    pub need: Need,
    pub verdicts: Vec<Judged>,
    pub given: Given,
    /// What it still needs; empty when it has what it needs.
    pub missing: Vec<String>,
}

/// The status of the checkout `repo`.
pub fn status(repo: &Path) -> Result<Status> {
    let head = git::commit_of(repo, "HEAD")?;
    let Some((base, on)) = git::default_branch(repo, None)? else {
        anyhow::bail!(
            "{} has no default branch (no origin/HEAD, origin/main or main); fetch it (`git \
             fetch origin`)",
            repo.display()
        );
    };
    let fork = git::stdout_of(repo, &["merge-base", &base, &head]).with_context(|| {
        format!(
            "the branch checked out shares no history with {on}; check out a branch made from it"
        )
    })?;
    let range = format!("{fork}..{head}");
    let commits: Vec<String> = git::stdout_of(repo, &["rev-list", &range])?
        .lines()
        .map(str::to_string)
        .collect();
    let paths: Vec<String> = git::stdout_of(repo, &["diff", "--name-only", &fork, &head])?
        .lines()
        .map(str::to_string)
        .collect();
    let kaava = crate::kaava::read(repo, &base, &on)?;
    let common = git::common_dir(repo)?;
    let notes = crate::hook::notes::sessions(&common)?;
    let mut verdicts = Vec::new();
    for commit in &commits {
        verdicts.extend(store::verdicts(&common, commit)?);
    }
    let approvals = store::approvals(&common, &head)?;
    let mut branch: BTreeSet<String> = commits.into_iter().collect();
    branch.insert(fork);
    let evidence = Evidence {
        head: &head,
        notes: &notes,
        branch: &branch,
    };
    let need = need(&paths, &kaava.high_risk, &kaava.boundary);
    let checked_out = git::stdout_of(repo, &["symbolic-ref", "-q", "--short", "HEAD"]).ok();
    let (verdicts, given) = judge(&verdicts, &evidence, &approvals);
    Ok(Status {
        branch: checked_out,
        missing: missing(need, &given),
        head,
        default_branch: on,
        need,
        verdicts,
        given,
    })
}

/// Each of `verdicts` judged by `evidence`, and what the head has: each session's latest
/// counting verdict and the owner's `approvals`.
pub fn judge(
    verdicts: &[Verdict],
    evidence: &Evidence,
    approvals: &[Approval],
) -> (Vec<Judged>, Given) {
    let judged: Vec<Judged> = verdicts
        .iter()
        .map(|verdict| {
            let reason = counts(verdict, evidence).err();
            Judged {
                verdict: verdict.clone(),
                counts: reason.is_none(),
                reason,
            }
        })
        .collect();
    let mut latest: BTreeMap<&str, &Verdict> = BTreeMap::new();
    for counted in judged.iter().filter(|judged| judged.counts) {
        let verdict = &counted.verdict;
        let later = latest
            .get(verdict.session.as_str())
            .is_none_or(|kept| kept.at <= verdict.at);
        if later {
            latest.insert(&verdict.session, verdict);
        }
    }
    let mut given = Given {
        owner: approvals
            .iter()
            .any(|a| !a.boundary && a.commit == evidence.head),
        boundary: approvals
            .iter()
            .any(|a| a.boundary && a.commit == evidence.head),
        ..Given::default()
    };
    for verdict in latest.values() {
        match &verdict.said {
            Said::Approve => given.approvals.push(verdict.maker),
            Said::Changes { what } => given.changes.push(what.clone()),
        }
    }
    (judged, given)
}

/// `status` as one screen of text.
pub fn describe(status: &Status) -> String {
    let branch = status.branch.as_deref().unwrap_or("HEAD (detached)");
    let need = match status.need {
        Need::Standard => "standard risk",
        Need::HighRisk => "high risk",
        Need::Boundary => "high risk, at the safety boundary",
    };
    let mut text = format!(
        "{branch} at {} (against {}): {need}\n",
        short(&status.head),
        status.default_branch
    );
    if status.verdicts.is_empty() {
        text.push_str("  no verdicts yet\n");
    }
    for judged in &status.verdicts {
        let v = &judged.verdict;
        let said = match &v.said {
            Said::Approve => "approve".to_string(),
            Said::Changes { what } => format!("changes ({what})"),
        };
        let counted = match &judged.reason {
            None => "counts".to_string(),
            Some(reason) => format!("doesn't count: {reason}"),
        };
        text.push_str(&format!(
            "  {said} on {}, session {} ({}, {}): {counted}\n",
            short(&v.commit),
            v.session,
            v.harness.name(),
            v.maker.name()
        ));
    }
    let yes = |given: bool| if given { "given" } else { "not given" };
    text.push_str(&format!(
        "  owner's approval: {}; boundary approval: {}\n",
        yes(status.given.owner),
        yes(status.given.boundary)
    ));
    if status.missing.is_empty() {
        text.push_str("It has what it needs.");
    } else {
        text.push_str("Still needs:");
        for lack in &status.missing {
            text.push_str(&format!("\n  - {lack}"));
        }
    }
    text
}
