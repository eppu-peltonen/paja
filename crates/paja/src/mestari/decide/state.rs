//! What an item's run carries from round to round, which [`super::decide`] reads and returns.

pub(in crate::mestari) use crate::run::{Approval, Prior};

use leima::land::{decide, Base, Ci, Decision, Facts};
use leima::review::{Given, Need};
use leima::ticket::Maker;

use crate::mestari::follow_ups::{Finding, FindingKind};
use crate::mestari::session::carried::Carried;
use crate::run::{Repeated, StepUsage};

/// Where a round's checks passed, which a resumed run of that round may reuse: the commit, the
/// default branch's tip they ran against, and a check that passed only when run again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::mestari) struct CheckedAt {
    pub(in crate::mestari) commit: String,
    pub(in crate::mestari) base: String,
    pub(in crate::mestari) repeated: Option<Repeated>,
}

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
    pub(in crate::mestari) reuse: Option<CheckedAt>,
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
    /// The `Settled:` lines of the builder's last final message in this run: where it settled a
    /// step of the fix plan another way than suggested, and why, for the re-review to judge.
    pub(in crate::mestari) settled: Vec<String>,
    /// How often each kind of step hit its turn limit in this run: a second hit escalates.
    pub(in crate::mestari) builder_limits: u32,
    pub(in crate::mestari) review_limits: u32,
    /// Whether the last round ended on a red CI, whose feedback holds a CI log.
    pub(in crate::mestari) ci_red: bool,
    /// How many waits for the pull request's CI in this run ended with it late or still going.
    pub(in crate::mestari) ci_waits: u32,
    /// How many rounds since the item was last queued went back to the builder for a conflict
    /// with the default branch: each adds a round to the run's limit, up to a cap.
    pub(in crate::mestari) merge_rounds: u32,
    /// The round under way: the approval of the run that stopped, which holds only while the
    /// build is skipped.
    pub(in crate::mestari) approval: Option<Approval>,
    /// The round under way: the commit Vasara's checks judge, once the build is done.
    pub(in crate::mestari) checked: String,
    /// The round under way: the change touches a high-risk path, so two reviewers must agree.
    pub(in crate::mestari) risky: bool,
    /// The round under way: the safety boundary paths the change touches, so it lands only once
    /// the person approves it.
    pub(in crate::mestari) boundary: Vec<String>,
    /// The person approved the change the cut-off round's approval names, at the safety
    /// boundary. It holds only with that approval: the first checks that pass take it.
    pub(in crate::mestari) person_approved: bool,
    /// The round under way: what its change needs to land, by the paths it touches.
    pub(in crate::mestari) need: Need,
    /// The round under way: the person approved the change it lands (`leima approve`, which
    /// resume records), so the owner's approval is among what it has.
    pub(in crate::mestari) owner: bool,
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
            settled: Vec::new(),
            builder_limits: 0,
            review_limits: 0,
            ci_red: false,
            ci_waits: 0,
            merge_rounds: 0,
            approval: None,
            checked: String::new(),
            risky: false,
            boundary: Vec::new(),
            person_approved: false,
            need: Need::Standard,
            owner: false,
            told: Vec::new(),
        }
    }

    /// The last round this run may reach ([`super::round_limit`]).
    pub(in crate::mestari) fn round_limit(&self) -> u32 {
        super::round_limit(self.merge_rounds)
    }

    /// How many reviewers the round's change needs: two that must agree when it is high risk.
    pub(in crate::mestari) fn reviewers(&self) -> usize {
        if self.risky {
            2
        } else {
            1
        }
    }

    /// Whether the round's approved change may merge, by Leima's gate ([`decide`]): the commit
    /// Vasara passed on is the one pushed, on the base it was checked against, with CI left to
    /// the landing, which merges only once it passed. Its reviewers are Claude Code sessions, one
    /// maker's, each recorded with its verdict (`mestari/verdict.rs`); the owner's approval is
    /// the person's answer to a hold.
    pub(in crate::mestari) fn landing(&self) -> Decision {
        let facts = Facts {
            head: self.checked.clone(),
            local: self.checked.clone(),
            remote: self.checked.clone(),
            base: Base::Contains,
            stamp: Some(self.base.clone()),
            standard: self.base.clone(),
            need: self.need,
            given: Given {
                approvals: vec![Maker::Anthropic; self.reviewers()],
                changes: Vec::new(),
                owner: self.owner,
                boundary: self.owner && !self.boundary.is_empty(),
            },
            ci: Ci::None,
        };
        decide(&facts)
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

/// The findings outside the change, the ones a re-review is asked to keep or drop.
pub(in crate::mestari) fn outside(findings: &[Finding]) -> Vec<Finding> {
    findings
        .iter()
        .filter(|f| f.kind == FindingKind::Outside)
        .cloned()
        .collect()
}
