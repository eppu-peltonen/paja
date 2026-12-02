//! What an item's run carries from round to round, which [`super::decide`] reads and returns.

use serde::{Deserialize, Serialize};

use crate::mestari::follow_ups::{Finding, FindingKind};
use crate::mestari::Carried;
use crate::run::StepUsage;

/// What an item's run carries from round to round, and what the round under way has found.
pub(in crate::mestari) struct RunState {
    /// The default branch the change is judged against: it moves forward when the branch is
    /// brought up to date with it.
    pub(in crate::mestari) base: String,
    /// The default branch's name, which the builder's feedback names.
    pub(in crate::mestari) branch: String,
    pub(in crate::mestari) feedback: String,
    pub(in crate::mestari) prior: Option<Prior>,
    pub(in crate::mestari) follow_ups: Vec<Finding>,
    /// A resumed item goes on in the round that was cut off, with what that round was given.
    pub(in crate::mestari) start: u32,
    pub(in crate::mestari) reuse: Option<(String, String)>,
    /// The findings of a review that approved the cut-off round's change, which goes on to land
    /// without being reviewed again while it is still that change.
    pub(in crate::mestari) approved: Option<Approval>,
    /// An earlier run's builder session is resumed only for work still on its branch: an
    /// environment made again from the default branch starts a fresh one.
    pub(in crate::mestari) carried: Option<Carried>,
    /// The builder's last result in this run: its session is resumed for a fix round, and its
    /// running totals come off the next step's. Not kept across runs: an earlier run's session
    /// comes from the event log instead (`carried`).
    pub(in crate::mestari) builder: Option<StepUsage>,
    /// The `Deviated:` lines of the builder's last final message in this run: where it left a
    /// step of the fix plan, and why, for the re-review to judge.
    pub(in crate::mestari) deviated: Vec<String>,
    /// How often each kind of step hit its turn limit in this run: a second hit escalates.
    pub(in crate::mestari) builder_limits: u32,
    pub(in crate::mestari) review_limits: u32,
    /// Whether the last round ended on a red CI, whose feedback holds a CI log.
    pub(in crate::mestari) ci_red: bool,
    /// The round under way: the approval of the run that stopped, which holds only while the
    /// build is skipped.
    pub(in crate::mestari) approval: Option<Approval>,
    /// The round under way: the commit Vasara's checks judge, once the build is done.
    pub(in crate::mestari) checked: String,
    /// The round under way: the change touches a high-risk path, so two reviewers must agree.
    pub(in crate::mestari) risky: bool,
    /// What was decided, in lines for the person, which the loop prints and clears.
    pub(in crate::mestari) told: Vec<String>,
}

impl RunState {
    /// A run that starts in round 1 with nothing carried, judged against `base` on `branch`.
    pub(in crate::mestari) fn new(base: &str, branch: &str) -> Self {
        RunState {
            base: base.to_string(),
            branch: branch.to_string(),
            feedback: String::new(),
            prior: None,
            follow_ups: Vec::new(),
            start: 1,
            reuse: None,
            approved: None,
            carried: None,
            builder: None,
            deviated: Vec::new(),
            builder_limits: 0,
            review_limits: 0,
            ci_red: false,
            approval: None,
            checked: String::new(),
            risky: false,
            told: Vec::new(),
        }
    }

    /// How many reviewers the round's change needs: two that must agree when it is high risk.
    pub(in crate::mestari) fn reviewers(&self) -> usize {
        if self.risky {
            2
        } else {
            1
        }
    }

    /// What a review narrows itself to: the earlier blockers, whose fix alone it reads. A
    /// high-risk change has none: both reviewers read all of it every round, since they must
    /// agree on all of it.
    pub(in crate::mestari) fn fix_only(&self) -> Option<&Prior> {
        self.prior.as_ref().filter(|_| !self.risky)
    }

    /// Remind the builder of the review's blockers, when a review named some.
    pub(super) fn blockers_too(&mut self) {
        if let Some(p) = &self.prior {
            self.feedback.push_str(&format!(
                "\n\nThe review's blockers still need fixing too:\n\n{}",
                p.blockers
            ));
        }
    }

    /// Leave a line for the person about what was decided.
    pub(super) fn tell(&mut self, line: impl Into<String>) {
        self.told.push(line.into());
    }
}

/// What an earlier round's reviewers asked for, so the next review judges only the fix.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub(in crate::mestari) struct Prior {
    /// The commit those reviewers judged.
    pub(in crate::mestari) reviewed: String,
    /// The fix plan they handed the builder, one numbered step per finding in the change (or,
    /// in a log written before plans, the blockers they named); after a red CI, its failure.
    pub(in crate::mestari) blockers: String,
    /// Their findings outside the change, for the next reviewer to keep or drop. Findings in
    /// the change are among the fixes asked for (`blockers`), which the next review checks.
    pub(in crate::mestari) follow_ups: Vec<Finding>,
}

/// A round's review that every reviewer approved, as `run.round` records it in `approved`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(in crate::mestari) struct Approval {
    /// The commit the review read.
    pub(in crate::mestari) reviewed: String,
    /// The commit the change lands as: the one reviewed, or Paja's own merge of the default
    /// branch into it at the turn to land, checked again.
    pub(in crate::mestari) commit: String,
    /// How many reviewers approved it: a change that needs more now is reviewed again.
    pub(in crate::mestari) reviewers: usize,
    /// The findings it lands with, in the change and outside it.
    pub(in crate::mestari) findings: Vec<Finding>,
}

/// The findings outside the change, the ones a re-review is asked to keep or drop.
pub(in crate::mestari) fn outside(findings: &[Finding]) -> Vec<Finding> {
    findings
        .iter()
        .filter(|f| f.kind == FindingKind::Outside)
        .cloned()
        .collect()
}
