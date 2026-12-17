//! Landing's rules on the in-memory forge ([`crate::forge::fake`]): what a landing does with
//! what GitHub says, with no process, no git and no network.

use std::ops::ControlFlow;

use super::ci::{wait_for_ci, Ci, CiTimedOut};
use super::{merge_method, open_and_check, Description, Landing, Pushed};
use crate::forge::fake::{FakeForge, REPO};
use crate::forge::{CheckHistory, Checks, MergeMethod, RepoSettings, Unmergeable};
use crate::home::Home;
use crate::jono::WorkItem;
use crate::mestari::decide::CI_WAITS;
use crate::mestari::decide::{decide, Ask, Happened, Landed, RunState, Then};
use crate::mestari::vcs::fake::FakeVcs;
use crate::mestari::{CiMode, CI_FILE, MAX_ROUNDS};

const BRANCH: &str = "paja/work-5";

fn home() -> (tempfile::TempDir, Home) {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::at(dir.path()).unwrap();
    (dir, home)
}

/// `then` with item #5's branch pushed for landing into `main` on `forge`, with `link` as the
/// run record's comment once published.
fn pushed_on<T>(forge: &FakeForge, link: Option<&str>, then: impl FnOnce(&Pushed) -> T) -> T {
    let (_dir, home) = home();
    let item: WorkItem = crate::mestari::tests::work_item(REPO, 5);
    let vcs = FakeVcs::new("head1");
    let publish = |_: &str| link.map(str::to_string);
    let on = Pushed {
        home: &home,
        repo: home.root(),
        item: &item,
        forge,
        vcs: &vcs,
        branch: BRANCH,
        target: "main",
        judged: "head1",
        rounds: 1,
        publish: &publish,
    };
    then(&on)
}

/// [`open_and_check`] of item #5's branch into `main` on `forge`, with `link` as the run
/// record's comment once published, and the CI `ci` with a one-minute wait.
fn open_and_check_on(
    forge: &FakeForge,
    description: &Description,
    ci: CiMode,
    link: Option<&str>,
) -> ControlFlow<Landing, String> {
    pushed_on(forge, link, |on| {
        open_and_check(on, description, ci, 1).unwrap()
    })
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
    let ControlFlow::Break(Landing::Retry {
        why,
        conflict: false,
    }) = flow
    else {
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
            conflict: false,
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
        Err(Landing::Ask(Ask {
            question, option, ..
        })) => {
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

/// [`merge`] of pull request #1 on `forge` with `ci`.
fn merge_on(forge: &FakeForge, ci: CiMode) -> anyhow::Result<Landing> {
    let pr = forge.put_pull(BRANCH, "");
    pushed_on(forge, None, |on| {
        super::merge(on, &pr, MergeMethod::Squash, ci)
    })
}

#[test]
fn a_check_that_ran_on_an_earlier_commit_is_waited_for_before_the_merge() {
    let forge = FakeForge::default();
    let history = |finished: &[&str]| CheckHistory {
        earlier: ["checks", "unity"].map(String::from).into(),
        last_merged: Default::default(),
        finished: finished.iter().map(|n| n.to_string()).collect(),
    };
    // The watch lists only `checks`, passed: `unity`, queued for a busy self-hosted runner,
    // has no check run on this commit yet.
    forge.0.borrow_mut().history = vec![history(&["checks"])];
    // Opened and checked within a wait of no minutes, the merge after it on a green CI.
    let land = || {
        pushed_on(&forge, None, |on| {
            let description = described(&[], CiMode::Required);
            match open_and_check(on, &description, CiMode::Required, 0).unwrap() {
                ControlFlow::Continue(pr) => {
                    super::merge(on, &pr, MergeMethod::Squash, CiMode::Required).unwrap()
                }
                ControlFlow::Break(landing) => landing,
            }
        })
    };
    let Landing::Late(why) = land() else {
        panic!("expected CI still going while `unity` is missing");
    };
    assert!(why.contains("was still going after 1 second"), "{why}");
    assert!(why.contains("\n```\nunity\n```"), "{why}");
    let pr = format!("https://example.com/{REPO}/pull/1");
    assert_eq!(forge.pulls()[&pr].merged, None);
    // Once `unity` has passed on this commit, it lands.
    forge.0.borrow_mut().history = vec![history(&["checks", "unity"])];
    assert!(matches!(land(), Landing::Done(_)));
    assert_eq!(forge.pulls()[&pr].merged, Some(MergeMethod::Squash));
}

#[test]
fn an_expected_check_that_ends_red_after_the_watch_is_a_red_ci() {
    let forge = FakeForge::default();
    let unity_red = Checks::Failed {
        checks: "unity\tfail\thttps://example.com/acme/app/actions/runs/7/job/9".into(),
        log: None,
    };
    // The watch saw only `checks`, passed; `unity` then appeared and failed before the history
    // was read, which shows it finished.
    forge.0.borrow_mut().checks = vec![Checks::Passed, unity_red];
    forge.0.borrow_mut().history = vec![CheckHistory {
        earlier: ["checks", "unity"].map(String::from).into(),
        last_merged: Default::default(),
        finished: ["checks", "unity"].map(String::from).into(),
    }];
    let flow = open_and_check_on(
        &forge,
        &described(&[], CiMode::Required),
        CiMode::Required,
        None,
    );
    let ControlFlow::Break(Landing::Retry {
        why,
        conflict: false,
    }) = flow
    else {
        panic!("expected the red `unity` to go back to the builder");
    };
    assert!(why.contains("unity\tfail"), "{why}");
    assert_eq!(forge.0.borrow().watched, 2);
    let pr = format!("https://example.com/{REPO}/pull/1");
    assert_eq!(forge.pulls()[&pr].merged, None);
}

#[test]
fn a_cancelled_check_is_never_landed_on_and_asks_the_person() {
    let forge = FakeForge::default();
    let cancelled = Checks::Cancelled {
        checks: "unity\tcancel\thttps://example.com/acme/app/actions/runs/7/job/9".into(),
    };
    forge.0.borrow_mut().checks = vec![cancelled];
    // A wait of no minutes has no room to look again, so nothing sleeps.
    let flow = pushed_on(&forge, None, |on| {
        open_and_check(on, &described(&[], CiMode::Required), CiMode::Required, 0).unwrap()
    });
    let ControlFlow::Break(Landing::Ask(Ask {
        question, option, ..
    })) = flow
    else {
        panic!("expected a cancelled CI to ask the person");
    };
    let pr = format!("https://example.com/{REPO}/pull/1");
    assert!(
        question.starts_with(&format!("CI cancelled on {pr}, so Paja did not land it")),
        "{question}"
    );
    assert!(
        question.contains("\n```\nunity\tcancel\thttps://"),
        "{question}"
    );
    assert!(option.unwrap().starts_with("Push again to re-run CI"));
    assert_eq!(forge.0.borrow().watched, 1);
    assert_eq!(forge.pulls()[&pr].merged, None);
}

#[test]
fn a_merge_github_refuses_asks_the_person_and_a_moved_branch_offers_to_try_again() {
    let forge = FakeForge::default();
    forge.0.borrow_mut().unmergeable = Some(Unmergeable::Refused("Allow squash merging.".into()));
    let Ok(Landing::Ask(Ask {
        question, option, ..
    })) = merge_on(&forge, CiMode::Required)
    else {
        panic!("expected a question");
    };
    assert!(question.contains("GitHub refused to merge"), "{question}");
    assert!(question.contains("Allow squash merging."), "{question}");
    assert!(option.is_none());

    forge.0.borrow_mut().unmergeable = Some(Unmergeable::Conflict);
    let Ok(Landing::Ask(Ask {
        question, option, ..
    })) = merge_on(&forge, CiMode::Required)
    else {
        panic!("expected a question");
    };
    assert!(question.contains("no longer merges"), "{question}");
    assert!(option.unwrap().starts_with("Try again"));
}

#[test]
fn required_status_checks_name_the_ci_file_only_when_it_says_none() {
    let forge = FakeForge::default();
    forge.0.borrow_mut().unmergeable = Some(Unmergeable::ChecksRequired);
    let err = merge_on(&forge, CiMode::None).err().unwrap();
    let text = format!("{err:#}");
    assert!(
        text.contains(&format!(
            "{CI_FILE} is `none`, but the default branch's protection"
        )),
        "{text}"
    );
    forge.0.borrow_mut().unmergeable = Some(Unmergeable::ChecksRequired);
    let err = merge_on(&forge, CiMode::Required).err().unwrap();
    assert!(!format!("{err:#}").contains("is `none`"), "{err:#}");
    // Any other failure is an error too.
    forge.0.borrow_mut().unmergeable = Some(Unmergeable::Failed);
    assert!(merge_on(&forge, CiMode::Required).is_err());
}

#[test]
fn required_ci_needs_a_workflow_and_the_default_settings_squash() {
    let forge = FakeForge::default();
    let err = crate::mestari::require_workflow(&forge).unwrap_err();
    assert!(format!("{err:#}").contains("no active GitHub Actions workflow"));
    forge.0.borrow_mut().workflow = true;
    assert!(crate::mestari::require_workflow(&forge).is_ok());
    let settings = crate::forge::Forge::settings(&forge).unwrap();
    assert_eq!(settings.merge_method(), Some(MergeMethod::Squash));
}

#[test]
fn checks_that_never_start_go_to_the_builder_only_when_the_default_branch_moved() {
    let forge = FakeForge::default();
    let pr = forge.put_pull(BRANCH, "");
    forge.0.borrow_mut().checks = vec![Checks::NoneYet];
    // A wait of no minutes gives up at the first try, so nothing sleeps.
    let Ci::Conflicts(text) = wait_for_ci(&forge, &pr, 0, &|| true).unwrap() else {
        panic!("expected the builder's round");
    };
    assert!(text.contains("the default branch moved on"), "{text}");
    let err = wait_for_ci(&forge, &pr, 0, &|| false).unwrap_err();
    let question = err.downcast_ref::<CiTimedOut>().unwrap().to_string();
    assert!(
        question.contains("so Paja did not land it") && question.contains("needs nothing"),
        "{question}"
    );
}

#[test]
fn ci_still_going_is_waited_for_again_and_asked_about_after_the_last_wait() {
    let forge = FakeForge::default();
    forge.0.borrow_mut().checks = vec![Checks::Running("test\tpending\t0".into())];
    let flow = open_and_check_on(
        &forge,
        &described(&[], CiMode::Required),
        CiMode::Required,
        None,
    );
    let ControlFlow::Break(Landing::Late(why)) = flow else {
        panic!("expected CI still going to be late, not a question or a builder's round");
    };
    assert!(why.contains("was still going after 1 minute"), "{why}");
    // The round loop takes the turn to land again, without a round for the builder, until the
    // last wait; then it asks the person itself, recommending another wait.
    let late = || Happened::Landing(Landed::CiLate(why.clone()));
    let mut state = RunState::new("base1", "main");
    for _ in 1..CI_WAITS {
        let (then, next) = decide(state, 1, late());
        assert!(matches!(then, Then::Land(None)), "expected another wait");
        state = next;
    }
    let (then, _) = decide(state, 1, late());
    let Then::Ask(Ask {
        question, option, ..
    }) = then
    else {
        panic!("expected a question for the person after the last wait");
    };
    assert!(
        question.starts_with(&format!("Paja waited for CI {CI_WAITS} times."))
            && question.contains("was still going after 1 minute"),
        "{question}"
    );
    assert!(option.unwrap().contains("wait for it and land"));
}
