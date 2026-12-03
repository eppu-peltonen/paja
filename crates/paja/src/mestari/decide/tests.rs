//! Each rule of the round loop ("Review rounds" in `docs/design/landing.md`) as a state, what
//! happened and the step that follows. No process, repository or home directory.

use super::{
    boundary_list, boundary_touched, decide, Approval, Back, Build, CatchUp, Checks, Escalation,
    Happened, Landed, Phase, Prior, Reviewed, RoundEnd, RunState, Then, CI_WAITS, MERGE_ROUNDS,
};
use crate::mestari::follow_ups::{Finding, FindingKind};
use crate::mestari::{Review, ReviewVerdict, RoundVerdict, RunReport, MAX_ROUNDS};

fn state() -> RunState {
    let mut state = RunState::new("base1", "main");
    state.checked = "head1".into();
    state
}

fn review(verdict: ReviewVerdict, findings: &[(FindingKind, &str)]) -> Review {
    Review {
        verdict,
        summary: "summary".into(),
        comments: "Fix the parser.".into(),
        question: "Which way?".into(),
        follow_ups: findings
            .iter()
            .map(|(kind, text)| Finding::new(*kind, *text))
            .collect(),
    }
}

fn land() -> Review {
    review(ReviewVerdict::Land, &[])
}

fn changes() -> Review {
    review(ReviewVerdict::Changes, &[])
}

fn reviewed(state: RunState, round: u32, reviews: Vec<Review>) -> (Then, RunState) {
    decide(state, round, Happened::Review(Reviewed::Verdicts(reviews)))
}

fn prior(reviewed: &str) -> Prior {
    Prior {
        reviewed: reviewed.into(),
        blockers: "Fix the parser.".into(),
        follow_ups: Vec::new(),
    }
}

fn approval(reviewers: usize) -> Approval {
    Approval {
        reviewed: "head1".into(),
        commit: "head1".into(),
        reviewers,
        findings: Vec::new(),
    }
}

#[track_caller]
fn back(then: Then) -> Back {
    match then {
        Then::Back(back) => back,
        _ => panic!("expected the round to go back to the builder"),
    }
}

#[track_caller]
fn escalation(then: Then) -> Escalation {
    match then {
        Then::Escalate(esc) => esc,
        _ => panic!("expected the run to escalate"),
    }
}

#[test]
fn at_most_five_rounds() {
    let (then, _) = reviewed(state(), MAX_ROUNDS - 1, vec![changes()]);
    assert!(!back(then).last);
    // After the fifth round a change the reviewers don't land escalates: no round follows.
    let (then, _) = reviewed(state(), MAX_ROUNDS, vec![changes()]);
    let back = back(then);
    assert!(back.last);
    assert_eq!(
        back.verdict,
        RoundVerdict::Reviewed(vec![ReviewVerdict::Changes])
    );
}

#[test]
fn a_conflict_with_the_default_branch_adds_a_round_up_to_three() {
    let conflict = || Happened::Landing(Landed::Conflict(vec!["a.rs".into()]));
    // A conflict in the fifth round is not the last: it adds the round it used.
    let (then, mut state) = decide(state(), MAX_ROUNDS, conflict());
    assert!(!back(then).last);
    let mut round = MAX_ROUNDS + 1;
    for _ in 1..MERGE_ROUNDS {
        let (then, next) = decide(state, round, conflict());
        assert!(!back(then).last, "round {round}");
        (state, round) = (next, round + 1);
    }
    // Past the cap a conflict uses up a round like any other, so the last round is the eighth.
    assert_eq!(state.round_limit(), MAX_ROUNDS + MERGE_ROUNDS);
    let (then, state) = reviewed(state, round, vec![changes()]);
    assert!(back(then).last && round == MAX_ROUNDS + MERGE_ROUNDS);
    // CI that GitHub didn't run because the branch conflicts with the default branch is such
    // a conflict too, not a red CI.
    let no_ci = Happened::Landing(Landed::CiRed {
        commit: "head1".into(),
        why: "CI did not run".into(),
        left: Vec::new(),
        conflict: true,
    });
    let (then, conflicted) = decide(super::RunState::new("b", "main"), MAX_ROUNDS, no_ci);
    let then = back(then);
    assert!(!then.last && then.verdict == RoundVerdict::Conflict && !conflicted.ci_red);
    // Nor does a review that left only findings to fix lose its round to the conflicts.
    let mut merged = state;
    merged.merge_rounds = 1;
    let nit = review(ReviewVerdict::Land, &[(FindingKind::Nit, "Rename x")]);
    let (then, _) = reviewed(merged, MAX_ROUNDS, vec![nit]);
    assert!(!back(then).last);
}

#[test]
fn the_waits_for_ci_count_per_landing() {
    let late = || Happened::Landing(Landed::CiLate("no CI checks appeared".into()));
    let (then, state) = decide(state(), 1, late());
    assert!(matches!(then, Then::Land(None)));
    // A conflict sends the change back to the builder: its next landing waits afresh.
    let conflict = Happened::Landing(Landed::Conflict(vec!["a.rs".into()]));
    let (_, mut state) = decide(state, 1, conflict);
    for _ in 1..CI_WAITS {
        let (then, next) = decide(state, 2, late());
        assert!(matches!(then, Then::Land(None)), "expected another wait");
        state = next;
    }
    assert!(matches!(decide(state, 2, late()).0, Then::Ask(_)));
}

#[test]
fn at_most_five_rounds_a_turn_limit_counts_without_a_verdict() {
    let limit = Build::TurnLimit {
        note: "the builder hit the turn limit of 50".into(),
        merge: Some("The merge of main isn't finished".into()),
    };
    let (then, state) = decide(state(), MAX_ROUNDS, Happened::Build(limit));
    let back = back(then);
    assert_eq!(back.verdict, RoundVerdict::TurnLimit);
    assert!(back.last);
    assert!(
        state.feedback.contains("Finish smaller"),
        "{}",
        state.feedback
    );
    assert!(
        state.feedback.contains("isn't finished"),
        "{}",
        state.feedback
    );
}

#[test]
fn at_most_five_rounds_a_second_builder_turn_limit_escalates() {
    let limit = || Build::TurnLimit {
        note: "the builder hit the turn limit of 50".into(),
        merge: None,
    };
    let (_, state) = decide(state(), 1, Happened::Build(limit()));
    let (then, _) = decide(state, 2, Happened::Build(limit()));
    let esc = escalation(then);
    assert!(esc.question.contains("max-turns"), "{}", esc.question);
    assert!(matches!(
        esc.end,
        RoundEnd::Ended {
            verdict: RoundVerdict::TurnLimit,
            ..
        }
    ));
}

#[test]
fn at_most_five_rounds_a_second_reviewer_turn_limit_escalates() {
    let limit = || Happened::Review(Reviewed::TurnLimit("reviewer 1 hit the turn limit".into()));
    let (then, state) = decide(state(), 1, limit());
    assert_eq!(back(then).verdict, RoundVerdict::TurnLimit);
    assert!(state.feedback.contains("easier to"), "{}", state.feedback);
    let (then, _) = decide(state, 2, limit());
    escalation(then);
}

#[test]
fn at_most_five_rounds_builder_and_reviewer_limits_are_counted_separately() {
    let builder = Build::TurnLimit {
        note: "the builder hit the turn limit of 50".into(),
        merge: None,
    };
    let (_, state) = decide(state(), 1, Happened::Build(builder));
    let reviewer = Reviewed::TurnLimit("reviewer 1 hit the turn limit".into());
    let (then, _) = decide(state, 2, Happened::Review(reviewer));
    back(then);
}

#[test]
fn every_finding_in_the_change_is_fixed_in_it_even_on_land() {
    let findings = [
        (FindingKind::Nit, "Rename x"),
        (FindingKind::Outside, "Off by one in z"),
    ];
    let (then, state) = reviewed(state(), 1, vec![review(ReviewVerdict::Land, &findings)]);
    let back = back(then);
    assert_eq!(
        back.verdict,
        RoundVerdict::Reviewed(vec![ReviewVerdict::Land])
    );
    assert!(state.feedback.contains("Rename x"), "{}", state.feedback);
    assert!(!state.feedback.contains("Off by one"), "{}", state.feedback);
    // The next review narrows itself to the fix, and still hears the finding outside it.
    let prior = state.prior.expect("a prior for the re-review");
    assert_eq!(prior.reviewed, "head1");
    assert_eq!(prior.follow_ups.len(), 1);
    assert_eq!(prior.follow_ups[0].kind, FindingKind::Outside);
}

#[test]
fn every_finding_in_the_change_is_fixed_in_it_outside_findings_alone_land() {
    let findings = [(FindingKind::Outside, "Off by one in z")];
    let (then, _) = reviewed(state(), 1, vec![review(ReviewVerdict::Land, &findings)]);
    let Then::Land(Some(RoundEnd::Noted {
        noted, approved, ..
    })) = then
    else {
        panic!("expected the change to land");
    };
    assert_eq!(noted.len(), 1);
    let approved = approved.expect("an approval a resumed run lands by");
    assert_eq!((approved.commit.as_str(), approved.reviewers), ("head1", 1));
}

#[test]
fn every_finding_in_the_change_is_fixed_in_it_changes_bring_the_other_findings() {
    let findings = [(FindingKind::Bug, "Wrong total")];
    let (then, state) = reviewed(state(), 1, vec![review(ReviewVerdict::Changes, &findings)]);
    back(then);
    assert!(
        state.feedback.contains("Fix the parser."),
        "{}",
        state.feedback
    );
    assert!(state.feedback.contains("Wrong total"), "{}", state.feedback);
    let prior = state.prior.expect("a prior for the re-review");
    assert!(prior.blockers.contains("Wrong total"), "{}", prior.blockers);
}

#[test]
fn every_finding_in_the_change_is_fixed_in_it_high_risk_reviewers_must_agree() {
    let mut split = state();
    split.risky = true;
    let (then, _) = reviewed(split, 1, vec![land(), changes()]);
    let esc = escalation(then);
    assert!(esc.question.contains("disagree"), "{}", esc.question);
    assert!(matches!(esc.end, RoundEnd::Noted { approved: None, .. }));
    // Both asking for changes is another round, not a split.
    let mut both = state();
    both.risky = true;
    let (then, _) = reviewed(both, 1, vec![changes(), changes()]);
    back(then);
    // Both landing lands, approved by two.
    let mut agree = state();
    agree.risky = true;
    let (then, _) = reviewed(agree, 1, vec![land(), land()]);
    let Then::Land(Some(RoundEnd::Noted {
        approved: Some(approved),
        ..
    })) = then
    else {
        panic!("expected the change to land");
    };
    assert_eq!(approved.reviewers, 2);
}

#[test]
fn every_finding_in_the_change_is_fixed_in_it_a_reviewer_may_escalate() {
    let (then, _) = reviewed(state(), 1, vec![review(ReviewVerdict::Escalate, &[])]);
    let esc = escalation(then);
    assert_eq!(esc.question, "Which way?");
    assert!(
        esc.context.contains("Reviewer 1: escalate"),
        "{}",
        esc.context
    );
}

#[test]
fn a_broken_design_rule_is_a_blocker() {
    let mut design = review(ReviewVerdict::Changes, &[]);
    design.comments = "Breaks design rule 3 in decide.rs: move the git call out.".into();
    let (_, named) = reviewed(state(), 1, vec![design]);
    let (_, plain) = reviewed(state(), 1, vec![changes()]);
    // The builder is told to fix the shape, not only the place.
    assert!(named.feedback.len() > plain.feedback.len() + 20);
    assert!(named.feedback.starts_with("A reviewer asked for changes"));
}

#[test]
fn at_the_round_limit_open_findings_land_with_the_change() {
    let findings = [(FindingKind::Nit, "Rename x")];
    let (then, _) = reviewed(
        state(),
        MAX_ROUNDS,
        vec![review(ReviewVerdict::Land, &findings)],
    );
    let Then::Land(Some(RoundEnd::Noted {
        approved: Some(approved),
        ..
    })) = then
    else {
        panic!("expected the change to land");
    };
    assert_eq!(approved.findings.len(), 1);
}

#[test]
fn at_the_round_limit_an_open_blocker_escalates() {
    let (then, _) = reviewed(state(), MAX_ROUNDS, vec![changes()]);
    assert!(back(then).last);
}

#[test]
fn at_the_round_limit_a_red_ci_escalates_with_what_did_not_land() {
    let red = || {
        Happened::Landing(Landed::CiRed {
            commit: "head1".into(),
            why: "test x failed".into(),
            left: vec!["[nit] Rename x".into()],
            conflict: false,
        })
    };
    let (then, state) = decide(state(), MAX_ROUNDS - 1, red());
    let early = back(then);
    assert!(!early.last && early.unlanded.is_empty());
    assert!(state.ci_red);
    assert_eq!(state.prior.as_ref().expect("a prior").reviewed, "head1");
    let (then, _) = decide(state, MAX_ROUNDS, red());
    let last = back(then);
    assert_eq!(last.verdict, RoundVerdict::CiFailed);
    assert!(last.last);
    assert_eq!(last.unlanded, ["[nit] Rename x"]);
}

#[test]
fn a_re_review_judges_the_fix() {
    let mut fix = state();
    fix.prior = Some(prior("old1"));
    let passed = Checks::Passed {
        risky: false,
        rewritten: false,
        boundary: Vec::new(),
    };
    let (then, fix) = decide(fix, 2, Happened::Checks(passed));
    assert!(matches!(then, Then::Run(Phase::Review)));
    assert_eq!(fix.fix_only().map(|p| p.reviewed.as_str()), Some("old1"));
}

#[test]
fn a_re_review_judges_the_fix_except_high_risk() {
    let mut risky = state();
    risky.prior = Some(prior("old1"));
    let passed = Checks::Passed {
        risky: true,
        rewritten: false,
        boundary: Vec::new(),
    };
    let (_, risky) = decide(risky, 2, Happened::Checks(passed));
    assert!(risky.fix_only().is_none());
    assert_eq!(risky.reviewers(), 2);
}

#[test]
fn a_re_review_judges_the_fix_unless_it_merged_or_rewrote_history() {
    let mut rewritten = state();
    rewritten.prior = Some(prior("old1"));
    let passed = Checks::Passed {
        risky: false,
        rewritten: true,
        boundary: Vec::new(),
    };
    let (_, rewritten) = decide(rewritten, 2, Happened::Checks(passed));
    assert!(rewritten.prior.is_none());
}

#[test]
fn a_re_review_judges_the_fix_and_a_round_that_commits_none_is_not_reviewed() {
    let mut none = state();
    none.prior = Some(prior("old1"));
    let committed = Build::Committed {
        head: "old1".into(),
    };
    let (then, none) = decide(none, 2, Happened::Build(committed));
    assert_eq!(back(then).verdict, RoundVerdict::NoChange);
    assert!(
        none.feedback.contains("Fix the parser."),
        "{}",
        none.feedback
    );
    let mut fixed = state();
    fixed.prior = Some(prior("old1"));
    let committed = Build::Committed {
        head: "new1".into(),
    };
    let (then, _) = decide(fixed, 2, Happened::Build(committed));
    assert!(matches!(then, Then::Run(Phase::CatchUp)));
    let (then, _) = decide(state(), 1, Happened::Build(Build::Nothing));
    assert_eq!(back(then).verdict, RoundVerdict::NoChange);
}

#[test]
fn one_change_lands_at_a_time_on_the_latest_default_branch() {
    let mut moved = state();
    moved.prior = Some(prior("old1"));
    let conflict = Landed::Conflict(vec!["a.rs".into()]);
    let (then, moved) = decide(moved, 2, Happened::Landing(conflict));
    assert_eq!(back(then).verdict, RoundVerdict::Conflict);
    // The fix after a merge is read whole.
    assert!(moved.prior.is_none());
    assert!(
        moved.feedback.contains("after the review"),
        "{}",
        moved.feedback
    );
    let failed = Landed::Failed {
        verdict: RoundVerdict::ChecksFailed,
        failure: "`cargo test` failed".into(),
    };
    let (then, moved) = decide(moved, 3, Happened::Landing(failed));
    assert_eq!(back(then).verdict, RoundVerdict::ChecksFailed);
    assert!(moved.feedback.contains("moved on after the review"));
    let over = RunReport::Landed {
        number: 5,
        pr: "url".into(),
        rounds: 3,
    };
    let (then, _) = decide(moved, 3, Happened::Landing(Landed::Over(over)));
    assert!(matches!(then, Then::Stop(RunReport::Landed { .. })));
}

#[test]
fn an_approval_from_a_stopped_run_lands_without_another_review() {
    let mut resumed = state();
    resumed.approval = Some(approval(1));
    let passed = Checks::Passed {
        risky: false,
        rewritten: false,
        boundary: Vec::new(),
    };
    let (then, _) = decide(resumed, 2, Happened::Checks(passed));
    assert!(matches!(then, Then::Land(None)));
    // A change now high risk needs two reviewers, so one approval no longer holds.
    let mut fewer = state();
    fewer.approval = Some(approval(1));
    let passed = Checks::Passed {
        risky: true,
        rewritten: false,
        boundary: Vec::new(),
    };
    let (then, fewer) = decide(fewer, 2, Happened::Checks(passed));
    assert!(matches!(then, Then::Run(Phase::Review)));
    assert!(fewer.told[0].contains("high risk now"), "{:?}", fewer.told);
}

fn touched(paths: &[&str], file: Option<&str>) -> Vec<String> {
    boundary_touched(paths, &boundary_list(file))
}

const BOUNDARY: &str =
    "# The safety boundary.\ncrates/paja/src/hook.rs\ncrates/paja/src/sandbox/\n";

#[test]
fn a_change_that_touches_no_boundary_path_needs_nobody() {
    assert!(touched(&["src/lib.rs", "crates/paja/src/hooks.rs"], Some(BOUNDARY)).is_empty());
}

#[test]
fn a_boundary_file_needs_the_person() {
    let paths = ["README.md", "crates/paja/src/hook.rs"];
    assert_eq!(touched(&paths, Some(BOUNDARY)), ["crates/paja/src/hook.rs"]);
}

#[test]
fn a_file_under_a_boundary_directory_needs_the_person() {
    let paths = ["crates/paja/src/sandbox/host.rs"];
    assert_eq!(touched(&paths, Some(BOUNDARY)), paths);
}

#[test]
fn an_empty_or_missing_boundary_list_names_no_path() {
    let paths = ["crates/paja/src/hook.rs"];
    assert!(touched(&paths, Some("")).is_empty());
    assert!(touched(&paths, Some("# nothing yet\n\n")).is_empty());
    assert!(touched(&paths, None).is_empty());
}

fn passed_touching(boundary: &[&str]) -> Happened {
    Happened::Checks(Checks::Passed {
        risky: true,
        rewritten: false,
        boundary: boundary.iter().map(|p| p.to_string()).collect(),
    })
}

#[test]
fn an_approved_change_at_the_boundary_is_held_for_the_person() {
    let (_, checked) = decide(state(), 1, passed_touching(&["crates/paja/src/hook.rs"]));
    let (then, _) = reviewed(checked, 1, vec![land(), land()]);
    assert!(matches!(then, Then::Hold(Some(RoundEnd::Noted { .. }))));
    // Elsewhere it lands as before.
    let (_, checked) = decide(state(), 1, passed_touching(&[]));
    let (then, _) = reviewed(checked, 1, vec![land(), land()]);
    assert!(matches!(then, Then::Land(Some(_))));
}

#[test]
fn a_wait_for_late_ci_keeps_a_change_held_until_the_person_approves_it() {
    let late = || Happened::Landing(Landed::CiLate("no CI checks appeared".into()));
    let (_, checked) = decide(state(), 1, passed_touching(&["crates/paja/src/hook.rs"]));
    let (_, held) = reviewed(checked, 1, vec![land(), land()]);
    let (then, _) = decide(held, 1, late());
    assert!(matches!(then, Then::Hold(None)));
    // Once the person approved it, the wait goes on to the merge.
    let mut approved = state();
    approved.approval = Some(approval(2));
    approved.person_approved = true;
    let (_, approved) = decide(approved, 1, passed_touching(&["crates/paja/src/hook.rs"]));
    let (then, _) = decide(approved, 1, late());
    assert!(matches!(then, Then::Land(None)));
}

#[test]
fn the_person_s_approval_lands_a_held_change_with_the_review_s() {
    let mut approved = state();
    approved.approval = Some(approval(2));
    approved.person_approved = true;
    let (then, approved) = decide(approved, 1, passed_touching(&["crates/paja/src/hook.rs"]));
    assert!(matches!(then, Then::Land(None)));
    assert!(!approved.person_approved);
    // The review's approval without the person's is held again.
    let mut reviewed_only = state();
    reviewed_only.approval = Some(approval(2));
    let (then, _) = decide(
        reviewed_only,
        1,
        passed_touching(&["crates/paja/src/hook.rs"]),
    );
    assert!(matches!(then, Then::Hold(None)));
    // The person's approval without the review's is no approval: the change is reviewed.
    let mut person_only = state();
    person_only.person_approved = true;
    let (then, person_only) = decide(
        person_only,
        1,
        passed_touching(&["crates/paja/src/hook.rs"]),
    );
    assert!(matches!(then, Then::Run(Phase::Review)));
    let (then, _) = reviewed(person_only, 1, vec![land(), land()]);
    assert!(matches!(then, Then::Hold(Some(_))));
}

#[test]
fn the_catch_up_moves_the_base_and_a_conflict_goes_to_the_builder() {
    let (then, caught) = decide(
        state(),
        1,
        Happened::CatchUp(CatchUp::Merged("base2".into())),
    );
    assert!(matches!(then, Then::Run(Phase::Checks)));
    assert_eq!(caught.base, "base2");
    let conflict = CatchUp::Conflict(vec!["a.rs".into()]);
    let (then, _) = decide(caught, 1, Happened::CatchUp(conflict));
    assert_eq!(back(then).detail, "a.rs");
}

#[test]
fn failed_checks_go_back_and_a_question_escalates() {
    let failed = Checks::Failed {
        verdict: RoundVerdict::Structure,
        failure: "too long".into(),
    };
    let (then, failed) = decide(state(), 1, Happened::Checks(failed));
    assert_eq!(back(then).verdict, RoundVerdict::Structure);
    assert!(failed
        .feedback
        .starts_with("Vasara's structure check failed"));
    let (then, _) = decide(state(), 1, Happened::Build(Build::Asked("Which?".into())));
    let esc = escalation(then);
    assert!(matches!(
        esc.end,
        RoundEnd::Ended {
            verdict: RoundVerdict::Question,
            ..
        }
    ));
}
