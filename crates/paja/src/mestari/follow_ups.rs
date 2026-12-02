//! Owns a reviewer's findings beside its verdict: their kinds, the fix plan they go back to the
//! builder as (one step per finding), and the findings outside the change, recorded and noted on
//! the issue.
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
    /// What keeps the change from landing: a bug in what the issue asks for, a security hole the
    /// change opens, a broken rule, missing tests, or a design rule the change breaks.
    Blocker,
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

/// One review finding, and the step of the fix plan it hands the builder: where, what is wrong,
/// the exact change and how to see it is done. A plain string, as reviewers wrote them before
/// findings were marked, reads as a `risk`, so it is still fixed rather than lost; a finding
/// written before findings were plan steps reads with no place, fix or check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub kind: FindingKind,
    #[serde(rename = "finding")]
    pub text: String,
    /// The repository-relative path, with a line or the function name when there is one.
    #[serde(rename = "where", skip_serializing_if = "String::is_empty")]
    pub place: String,
    /// The exact change the builder makes.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub fix: String,
    /// How the builder and the re-review see it is done.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub check: String,
}

impl<'de> Deserialize<'de> for Finding {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Shape {
            Plain(String),
            Marked {
                kind: FindingKind,
                finding: String,
                #[serde(default, rename = "where")]
                place: String,
                #[serde(default)]
                fix: String,
                #[serde(default)]
                check: String,
            },
        }
        Ok(match Shape::deserialize(deserializer)? {
            Shape::Plain(text) => Finding::new(FindingKind::Risk, text),
            Shape::Marked {
                kind,
                finding,
                place,
                fix,
                check,
            } => Finding {
                kind,
                text: finding,
                place,
                fix,
                check,
            },
        })
    }
}

impl Finding {
    /// A finding with no place, fix or check: what a reviewer wrote before findings were plan
    /// steps, or a blocker Mestari makes from a review's text.
    pub fn new(kind: FindingKind, text: impl Into<String>) -> Self {
        Finding {
            kind,
            text: text.into(),
            place: String::new(),
            fix: String::new(),
            check: String::new(),
        }
    }

    /// The finding with its kind, its place and its fix, as a reviewer, the log or a pull
    /// request sees it.
    pub fn shown(&self) -> String {
        // Named as serde names it, so the log, the schema and this text agree.
        let kind = serde_json::to_value(self.kind).expect("a unit variant serialises");
        let mut shown = format!("[{}] ", kind.as_str().unwrap_or_default());
        let place = self.place.trim();
        if !place.is_empty() {
            shown.push_str(&format!("{place}: "));
        }
        let fix = self.fix.trim();
        if fix.is_empty() {
            shown.push_str(self.text.trim());
        } else {
            shown.push_str(&format!("{} Fix: {fix}", sentence(&self.text)));
        }
        shown
    }

    /// The finding as a step of the fix plan: [`Finding::shown`] and its check.
    fn step(&self) -> String {
        let check = self.check.trim();
        if check.is_empty() {
            self.shown()
        } else {
            format!("{} Check: {check}", sentence(&self.shown()))
        }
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

/// What the builder is told of a fix plan: follow it and change nothing else, and how to say
/// it left a step.
pub(super) const FOLLOW_THE_PLAN: &str = "Follow this fix plan step by step and make no other \
     change. If a step is wrong or can't be done as written, make the nearest change that meets \
     its check, and end your final message with a line `Deviated: <step> — <reason>` for each \
     such step.";

/// The fix plan the builder follows: one numbered step per finding, in order, each marked with
/// its reviewer when there are two. Where two steps name the same place, both are shown, and
/// the builder is told to follow the one whose fix meets both checks. Empty for no steps.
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
                "Steps {} and {} name the same place ({place}): follow the one whose fix meets \
                 both checks, and if you drop the other, say so with a `Deviated:` line.",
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
            "1. (reviewer 1) [blocker] a.rs:3: Wrong sum. Fix: Add y. Check: Test z\n\n\
             2. (reviewer 1) [nit] Rename x\n\n\
             3. (reviewer 2) [bug] a.rs:3: Off by one. Fix: Use <=. Check: Test w\n\n\
             Steps 1 and 3 name the same place (a.rs:3): follow the one whose fix meets both \
             checks, and if you drop the other, say so with a `Deviated:` line."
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
