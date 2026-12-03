//! The queue rebuilt from a log holding every `work.*` kind in every shape a release has written,
//! a log from before items carried a repository included, so a change to how the payloads are
//! read can be seen to change nothing.

use serde_json::{json, Value};

use super::{queue_order, replay, replay_with_hidden, run_candidates, WorkItem};
use crate::events::Event;

const APP: &str = "acme/app";
const LIB: &str = "acme/lib";

fn event(seq: u64, kind: &str, data: Value) -> Event {
    let mut event = Event {
        v: 1,
        seq,
        ts_ms: seq * 1000,
        kind: kind.to_string(),
        data,
    };
    // As the log is read.
    crate::events::compat::upgrade(&mut event);
    event
}

fn step(cost: f64) -> Value {
    json!({"step": "build", "role": "build", "model": null, "input_tokens": 10,
           "output_tokens": 2, "cache_read_input_tokens": 3, "cache_creation_input_tokens": 1,
           "cost_usd": cost, "num_turns": 2, "duration_ms": 50, "session_id": "s"})
}

/// Events from before work items carried a repository, each payload as those releases wrote it.
fn unkeyed() -> Vec<Event> {
    let issue = |n: u64, title: &str, body: &str| json!({"number": n, "title": title, "body": body, "url": format!("https://example.com/{n}")});
    vec![
        event(1, "work.imported", issue(1, "One", "")),
        event(2, "work.imported", issue(2, "Two", "Depends on #1")),
        // No body, which the oldest releases left out when empty.
        event(
            3,
            "work.imported",
            json!({"number": 3, "title": "Three", "url": "https://example.com/3"}),
        ),
        event(
            4,
            "work.changed",
            issue(1, "One, renamed", "Now with a body"),
        ),
        event(
            5,
            "work.status",
            json!({"number": 1, "status": "active", "note": null}),
        ),
        // Before usage was kept: no steps.
        event(
            6,
            "run.round",
            json!({"number": 1, "round": 1, "verdict": "changes", "detail": ""}),
        ),
        event(
            7,
            "run.round",
            json!({"number": 1, "round": 2, "verdict": "escalated", "detail": "",
                   "steps": [step(0.5), {"step": 7}]}),
        ),
        event(
            8,
            "work.status",
            json!({"number": 1, "status": "escalated", "note": "Which API?"}),
        ),
        event(
            9,
            "work.answered",
            json!({"number": 1, "question": "Which API?", "answer": "v2"}),
        ),
        event(
            10,
            "work.answered",
            json!({"number": 1, "answer": "Keep it small"}),
        ),
        event(
            11,
            "work.status",
            json!({"number": 1, "status": "queued", "note": null}),
        ),
        event(12, "work.closed", json!({"number": 3})),
        event(13, "work.reopened", json!({"number": 3})),
        event(14, "work.closed", json!({"number": 2})),
        // The claim's old key, which the log's reader renames.
        event(
            15,
            "work.claim",
            json!({"number": 3, "runner": "ab12", "stale_after": "2999-01-01T00:00:00Z"}),
        ),
        event(16, "run.started", json!({"number": 3, "env": "work-3"})),
    ]
}

/// Events from today's releases, each with its repository, in two repositories.
fn keyed() -> Vec<Event> {
    let issue = |repo: &str, n: u64, title: &str, body: &str| {
        json!({"repo": repo, "number": n, "title": title, "body": body,
               "url": format!("https://example.com/{n}")})
    };
    let follow_up = |repo: &str, n: u64, title: &str| {
        json!({"repo": repo, "number": n, "title": title, "body": "",
               "url": format!("https://example.com/{n}"), "priority": "follow-up"})
    };
    let brief = json!({"about": "A plugin", "happened": "Two rounds", "decision": "Which port?",
                       "options": ["8080", "9090"], "recommended": 0, "why": "free"});
    let mut events = vec![
        event(20, "work.synced", json!({"repo": APP})),
        event(
            21,
            "work.checkout",
            json!({"repo": APP, "path": "/src/app"}),
        ),
        event(
            22,
            "work.imported",
            issue(APP, 4, "Four", "Depends on #3, #9"),
        ),
        event(23, "work.imported", follow_up(APP, 5, "Five")),
        event(24, "work.imported", issue(LIB, 4, "Lib four", "")),
        event(
            25,
            "work.waiting",
            json!({"repo": APP, "number": 4, "on": [3]}),
        ),
        event(
            26,
            "work.changed",
            follow_up(APP, 4, "Four, a follow-up now"),
        ),
        event(
            27,
            "work.status",
            json!({"repo": APP, "number": 5, "status": "active", "note": null, "run": true}),
        ),
        event(
            28,
            "work.claim",
            json!({"repo": APP, "number": 5, "factory": "cd34",
                   "stale_after": "2999-01-01T00:00:00Z"}),
        ),
        event(
            29,
            "work.status",
            json!({"repo": APP, "number": 5, "status": "landed", "note": "merged"}),
        ),
        event(
            30,
            "work.claim",
            json!({"repo": APP, "number": 5, "factory": null, "stale_after": null}),
        ),
        // A landed follow-up hidden by `follow-ups = off`, back when they are on again: landed.
        event(
            31,
            "work.closed",
            json!({"repo": APP, "number": 5, "follow_ups_off": true}),
        ),
        event(32, "work.reopened", json!({"repo": APP, "number": 5})),
        event(
            33,
            "work.status",
            json!({"repo": LIB, "number": 4, "status": "escalated", "note": "Which port?",
                   "brief": brief}),
        ),
        event(
            34,
            "run.arbitrated",
            json!({"repo": LIB, "number": 4, "round": 2, "verdict": "escalate", "model": null,
                   "steps": [step(0.25)], "question": "Which port?", "overruled": null}),
        ),
        event(
            35,
            "work.discussed",
            json!({"repo": LIB, "number": 4, "said": "Why?", "reply": "Because", "answer": null,
                   "model": "m", "steps": [step(0.125)]}),
        ),
        event(
            36,
            "work.discussed",
            json!({"repo": LIB, "number": 4, "said": "Use 8080", "reply": "Fine",
                   "answer": "Use 8080", "model": null, "steps": [step(0.125), step(0.125)]}),
        ),
        event(
            37,
            "work.discussed",
            json!({"repo": LIB, "number": 4, "said": "And?", "failed": true, "model": null,
                   "steps": [step(1.0)]}),
        ),
        event(
            38,
            "work.drafted",
            json!({"repo": APP, "said": "a thing", "title": "A thing", "model": null,
                   "steps": [step(0.5)]}),
        ),
        event(
            39,
            "work.drafted",
            json!({"repo": APP, "said": "", "failed": true, "model": "m", "steps": [step(0.5)],
                   "from": 4}),
        ),
        // A landed follow-up hidden, reopened on GitHub while hidden: queued again.
        event(40, "work.imported", follow_up(LIB, 6, "Six")),
        event(
            41,
            "work.status",
            json!({"repo": LIB, "number": 6, "status": "landed", "note": null}),
        ),
        event(
            42,
            "work.closed",
            json!({"repo": LIB, "number": 6, "follow_ups_off": true}),
        ),
        event(
            43,
            "work.reopened",
            json!({"repo": LIB, "number": 6, "reopened_on_github": true}),
        ),
        // Hidden and still closed.
        event(
            44,
            "work.closed",
            json!({"repo": APP, "number": 5, "follow_ups_off": true}),
        ),
        event(
            45,
            "work.answered",
            json!({"repo": APP, "number": 4, "question": "Which?", "answer": "This",
                   "by": "arbiter"}),
        ),
        event(
            46,
            "work.status",
            json!({"repo": APP, "number": 4, "status": "waiting", "note": "a release"}),
        ),
        event(47, "work.closed", json!({"repo": LIB, "number": 4})),
        event(48, "work.reopened", json!({"repo": LIB, "number": 4})),
        // An item of a repository nothing imported, and kinds the queue doesn't read.
        event(
            49,
            "work.status",
            json!({"repo": "acme/gone", "number": 1, "status": "active", "note": null}),
        ),
        event(50, "factory.created", json!({"id": "cd34"})),
    ];
    events.extend([event(
        51,
        "run.round",
        json!({"repo": APP, "number": 4, "round": 1, "verdict": "changes", "detail": "",
               "steps": "not a list"}),
    )]);
    events
}

fn listed(events: &[Event], fallback: &str) -> Value {
    let mut items: Vec<WorkItem> = replay(events, fallback).unwrap().into_values().collect();
    queue_order(&mut items);
    serde_json::to_value(items).unwrap()
}

/// What the fixture gave before the payloads were typed, one JSON value a line: every item of
/// the whole log, the follow-ups hidden by `follow-ups = off`, and every item of the unkeyed
/// events alone, placed in the checkout's repository.
const BEFORE: &str = include_str!("replay_tests.jsonl");

#[test]
fn every_shape_of_every_work_event_replays_to_the_same_queue() {
    let all: Vec<Event> = unkeyed().into_iter().chain(keyed()).collect();
    let hidden = serde_json::to_value(replay_with_hidden(&all, "other/checkout").unwrap().hidden);
    let after = [
        listed(&all, "other/checkout"),
        hidden.unwrap(),
        listed(&unkeyed(), APP),
    ];
    let after: Vec<String> = after.iter().map(Value::to_string).collect();
    let before: Vec<&str> = BEFORE.lines().collect();
    assert_eq!(after, before, "\n{}\n", after.join("\n"));
}

/// Begun items (a run recorded a step for them) go before untouched ones, within work items and
/// within follow-ups, in the queue's order and in what a run takes, so a requeued item lands
/// before fresh work moves main under its pull request.
#[test]
fn begun_items_go_before_untouched_ones_so_they_land_before_main_moves_on() {
    let item = |n: u64, priority: &str| {
        event(
            n,
            "work.imported",
            json!({"repo": APP, "number": n, "title": "t", "body": "",
                   "url": format!("https://example.com/{n}"), "priority": priority}),
        )
    };
    let priorities = ["work", "work", "work", "follow-up", "follow-up"];
    let mut events: Vec<Event> = (1..).zip(priorities).map(|(n, p)| item(n, p)).collect();
    // A run recorded a step for #3 and the follow-up #5.
    for (seq, n) in [(6, 3), (7, 5)] {
        let round = json!({"repo": APP, "number": n, "round": 1, "steps": [step(0.1)]});
        events.push(event(seq, "run.round", round));
    }
    let numbers = |items: &[WorkItem]| items.iter().map(|i| i.number).collect::<Vec<_>>();
    // Work before follow-ups still; within each, begun before untouched, then oldest first.
    let mut items: Vec<WorkItem> = replay(&events, APP).unwrap().into_values().collect();
    queue_order(&mut items);
    assert_eq!(numbers(&items), [3, 1, 2, 5, 4]);
    let (left, ready) = run_candidates(&events, APP).unwrap();
    assert!(left.is_empty());
    assert_eq!(numbers(&ready), [3, 1, 2, 5, 4]);
}
