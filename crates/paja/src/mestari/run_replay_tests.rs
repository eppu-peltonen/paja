//! A log holding every `run.*` kind in every shape a release has written, old names included,
//! replayed through the readers that read them: `resume_point`, `live`, `pool::status` and
//! `paja usage`. A change to how the payloads are read must change none of their output.

use serde_json::{json, Value};

use super::resume::{merge_rounds_reached, resume_point};
use crate::events::Event;
use crate::jono::WorkItem;
use crate::run::RunEvent;

const REPO: &str = "o/a";
const SESSION: &str = "11111111-2222-4333-8444-555555555555";

fn event(seq: u64, kind: &str, data: Value) -> Event {
    Event {
        v: 1,
        seq,
        ts_ms: seq * 1000,
        kind: kind.to_string(),
        data,
    }
}

fn item(number: u64) -> WorkItem {
    serde_json::from_value(json!({
        "repo": REPO, "number": number, "title": format!("item {number}"), "body": "",
        "url": "u", "open": true, "status": "active",
    }))
    .unwrap()
}

fn step_usage(cost: f64) -> Value {
    json!({"step": "build", "role": "build", "input_tokens": 10, "output_tokens": 5,
           "cache_read_input_tokens": 0, "cache_creation_input_tokens": 0, "cost_usd": cost,
           "num_turns": 2, "duration_ms": 100, "session_id": SESSION})
}

/// The log of item 5 up to its landing and of item 6, which an older release wrote with no
/// `repo`; each payload as the `json!` calls of the releases before typed events wrote it.
fn fixture() -> Vec<Event> {
    let k = |n: u64, extra: Value| {
        let mut data = json!({"repo": REPO, "number": n});
        data.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        data
    };
    let plain = "Off by one";
    vec![
        event(1, "work.imported", serde_json::to_value(item(5)).unwrap()),
        event(2, "work.imported", serde_json::to_value(item(6)).unwrap()),
        // Item 5: a run of an older release (no `backend`), then newer shapes.
        event(
            3,
            "run.started",
            k(5, json!({"env": "app-5", "base": "b1"})),
        ),
        event(
            4,
            "run.step",
            k(
                5,
                json!({"round": 1, "role": "build", "model": null, "reviewer": null, "reviewers": null}),
            ),
        ),
        event(
            5,
            "run.step_started",
            k(
                5,
                json!({"round": 1, "role": "build", "session_id": SESSION, "branch": "paja/5", "resumed": false}),
            ),
        ),
        event(
            6,
            "run.step",
            k(
                5,
                json!({"round": 1, "role": "checks", "model": null, "reviewer": null, "reviewers": null, "outside_cone": ["x"], "outside_cone_more": 2}),
            ),
        ),
        // Checks before `structure` and `landing` were recorded.
        event(
            7,
            "run.checked",
            k(
                5,
                json!({"round": 1, "commit": "c1", "base": "b1", "checks_passed": 2}),
            ),
        ),
        event(
            8,
            "run.changed",
            k(5, json!({"round": 1, "paths": ["src/a.rs"]})),
        ),
        event(
            9,
            "run.step",
            k(
                5,
                json!({"round": 1, "role": "review", "model": "m", "reviewer": 1, "reviewers": 2}),
            ),
        ),
        event(
            10,
            "run.reviewed",
            k(5, json!({"round": 1, "reviewer": 1, "verdict": "changes"})),
        ),
        // A round with a `next` whose prior holds a plain-string finding, steps and a verdict a
        // later release doesn't know.
        event(
            11,
            "run.round",
            k(
                5,
                json!({"round": 1, "verdict": "changes,land", "detail": "d", "steps": [step_usage(0.5)],
            "next": {"feedback": "fix it", "prior": {"reviewed": "c1", "blockers": "1. fix", "follow_ups": [plain]}}}),
            ),
        ),
        event(
            12,
            "run.step_started",
            k(
                5,
                json!({"round": 2, "role": "fix", "session_id": "gone", "branch": "paja/5", "resumed": true}),
            ),
        ),
        event(
            13,
            "run.step_discarded",
            k(5, json!({"session_id": "gone"})),
        ),
        event(
            14,
            "run.checked",
            k(
                5,
                json!({"round": 2, "commit": "c2", "base": "b1", "checks_passed": 2, "structure": {"over": 0, "inherited": 1}, "landing": false}),
            ),
        ),
        // A hold without `window_hold`, before it was recorded: a usage limit with a reset time.
        event(
            15,
            "run.round",
            k(
                5,
                json!({"round": 2, "verdict": "usage_limit", "detail": "d", "steps": [],
            "resets_at": 9_000_000, "claude_result": null, "claude_error": null}),
            ),
        ),
        event(
            16,
            "run.round",
            k(
                5,
                json!({"round": 2, "verdict": "land", "detail": "d", "steps": [step_usage(0.25)],
            "noted": [plain],
            "approved": {"reviewed": "c2", "commit": "c2", "reviewers": 1, "findings": [plain]}}),
            ),
        ),
        event(17, "pool.merging", k(5, json!({"round": 2}))),
        event(18, "pool.landing", k(5, json!({"round": 2}))),
        event(19, "run.merging", k(5, json!({"round": 2}))),
        event(20, "run.landing", k(5, json!({"round": 2}))),
        event(21, "run.pushed", k(5, json!({"commit": "c2"}))),
        event(
            22,
            "run.step",
            k(5, json!({"round": 2, "role": "ci", "pr": "u/1"})),
        ),
        event(
            23,
            "run.arbitrated",
            k(
                5,
                json!({"round": 2, "verdict": "escalate", "model": null, "steps": [step_usage(0.1)], "question": "q", "overruled": null}),
            ),
        ),
        event(
            24,
            "run.follow_up",
            k(
                5,
                json!({"finding": "f", "issue": null, "error": "not filed: outside the change"}),
            ),
        ),
        event(25, "run.escalated", k(5, json!({"rounds": 2}))),
        event(
            26,
            "run.tampered",
            json!({"repo": "/r/.git", "work_repo": REPO, "number": 5, "error": "e"}),
        ),
        event(27, "run.tamper_checked", json!({"repo": "/r/.git"})),
        event(
            28,
            "run.landed",
            k(
                5,
                json!({"pr": "u/1", "rounds": 2, "merge_commit": null, "checks_passed": null}),
            ),
        ),
        // Item 6, from before items carried a repository, and rounds an older Paja wrote with
        // no `steps`, a verdict word of its own and no `next`.
        event(
            29,
            "run.started",
            json!({"number": 6, "env": "work-6", "base": "b1"}),
        ),
        event(
            30,
            "run.round",
            json!({"number": 6, "round": 1, "verdict": "a_word_from_the_future", "detail": "d", "steps": [step_usage(1.0)]}),
        ),
        event(
            31,
            "run.round",
            json!({"number": 6, "round": 2, "verdict": "error", "detail": "d"}),
        ),
    ]
}

#[test]
fn every_kind_in_every_shape_reads_as_a_typed_event() {
    let events = fixture();
    let unread: Vec<_> = events
        .iter()
        .filter(|e| {
            e.kind.starts_with("run.")
                || e.kind.starts_with("pool.m")
                || e.kind.starts_with("pool.l")
        })
        .filter(|e| RunEvent::read(e).is_none())
        .map(|e| e.seq)
        .collect();
    assert_eq!(unread, Vec::<u64>::new());
    let kinds: std::collections::BTreeSet<&str> = events
        .iter()
        .filter(|e| RunEvent::read(e).is_some())
        .map(|e| e.kind.as_str())
        .collect();
    // The 17 kinds, and the two legacy names of `run.merging` and `run.landing`.
    assert_eq!(kinds.len(), 17 + 2);
}

#[test]
fn resume_point_is_what_the_keys_gave() {
    let events = fixture();
    // Before the landing: round 2 was cut off after its checks, with the earlier round's prior.
    let before = &events[..15];
    let point = resume_point(before, REPO, 5);
    assert_eq!(point.round, 2);
    assert_eq!(point.feedback, "fix it");
    assert_eq!(
        point.prior.as_ref().map(|p| p.reviewed.as_str()),
        Some("c1")
    );
    assert_eq!(point.prior.as_ref().map(|p| p.follow_ups.len()), Some(1));
    let checked = point
        .checked
        .as_ref()
        .map(|c| (c.commit.as_str(), c.base.as_str()));
    assert_eq!(checked, Some(("c2", "b1")));
    assert!(point.approved.is_none());
    // After the round the review approved.
    let point = resume_point(&events[..17], REPO, 5);
    assert_eq!(
        point.approved.as_ref().map(|a| a.commit.as_str()),
        Some("c2")
    );
    assert_eq!(point.noted.len(), 1);
    // A landing starts it over.
    assert_eq!(resume_point(&events, REPO, 5).round, 1);
}

#[test]
fn live_pool_and_usage_are_what_the_keys_gave() {
    let events = fixture();
    let live = super::live::from_events(&events, &item(5), false, |_| None).unwrap();
    assert_eq!(live.round, 2);
    assert_eq!(live.pr.as_deref(), Some("u/1"));
    assert_eq!(live.rounds.len(), 2);
    let pool = super::pool::from_events(&events, REPO, false, &[item(5), item(6)], 100_000);
    assert_eq!(pool.landed.len(), 1);
    assert_eq!(pool.landed[0].number, 5);
    assert_eq!(pool.landed[0].pr.as_deref(), Some("u/1"));
    let titles = std::collections::BTreeMap::new();
    let report = crate::usage::summarise(&events, REPO, &titles, None, None);
    let spent: Vec<(u64, u64, u64)> = report
        .items
        .iter()
        .map(|i| (i.number, i.spend.steps, i.spend.output_tokens))
        .collect();
    assert_eq!(spent, [(5, 3, 15), (6, 1, 5)]);
}

#[test]
fn rounds_that_went_back_for_a_conflict_raise_the_round_limit_up_to_its_cap() {
    let round = |seq: u64, n: u32, verdict: &str| {
        event(
            seq,
            "run.round",
            json!({"repo": REPO, "number": 7, "round": n, "verdict": verdict, "detail": "d",
                   "steps": [], "next": {"feedback": "merge it"}}),
        )
    };
    let mut events = vec![
        event(1, "work.imported", serde_json::to_value(item(7)).unwrap()),
        event(
            2,
            "run.started",
            json!({"repo": REPO, "number": 7, "env": "app-7", "base": "b1"}),
        ),
        round(3, 1, "conflict"),
        round(4, 2, "changes"),
    ];
    assert_eq!(resume_point(&events, REPO, 7).merge_rounds, 1);
    let live = super::live::from_events(&events, &item(7), false, |_| None).unwrap();
    assert_eq!(live.max_rounds, super::MAX_ROUNDS + 1);
    for n in 3..=6 {
        events.push(round(2 + u64::from(n), n, "conflict"));
    }
    // Five conflicts in all, but only three add a round.
    assert_eq!(resume_point(&events, REPO, 7).merge_rounds, 5);
    let live = super::live::from_events(&events, &item(7), false, |_| None).unwrap();
    assert_eq!(live.max_rounds, super::MAX_ROUNDS + 3);
    // Once the run has ended, the view keeps the limit its rounds reached.
    events.push(event(
        8,
        "run.escalated",
        json!({"repo": REPO, "number": 7, "rounds": 8}),
    ));
    assert_eq!(resume_point(&events, REPO, 7).merge_rounds, 0);
    let live = super::live::from_events(&events, &item(7), false, |_| None).unwrap();
    assert_eq!(live.max_rounds, super::MAX_ROUNDS + 3);
    assert!(
        live.round <= live.max_rounds,
        "{} of {}",
        live.round,
        live.max_rounds
    );
    // So does a run that resumed after conflicts of an earlier run and then escalated.
    let mut resumed = events[..4].to_vec();
    resumed.push(event(
        5,
        "run.started",
        json!({"repo": REPO, "number": 7, "env": "app-7", "base": "b1"}),
    ));
    resumed.push(round(6, 3, "changes"));
    resumed.push(event(
        7,
        "run.escalated",
        json!({"repo": REPO, "number": 7, "rounds": 3}),
    ));
    let live = super::live::from_events(&resumed, &item(7), false, |_| None).unwrap();
    assert_eq!(live.max_rounds, super::MAX_ROUNDS + 1);
    // An answer starts the count over, as it does the rounds.
    events.push(event(
        9,
        "work.answered",
        json!({"repo": REPO, "number": 7, "answer": "go on"}),
    ));
    assert_eq!(resume_point(&events, REPO, 7).merge_rounds, 0);
    // The answered run is still the one shown, with the limit its rounds reached; the next
    // run starts from five.
    let mut answered = item(7);
    answered.status = crate::jono::Status::Queued;
    let live = super::live::from_events(&events, &answered, false, |_| None).unwrap();
    assert_eq!(live.max_rounds, super::MAX_ROUNDS + 3);
    assert!(
        live.round <= live.max_rounds,
        "{} of {}",
        live.round,
        live.max_rounds
    );
    assert_eq!(merge_rounds_reached(&events, REPO, 7, None), 0);
}

#[test]
fn a_resumed_run_shows_the_limit_its_earlier_runs_raised_also_after_an_answer() {
    let mut events = vec![event(
        1,
        "work.imported",
        serde_json::to_value(item(8)).unwrap(),
    )];
    let started = |seq: u64| {
        event(
            seq,
            "run.started",
            json!({"repo": REPO, "number": 8, "env": "app-8", "base": "b1"}),
        )
    };
    let round = |seq: u64, n: u32, verdict: &str| {
        event(
            seq,
            "run.round",
            json!({"repo": REPO, "number": 8, "round": n, "verdict": verdict, "detail": "d",
                   "steps": [], "next": {"feedback": "go on"}}),
        )
    };
    // Run A: two conflicts, then it stops. Run B resumes: one more, and out of rounds at 8.
    events.extend([started(2), round(3, 1, "conflict"), round(4, 2, "conflict")]);
    events.extend([started(5), round(6, 3, "conflict")]);
    events.extend((4..=8).map(|n| round(3 + u64::from(n), n, "changes")));
    events.push(event(
        12,
        "run.escalated",
        json!({"repo": REPO, "number": 8, "rounds": 8}),
    ));
    events.push(event(
        13,
        "work.answered",
        json!({"repo": REPO, "number": 8, "answer": "go on"}),
    ));
    let mut answered = item(8);
    answered.status = crate::jono::Status::Queued;
    let live = super::live::from_events(&events, &answered, false, |_| None).unwrap();
    assert_eq!((live.round, live.max_rounds), (8, super::MAX_ROUNDS + 3));
    // The next run starts from five.
    assert_eq!(merge_rounds_reached(&events, REPO, 8, None), 0);
}

#[test]
fn a_resume_point_keeps_a_check_that_passed_only_when_repeated() {
    let checked = |seq: u64, extra: Value| {
        let mut data = json!({"repo": REPO, "number": 9, "round": 1, "commit": "c1",
                              "base": "b1", "checks_passed": 1, "landing": false});
        data.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        event(seq, "run.checked", data)
    };
    let started = event(
        2,
        "run.started",
        json!({"repo": REPO, "number": 9, "env": "app-9", "base": "b1"}),
    );
    let imported = event(1, "work.imported", serde_json::to_value(item(9)).unwrap());
    let repeated = json!({"repeated": {"command": "cargo test", "first": "a ... FAILED"}});
    let events = [imported.clone(), started.clone(), checked(3, repeated)];
    let point = resume_point(&events, REPO, 9).checked.unwrap();
    assert_eq!((point.commit.as_str(), point.base.as_str()), ("c1", "b1"));
    let repeated = point.repeated.unwrap();
    assert_eq!(
        (repeated.command.as_str(), repeated.first.as_str()),
        ("cargo test", "a ... FAILED")
    );
    // Without the field (an older log, or checks that passed the first time): no repeat.
    let events = [imported, started, checked(3, json!({}))];
    let point = resume_point(&events, REPO, 9).checked.unwrap();
    assert_eq!(point.repeated, None);
}
