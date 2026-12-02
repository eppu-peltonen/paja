//! The rules of an item's run: what a round does next, from what its last phase found and the
//! state the run carries. [`decide`] reads no clock, starts nothing, records nothing and touches
//! no file. The loop in `mod.rs` runs the phase it names, hands back what happened, records the
//! round from what it returned, and goes on.
//!
//! The phases keep the run's books themselves (the commit they checked, the base a merge at the
//! turn to land moved to, the builder's session); every choice of what follows is made here.

use super::builder::{end_with_shape, names_a_design_rule};
use super::follow_ups::to_fix;
use super::{Review, ReviewVerdict, RoundVerdict, MAX_ROUNDS, MODELS_FILE};

mod state;
mod steps;
#[cfg(test)]
mod tests;

pub(super) use state::{outside, Approval, Prior, RunState};
pub(super) use steps::{
    Back, Build, CatchUp, Checks, Escalation, Happened, Landed, Phase, Reviewed, RoundEnd, Then,
};

/// What round `round` does next, now that `happened`, and the state it goes on with.
pub(super) fn decide(state: RunState, round: u32, happened: Happened) -> (Then, RunState) {
    let mut state = state;
    let then = match happened {
        Happened::Build(build) => built(&mut state, round, build),
        Happened::CatchUp(caught) => caught_up(&mut state, round, caught),
        Happened::Checks(checks) => checked(&mut state, round, checks),
        Happened::Review(reviewed) => judged(&mut state, round, reviewed),
        Happened::Landing(landed) => landing(&mut state, round, landed),
    };
    (then, state)
}

/// Back to the builder with the round's verdict and detail; the fifth round is the last.
fn back(round: u32, verdict: RoundVerdict, detail: String) -> Then {
    Then::Back(Back {
        verdict,
        detail,
        unlanded: Vec::new(),
        last: round >= MAX_ROUNDS,
    })
}

/// What the round leaves must be a finished change: a merge Paja handed over is finished, the
/// round committed something, and after a review it committed a fix. A question goes to the
/// person at once; a turn limit sends the builder back to finish smaller once and escalates the
/// second time.
fn built(state: &mut RunState, round: u32, build: Build) -> Then {
    match build {
        Build::Committed { head } => {
            // A round after a review must commit a fix; an empty fix is never reviewed.
            let Some(prior) = state.prior.as_ref().filter(|p| p.reviewed == head) else {
                return Then::Run(Phase::CatchUp);
            };
            let blockers = &prior.blockers;
            state.feedback = format!(
                "The previous round made no new commits. Fix these blockers and commit:\n\n{blockers}"
            );
            state.tell("the builder committed no fix; asking again");
            back(round, RoundVerdict::NoChange, state.feedback.clone())
        }
        Build::Nothing => {
            state.feedback =
                "The previous round made no commits. Make the change and commit it.".into();
            state.tell("the builder committed nothing; asking again");
            back(round, RoundVerdict::NoChange, state.feedback.clone())
        }
        Build::Unfinished(caught) => {
            let branch = &state.branch;
            state.feedback = match caught {
                CatchUp::Conflict(files) => format!(
                    "The merge of {} isn't finished: these files still have conflicts: {}. \
                     Paja started the merge again, so they hold conflict markers. Resolve each \
                     one, keeping what both sides meant, then `git add` the files and `git \
                     commit -m '<message>'` to finish the merge.",
                    branch,
                    files.join(", ")
                ),
                // The default branch moved so the merge is clean now, or the branch already
                // holds it: nothing is left to resolve.
                CatchUp::Current(_) | CatchUp::Merged(_) => format!(
                    "The merge of {branch} wasn't finished and Paja has started it again. Make \
                     the change and commit it."
                ),
            };
            state.blockers_too();
            state.tell("the builder left the merge unfinished; asking again");
            back(round, RoundVerdict::Conflict, state.feedback.clone())
        }
        Build::Asked(asked) => Then::Escalate(Escalation {
            question: format!("Paja's builder needs a decision before it can go on:\n\n{asked}"),
            quoted: String::new(),
            context: String::new(),
            end: RoundEnd::Ended {
                verdict: RoundVerdict::Question,
                detail: asked,
            },
        }),
        Build::TurnLimit { note, merge } => {
            state.builder_limits += 1;
            if state.builder_limits > 1 {
                return turn_limit_twice(note);
            }
            state.tell(format!("{note}; asking it to finish smaller"));
            state.feedback = format!(
                "Your last session stopped because {note}. Finish smaller: do only what the \
                 issue needs, avoid long explorations, commit what works, and keep outputs \
                 short (pipe long ones through `tail` or `grep`)."
            );
            // A merge it was finishing still has conflicts: name them, or the next round
            // starts without knowing.
            if let Some(merge) = merge {
                state.feedback.push_str(&format!("\n\n{merge}"));
            }
            state.blockers_too();
            back(round, RoundVerdict::TurnLimit, note)
        }
        Build::UsageLimit(limit) => Then::Pause(limit),
    }
}

/// The same kind of step hit its turn limit a second time in this run: ask a person rather
/// than spend another round.
fn turn_limit_twice(note: String) -> Then {
    Then::Escalate(Escalation {
        question: format!(
            "In this run {note}, the second time that step stopped at its turn limit. The issue \
             may be too big for one change: split it into smaller issues, or raise the limit \
             with a `max-turns` line in `{MODELS_FILE}` on the default branch, then answer with \
             what you changed."
        ),
        quoted: String::new(),
        context: String::new(),
        end: RoundEnd::Ended {
            verdict: RoundVerdict::TurnLimit,
            detail: note,
        },
    })
}

/// The catch-up: the change is judged as it would land. A conflict goes to the builder.
fn caught_up(state: &mut RunState, round: u32, caught: CatchUp) -> Then {
    match caught {
        CatchUp::Current(tip) | CatchUp::Merged(tip) => {
            state.base = tip;
            Then::Run(Phase::Checks)
        }
        CatchUp::Conflict(files) => {
            // An approved change from the run that stopped meets main as at the turn to land.
            let approved = state.approval.is_some();
            let prior = state.prior.as_ref();
            state.feedback = conflict_feedback(&state.branch, approved, &files, prior);
            state.tell(format!(
                "the branch conflicts with {}; sending the merge to the builder",
                state.branch
            ));
            back(round, RoundVerdict::Conflict, files.join(", "))
        }
    }
}

/// Vasara's checks: a failure goes back to the builder. A passed change is reviewed by one
/// reviewer, or two when it is high risk, unless the run that stopped already approved it with
/// as many.
fn checked(state: &mut RunState, round: u32, checks: Checks) -> Then {
    match checks {
        Checks::Hidden(hidden) => {
            state.feedback = hidden.clone();
            state.blockers_too();
            back(round, RoundVerdict::IndexFlags, hidden)
        }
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
            back(round, verdict, failure)
        }
        Checks::Passed { risky, rewritten } => {
            state.risky = risky;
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
                    state.follow_ups = approval.findings;
                    Then::Land(None)
                }
                None => Then::Run(Phase::Review),
            }
        }
    }
}

/// How the builder's feedback and progress name what failed: the commands or the structure check.
fn failed_check(verdict: &RoundVerdict) -> &'static str {
    if verdict.is_structure() {
        "Vasara's structure check"
    } else {
        "Vasara's checks"
    }
}

/// What the builder is told when merging the latest `branch` conflicts in `files`, with the
/// review's blockers when they still need fixing. `after_review` is for a conflict at the turn to
/// land, when `branch` moved on after the review rather than since the branch was made.
fn conflict_feedback(
    branch: &str,
    after_review: bool,
    files: &[String],
    prior: Option<&Prior>,
) -> String {
    let when = if after_review {
        "after the review"
    } else {
        "since this branch was made"
    };
    let mut feedback = format!(
        "{branch} moved on {when}, and merging it conflicts in: {}. Paja \
         started the merge: the conflicted files hold conflict markers. Resolve each one, keeping \
         what both sides meant, then `git add` the files and `git commit -m '<message>'` to \
         finish the merge.",
        files.join(", ")
    );
    if let Some(prior) = prior {
        feedback.push_str(&format!(
            "\n\nThe review's blockers still need fixing too:\n\n{}",
            prior.blockers
        ));
    }
    feedback
}

/// The review: a reviewer at its turn limit sends the builder back to make the change easier to
/// review once and escalates the second time; verdicts are judged.
fn judged(state: &mut RunState, round: u32, reviewed: Reviewed) -> Then {
    match reviewed {
        Reviewed::Verdicts(reviews) => verdicts(state, round, &reviews),
        Reviewed::TurnLimit(note) => {
            state.review_limits += 1;
            if state.review_limits > 1 {
                return turn_limit_twice(note);
            }
            state.tell(format!(
                "{note}; asking the builder to make the change easier to review"
            ));
            state.feedback = format!(
                "The change was not reviewed: {note} reading it. Make it smaller and easier to \
                 review: drop anything the issue doesn't need, and commit."
            );
            state.blockers_too();
            back(round, RoundVerdict::TurnLimit, note)
        }
        Reviewed::UsageLimit(limit) => Then::Pause(limit),
    }
}

/// What the reviews decide: findings left in an approved change go back to the builder before
/// the round limit, an approval goes on to the landing, an escalation or a split on a high-risk
/// change goes to the arbiter, and a reviewer's `changes` go back to the builder.
fn verdicts(state: &mut RunState, round: u32, reviews: &[Review]) -> Then {
    // Only the latest review's findings count: an earlier round's may be about code the fix
    // has since changed.
    state.follow_ups.clear();
    for finding in reviews.iter().flat_map(|r| &r.follow_ups) {
        if !finding.text.trim().is_empty() && !state.follow_ups.contains(finding) {
            state.follow_ups.push(finding.clone());
        }
    }
    let verdicts: Vec<ReviewVerdict> = reviews.iter().map(|r| r.verdict.clone()).collect();
    let all_land = verdicts.iter().all(ReviewVerdict::lands);
    // Every finding in the change is fixed in it: a clean `land` with some still open goes
    // back to the builder, until the last round, which lands with them listed.
    let fixes: Vec<String> = to_fix(&state.follow_ups)
        .iter()
        .map(|f| f.shown())
        .collect();
    if all_land && !fixes.is_empty() && round < MAX_ROUNDS {
        let list = fixes.join("\n\n");
        state.tell("review left findings; sending them back to the builder");
        state.feedback = format!(
            "The reviewers would land this once these findings are fixed. Fix each one, or \
             leave one only when it is plainly wrong, and commit:\n\n{list}"
        );
        state.prior = Some(Prior {
            reviewed: state.checked.clone(),
            blockers: list,
            follow_ups: outside(&state.follow_ups),
        });
        return back(round, RoundVerdict::Reviewed(verdicts), summaries(reviews));
    }
    // The approved review's findings go in the log too: a run stopped at the turn to land, or
    // in the CI wait, resumes with them and without reviewing again.
    let end = RoundEnd::Noted {
        verdict: RoundVerdict::Reviewed(verdicts.clone()),
        detail: summaries(reviews),
        noted: outside(&state.follow_ups),
        approved: all_land.then(|| Approval {
            reviewed: state.checked.clone(),
            commit: state.checked.clone(),
            reviewers: state.reviewers(),
            findings: state.follow_ups.clone(),
        }),
    };
    if let Some(esc) = reviews.iter().find(|r| r.verdict.asks()) {
        return Then::Escalate(Escalation {
            question: esc.question.clone(),
            quoted: String::new(),
            context: summaries(reviews),
            end,
        });
    }
    if all_land {
        return Then::Land(Some(end));
    }
    if state.risky && verdicts.iter().any(ReviewVerdict::lands) {
        // High-risk reviewers must agree; a split is a question, not another round.
        let said = summaries(reviews);
        return Then::Escalate(Escalation {
            question: format!("The two reviewers disagree on this high-risk change.\n\n{said}"),
            quoted: said,
            context: String::new(),
            end,
        });
    }
    changes_asked(state, round, reviews)
}

/// A reviewer asked for changes: its blockers, and every other finding in the change, go back
/// to the builder, and the next review narrows itself to them.
fn changes_asked(state: &mut RunState, round: u32, reviews: &[Review]) -> Then {
    // A `changes` verdict without comments still names something: its summary.
    let blockers = reviews
        .iter()
        .filter(|r| r.verdict.wants_changes())
        .map(|r| {
            if r.comments.trim().is_empty() {
                r.summary.as_str()
            } else {
                r.comments.as_str()
            }
        })
        .filter(|text| !text.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    state.feedback = format!("A reviewer asked for changes:\n\n{blockers}");
    // Every other finding in the change is fixed in it too. A nit that needs more than a
    // rename or a comment may be left.
    let others: Vec<String> = to_fix(&state.follow_ups)
        .iter()
        .map(|f| f.shown())
        .collect();
    if !others.is_empty() {
        state.feedback.push_str(&format!(
            "\n\nThe reviewers also noted these findings. Fix each one; a nit that needs \
             more than a rename or a comment may be left:\n\n{}",
            others.join("\n\n")
        ));
    }
    end_with_shape(&mut state.feedback, names_a_design_rule(&blockers));
    // Without named blockers there is nothing to narrow the next review to. The other
    // findings in the change join the fixes it checks; only those outside it are kept or
    // dropped.
    let follow_ups = outside(&state.follow_ups);
    state.prior = (!blockers.is_empty()).then(|| {
        let mut asked = blockers;
        if !others.is_empty() {
            asked.push_str(&format!("\n\n{}", others.join("\n\n")));
        }
        Prior {
            reviewed: state.checked.clone(),
            blockers: asked,
            follow_ups,
        }
    });
    let verdict = RoundVerdict::Reviewed(reviews.iter().map(|r| r.verdict.clone()).collect());
    back(round, verdict, summaries(reviews))
}

/// The turn to land: a conflict or failed checks on the latest default branch, or a red CI, is
/// a round for the builder like any other. A red CI at the round limit keeps what the change
/// would have landed without.
fn landing(state: &mut RunState, round: u32, landed: Landed) -> Then {
    let branch = state.branch.clone();
    match landed {
        Landed::Conflict(files) => {
            state.feedback = conflict_feedback(&branch, true, &files, None);
            state.prior = None;
            state.tell(format!(
                "{branch} moved on after the review and conflicts with the branch; sending the \
                 merge to the builder"
            ));
            back(round, RoundVerdict::Conflict, files.join(", "))
        }
        Landed::Failed { verdict, failure } => {
            let what = failed_check(&verdict);
            state.feedback = format!(
                "{branch} moved on after the review, and with it merged in {what} fail. Fix the \
                 cause, not the check:\n\n{failure}"
            );
            end_with_shape(&mut state.feedback, verdict.is_structure());
            // The next review reads all of it: the fix comes after a merge.
            state.prior = None;
            state.tell(format!(
                "{what} failed on the latest default branch; sending the failure back to the \
                 builder"
            ));
            back(round, verdict, failure)
        }
        Landed::CiRed { commit, why, left } => {
            state.tell("CI failed; sending the failure back to the builder");
            state.ci_red = true;
            state.feedback = why.clone();
            // Every finding in the change was fixed before landing, so only those outside
            // it are left for the re-reviewer to keep or drop.
            state.prior = Some(Prior {
                reviewed: commit,
                blockers: why.clone(),
                follow_ups: outside(&state.follow_ups),
            });
            let mut then = back(round, RoundVerdict::CiFailed, why);
            if let Then::Back(back) = &mut then {
                if back.last {
                    back.unlanded = left;
                }
            }
            then
        }
        Landed::Over(report) => Then::Stop(report),
    }
}

/// Each review's verdict and summary, one line per reviewer.
fn summaries(reviews: &[Review]) -> String {
    reviews
        .iter()
        .enumerate()
        .map(|(i, r)| format!("Reviewer {}: {} — {}", i + 1, r.verdict, r.summary))
        .collect::<Vec<_>>()
        .join("\n")
}
