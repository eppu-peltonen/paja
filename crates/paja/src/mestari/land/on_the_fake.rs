//! Landing's rules on the in-memory forge ([`crate::forge::fake`]): what a landing does with
//! what GitHub says, with no process, no git and no network.

use std::ops::ControlFlow;

use super::{merge_method, open_and_check, Description, Landing, Pushed};
use crate::forge::fake::{FakeForge, REPO};
use crate::forge::{Checks, MergeMethod, RepoSettings};
use crate::home::Home;
use crate::jono::WorkItem;
use crate::mestari::decide::{decide, Happened, Landed, RunState, Then};
use crate::mestari::{CiMode, CI_FILE, MAX_ROUNDS};

const BRANCH: &str = "paja/work-5";

fn home() -> (tempfile::TempDir, Home) {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::at(dir.path()).unwrap();
    (dir, home)
}

/// [`open_and_check`] of item #5's branch into `main` on `forge`, with `link` as the run
/// record's comment once published, and the CI `ci` with a one-minute wait.
fn open_and_check_on(
    forge: &FakeForge,
    description: &Description,
    ci: CiMode,
    link: Option<&str>,
) -> ControlFlow<Landing, String> {
    let (_dir, home) = home();
    let item: WorkItem = crate::mestari::tests::work_item(REPO, 5);
    let publish = |_: &str| link.map(str::to_string);
    let on = Pushed {
        home: &home,
        repo: home.root(),
        item: &item,
        forge,
        branch: BRANCH,
        target: "main",
        judged: "head1",
        rounds: 1,
        publish: &publish,
    };
    open_and_check(&on, description, ci, 1).unwrap()
}

fn described(unsettled: &[String], ci: CiMode) -> Description {
    Description::new(&crate::mestari::tests::work_item(REPO, 5), unsettled, ci)
}

/// What a failed CI run looks like to the forge.
fn red() -> Checks {
    Checks::Failed {
        checks: "test\tfail\thttps://example.com/acme/app/actions/runs/7/job/8".into(),
        log: Some("test init_works ... FAILED".into()),
    }
}

#[track_caller]
fn back_is_last(then: Then) -> bool {
    match then {
        Then::Back(back) => back.last,
        _ => panic!("expected the round to go back to the builder"),
    }
}

#[test]
fn a_red_ci_goes_back_to_the_builder_and_escalates_at_the_round_limit() {
    let forge = FakeForge::default();
    forge.0.borrow_mut().checks = vec![red()];
    let flow = open_and_check_on(
        &forge,
        &described(&[], CiMode::Required),
        CiMode::Required,
        None,
    );
    let ControlFlow::Break(Landing::Retry(why)) = flow else {
        panic!("expected a red CI to go back to the builder");
    };
    let pr = format!("https://example.com/{REPO}/pull/1");
    assert!(why.contains(&format!("CI failed on {pr}")), "{why}");
    assert!(why.contains("test\tfail\thttps://"), "{why}");
    assert!(
        why.contains("The end of the failed job's log:\n\ntest init_works ... FAILED"),
        "{why}"
    );
    // The pull request stays open for the next round to push to.
    assert_eq!(forge.pulls()[&pr].merged, None);
    assert!(forge.pulls()[&pr].open);
    // The round loop sends it back to the builder, and at the round limit escalates instead.
    let landed = || {
        Happened::Landing(Landed::CiRed {
            commit: "head1".into(),
            why: why.clone(),
            left: Vec::new(),
        })
    };
    let (then, state) = decide(RunState::new("base1", "main"), MAX_ROUNDS - 1, landed());
    assert!(!back_is_last(then));
    let (then, _) = decide(state, MAX_ROUNDS, landed());
    assert!(back_is_last(then));
}

#[test]
fn a_repository_that_allows_no_merge_method_escalates() {
    let none = RepoSettings {
        branch: "main".into(),
        squash: false,
        merge_commit: false,
        rebase: false,
    };
    match merge_method(&none, REPO) {
        Err(Landing::Ask {
            question, option, ..
        }) => {
            assert!(
                question.contains("acme/app allows no merge method"),
                "{question}"
            );
            assert!(option.is_none());
        }
        _ => panic!("expected a question for the person"),
    }
    let rebase = RepoSettings {
        rebase: true,
        ..none.clone()
    };
    assert_eq!(merge_method(&rebase, REPO).ok(), Some(MergeMethod::Rebase));
}

#[test]
fn an_open_pull_request_is_reused_with_this_round_s_description() {
    let forge = FakeForge::default();
    let pr = forge.put_pull(BRANCH, "last round's");
    let unsettled = ["[nit] Rename x".to_string()];
    let link = "https://example.com/acme/app/pull/1#issuecomment-9";
    let flow = open_and_check_on(
        &forge,
        &described(&unsettled, CiMode::Required),
        CiMode::Required,
        Some(link),
    );
    assert!(matches!(flow, ControlFlow::Continue(ref url) if *url == pr));
    let pulls = forge.pulls();
    assert_eq!(pulls.len(), 1, "no second pull request is opened");
    let body = &pulls[&pr].body;
    assert!(body.starts_with("Closes #5."), "{body}");
    assert!(
        body.contains(&format!("[the run record]({link})")),
        "{body}"
    );
    assert!(body.contains("\n- [nit] Rename x"), "{body}");
    assert_eq!(forge.0.borrow().watched, 1);
}

#[test]
fn a_failed_description_edit_does_not_stop_the_landing() {
    let forge = FakeForge::default();
    let pr = forge.put_pull(BRANCH, "last round's");
    forge.fail("describe_pull_request");
    let flow = open_and_check_on(
        &forge,
        &described(&[], CiMode::Required),
        CiMode::Required,
        Some("https://example.com/acme/app/pull/1#issuecomment-9"),
    );
    assert!(matches!(flow, ControlFlow::Continue(ref url) if *url == pr));
    // Last round's description stays, and the landing went on to wait for CI.
    assert_eq!(forge.pulls()[&pr].body, "last round's");
    assert_eq!(forge.0.borrow().watched, 1);
}

#[test]
fn with_no_ci_no_check_is_waited_for_and_the_description_says_so() {
    let forge = FakeForge::default();
    // Checks that would send the change back, were they looked at.
    forge.0.borrow_mut().checks = vec![red()];
    let flow = open_and_check_on(&forge, &described(&[], CiMode::None), CiMode::None, None);
    let ControlFlow::Continue(pr) = flow else {
        panic!("expected the landing to go on to the merge");
    };
    assert_eq!(forge.0.borrow().watched, 0);
    let pull = &forge.pulls()[&pr];
    assert_eq!((pull.head.as_str(), pull.base.as_str()), (BRANCH, "main"));
    assert!(
        pull.body.contains(&format!(
            "This repository has no CI (`{CI_FILE}` is `none`)"
        )),
        "{}",
        pull.body
    );
}
