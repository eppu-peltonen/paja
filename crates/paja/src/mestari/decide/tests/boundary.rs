//! The safety boundary's rules: which paths need the person, and when an approved change is held
//! for them at its merge.

use super::{approval, land, reviewed, state};
use leima::kaava::boundary_touched;

use crate::mestari::decide::{decide, Checks, Happened, Landed, Phase, RoundEnd, Then};

fn touched(paths: &[&str], file: Option<&str>) -> Vec<String> {
    boundary_touched(paths, &leima::kaava::lines(file.unwrap_or_default()))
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

/// Checks that passed on a high-risk change touching the `boundary` paths.
fn passed_touching(boundary: &[&str]) -> Happened {
    let need = if boundary.is_empty() {
        leima::review::Need::HighRisk
    } else {
        leima::review::Need::Boundary
    };
    Happened::Checks(Checks::Passed {
        need,
        rewritten: false,
        boundary: boundary.iter().map(|p| p.to_string()).collect(),
    })
}

#[test]
fn an_approved_change_at_the_boundary_is_held_for_the_person() {
    let (_, checked) = decide(state(), 1, passed_touching(&["crates/paja/src/hook.rs"]));
    let (then, _) = reviewed(checked, 1, vec![land(), land()]);
    assert!(matches!(then, Then::Hold(Some(RoundEnd::Noted { .. }))));
    // A high-risk change is held too: its two reviewers are one maker's, so Leima's gate wants
    // the owner's approval as its second view.
    let (_, checked) = decide(state(), 1, passed_touching(&[]));
    let (then, _) = reviewed(checked, 1, vec![land(), land()]);
    assert!(matches!(then, Then::Hold(Some(_))));
    // A standard-risk change lands on its one reviewer's approval.
    let standard = Happened::Checks(Checks::Passed {
        need: leima::review::Need::Standard,
        rewritten: false,
        boundary: Vec::new(),
    });
    let (_, checked) = decide(state(), 1, standard);
    let (then, _) = reviewed(checked, 1, vec![land()]);
    assert!(matches!(then, Then::Land(Some(_))));
}

#[test]
fn the_owner_s_approval_lands_a_held_high_risk_change() {
    let mut approved = state();
    approved.approval = Some(approval(2));
    approved.person_approved = true;
    let (then, _) = decide(approved, 1, passed_touching(&[]));
    assert!(matches!(then, Then::Land(None)));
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
    let hook = || passed_touching(&["crates/paja/src/hook.rs"]);
    let mut approved = state();
    approved.approval = Some(approval(2));
    approved.person_approved = true;
    let (then, approved) = decide(approved, 1, hook());
    assert!(matches!(then, Then::Land(None)));
    assert!(!approved.person_approved);
    // The review's approval without the person's is held again.
    let mut reviewed_only = state();
    reviewed_only.approval = Some(approval(2));
    let (then, _) = decide(reviewed_only, 1, hook());
    assert!(matches!(then, Then::Hold(None)));
    // The person's approval without the review's is no approval: the change is reviewed.
    let mut person_only = state();
    person_only.person_approved = true;
    let (then, person_only) = decide(person_only, 1, hook());
    assert!(matches!(then, Then::Run(Phase::Review)));
    let (then, _) = reviewed(person_only, 1, vec![land(), land()]);
    assert!(matches!(then, Then::Hold(Some(_))));
}
