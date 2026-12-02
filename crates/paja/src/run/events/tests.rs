use serde_json::{json, Value};

use super::*;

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

/// Each typed event with the payload the `json!` calls before the types wrote for it.
fn written_before() -> Vec<(RunEvent, &'static str, Value)> {
    let repo = Some("o/a".to_string());
    let mut limit = round(RoundVerdict::UsageLimit);
    limit.resets_at = Some(None);
    limit.claude_result = Some(Value::Null);
    limit.claude_error = Some(None);
    vec![
        (
            RunEvent::Started(Started {
                repo: repo.clone(),
                number: 7,
                env: "e".into(),
                base: Some("b".into()),
                backend: Some("host".into()),
                backend_why: Some("w".into()),
                unattended: false,
            }),
            EV_STARTED,
            json!({"repo": "o/a", "number": 7, "env": "e", "base": "b", "backend": "host", "backend_why": "w"}),
        ),
        (
            RunEvent::Escalated(Escalated {
                repo: repo.clone(),
                number: 7,
                rounds: 3,
            }),
            EV_ESCALATED,
            json!({"repo": "o/a", "number": 7, "rounds": 3}),
        ),
        (
            RunEvent::Pushed(Pushed {
                repo: repo.clone(),
                number: 7,
                commit: "c".into(),
            }),
            EV_PUSHED,
            json!({"repo": "o/a", "number": 7, "commit": "c"}),
        ),
        (
            RunEvent::Landing(Turn {
                repo,
                number: 7,
                round: 2,
            }),
            EV_LANDING,
            json!({"repo": "o/a", "number": 7, "round": 2}),
        ),
        (
            RunEvent::Round(Box::new(round(RoundVerdict::Error))),
            EV_ROUND,
            json!({"repo": "o/a", "number": 7, "round": 2, "verdict": "error", "detail": "d", "steps": []}),
        ),
        (
            RunEvent::Round(Box::new(limit)),
            EV_ROUND,
            json!({"repo": "o/a", "number": 7, "round": 2, "verdict": "usage_limit", "detail": "d",
                   "steps": [], "resets_at": null, "claude_result": null, "claude_error": null}),
        ),
    ]
}

#[test]
fn each_typed_event_writes_the_bytes_written_before() {
    for (typed, kind, data) in written_before() {
        let (written_kind, written) = typed.write().unwrap();
        assert_eq!(written_kind, kind);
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
