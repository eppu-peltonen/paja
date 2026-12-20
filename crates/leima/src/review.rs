//! Reviews: a verdict on one commit, the rule for when it counts, and what a change needs.
//!
//! A verdict is given from inside the reviewing session (`leima review`), which the hook's
//! ticket names ([`crate::ticket`]), or recorded by Mestari for a reviewer it started. It counts
//! ([`counts`]) when its session wrote nothing and committed nothing by the hook's notes, and is
//! the session of no commit on the branch: separation of sessions, not the quality of the review.
//! What a change needs ([`need`], [`missing`]) follows from the paths it touches and the standard.
//! The owner's own approval is `leima approve`, which the hook refuses in every session.
//!
//! The decisions here take data; [`store`] keeps verdicts and approvals in the git directory and
//! [`status`] gathers what a branch has.

mod status;
mod store;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

pub use status::{describe, judge, status, Judged, Status};
pub use store::{approve, give, record, Approval};

use crate::hook::notes::Noted;
use crate::ticket::{Harness, Maker};

/// What a reviewer said of a commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "said", rename_all = "kebab-case")]
pub enum Said {
    Approve,
    /// What must change.
    Changes {
        what: String,
    },
}

/// Who recorded a verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Recorder {
    /// `leima review`, from inside the session, which the hook's ticket named.
    Session,
    /// Mestari, for a reviewer it started read-only under its own hook.
    Mestari,
}

/// One verdict on one commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verdict {
    pub commit: String,
    pub session: String,
    pub harness: Harness,
    pub maker: Maker,
    #[serde(flatten)]
    pub said: Said,
    /// When it was given, in seconds since the Unix epoch.
    pub at: u64,
    pub by: Recorder,
}

/// What [`counts`] judges a verdict against.
#[derive(Debug, Clone, Copy)]
pub struct Evidence<'a> {
    /// The commit a change would land: a verdict is for one commit.
    pub head: &'a str,
    /// Every session's notes in the repository.
    pub notes: &'a BTreeMap<String, Noted>,
    /// The commits a commit of the branch can be made on: where it left the default branch and
    /// each of its commits.
    pub branch: &'a BTreeSet<String>,
}

/// Whether `verdict` counts for the head, or why not.
pub fn counts(verdict: &Verdict, evidence: &Evidence) -> Result<(), String> {
    let session = &verdict.session;
    if verdict.commit != evidence.head {
        return Err(format!(
            "it is for {}, not the head {}: a new commit ends a verdict, so review the head",
            short(&verdict.commit),
            short(evidence.head)
        ));
    }
    let notes = evidence.notes.get(session);
    let on_branch = notes.is_some_and(|noted| {
        noted
            .commits
            .iter()
            .flatten()
            .any(|on| evidence.branch.contains(on))
    });
    if on_branch {
        return Err(format!(
            "session {session} made a commit on this branch, so it reviewed its own work; \
             review in a fresh session"
        ));
    }
    match (notes, verdict.by) {
        (None, Recorder::Session) => Err(format!(
            "the hook has no notes of session {session} in this repository, so it can't be told \
             that it wrote nothing; review in a session whose PreToolUse hook is `leima hook`"
        )),
        (Some(noted), _) if !noted.writes.is_empty() => Err(format!(
            "session {session} wrote {}{}, so it is not independent of the change; review in a \
             fresh session that writes nothing",
            noted.writes[0],
            more(noted.writes.len())
        )),
        (Some(noted), _) if !noted.commits.is_empty() => Err(format!(
            "session {session} made a commit, so it is not independent of the change; review in \
             a fresh session that commits nothing"
        )),
        _ => Ok(()),
    }
}

fn more(count: usize) -> String {
    match count {
        0 | 1 => String::new(),
        n => format!(" and {} more", n - 1),
    }
}

/// A commit id as messages show it.
pub fn short(commit: &str) -> &str {
    commit.get(..12).unwrap_or(commit)
}

/// How hard a change is judged, by the paths it touches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Need {
    /// One verdict that counts.
    Standard,
    /// Two that count from two makers, or one and the owner's approval.
    HighRisk,
    /// What a high-risk change needs, and the owner's approval of the boundary change.
    Boundary,
}

/// What a change touching `paths` needs, by the standard's high-risk and boundary lists.
pub fn need(paths: &[String], high_risk: &[String], boundary: &[String]) -> Need {
    if !crate::kaava::boundary_touched(paths, boundary).is_empty() {
        Need::Boundary
    } else if paths
        .iter()
        .any(|path| crate::kaava::is_high_risk(path, high_risk))
    {
        Need::HighRisk
    } else {
        Need::Standard
    }
}

/// What a commit has: the counting verdicts (each session's latest) and the owner's approvals.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Given {
    /// The maker of each session whose latest counting verdict approves.
    pub approvals: Vec<Maker>,
    /// What each session whose latest counting verdict asks for changes asked.
    pub changes: Vec<String>,
    /// `leima approve`.
    pub owner: bool,
    /// `leima approve --boundary`.
    pub boundary: bool,
}

/// What a change that needs `need` still lacks, given `given`: nothing when it may land.
pub fn missing(need: Need, given: &Given) -> Vec<String> {
    let mut lacks: Vec<String> = given
        .changes
        .iter()
        .map(|what| format!("a reviewer asked for changes: {what}"))
        .collect();
    let one = !given.approvals.is_empty();
    match need {
        Need::Standard if !one => lacks.push(
            "an approval that counts: `leima review --approve` in a fresh session that writes \
             nothing"
                .into(),
        ),
        Need::HighRisk | Need::Boundary if !one => lacks.push(
            "an approval that counts, then a second from another maker's harness or the \
             owner's (`leima approve`)"
                .into(),
        ),
        Need::HighRisk | Need::Boundary if lacks_second(given) => lacks.push(
            "a second approval that counts from another maker's harness, or the owner's \
             (`leima approve`), since the change is high risk"
                .into(),
        ),
        _ => {}
    }
    if need == Need::Boundary && !given.boundary {
        lacks.push(
            "the owner's approval of the boundary change: `leima approve --boundary`, at a \
             terminal"
                .into(),
        );
    }
    lacks
}

/// Whether a high-risk change with `given` lacks its second view: fewer than two makers
/// approved and the owner didn't.
fn lacks_second(given: &Given) -> bool {
    let makers: BTreeSet<Maker> = given.approvals.iter().copied().collect();
    makers.len() < 2 && !given.owner
}

/// Whether the owner's approval is among what a change that needs `need` lacks, given `given`
/// (what `needs-owner` marks): the boundary approval, or, once one approval counts, the second
/// view the owner can give.
pub fn owner_missing(need: Need, given: &Given) -> bool {
    let boundary = need == Need::Boundary && !given.boundary;
    let second = need != Need::Standard && !given.approvals.is_empty() && lacks_second(given);
    boundary || second
}

/// Why `leima approve` refuses to run, if it does: the owner's approval is given at a terminal
/// (`terminal`, whether its input is one), never by a command a harness started (`harness`,
/// whether the environment says one did).
pub fn owner_refusal(terminal: bool, harness: bool) -> Option<String> {
    let why = if harness {
        "the environment says an agent harness started it (CLAUDECODE=1)"
    } else if !terminal {
        "its input is not a terminal"
    } else {
        return None;
    };
    Some(format!(
        "`leima approve` is the owner's own answer, and {why}; run it yourself in a terminal"
    ))
}
