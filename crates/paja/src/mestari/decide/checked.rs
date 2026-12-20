//! Vasara's part of the round's rules: what follows the checks.

use super::{back, failed_check, to_land, Checks, Phase, RunState, Then};
use crate::mestari::builder::end_with_shape;
use crate::mestari::RoundVerdict;

/// Vasara's checks: a failure goes back to the builder. A passed change is reviewed by one
/// reviewer, or two when it is high risk, unless the run that stopped already approved it with
/// as many.
pub(super) fn checked(state: &mut RunState, round: u32, checks: Checks) -> Then {
    match checks {
        Checks::Hidden(hidden) => {
            state.feedback = hidden.clone();
            state.blockers_too();
            back(round, RoundVerdict::IndexFlags, hidden, state)
        }
        Checks::DiskFull(largest) => super::disk::parked(&largest),
        Checks::Failed { verdict, failure } => {
            let what = failed_check(&verdict);
            state.feedback = if state.approval.is_some() {
                format!(
                    "{} moved on after the review, and with it merged in {what} fail. Fix the \
                     cause, not the check:\n\n{failure}",
                    state.branch
                )
            } else {
                format!("{what} failed. Fix the cause, not the check:\n\n{failure}")
            };
            state.blockers_too();
            end_with_shape(&mut state.feedback, verdict.is_structure());
            state.tell(format!(
                "{what} failed; sending the failure back to the builder"
            ));
            back(round, verdict, failure, state)
        }
        Checks::Passed {
            need,
            rewritten,
            boundary,
        } => {
            state.need = need;
            state.risky = need != leima::review::Need::Standard;
            state.owner = false;
            state.boundary = boundary;
            // The person's approval goes with the review's: taken here, used only with it.
            let by_person = std::mem::take(&mut state.person_approved);
            let reviewers = state.reviewers();
            // `.paja/high-risk` on the default branch may have changed since the approval.
            if let Some(fewer) = state.approval.as_ref().filter(|a| a.reviewers < reviewers) {
                let line = format!(
                    "the change is high risk now and needs {reviewers} reviewers, but {} \
                     approved it; reviewing it again",
                    fewer.reviewers
                );
                state.tell(line);
                state.approval = None;
            }
            // A fix that merged or rewrote history isn't a plain diff on what was reviewed:
            // the review reads it all.
            if rewritten {
                state.prior = None;
            }
            match state.approval.take() {
                Some(approval) => {
                    state.tell("the review already approved this change; skipping it");
                    if by_person {
                        state.tell("the person approved it; landing it");
                        // Their approval holds for this landing, a wait for late CI included.
                        state.owner = true;
                    }
                    state.follow_ups = approval.findings;
                    to_land(state, None)
                }
                None => Then::Run(Phase::Review),
            }
        }
    }
}
