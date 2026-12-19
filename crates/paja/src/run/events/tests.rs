use serde_json::{json, Value};

use super::*;
use crate::run::FindingKind;
use crate::run::{EV_LANDING, EV_MERGING};

fn event(kind: &str, data: Value) -> Event {
    Event {
        v: 1,
        seq: 1,
        ts_ms: 0,
        kind: kind.into(),
        data,
    }
}

fn round(verdict: RoundVerdict) -> Round {
    Round::new("o/a", 7, 2, verdict, "d".into(), Vec::new())
}

fn finding(text: &str) -> Finding {
    Finding::new(FindingKind::Nit, text)
}

fn finding_json(text: &str) -> Value {
    json!({"kind": "nit", "finding": text})
}

fn at(_number: u64) -> Option<String> {
    Some("o/a".to_string())
}

/// Each typed event with the payload the `json!` calls before the types wrote for it, in each
/// shape a writer has.
fn written_before() -> Vec<(RunEvent, &'static str, Value)> {
    let repo = at(7);
    let key = |data: Value| {
        let mut data = data;
        data["repo"] = json!("o/a");
        data["number"] = json!(7);
        data
    };
    let used = StepUsage::default();
    let used_json = serde_json::to_value(&used).unwrap();
    let turn = Turn {
        repo: repo.clone(),
        number: 7,
        round: 2,
    };
    let session = |model: Option<&str>, reviewer, reviewers| StepOn::Session {
        model: model.map(str::to_string),
        reviewer,
        reviewers,
        outside_cone: Vec::new(),
        outside_cone_more: None,
    };
    let step = |role: &str, on| {
        RunEvent::Step(Step {
            repo: repo.clone(),
            number: 7,
            round: 2,
            role: role.into(),
            on,
        })
    };
    let arbitrated =
        |verdict, answer: Option<&str>, reason: Option<&str>, question: Option<&str>, overruled| {
            RunEvent::Arbitrated(Arbitrated {
                repo: repo.clone(),
                number: 7,
                round: 2,
                verdict,
                model: Some("m".into()),
                steps: vec![used.clone()],
                answer: answer.map(str::to_string),
                reason: reason.map(str::to_string),
                question: question.map(str::to_string),
                overruled,
            })
        };
    let arbiter_json = |verdict: &str, extra: Value| {
        let mut data =
            key(json!({"round": 2, "verdict": verdict, "model": "m", "steps": [used_json]}));
        data.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        data
    };
    let round_event = |round: Round| RunEvent::Round(Box::new(round));
    let mut limit = round(RoundVerdict::UsageLimit);
    limit.resets_at = Some(None);
    limit.claude_result = Some(Value::Null);
    limit.claude_error = Some(None);
    let mut held = round(RoundVerdict::UsageLimit);
    held.resets_at = Some(Some(9_000));
    held.window_hold = true;
    held.window_why = Some("the weekly window".into());
    held.window_rejected = true;
    held.claude_result = Some(json!({"is_error": true, "n": 1}));
    held.claude_error = Some(Some("limit".into()));
    let mut next_noted = round(RoundVerdict::ChecksFailed);
    next_noted.next = Some(Next {
        feedback: "f".into(),
        prior: None,
        noted: vec![finding("n")],
    });
    let mut next_none = round(RoundVerdict::ChecksFailed);
    next_none.next = Some(Next {
        feedback: "f".into(),
        prior: None,
        noted: Vec::new(),
    });
    let mut next_prior = round(RoundVerdict::Reviewed(vec![ReviewVerdict::Changes]));
    next_prior.next = Some(Next {
        feedback: "f".into(),
        prior: Some(Prior {
            reviewed: "c".into(),
            blockers: "b".into(),
            follow_ups: vec![finding("n")],
        }),
        noted: Vec::new(),
    });
    let mut approved = round(RoundVerdict::Reviewed(vec![ReviewVerdict::Land]));
    approved.noted = Some(vec![finding("n")]);
    approved.approved = Some(Approval {
        reviewed: "c".into(),
        commit: "d".into(),
        reviewers: 2,
        findings: vec![finding("n")],
    });
    let round_json = |verdict: &str, extra: Value| {
        let mut data = key(json!({"round": 2, "verdict": verdict, "detail": "d", "steps": []}));
        data.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        data
    };
    let mut outside = Step {
        repo: repo.clone(),
        number: 7,
        round: 2,
        role: "checks".into(),
        on: session(None, None, None),
    };
    outside.on = StepOn::Session {
        model: None,
        reviewer: None,
        reviewers: None,
        outside_cone: vec!["a".into(), "b".into()],
        outside_cone_more: Some(3),
    };
    vec![
        (
            RunEvent::Started(Started {
                repo: repo.clone(),
                number: 7,
                env: "e".into(),
                base: Some("b".into()),
                backend: Some("host".into()),
                backend_why: Some("w".into()),
                agent_sandbox: false,
                unattended: false,
            }),
            EV_STARTED,
            key(json!({"env": "e", "base": "b", "backend": "host", "backend_why": "w"})),
        ),
        (
            RunEvent::Started(Started {
                repo: repo.clone(),
                number: 7,
                env: "e".into(),
                base: Some("b".into()),
                backend: Some("host".into()),
                backend_why: Some("w".into()),
                agent_sandbox: true,
                unattended: true,
            }),
            EV_STARTED,
            key(
                json!({"env": "e", "base": "b", "backend": "host", "backend_why": "w", "agent_sandbox": true, "unattended": true}),
            ),
        ),
        (
            step("build", session(Some("m"), None, None)),
            EV_STEP,
            key(
                json!({"round": 2, "role": "build", "model": "m", "reviewer": null, "reviewers": null}),
            ),
        ),
        (
            step("review", session(None, Some(2), Some(2))),
            EV_STEP,
            key(
                json!({"round": 2, "role": "review", "model": null, "reviewer": 2, "reviewers": 2}),
            ),
        ),
        (
            RunEvent::Step(outside),
            EV_STEP,
            key(
                json!({"round": 2, "role": "checks", "model": null, "reviewer": null, "reviewers": null,
                       "outside_cone": ["a", "b"], "outside_cone_more": 3}),
            ),
        ),
        (
            step("ci", StepOn::PullRequest { pr: "u/1".into() }),
            EV_STEP,
            key(json!({"round": 2, "role": "ci", "pr": "u/1"})),
        ),
        (
            RunEvent::StepStarted(StepStarted {
                repo: repo.clone(),
                number: 7,
                round: 2,
                role: Some("build".into()),
                session_id: "s".into(),
                branch: Some("br".into()),
                resumed: true,
            }),
            EV_STEP_STARTED,
            key(
                json!({"round": 2, "role": "build", "session_id": "s", "branch": "br", "resumed": true}),
            ),
        ),
        (
            RunEvent::StepDiscarded(StepDiscarded {
                repo: repo.clone(),
                number: 7,
                session_id: "s".into(),
            }),
            EV_STEP_DISCARDED,
            key(json!({"session_id": "s"})),
        ),
        (
            RunEvent::Checked(Checked {
                repo: repo.clone(),
                number: 7,
                round: 2,
                commit: "c".into(),
                base: Some("b".into()),
                checks_passed: Some(3),
                structure: Some(Counts {
                    over: 0,
                    inherited: 2,
                }),
                landing: true,
                repeated: Some(crate::run::Repeated {
                    command: "cargo test".into(),
                    first: "a ... FAILED".into(),
                }),
            }),
            EV_CHECKED,
            key(
                json!({"round": 2, "commit": "c", "base": "b", "checks_passed": 3,
                       "structure": {"over": 0, "inherited": 2}, "landing": true,
                       "repeated": {"command": "cargo test", "first": "a ... FAILED"}}),
            ),
        ),
        (
            RunEvent::Changed(Changed {
                repo: repo.clone(),
                number: 7,
                round: 2,
                paths: vec!["a".into()],
            }),
            EV_CHANGED,
            key(json!({"round": 2, "paths": ["a"]})),
        ),
        (
            RunEvent::Reviewed(Reviewed {
                repo: repo.clone(),
                number: 7,
                round: 2,
                reviewer: Some(1),
                verdict: ReviewVerdict::Changes,
            }),
            EV_REVIEWED,
            key(json!({"round": 2, "reviewer": 1, "verdict": "changes"})),
        ),
        (
            round_event(round(RoundVerdict::Error)),
            EV_ROUND,
            round_json("error", json!({})),
        ),
        (
            round_event(next_none),
            EV_ROUND,
            round_json(
                "checks_failed",
                json!({"next": {"feedback": "f", "prior": null}}),
            ),
        ),
        (
            round_event(next_noted),
            EV_ROUND,
            round_json(
                "checks_failed",
                json!({"next": {"feedback": "f", "prior": null, "noted": [finding_json("n")]}}),
            ),
        ),
        (
            round_event(next_prior),
            EV_ROUND,
            round_json(
                "changes",
                json!({"next": {"feedback": "f", "prior": {"reviewed": "c", "blockers": "b",
                                                            "follow_ups": [finding_json("n")]}}}),
            ),
        ),
        (
            round_event(approved),
            EV_ROUND,
            round_json(
                "land",
                json!({"noted": [finding_json("n")],
                       "approved": {"reviewed": "c", "commit": "d", "reviewers": 2,
                                    "findings": [finding_json("n")]}}),
            ),
        ),
        (
            round_event(limit),
            EV_ROUND,
            round_json(
                "usage_limit",
                json!({"resets_at": null, "claude_result": null, "claude_error": null}),
            ),
        ),
        (
            round_event(held),
            EV_ROUND,
            round_json(
                "usage_limit",
                json!({"resets_at": 9000, "window_hold": true, "window_why": "the weekly window",
                       "window_rejected": true, "claude_result": {"is_error": true, "n": 1},
                       "claude_error": "limit"}),
            ),
        ),
        (
            RunEvent::Merging(turn.clone()),
            EV_MERGING,
            key(json!({"round": 2})),
        ),
        (
            RunEvent::Landing(turn),
            EV_LANDING,
            key(json!({"round": 2})),
        ),
        (
            RunEvent::Pushed(Pushed {
                repo: repo.clone(),
                number: 7,
                commit: "c".into(),
            }),
            EV_PUSHED,
            key(json!({"commit": "c"})),
        ),
        (
            RunEvent::Landed(Landed {
                repo: repo.clone(),
                number: 7,
                pr: Some("u/1".into()),
                rounds: 2,
                merge_commit: Some("m".into()),
                checks_passed: Some(3),
            }),
            EV_LANDED,
            key(json!({"pr": "u/1", "rounds": 2, "merge_commit": "m", "checks_passed": 3})),
        ),
        (
            RunEvent::Landed(Landed {
                repo: repo.clone(),
                number: 7,
                pr: Some("u/1".into()),
                rounds: 2,
                merge_commit: None,
                checks_passed: None,
            }),
            EV_LANDED,
            key(json!({"pr": "u/1", "rounds": 2, "merge_commit": null, "checks_passed": null})),
        ),
        (
            RunEvent::Escalated(Escalated {
                repo: repo.clone(),
                number: 7,
                rounds: 3,
                boundary: None,
                environment: None,
            }),
            EV_ESCALATED,
            key(json!({"rounds": 3})),
        ),
        (
            RunEvent::Escalated(Escalated {
                repo: repo.clone(),
                number: 7,
                rounds: 2,
                environment: None,
                boundary: Some(Held {
                    paths: vec!["src/hook.rs".into()],
                    pr: "u/1".into(),
                    base: "b1".into(),
                    merge_rounds: 0,
                    approval: Approval {
                        reviewed: "c1".into(),
                        commit: "c2".into(),
                        reviewers: 2,
                        findings: Vec::new(),
                    },
                }),
            }),
            EV_ESCALATED,
            key(json!({"rounds": 2, "boundary": {
                "paths": ["src/hook.rs"], "pr": "u/1", "base": "b1",
                "approval": {"reviewed": "c1", "commit": "c2", "reviewers": 2, "findings": []}
            }})),
        ),
        (
            arbitrated(RulingVerdict::Escalate, None, None, Some("q"), None),
            EV_ARBITRATED,
            arbiter_json("escalate", json!({"question": "q"})),
        ),
        (
            arbitrated(RulingVerdict::Answer, Some("a"), Some("r"), None, None),
            EV_ARBITRATED,
            arbiter_json("answer", json!({"answer": "a", "reason": "r"})),
        ),
        (
            arbitrated(RulingVerdict::Escalate, None, None, Some("q"), Some(None)),
            EV_ARBITRATED,
            arbiter_json("escalate", json!({"question": "q", "overruled": null})),
        ),
        (
            arbitrated(
                RulingVerdict::Escalate,
                None,
                None,
                Some("q"),
                Some(Some("why".into())),
            ),
            EV_ARBITRATED,
            arbiter_json("escalate", json!({"question": "q", "overruled": "why"})),
        ),
        (
            RunEvent::FollowUp(FollowUp {
                repo: repo.clone(),
                number: 7,
                finding: "f".into(),
                issue: None,
                error: None,
            }),
            EV_FOLLOW_UP,
            key(json!({"finding": "f", "issue": null, "error": null})),
        ),
        (
            RunEvent::FollowUp(FollowUp {
                repo,
                number: 7,
                finding: "f".into(),
                issue: Some("u/9".into()),
                error: Some("not filed: outside the change".into()),
            }),
            EV_FOLLOW_UP,
            key(json!({"finding": "f", "issue": "u/9", "error": "not filed: outside the change"})),
        ),
        (
            RunEvent::Tampered(Tampered {
                repo: "/r/.git".into(),
                work_repo: Some("o/a".into()),
                number: Some(7),
                error: "e".into(),
            }),
            EV_TAMPERED,
            json!({"repo": "/r/.git", "work_repo": "o/a", "number": 7, "error": "e"}),
        ),
        (
            RunEvent::TamperChecked(TamperChecked {
                repo: "/r/.git".into(),
            }),
            EV_TAMPER_CHECKED,
            json!({"repo": "/r/.git"}),
        ),
    ]
}

#[test]
fn each_typed_event_writes_the_bytes_written_before() {
    for (typed, kind, data) in written_before() {
        let (written_kind, written) = typed.write().unwrap();
        assert_eq!(written_kind, kind);
        assert_eq!(written, data, "{kind}");
        assert_eq!(written.to_string(), data.to_string(), "{kind}");
        assert_eq!(RunEvent::read(&event(kind, data)), Some(typed), "{kind}");
    }
}

#[test]
fn old_payloads_read_with_what_they_lack_left_out() {
    let read = |kind: &str, data: Value| RunEvent::read(&event(kind, data));
    let Some(RunEvent::Round(old)) = read(EV_ROUND, json!({"number": 7})) else {
        panic!("a round without repo, next or steps reads");
    };
    assert_eq!((old.repo, old.next, old.steps.len()), (None, None, 0));
    assert!(matches!(
        read("pool.merging", json!({"repo": "o/a", "number": 7})),
        Some(RunEvent::Merging(_))
    ));
    assert!(matches!(
        read("pool.landing", json!({"number": 7})),
        Some(RunEvent::Landing(_))
    ));
    assert_eq!(read(EV_PUSHED, json!({"repo": "o/a"})), None);
    assert_eq!(read("run.account", json!({})), None);
}

#[test]
fn a_verdict_that_is_not_a_word_still_reads_the_round() {
    let read = |data: Value| RunEvent::read(&event(EV_ROUND, data));
    for verdict in [json!("a_word_from_the_future"), json!(7)] {
        let Some(RunEvent::Round(round)) =
            read(json!({"number": 7, "verdict": verdict, "steps": [{"step": "build"}, 3]}))
        else {
            panic!("the round reads");
        };
        // The step that can't be read is left out; the one that can still counts.
        assert_eq!(round.steps.len(), 1);
    }
}
