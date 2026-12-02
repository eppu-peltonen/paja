//! Owns a reviewer's findings beside its verdict: their kinds, which go back to the builder,
//! and the findings outside the change, recorded and noted on the issue.
//!
//! Used by: `mod` (which re-exports `Finding` for `record` and `resume`), `arbiter`, `land`,
//! `review`, `triage`.

use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::json;

use super::{record, run_gh};
use crate::comment::{body_file, GITHUB_COMMENT_CHARS};
use crate::home::Home;
use crate::jono::WorkItem;
use crate::redact::{public_places, redact, user_homes};
use crate::run::EV_FOLLOW_UP;

/// What kind of finding a reviewer reports beside its verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingKind {
    /// A wrong result in the change that is not a blocker.
    Bug,
    /// A security or data-loss risk, or a missing test for behaviour that could break.
    Risk,
    /// A real design improvement in the change that breaks no design rule.
    Design,
    /// Style, naming, comment wording or a small refactor.
    Nit,
    /// A real problem in code the change doesn't touch: not fixed here, since one concern goes
    /// in each pull request. Recorded in the log and the pull request's description.
    Outside,
}

/// One non-blocking review finding. A plain string, as reviewers wrote them before findings
/// were marked, reads as a `risk`, so it is still fixed rather than lost.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub kind: FindingKind,
    #[serde(rename = "finding")]
    pub text: String,
}

impl<'de> Deserialize<'de> for Finding {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Shape {
            Plain(String),
            Marked { kind: FindingKind, finding: String },
        }
        Ok(match Shape::deserialize(deserializer)? {
            Shape::Plain(text) => Finding {
                kind: FindingKind::Risk,
                text,
            },
            Shape::Marked { kind, finding } => Finding {
                kind,
                text: finding,
            },
        })
    }
}

impl Finding {
    /// The finding with its kind, as a reviewer or the log sees it.
    pub fn shown(&self) -> String {
        // Named as serde names it, so the log, the schema and this text agree.
        let kind = serde_json::to_value(self.kind).expect("a unit variant serialises");
        format!("[{}] {}", kind.as_str().unwrap_or_default(), self.text)
    }
}

/// The findings the builder is sent back to fix: everything but what lies outside the change.
pub(super) fn to_fix(findings: &[Finding]) -> Vec<&Finding> {
    findings
        .iter()
        .filter(|f| f.kind != FindingKind::Outside)
        .collect()
}

/// Why a finding in the change is left: it was still open at the round limit.
pub(super) const ROUND_LIMIT: &str = "not filed: round limit";

/// The findings a change lands without, each as text fit for a pull request's description and
/// the log, with why it is left: outside the change, or still open at the round limit. No issue
/// is filed: a finding is fixed in the change that drew it, and what is left is for a person to
/// read in the pull request.
pub(super) fn unsettled(
    home: &Home,
    repo: &Path,
    findings: &[Finding],
) -> Vec<(String, &'static str)> {
    // Review text came from an agent that read untrusted code: keep each finding short, never
    // let it mention anyone, and keep tokens and local paths out of a public pull request and
    // the log.
    let user_home = user_homes();
    let places = public_places(home.root(), repo, &user_home);
    findings
        .iter()
        .map(|finding| {
            // Mentions are made inert before the cut, so a cut can't leave a bare `@` behind.
            let text = redact(&finding.shown(), &places).replace('@', "@\u{200b}");
            let mut cut: String = text.chars().take(4000).collect();
            if cut.len() < text.len() {
                cut.push_str("\n\n(cut short)");
            }
            let why = if finding.kind == FindingKind::Outside {
                "not filed: outside the change"
            } else {
                ROUND_LIMIT
            };
            (cut, why)
        })
        .collect()
}

/// Post `body`, whose quoted parts went through [`redact_for_comment`], as a comment on issue
/// `number`, from a [`body_file`] removed once `gh` is done. A body past GitHub's limit is cut
/// to it, so the comment still posts.
pub(super) fn comment_on_issue(home: &Home, repo: &Path, number: u64, body: &str) -> Result<()> {
    // Never reached while each comment quotes at most three parts of `QUOTED_CHARS`; a check
    // at build time holds that sum under the limit.
    let body: String = body.chars().take(GITHUB_COMMENT_CHARS).collect();
    let file = body_file(home, &format!("comment-{number}"), &body)?;
    let posted = run_gh(
        repo,
        &[
            "issue",
            "comment",
            &number.to_string(),
            "--body-file",
            &file.to_string_lossy(),
        ],
    );
    let _ = std::fs::remove_file(&file);
    posted.map(|_| ())
}

/// Keep a follow-up in the log, filed or not, so no finding is lost.
pub(super) fn record_follow_up(
    home: &Home,
    item: &WorkItem,
    finding: &str,
    issue: Option<&str>,
    error: &str,
) {
    let _ = record(
        home,
        EV_FOLLOW_UP,
        json!({
            "repo": item.repo,
            "number": item.number,
            "finding": finding,
            "issue": issue,
            "error": (!error.is_empty()).then_some(error),
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(kind: FindingKind, text: &str) -> Finding {
        Finding {
            kind,
            text: text.into(),
        }
    }

    #[test]
    fn every_finding_in_the_change_is_fixed_and_only_outside_ones_are_left() {
        let mixed = [
            finding(FindingKind::Nit, "Rename x"),
            finding(FindingKind::Outside, "Off by one in z"),
            finding(FindingKind::Risk, "No test for y"),
            finding(FindingKind::Design, "Split run"),
        ];
        assert_eq!(to_fix(&mixed), [&mixed[0], &mixed[2], &mixed[3]]);
    }

    #[test]
    fn a_finding_reads_marked_or_plain() {
        let marked: Finding =
            serde_json::from_value(json!({"kind": "nit", "finding": "Rename x"})).unwrap();
        assert_eq!(marked, finding(FindingKind::Nit, "Rename x"));
        // A reviewer that still writes plain strings has them fixed, not lost.
        let plain: Finding = serde_json::from_value(json!("Off by one")).unwrap();
        assert_eq!(plain, finding(FindingKind::Risk, "Off by one"));
        assert!(
            serde_json::from_value::<Finding>(json!({"kind": "idea", "finding": "x"})).is_err()
        );
    }
}
