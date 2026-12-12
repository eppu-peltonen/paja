//! The rules of an item's run: what a round does next, from what its last phase found and the
//! state the run carries. [`decide`] reads no clock, starts nothing, records nothing and touches
//! no file. The loop in `mod.rs` runs the phase it names, hands back what happened, records the
//! round from what it returned, and goes on.
//!
//! The phases keep the run's books themselves (the commit they checked, the base a merge at the
//! turn to land moved to, the builder's session); every choice of what follows is made here.

use super::builder::{end_with_shape, names_a_design_rule};
use super::follow_ups::{plan, to_fix, Finding, FindingKind, Step, SETTLE_THE_FINDINGS};
use super::{is_high_risk, lines, Review, ReviewVerdict, RoundVerdict, MAX_ROUNDS, MODELS_FILE};

mod state;
mod steps;
#[cfg(test)]
mod tests;

pub(super) use state::{outside, Approval, Prior, RunState};
pub(super) use steps::{
    Ask, Back, Build, CatchUp, Checks, Escalation, Happened, Landed, Phase, Reviewed, RoundEnd,
    Then,
};

/// How many times a run waits for a pull request's CI before it asks the person, when each wait
/// ends with CI late to start or still going. GitHub can start a workflow many minutes late or
/// keep a job queued for a while, and another wait is what a person would answer then.
pub(super) const CI_WAITS: u32 = 3;

/// The most environment changes runs make for one item: a change that didn't make the checks
/// run is the arbiter's to settle, so an item never loops through environment changes.
pub(super) const ENVIRONMENT_CHANGES: u32 = 2;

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

/// The safety boundary as `.paja/boundary` on the default branch lists it (`file`, None when it
/// is missing): path prefixes, one per line, in the format of `.paja/high-risk`. A missing or
/// empty file names no path.
pub(crate) fn boundary_list(file: Option<&str>) -> Vec<String> {
    file.map(lines).unwrap_or_default()
}

/// The safety boundary paths among `paths`, the files a change touches: each that an entry of
/// `list` ([`boundary_list`]) names, matched as a high-risk path is. A change that touches any
/// lands only once the person approves it.
pub(super) fn boundary_touched(paths: &[impl AsRef<str>], list: &[String]) -> Vec<String> {
    paths
        .iter()
        .map(AsRef::as_ref)
        .filter(|path| is_high_risk(path, list))
        .map(str::to_string)
        .collect()
}

/// The turn to land an approved change, after recording `end`: one that touches the safety
/// boundary is held for the person at its merge. [`checked`] empties [`RunState::boundary`] once
/// the person approved the change.
fn to_land(state: &RunState, end: Option<RoundEnd>) -> Then {
    if state.boundary.is_empty() {
        Then::Land(end)
    } else {
        Then::Hold(end)
    }
}

/// The most rounds a run adds to [`MAX_ROUNDS`] for merging the default branch in: a round that
/// went back to the builder only because the branch conflicts with it doesn't use up one of the
/// rounds the change gets to settle its review, up to this many times.
pub(super) const MERGE_ROUNDS: u32 = 3;

/// The last round a run may reach once `merge_rounds` of its rounds went back to the builder
/// for a conflict with the default branch.
pub(super) fn round_limit(merge_rounds: u32) -> u32 {
    MAX_ROUNDS + merge_rounds.min(MERGE_ROUNDS)
}

/// Back to the builder with the round's verdict and detail. A conflict with the default branch
/// adds a round to the run's limit, up to [`MERGE_ROUNDS`]; the round at the limit is the last.
fn back(round: u32, verdict: RoundVerdict, detail: String, state: &mut RunState) -> Then {
    if verdict == RoundVerdict::Conflict {
        state.merge_rounds += 1;
    }
    // The waits for CI count for one landing: a change back from the builder lands afresh.
    state.ci_waits = 0;
    Then::Back(Back {
        verdict,
        detail,
        unlanded: Vec::new(),
        last: round >= state.round_limit(),
    })
}

/// What the round leaves must be a finished change: a merge Paja handed over is finished, the
/// round committed something, and after a review it committed a fix. A question goes to the
/// person at once; a turn limit hands the work to the next session once and escalates the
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
            back(round, RoundVerdict::NoChange, state.feedback.clone(), state)
        }
        Build::Nothing => {
            state.feedback =
                "The previous round made no commits. Make the change and commit it.".into();
            state.tell("the builder committed nothing; asking again");
            back(round, RoundVerdict::NoChange, state.feedback.clone(), state)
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
            back(round, RoundVerdict::Conflict, state.feedback.clone(), state)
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
        // An environment that installs the wrong toolchain is the run's to change; past the
        // cap, a technical question the arbiter settles. The person is never asked to edit the
        // environment files.
        Build::Environment { need, made } if made < ENVIRONMENT_CHANGES => Then::Environment(need),
        Build::Environment { need, .. } => Then::Escalate(Escalation {
            question: super::environment::question(&need),
            quoted: String::new(),
            context: String::new(),
            end: RoundEnd::Ended {
                verdict: RoundVerdict::Question,
                detail: need,
            },
        }),
        Build::TurnLimit {
            note,
            merge,
            handed,
        } => {
            state.builder_limits += 1;
            if state.builder_limits > 1 {
                return turn_limit_twice(note, handed.left());
            }
            state.tell(format!("{note}; handing its work to the next session"));
            state.feedback = handed.feedback(&note);
            // A merge it was finishing still has conflicts: name them, or the next round
            // starts without knowing.
            if let Some(merge) = merge {
                state.feedback.push_str(&format!("\n\n{merge}"));
            }
            state.blockers_too();
            back(round, RoundVerdict::TurnLimit, note, state)
        }
        Build::UsageLimit(limit) => Then::Pause(limit),
    }
}

/// The same kind of step hit its turn limit a second time in this run: ask a person rather
/// than spend another round, with what the step said is `left` when it said.
fn turn_limit_twice(note: String, left: Option<String>) -> Then {
    let left = left.map(|left| format!("\n\n{left}")).unwrap_or_default();
    Then::Escalate(Escalation {
        question: format!(
            "In this run {note}, the second time that step stopped at its turn limit.{left}\n\n\
             The issue may be too big for one change: split it into smaller issues, or raise \
             the limit with a `max-turns` line in `{MODELS_FILE}` on the default branch, then \
             answer with what you changed."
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
            back(round, RoundVerdict::Conflict, files.join(", "), state)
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
            back(round, RoundVerdict::IndexFlags, hidden, state)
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
            back(round, verdict, failure, state)
        }
        Checks::Passed {
            risky,
            rewritten,
            boundary,
        } => {
            state.risky = risky;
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
                    if by_person && !state.boundary.is_empty() {
                        state.tell("the person approved it at the safety boundary; landing it");
                        // Nothing is left to ask in this landing, a wait for late CI included.
                        state.boundary.clear();
                    }
                    state.follow_ups = approval.findings;
                    to_land(state, None)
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
                return turn_limit_twice(note, None);
            }
            state.tell(format!(
                "{note}; asking the builder to make the change easier to review"
            ));
            state.feedback = format!(
                "The change was not reviewed: {note} reading it. Make it smaller and easier to \
                 review: drop anything the issue doesn't need, and commit."
            );
            state.blockers_too();
            back(round, RoundVerdict::TurnLimit, note, state)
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
    // back to the builder as a fix plan, until the last round, which lands with them listed.
    let steps = plan_steps(reviews);
    if all_land && !steps.is_empty() && round < state.round_limit() {
        let plan = plan_of(&steps);
        state.tell("review left findings; sending them back to the builder");
        state.feedback = format!(
            "The reviewers would land this once these findings are settled. {SETTLE_THE_FINDINGS} \
             Commit the fix.\n\n{plan}"
        );
        state.prior = Some(Prior {
            reviewed: state.checked.clone(),
            blockers: plan,
            follow_ups: outside(&state.follow_ups),
        });
        return back(
            round,
            RoundVerdict::Reviewed(verdicts),
            summaries(reviews),
            state,
        );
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
        return to_land(state, Some(end));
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
    changes_asked(state, round, reviews, &steps)
}

/// The fix plan's findings, each with its reviewer when there are two, in the reviewers' order:
/// every finding in the change, and for a `changes` verdict that marked no `blocker` (a
/// reviewer that named its blockers in `comments`, as before findings were plan steps) one
/// blocker made from its comments, or its summary when it wrote none. A finding both reviewers
/// wrote is one step.
fn plan_steps(reviews: &[Review]) -> Vec<(Option<usize>, Finding)> {
    let two = reviews.len() > 1;
    let mut steps: Vec<(Option<usize>, Finding)> = Vec::new();
    for (i, review) in reviews.iter().enumerate() {
        let reviewer = two.then_some(i + 1);
        let marked = review
            .follow_ups
            .iter()
            .any(|f| f.kind == FindingKind::Blocker);
        if review.verdict.wants_changes() && !marked {
            let text = match review.comments.trim() {
                "" => review.summary.trim(),
                comments => comments,
            };
            if !text.is_empty() {
                steps.push((reviewer, Finding::new(FindingKind::Blocker, text)));
            }
        }
        for finding in to_fix(&review.follow_ups) {
            if !finding.text.trim().is_empty() && !steps.iter().any(|(_, s)| s == finding) {
                steps.push((reviewer, finding.clone()));
            }
        }
    }
    steps
}

/// The numbered fix plan of `steps` ([`plan`]).
fn plan_of(steps: &[(Option<usize>, Finding)]) -> String {
    let steps: Vec<Step> = steps
        .iter()
        .map(|(reviewer, finding)| Step {
            finding,
            reviewer: *reviewer,
        })
        .collect();
    plan(&steps)
}

/// A reviewer asked for changes: the fix plan of its blockers and every other finding in the
/// change goes back to the builder, and the next review narrows itself to it.
fn changes_asked(
    state: &mut RunState,
    round: u32,
    reviews: &[Review],
    steps: &[(Option<usize>, Finding)],
) -> Then {
    let plan = plan_of(steps);
    state.feedback = format!("A reviewer asked for changes. {SETTLE_THE_FINDINGS}\n\n{plan}");
    end_with_shape(&mut state.feedback, names_a_design_rule(&plan));
    // Without a plan there is nothing to narrow the next review to. Only the findings outside
    // the change are left for it to keep or drop.
    let follow_ups = outside(&state.follow_ups);
    state.prior = (!plan.is_empty()).then(|| Prior {
        reviewed: state.checked.clone(),
        blockers: plan,
        follow_ups,
    });
    let verdict = RoundVerdict::Reviewed(reviews.iter().map(|r| r.verdict.clone()).collect());
    back(round, verdict, summaries(reviews), state)
}

/// The turn to land: a conflict or failed checks on the latest default branch, or a red CI, is
/// a round for the builder like any other. A red CI at the round limit keeps what the change
/// would have landed without. CI late to start or still going is waited for again, from the
/// back of the queue to land, until [`CI_WAITS`] waits; then the person is asked.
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
            back(round, RoundVerdict::Conflict, files.join(", "), state)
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
            back(round, verdict, failure, state)
        }
        Landed::CiRed {
            commit,
            why,
            left,
            conflict,
        } => {
            state.feedback = why.clone();
            let verdict = if conflict {
                state.tell(format!(
                    "{branch} moved on and conflicts with the branch, so CI didn't run; sending \
                     the merge to the builder"
                ));
                // As for any conflict at the turn to land, the next review reads all of it.
                state.prior = None;
                RoundVerdict::Conflict
            } else {
                state.tell("CI failed; sending the failure back to the builder");
                state.ci_red = true;
                // Every finding in the change was fixed before landing, so only those outside
                // it are left for the re-reviewer to keep or drop.
                state.prior = Some(Prior {
                    reviewed: commit,
                    blockers: why.clone(),
                    follow_ups: outside(&state.follow_ups),
                });
                RoundVerdict::CiFailed
            };
            let mut then = back(round, verdict, why, state);
            if let Then::Back(back) = &mut then {
                if back.last {
                    back.unlanded = left;
                }
            }
            then
        }
        Landed::CiLate(why) => ci_late(state, why),
        Landed::Over(report) => Then::Stop(report),
    }
}

/// CI was late or still going when a wait ended: wait again, or ask the person once the run has
/// waited [`CI_WAITS`] times. No agent can make GitHub run CI, so the arbiter is skipped.
fn ci_late(state: &mut RunState, why: String) -> Then {
    state.ci_waits += 1;
    if state.ci_waits < CI_WAITS {
        state.tell(format!(
            "CI hasn't reported yet; waiting for it again ({} of {CI_WAITS} waits)",
            state.ci_waits + 1
        ));
        // The wait is a landing like the first: one held at the safety boundary stays held.
        return to_land(state, None);
    }
    Then::Ask(Ask {
        question: format!("Paja waited for CI {CI_WAITS} times. The last wait: {why}"),
        happened: format!(
            "The reviewers approved the change and its checks passed, but each of {CI_WAITS} \
             waits for the pull request's CI ended without a result."
        ),
        option: Some(
            "CI has run now, or was started again: wait for it and land the change if it is \
             green."
                .into(),
        ),
    })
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
