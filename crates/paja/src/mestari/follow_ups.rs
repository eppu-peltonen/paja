//! Owns a reviewer's findings beside its verdict: their kinds, the fix plan they go back to the
//! builder as (one step per finding), and the findings outside the change, recorded and noted on
//! the issue.
//!
//! Used by: `mod` (which re-exports `Finding` for `record` and `resume`), `arbiter`, `land`,
//! `review`, `triage`.

use std::path::Path;

use anyhow::Result;

use crate::comment::GITHUB_COMMENT_CHARS;
use crate::forge::Forge;
use crate::home::Home;
use crate::jono::WorkItem;
use crate::redact::{public_places, redact, user_homes};
pub use crate::run::{Finding, FindingKind};
use crate::run::{FollowUp, RunEvent};

impl Finding {
    /// The finding with its kind, its place and its fix, as a reviewer, the log or a pull
    /// request sees it.
    pub fn shown(&self) -> String {
        let mut shown = self.head();
        let fix = self.fix.trim();
        if fix.is_empty() {
            shown.push_str(self.text.trim());
        } else {
            shown.push_str(&format!("{} Fix: {fix}", sentence(&self.text)));
        }
        shown
    }

    /// The finding as a step of the fix plan: its kind, place and problem, then its check,
    /// which is what the builder is held to, then its fix, marked as the reviewer's suggestion.
    fn step(&self) -> String {
        let mut step = format!("{}{}", self.head(), self.text.trim());
        for (label, part) in [("Check", &self.check), ("Suggested fix", &self.fix)] {
            let part = part.trim();
            if !part.is_empty() {
                step = format!("{} {label}: {part}", sentence(&step));
            }
        }
        step
    }

    /// The start of the finding's text: its kind, and its place when it names one.
    fn head(&self) -> String {
        // Named as serde names it, so the log, the schema and this text agree.
        let kind = serde_json::to_value(self.kind).expect("a unit variant serialises");
        let mut head = format!("[{}] ", kind.as_str().unwrap_or_default());
        let place = self.place.trim();
        if !place.is_empty() {
            head.push_str(&format!("{place}: "));
        }
        head
    }
}

/// `text` trimmed and ending as a sentence does, so another part can follow it.
fn sentence(text: &str) -> String {
    let text = text.trim();
    if text.is_empty() || text.ends_with(['.', '!', '?', ':']) {
        text.to_string()
    } else {
        format!("{text}.")
    }
}

/// One step of a fix plan: a finding the builder fixes and, when two reviewers wrote the plan,
/// which one wrote it (numbered from 1).
pub(super) struct Step<'a> {
    pub(super) finding: &'a Finding,
    pub(super) reviewer: Option<usize>,
}

/// What the builder is told of a fix plan: each finding's check binds it, each suggested fix is
/// the reviewer's proposal, nothing else changes, and how to say it settled a step another way.
pub(super) const SETTLE_THE_FINDINGS: &str = "Settle every finding below so that its check \
     holds. Each suggested fix is the reviewer's proposal: use it unless you see a better change \
     that meets the same check. Change nothing the findings don't need. For each finding you \
     settle another way than suggested, end your final message with a line \
     `Settled: <step> — <what was done and why>`.";

/// The fix plan the builder settles: one numbered step per finding, in order, each marked with
/// its reviewer when there are two. Where two steps name the same place, both are shown, and
/// the builder is told to make the one change that meets both checks. Empty for no steps.
pub(super) fn plan(steps: &[Step]) -> String {
    let mut lines: Vec<String> = steps
        .iter()
        .enumerate()
        .map(|(i, step)| match step.reviewer {
            Some(reviewer) => format!("{}. (reviewer {reviewer}) {}", i + 1, step.finding.step()),
            None => format!("{}. {}", i + 1, step.finding.step()),
        })
        .collect();
    for (i, step) in steps.iter().enumerate() {
        let place = step.finding.place.trim();
        if place.is_empty() {
            continue;
        }
        // Each pair once, named from its first step.
        if let Some(j) = steps[i + 1..]
            .iter()
            .position(|other| other.finding.place.trim() == place)
        {
            lines.push(format!(
                "Steps {} and {} name the same place ({place}): make the one change that meets \
                 both checks, and say what it was with a `Settled:` line.",
                i + 1,
                i + j + 2
            ));
        }
    }
    lines.join("\n\n")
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

/// Post `body`, whose quoted parts went through [`crate::comment::redact_for_comment`], as a
/// comment on issue `number`. A body past GitHub's limit is cut to it, so the comment still
/// posts.
pub(super) fn comment_on_issue(forge: &dyn Forge, number: u64, body: &str) -> Result<()> {
    // Never reached while each comment quotes at most three parts of `QUOTED_CHARS`; a check
    // at build time holds that sum under the limit.
    let body: String = body.chars().take(GITHUB_COMMENT_CHARS).collect();
    forge.post_comment(number, &body).map(drop)
}

/// Keep a follow-up in the log, filed or not, so no finding is lost.
pub(super) fn record_follow_up(
    home: &Home,
    item: &WorkItem,
    finding: &str,
    issue: Option<&str>,
    error: &str,
) {
    let _ = RunEvent::FollowUp(FollowUp {
        repo: Some(item.repo.clone()),
        number: item.number,
        finding: finding.to_string(),
        issue: issue.map(str::to_string),
        error: (!error.is_empty()).then(|| error.to_string()),
    })
    .record(home);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn finding(kind: FindingKind, text: &str) -> Finding {
        Finding::new(kind, text)
    }

    /// A finding written as a plan step.
    fn step(kind: FindingKind, place: &str, text: &str, fix: &str, check: &str) -> Finding {
        Finding {
            kind,
            text: text.into(),
            place: place.into(),
            fix: fix.into(),
            check: check.into(),
        }
    }

    #[test]
    fn a_finding_reads_as_a_plan_step_and_one_before_them_still_reads() {
        let written = json!({"kind": "blocker", "finding": "Drops the last line",
            "where": "src/parse.rs:12", "fix": "Keep the remainder in `split`.",
            "check": "Add a test that parses `a\\nb`."});
        let read: Finding = serde_json::from_value(written.clone()).unwrap();
        assert_eq!(
            read,
            step(
                FindingKind::Blocker,
                "src/parse.rs:12",
                "Drops the last line",
                "Keep the remainder in `split`.",
                "Add a test that parses `a\\nb`."
            )
        );
        // It goes into the log as it came, and one without a plan leaves the fields out.
        assert_eq!(serde_json::to_value(&read).unwrap(), written);
        assert_eq!(
            serde_json::to_value(finding(FindingKind::Nit, "Rename x")).unwrap(),
            json!({"kind": "nit", "finding": "Rename x"})
        );
        // A pull request's list shows the place and the fix.
        assert_eq!(
            read.shown(),
            "[blocker] src/parse.rs:12: Drops the last line. Fix: Keep the remainder in `split`."
        );
        assert_eq!(
            finding(FindingKind::Nit, "Rename x").shown(),
            "[nit] Rename x"
        );
    }

    #[test]
    fn a_plan_numbers_its_steps_and_names_two_at_one_place() {
        let first = step(
            FindingKind::Blocker,
            "a.rs:3",
            "Wrong sum",
            "Add y.",
            "Test z",
        );
        let other = finding(FindingKind::Nit, "Rename x");
        let second = step(
            FindingKind::Bug,
            "a.rs:3",
            "Off by one",
            "Use <=.",
            "Test w",
        );
        let plan = plan(&[
            Step {
                finding: &first,
                reviewer: Some(1),
            },
            Step {
                finding: &other,
                reviewer: Some(1),
            },
            Step {
                finding: &second,
                reviewer: Some(2),
            },
        ]);
        assert_eq!(
            plan,
            "1. (reviewer 1) [blocker] a.rs:3: Wrong sum. Check: Test z. Suggested fix: Add y.\n\n\
             2. (reviewer 1) [nit] Rename x\n\n\
             3. (reviewer 2) [bug] a.rs:3: Off by one. Check: Test w. Suggested fix: Use <=.\n\n\
             Steps 1 and 3 name the same place (a.rs:3): make the one change that meets both \
             checks, and say what it was with a `Settled:` line."
        );
        assert_eq!(super::plan(&[]), "");
    }

    #[test]
    fn every_finding_in_the_change_is_fixed_and_only_outside_ones_are_left() {
        let mixed = [
            finding(FindingKind::Nit, "Rename x"),
            finding(FindingKind::Outside, "Off by one in z"),
            finding(FindingKind::Risk, "No test for y"),
            finding(FindingKind::Design, "Split run"),
            finding(FindingKind::Blocker, "Wrong total"),
        ];
        assert_eq!(to_fix(&mixed), [&mixed[0], &mixed[2], &mixed[3], &mixed[4]]);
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
