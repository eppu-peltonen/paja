use serde_json::json;

use super::{
    waiting_ahead, EV_LANDED, EV_LANDING, EV_MERGING, EV_ROUND, EV_STARTED, OLD_LANDING,
    OLD_MERGING,
};

#[test]
fn a_push_expects_what_origin_has_only_when_nothing_of_anyone_else_s_is_lost() {
    let r = "refs/heads/paja/w";
    let choose = super::choose_lease;
    assert_eq!(
        choose(r, None, false, None).unwrap(),
        format!("--force-with-lease={r}:")
    );
    let expect = format!("--force-with-lease={r}:abc");
    assert_eq!(choose(r, Some("abc"), true, None).unwrap(), expect);
    assert_eq!(choose(r, Some("abc"), false, Some("abc")).unwrap(), expect);
    assert!(choose(r, Some("abc"), false, Some("def")).is_none());
    assert!(choose(r, Some("abc"), false, None).is_none());
}

#[test]
fn the_turn_to_land_goes_to_the_run_that_waited_longest() {
    let ev = |seq: u64, kind: &str, number: u64| crate::events::Event {
        seq,
        kind: kind.to_string(),
        data: json!({ "repo": "o/r", "number": number }),
        v: 1,
        ts_ms: 0,
    };
    let events = vec![
        ev(1, EV_STARTED, 5),
        ev(2, EV_STARTED, 6),
        ev(3, EV_STARTED, 7),
        ev(4, EV_MERGING, 6),
        ev(5, EV_MERGING, 7),
        ev(6, EV_MERGING, 5),
        // Another repository's waiter never counts.
        crate::events::Event {
            seq: 7,
            kind: EV_MERGING.to_string(),
            data: json!({ "repo": "o/other", "number": 8 }),
            v: 1,
            ts_ms: 0,
        },
    ];
    let all = |_: u64| true;
    // #6 waited first, so it goes first; #7 and #5 wait behind it, in that order.
    assert!(waiting_ahead(&events, "o/r", 6, Some(4), all).is_empty());
    assert_eq!(waiting_ahead(&events, "o/r", 7, Some(5), all), [6]);
    assert_eq!(waiting_ahead(&events, "o/r", 5, Some(6), all), [6, 7]);
    // A run that hasn't waited yet queues behind every waiter.
    assert_eq!(waiting_ahead(&events, "o/r", 9, None, all), [5, 6, 7]);
    // A waiter whose run is gone holds no one up.
    assert!(waiting_ahead(&events, "o/r", 7, Some(5), |n| n != 6).is_empty());
    // Nor does one whose item moved on: a round, a landing or a new run since it waited.
    for kind in [EV_LANDING, EV_ROUND, EV_LANDED, EV_STARTED] {
        let mut moved = events.clone();
        moved.push(ev(8, kind, 6));
        assert!(
            waiting_ahead(&moved, "o/r", 7, Some(5), all).is_empty(),
            "{kind}"
        );
    }
    // A log written before the rename says `pool.merging` and `pool.landing`: read the same.
    let renamed = |events: &[crate::events::Event]| -> Vec<crate::events::Event> {
        events
            .iter()
            .cloned()
            .map(|mut e| {
                e.kind = match e.kind.as_str() {
                    EV_MERGING => OLD_MERGING.to_string(),
                    EV_LANDING => OLD_LANDING.to_string(),
                    _ => e.kind,
                };
                e
            })
            .collect()
    };
    let old = renamed(&events);
    assert_eq!(waiting_ahead(&old, "o/r", 5, Some(6), all), [6, 7]);
    let mut took_turn = events.clone();
    took_turn.push(ev(8, EV_LANDING, 6));
    assert_eq!(
        waiting_ahead(&renamed(&took_turn), "o/r", 5, Some(6), all),
        [7]
    );
    // A log upgraded midway: #6 began to wait before the rename, #7 and #5 after.
    let mut mixed = events.clone();
    mixed[3].kind = OLD_MERGING.to_string();
    assert_eq!(waiting_ahead(&mixed, "o/r", 5, Some(6), all), [6, 7]);
    assert_eq!(waiting_ahead(&mixed, "o/r", 7, Some(5), all), [6]);
    // #6 then takes the turn under the new name, and waits no more.
    mixed.push(ev(8, EV_LANDING, 6));
    assert_eq!(waiting_ahead(&mixed, "o/r", 5, Some(6), all), [7]);
}

#[test]
fn the_timeout_question_shows_the_checks_in_a_fence_it_cannot_end() {
    let question = super::still_going(
        "https://example.com/pull/1",
        std::time::Duration::from_secs(60),
        1,
        "odd ``` name\tpending\t0",
    )
    .to_string();
    assert!(question.contains("after 1 minute,") && question.contains("(it is now 1 minute)"));
    assert!(
        question.ends_with("\n````\nodd ``` name\tpending\t0\n````"),
        "{question}"
    );
    let quiet = super::still_going(
        "https://example.com/pull/1",
        std::time::Duration::from_secs(1),
        1,
        "",
    );
    assert!(!quiet.to_string().contains("The checks when"), "{quiet}");
    assert!(quiet.to_string().contains("after 1 second,"), "{quiet}");
}
