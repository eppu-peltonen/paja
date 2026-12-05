use serde_json::{json, Value};

use super::{legacy_repo, placed, unplaced, Fact, Talked, WorkEvent};
use crate::events::Event;

fn event(seq: u64, kind: &str, data: Value) -> Event {
    Event {
        v: 1,
        seq,
        ts_ms: seq,
        kind: kind.to_string(),
        data,
    }
}

/// Each payload as the releases before typed events wrote it.
fn written() -> Vec<(&'static str, Value)> {
    vec![
        (
            "work.imported",
            json!({"repo": "a/b", "number": 1, "title": "T", "body": "", "url": "u"}),
        ),
        (
            "work.changed",
            json!({"repo": "a/b", "number": 1, "title": "T", "body": "", "url": "u",
                   "priority": "follow-up"}),
        ),
        ("work.closed", json!({"repo": "a/b", "number": 1})),
        (
            "work.closed",
            json!({"repo": "a/b", "number": 1, "follow_ups_off": true}),
        ),
        (
            "work.reopened",
            json!({"repo": "a/b", "number": 1, "reopened_on_github": true}),
        ),
        (
            "work.status",
            json!({"repo": "a/b", "number": 1, "status": "active", "note": null, "run": true}),
        ),
        (
            "work.answered",
            json!({"repo": "a/b", "number": 1, "question": null, "answer": "A"}),
        ),
        (
            "work.answered",
            json!({"repo": "a/b", "number": 1, "question": "Q", "answer": "A", "by": "arbiter"}),
        ),
        (
            "work.waiting",
            json!({"repo": "a/b", "number": 1, "on": [2]}),
        ),
        ("work.synced", json!({"repo": "a/b"})),
        ("work.checkout", json!({"repo": "a/b", "path": "/x"})),
        (
            "work.claim",
            json!({"repo": "a/b", "number": 1, "factory": null, "stale_after": null}),
        ),
        (
            "work.discussed",
            json!({"repo": "a/b", "number": 1, "said": "s", "reply": "r", "answer": null,
                   "model": null, "steps": []}),
        ),
        (
            "work.discussed",
            json!({"repo": "a/b", "number": 1, "said": "s", "failed": true, "model": "m",
                   "steps": []}),
        ),
        (
            "work.drafted",
            json!({"repo": "a/b", "said": "s", "title": "T", "model": null, "steps": [],
                   "from": 3}),
        ),
    ]
}

#[test]
fn every_kind_is_written_as_it_was_read() {
    for (kind, data) in written() {
        let read = WorkEvent::read(&event(1, kind, data.clone()))
            .unwrap()
            .unwrap();
        assert_eq!(read.write().unwrap(), (kind, data));
    }
}

#[test]
fn a_payload_the_queue_reads_that_cant_be_read_is_an_error_naming_it() {
    let err = WorkEvent::read(&event(7, "work.status", json!({"number": "x"}))).unwrap_err();
    assert!(
        format!("{err:#}").contains("event 7 (work.status)"),
        "{err:#}"
    );
    // Kinds no state is derived from are skipped instead, and other kinds aren't work events.
    let skipped = event(8, "work.checkout", json!({"repo": 1}));
    assert_eq!(WorkEvent::read(&skipped).unwrap(), None);
    assert_eq!(
        WorkEvent::read(&event(9, "env.created", json!({}))).unwrap(),
        None
    );
}

#[test]
fn a_talk_that_cant_be_read_counts_as_a_failed_message() {
    let data = json!({"repo": "a/b", "number": 1, "said": 5, "reply": "x", "steps": {}});
    let Some(WorkEvent::Discussed(talk)) =
        WorkEvent::read(&event(1, "work.discussed", data)).unwrap()
    else {
        panic!("not a talk");
    };
    assert!(talk.talked.failed && talk.talked.reply.is_none());
    assert_eq!(talk.talked.steps.0.len(), 1);
    // Written by hand, as a test does.
    let talked: Talked = json!({"said": "s", "failed": true}).try_into().unwrap();
    assert!(talked.failed);
}

#[test]
fn events_without_a_repository_are_placed_in_the_first_one_named() {
    let old = event(1, "work.closed", json!({"number": 1}));
    assert!(unplaced(std::slice::from_ref(&old)));
    let events = vec![
        old,
        event(2, "work.synced", json!({"repo": "a/b"})),
        event(3, "run.round", json!({"number": 1})),
    ];
    assert!(!unplaced(&events));
    assert_eq!(legacy_repo(&events, "c/d"), "a/b");
    let facts = placed(&events, "c/d").unwrap();
    assert!(facts.iter().all(|f| f.repo == "a/b"));
    assert!(matches!(facts[2].fact, Fact::Spent(_)));
    // With no repository named anywhere, the checkout's.
    let alone = placed(&events[..1], "c/d").unwrap();
    assert_eq!(alone[0].repo, "c/d");
}

#[test]
fn the_newest_checkout_is_the_last_one_a_sync_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let home = crate::home::Home::at(dir.path().join("home")).unwrap();
    assert_eq!(super::newest_checkout(&home).unwrap(), None);
    let lock = home.lock().unwrap();
    for (repo, path) in [("acme/a", "/src/a"), ("acme/b", "/work/b")] {
        home.events()
            .append(
                &lock,
                super::EV_CHECKOUT,
                json!({ "repo": repo, "path": path }),
            )
            .unwrap();
    }
    // A payload that isn't a checkout's shape is skipped.
    home.events()
        .append(&lock, super::EV_CHECKOUT, json!({ "repo": "acme/c" }))
        .unwrap();
    drop(lock);
    assert_eq!(
        super::newest_checkout(&home).unwrap(),
        Some(std::path::PathBuf::from("/work/b"))
    );
}
