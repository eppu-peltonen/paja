//! The pool rebuilt from a log holding every `pool.*` kind in every shape a release has written,
//! old names included, so a change to how the payloads are read can be seen to change nothing.

use serde_json::{json, Value};

use super::from_events;
use crate::events::Event;
use crate::jono::WorkItem;
use crate::mestari::plan::text_basis;

const REPO: &str = "acme/app";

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

fn item(number: u64) -> WorkItem {
    serde_json::from_value(json!({
        "repo": REPO, "number": number, "title": format!("item {number}"), "body": "",
        "url": "u", "open": true, "status": "queued",
    }))
    .unwrap()
}

fn imported(seq: u64, number: u64) -> Event {
    event(
        seq,
        "work.imported",
        serde_json::to_value(item(number)).unwrap(),
    )
}

/// The log, each payload as the `json!` calls of the releases before typed events wrote it.
fn fixture() -> Vec<Event> {
    let basis = |n: u64| text_basis(&format!("item {n}"), "");
    vec![
        // An older release's pool: old kinds and keys, a plan without `basis`, an admission
        // without `error`, a failed run's `done` without `error`.
        event(1, "pool.lanes", json!({"repo": REPO, "lanes": 2})),
        event(
            2,
            "pool.started",
            json!({"repo": REPO, "lanes": 2, "pid": 10}),
        ),
        event(3, "pool.planning", json!({"repo": REPO, "number": 5})),
        event(
            4,
            "pool.planned",
            json!({"repo": REPO, "number": 5, "paths": ["src/a.rs"], "source": "plan",
                   "high_risk": false}),
        ),
        event(
            5,
            "pool.lane",
            json!({"repo": REPO, "lane": 1, "number": 5, "stage": "starting", "step": null}),
        ),
        event(
            6,
            "pool.admitted",
            json!({"repo": REPO, "number": 5, "lane": 1, "paths": ["src/a.rs"],
                   "source": "plan", "high_risk": false}),
        ),
        event(
            7,
            "pool.lane",
            json!({"repo": REPO, "lane": 1, "number": 5, "stage": "build", "step": "build"}),
        ),
        event(
            8,
            "pool.drift",
            json!({"repo": REPO, "number": 5, "lane": 1, "outside": ["src/b.rs"],
                   "admitted": ["src/a.rs"]}),
        ),
        event(
            9,
            "pool.lane",
            json!({"repo": REPO, "lane": 1, "number": 5, "stage": "done", "step": null,
                   "outcome": "error"}),
        ),
        event(10, "pool.stopped", json!({"repo": REPO, "error": "boom"})),
        event(
            11,
            "pool.started",
            json!({"repo": REPO, "workers": 3, "pid": 11}),
        ),
        event(12, "pool.stopped", json!({"repo": REPO})),
        imported(13, 6),
        imported(14, 7),
        imported(15, 8),
        imported(16, 9),
        event(
            17,
            "pool.high_risk",
            json!({"repo": REPO, "base": "abc", "paths": ["src/hr/"]}),
        ),
        event(18, "pool.workers", json!({"repo": REPO, "workers": 3})),
        // Today's pool.
        event(
            19,
            "pool.started",
            json!({"repo": REPO, "workers": 3, "pid": 12}),
        ),
        event(
            20,
            "pool.planned",
            json!({"repo": REPO, "number": 6, "paths": ["src/hr/x.rs"], "source": "spec",
                   "high_risk": false, "basis": basis(6)}),
        ),
        event(
            21,
            "pool.planned",
            json!({"repo": REPO, "number": 7, "paths": [], "source": "failed",
                   "high_risk": false, "error": "no network"}),
        ),
        event(
            22,
            "pool.planned",
            json!({"repo": REPO, "number": 8, "paths": ["src/c.rs"], "source": "plan",
                   "high_risk": false, "basis": basis(8)}),
        ),
        event(23, "pool.planning", json!({"repo": REPO, "number": 9})),
        event(
            24,
            "pool.worker",
            json!({"repo": REPO, "worker": 1, "number": 6, "stage": "starting", "step": null}),
        ),
        event(
            25,
            "pool.admitted",
            json!({"repo": REPO, "number": 6, "worker": 1, "paths": ["src/hr/x.rs"],
                   "source": "spec", "high_risk": true, "error": null}),
        ),
        event(
            26,
            "pool.worker",
            json!({"repo": REPO, "worker": 1, "number": 6, "stage": "review",
                   "step": "review-1"}),
        ),
        event(
            27,
            "pool.worker",
            json!({"repo": REPO, "worker": 2, "number": 10, "stage": "starting", "step": null}),
        ),
        event(
            28,
            "pool.worker",
            json!({"repo": REPO, "worker": 2, "number": 10, "stage": "done", "step": null,
                   "outcome": "error", "error": "gh failed"}),
        ),
        event(
            29,
            "pool.worker",
            json!({"repo": REPO, "worker": 2, "number": 11, "stage": "starting", "step": null}),
        ),
        event(
            30,
            "pool.worker",
            json!({"repo": REPO, "worker": 2, "number": 11, "stage": "done", "step": null,
                   "outcome": "landed"}),
        ),
        event(
            31,
            "pool.worker",
            json!({"repo": REPO, "worker": 3, "number": 12, "stage": "starting", "step": null}),
        ),
        event(
            32,
            "pool.worker",
            json!({"repo": REPO, "worker": 3, "number": 12, "stage": "done", "step": null,
                   "outcome": "paused", "resets_at": 5_000_000, "why": "weekly window used"}),
        ),
        // Another repository's pool, which this one's status ignores.
        event(
            33,
            "pool.worker",
            json!({"repo": "other/app", "worker": 1, "number": 6, "stage": "build",
                   "step": "build"}),
        ),
        event(34, "pool.stopped", json!({"repo": "other/app"})),
    ]
}

fn status(running: bool, now_ms: u64) -> Value {
    let items: Vec<WorkItem> = (5..=13).map(item).collect();
    serde_json::to_value(from_events(&fixture(), REPO, running, &items, now_ms)).unwrap()
}

/// The status JSON the fixture gave before the payloads were typed: paused, running, stopped.
const BEFORE: &str = include_str!("replay_tests.jsonl");

#[test]
fn every_shape_of_every_pool_event_replays_to_the_same_status() {
    let views = [(true, 40_000), (true, 6_000_000), (false, 6_000_000)];
    let before: Vec<Value> = BEFORE
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(before.len(), views.len());
    for ((running, now_ms), before) in views.into_iter().zip(before) {
        assert_eq!(
            status(running, now_ms),
            before,
            "running {running}, at {now_ms}"
        );
    }
}

#[test]
fn a_pool_payload_that_cant_be_read_is_skipped() {
    let mut events = fixture();
    // Unreadable: the latest worker count and a running worker's latest stage.
    events.push(event(
        35,
        "pool.workers",
        json!({"repo": REPO, "workers": "x"}),
    ));
    events.push(event(
        36,
        "pool.worker",
        json!({"repo": REPO, "worker": "one"}),
    ));
    events.push(event(37, "pool.started", json!("not an object")));
    let items: Vec<WorkItem> = (5..=13).map(item).collect();
    let after = serde_json::to_value(from_events(&events, REPO, true, &items, 6_000_000)).unwrap();
    assert_eq!(after, status(true, 6_000_000));
}

/// A pool that holds queued items back for disk space says so for each, until a later
/// `pool.disk` says it has room again; an earlier pool's doesn't count.
#[test]
fn a_pool_waiting_for_disk_space_says_so_until_it_has_room() {
    let disk = |seq: u64, waits: bool| {
        let data = json!({"repo": REPO, "waits": waits, "free": 1u64 << 30, "needed": 4u64 << 30});
        event(seq, "pool.disk", data)
    };
    let started = |seq: u64| event(seq, "pool.started", json!({"repo": REPO, "workers": 2}));
    let why = |events: &[Event]| {
        let status = from_events(events, REPO, true, &[item(5)], 0);
        status.waiting[0].why.clone()
    };
    let mut events = vec![imported(1, 5), started(2), disk(3, true)];
    let said = why(&events);
    assert!(
        said.starts_with("waits for disk space: the sandbox has 1.0 GB free"),
        "{said}"
    );
    assert!(said.contains("needs 4.0 GB"), "{said}");
    events.push(disk(4, false));
    assert_eq!(why(&events), "no free worker");
    events.extend([disk(5, true), started(6)]);
    assert_eq!(why(&events), "no free worker");
}
