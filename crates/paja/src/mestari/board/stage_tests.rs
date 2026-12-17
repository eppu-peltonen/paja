//! The stages a card shows, read from its item's events.

use serde_json::{json, Value};

use super::{stages, Stage, EV_LANDED, EV_POOL_PLANNING, EV_ROUND, EV_STARTED, EV_STEP};
use crate::events::Event;
use crate::jono::Status;

fn event(seq: u64, kind: &str, data: Value) -> Event {
    let mut data = data;
    data["repo"] = json!("acme/app");
    Event {
        v: 1,
        seq,
        ts_ms: seq * 1000,
        kind: kind.to_string(),
        data,
    }
}

fn states(stages: &[Stage]) -> Vec<String> {
    stages
        .iter()
        .map(|s| match s.round {
            Some(r) => format!("{}{r}:{}", s.name, s.state),
            None => format!("{}:{}", s.name, s.state),
        })
        .collect()
}

fn step(seq: u64, round: u64, role: &str) -> Event {
    event(
        seq,
        EV_STEP,
        json!({"number": 7, "round": round, "role": role}),
    )
}

fn round(seq: u64, round: u64, verdict: &str) -> Event {
    event(
        seq,
        EV_ROUND,
        json!({"number": 7, "round": round, "verdict": verdict, "steps": []}),
    )
}

fn started(seq: u64) -> Event {
    event(seq, EV_STARTED, json!({"number": 7}))
}

#[test]
fn an_item_no_run_started_shows_every_stage_to_do() {
    assert_eq!(
        states(&stages(&[], Status::Queued)),
        [
            "plan:todo",
            "build1:todo",
            "checks1:todo",
            "review1:todo",
            "land1:todo"
        ]
    );
    let planning = event(1, EV_POOL_PLANNING, json!({"number": 7}));
    assert_eq!(states(&stages(&[&planning], Status::Queued))[0], "plan:now");
}

#[test]
fn a_round_sent_back_by_review_shows_the_failed_review_then_the_fix() {
    let events = [
        started(1),
        step(2, 1, "build"),
        step(3, 1, "checks"),
        step(4, 1, "review"),
        step(5, 1, "review-2"),
        round(6, 1, "land,changes"),
        step(7, 2, "fix"),
    ];
    let mine: Vec<&Event> = events.iter().collect();
    assert_eq!(
        states(&stages(&mine, Status::Active)),
        [
            "plan:done",
            "build1:done",
            "checks1:done",
            "review1:failed",
            "fix2:now",
            "checks2:todo",
            "review2:todo",
            "land2:todo"
        ]
    );
}

#[test]
fn a_structure_failure_fails_the_checks_stage() {
    let events = [
        started(1),
        step(2, 1, "build"),
        step(3, 1, "checks"),
        round(4, 1, "structure"),
    ];
    let mine: Vec<&Event> = events.iter().collect();
    let shown = states(&stages(&mine, Status::Active));
    assert!(shown.contains(&"checks1:failed".to_string()), "{shown:?}");
    assert!(!shown.contains(&"build1:failed".to_string()), "{shown:?}");
}

#[test]
fn a_landed_run_is_done_end_to_end_and_failed_checks_stay_red() {
    let events = [
        started(1),
        step(2, 1, "build"),
        step(3, 1, "checks"),
        round(4, 1, "checks_failed"),
        step(5, 2, "fix"),
        step(6, 2, "checks"),
        step(7, 2, "review"),
        round(8, 2, "land"),
        step(9, 2, "ci"),
        step(10, 2, "land"),
        event(11, EV_LANDED, json!({"number": 7})),
    ];
    let mine: Vec<&Event> = events.iter().collect();
    assert_eq!(
        states(&stages(&mine, Status::Landed)),
        [
            "plan:done",
            "build1:done",
            "checks1:failed",
            "fix2:done",
            "checks2:done",
            "review2:done",
            "land2:done"
        ]
    );
}

#[test]
fn a_failure_at_the_turn_to_land_marks_land_and_a_stop_leaves_the_step_to_do() {
    let events = [
        started(1),
        step(2, 1, "build"),
        step(3, 1, "checks"),
        step(4, 1, "review"),
        round(5, 1, "land"),
        round(6, 1, "conflict"),
        step(7, 2, "fix"),
        round(8, 2, "stopped"),
    ];
    let mine: Vec<&Event> = events.iter().collect();
    assert_eq!(
        states(&stages(&mine, Status::Queued)),
        [
            "plan:done",
            "build1:done",
            "checks1:done",
            "review1:done",
            "land1:failed",
            "fix2:todo",
            "checks2:todo",
            "review2:todo",
            "land2:todo"
        ]
    );
}
