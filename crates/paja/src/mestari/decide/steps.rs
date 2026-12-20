//! What a phase found ([`Happened`]) and what the round does next ([`Then`]): the data
//! [`super::decide`] takes and returns.

use super::state::Approval;
use crate::mestari::follow_ups::Finding;
use crate::mestari::turns::HandOver;
use crate::mestari::{Review, RoundVerdict, RunReport, UsageLimit};

/// The phases of a round before the landing, which [`Then::Land`] names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::mestari) enum Phase {
    /// The builder makes the change, or fixes it.
    Build,
    /// The branch is brought up to date with the default branch.
    CatchUp,
    /// Vasara's checks judge the round's commit.
    Checks,
    /// One reviewer reads the change, or two that must agree when it is high risk.
    Review,
}

/// What a phase found.
pub(in crate::mestari) enum Happened {
    Build(Build),
    CatchUp(CatchUp),
    Checks(Checks),
    Review(Reviewed),
    Landing(Landed),
}

/// What the build left.
pub(in crate::mestari) enum Build {
    /// The round's commits are in place; `head` is the branch's tip.
    Committed { head: String },
    /// The round made no commits.
    Nothing,
    /// The builder left a merge Paja handed over unfinished; Paja started it again, and this is
    /// what that found.
    Unfinished(CatchUp),
    /// The builder asked for a decision.
    Asked(String),
    /// The builder found the checks can't run because the environment installs the wrong
    /// toolchain: what they need, and how many environment changes runs made for the item before.
    Environment { need: String, made: u32 },
    /// The builder hit its turn limit (`note` says which), with a merge it left unfinished and
    /// what it hands the next session.
    TurnLimit {
        note: String,
        merge: Option<String>,
        handed: HandOver,
    },
    /// The usage window stopped the build, or held it back.
    UsageLimit(UsageLimit),
}

/// What bringing a branch up to date with the default branch found.
pub(in crate::mestari) enum CatchUp {
    /// The branch already holds the default branch's tip, given here.
    Current(String),
    /// The default branch merged in cleanly; its tip, the new base.
    Merged(String),
    /// The merge conflicts in these files. It is left in progress for the builder to finish.
    Conflict(Vec<String>),
}

/// What Vasara's checks found.
pub(in crate::mestari) enum Checks {
    /// They passed on the round's commit, or already had. `need`: what the change needs to land,
    /// by the paths it touches ([`leima::review::need`]). `rewritten`: the fix after a review
    /// merged or rewrote history, so it isn't a plain diff on what was reviewed. `boundary`: the
    /// safety boundary paths it touches ([`leima::kaava::boundary_touched`]).
    Passed {
        need: leima::review::Need,
        rewritten: bool,
        boundary: Vec<String>,
    },
    /// The commit hides files with index flags; what to tell the builder.
    Hidden(String),
    /// The checks or the structure check failed (the round's verdict says which), with the
    /// failure, which includes checks that changed the worktree.
    Failed {
        verdict: RoundVerdict,
        failure: String,
    },
    /// The checks failed because the sandbox's disk stayed full, after a prune and a wait for
    /// space: its largest directories, each a path and its size in bytes.
    DiskFull(Vec<(String, u64)>),
}

/// What the review found.
pub(in crate::mestari) enum Reviewed {
    /// Each reviewer's verdict and findings.
    Verdicts(Vec<Review>),
    /// A reviewer hit its turn limit twice in the round (`note` says which).
    TurnLimit(String),
    /// The usage window stopped a reviewer.
    UsageLimit(UsageLimit),
}

/// What the turn to land found.
pub(in crate::mestari) enum Landed {
    /// The default branch moved after the review and merging it conflicts in these files.
    Conflict(Vec<String>),
    /// The default branch moved after the review, and with it merged in the checks fail.
    Failed {
        verdict: RoundVerdict,
        failure: String,
    },
    /// The default branch moved after the review, and the checks on the merge failed because the
    /// sandbox's disk stayed full: its largest directories, each a path and its size in bytes.
    DiskFull(Vec<(String, u64)>),
    /// CI failed on `commit` (`why`); `left` is what the change would have landed without.
    CiRed {
        commit: String,
        why: String,
        left: Vec<String>,
        /// GitHub ran no CI because the default branch moved on in a way the change conflicts
        /// with: a conflict with the default branch, not a failure of the change.
        conflict: bool,
    },
    /// The wait for CI ended with no checks yet, with checks still going, or without an answer
    /// from GitHub: why, in words for the person.
    CiLate(String),
    /// The run is over: the change landed, or the landing escalated.
    Over(RunReport),
}

/// What the round does next.
pub(in crate::mestari) enum Then {
    /// Run this phase.
    Run(Phase),
    /// Land the change, after recording the round as the review ended it when it did.
    Land(Option<RoundEnd>),
    /// As [`Then::Land`] up to the merge, then ask the person instead of merging: the approved
    /// change touches the safety boundary ([`super::RunState::boundary`] names the paths), so
    /// only the person's approval lands it. The arbiter is never asked.
    Hold(Option<RoundEnd>),
    /// Back to the builder: the next round starts from the run's state.
    Back(Back),
    /// Make the environment change the checks need ([`ENVIRONMENT_CHANGES`](super::environment::ENVIRONMENT_CHANGES)): Paja
    /// commits the setup script and the CI toolchain version on a branch of their own, and lands
    /// that pull request or holds it at the safety boundary for the person's approval.
    Environment(String),
    /// Ask the arbiter, then the person.
    Escalate(Escalation),
    /// Ask the person at once, with Mestari's own brief: no agent can settle it.
    Ask(Ask),
    /// The run is over.
    Stop(RunReport),
    /// The usage window paused the run: the item stays active.
    Pause(UsageLimit),
}

/// A round that goes back to the builder, with the verdict and detail its `run.round` records.
pub(in crate::mestari) struct Back {
    pub(in crate::mestari) verdict: RoundVerdict,
    pub(in crate::mestari) detail: String,
    /// What the change would have landed without, kept in the log once the round is recorded:
    /// at the round limit no round follows, and the run escalates.
    pub(in crate::mestari) unlanded: Vec<String>,
    /// The round was the last: no round follows, and the run escalates.
    pub(in crate::mestari) last: bool,
}

/// An escalation, with the round it ends.
pub(in crate::mestari) struct Escalation {
    pub(in crate::mestari) question: String,
    /// What the arbiter quotes as what happened.
    pub(in crate::mestari) quoted: String,
    /// What else the arbiter reads.
    pub(in crate::mestari) context: String,
    pub(in crate::mestari) end: RoundEnd,
}

/// A question for the person that skips the arbiter: what happened, and the one answer
/// Mestari recommends when there is one.
pub(in crate::mestari) struct Ask {
    pub(in crate::mestari) question: String,
    pub(in crate::mestari) happened: String,
    pub(in crate::mestari) option: Option<String>,
}

/// How the round's `run.round` is recorded when no round follows it.
pub(in crate::mestari) enum RoundEnd {
    Ended {
        verdict: RoundVerdict,
        detail: String,
    },
    /// A round the review ended: the findings outside the change it noted, and, when every
    /// reviewer approved, the approval a resumed run lands by.
    Noted {
        verdict: RoundVerdict,
        detail: String,
        noted: Vec<Finding>,
        approved: Option<Approval>,
    },
}
