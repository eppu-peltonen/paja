use serde_json::json;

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

fn plan(source: &str, basis: Option<&str>, error: Option<&str>) -> Plan {
    Plan {
        repo: "acme/app".into(),
        number: 7,
        paths: vec!["src/a.rs".into(), "docs/".into()],
        source: source.into(),
        high_risk: true,
        basis: basis.map(str::to_string),
        error: error.map(str::to_string),
    }
}

fn change(stage: Stage, step: Option<&str>) -> WorkerChange {
    WorkerChange {
        repo: "acme/app".into(),
        worker: 2,
        number: 7,
        stage,
        step: step.map(str::to_string),
        outcome: None,
        error: None,
        resets_at: None,
        why: None,
    }
}

/// Each typed event with the payload the `json!` calls before the types wrote for it.
fn written_before() -> Vec<(PoolEvent, Value)> {
    let (repo, worker, number) = ("acme/app", 2u32, 7u64);
    let step: Option<&str> = None;
    let worker_data = |stage: &str, step: Option<&str>| json!({ "repo": repo, "worker": worker, "number": number, "stage": stage, "step": step });
    let mut failed = worker_data("done", None);
    failed["outcome"] = json!("error");
    failed["error"] = json!("gh failed");
    let mut paused = worker_data("done", None);
    paused["outcome"] = json!("paused");
    paused["resets_at"] = json!(5_000_000);
    paused["why"] = json!("the weekly window is used");
    let mut landed = worker_data("done", None);
    landed["outcome"] = json!("landed");
    let mut errored = change(Stage::Done, None);
    errored.outcome = Some("error".into());
    errored.error = Some("gh failed".into());
    let mut held = change(Stage::Done, None);
    held.outcome = Some("paused".into());
    held.resets_at = Some(5_000_000);
    held.why = Some("the weekly window is used".into());
    let mut done = change(Stage::Done, None);
    done.outcome = Some("landed".into());
    let good = plan("plan", Some("0123456789abcdef"), None);
    let lost = plan("failed", None, Some("no network"));
    let paths = good.paths.clone();
    let error: Option<String> = None;
    vec![
        (
            PoolEvent::Workers(WorkerCount {
                repo: repo.into(),
                workers: 3,
            }),
            json!({ "repo": repo, "workers": 3 }),
        ),
        (
            PoolEvent::Started(Started {
                repo: repo.into(),
                workers: Some(3),
                pid: Some(4242),
            }),
            json!({ "repo": repo, "workers": 3, "pid": 4242 }),
        ),
        (
            PoolEvent::Stopped(Stopped {
                repo: repo.into(),
                error: None,
            }),
            json!({ "repo": repo }),
        ),
        (
            PoolEvent::Stopped(Stopped {
                repo: repo.into(),
                error: Some("tampered".into()),
            }),
            json!({ "repo": repo, "error": "tampered" }),
        ),
        (
            PoolEvent::Planning(Planning {
                repo: repo.into(),
                number,
            }),
            json!({ "repo": repo, "number": number }),
        ),
        (
            PoolEvent::Worker(change(Stage::Starting, None)),
            worker_data("starting", step),
        ),
        (
            PoolEvent::Worker(change(Stage::Review, Some("review-1"))),
            worker_data("review", Some("review-1")),
        ),
        (PoolEvent::Worker(errored), failed),
        (PoolEvent::Worker(held), paused),
        (PoolEvent::Worker(done), landed),
        (
            PoolEvent::Admitted(Admitted {
                repo: repo.into(),
                number,
                worker,
                paths: paths.clone(),
                source: "plan".into(),
                high_risk: true,
                error: None,
            }),
            json!({
                "repo": repo, "number": number, "worker": worker, "paths": paths,
                "source": "plan", "high_risk": true, "error": error,
            }),
        ),
        (
            PoolEvent::Drift(Drift {
                repo: repo.into(),
                number,
                worker,
                outside: vec!["src/b.rs".into()],
                admitted: paths.clone(),
            }),
            json!({
                "repo": repo, "number": number, "worker": worker, "outside": ["src/b.rs"],
                "admitted": paths,
            }),
        ),
        (
            PoolEvent::HighRisk(HighRisk {
                repo: repo.into(),
                base: "abc123".into(),
                paths: vec![".paja/".into()],
            }),
            json!({ "repo": repo, "base": "abc123", "paths": Some(vec![".paja/"]) }),
        ),
        // The plan was written with `serde_json::to_value` of itself, as now.
        (
            PoolEvent::Planned(good.clone()),
            json!({
                "repo": repo, "number": number, "paths": paths, "source": "plan",
                "high_risk": true, "basis": "0123456789abcdef",
            }),
        ),
        (
            PoolEvent::Planned(lost.clone()),
            json!({
                "repo": repo, "number": number, "paths": paths, "source": "failed",
                "high_risk": true, "error": "no network",
            }),
        ),
    ]
}

#[test]
fn each_typed_event_writes_the_bytes_written_before() {
    for (typed, before) in written_before() {
        let (kind, data) = typed.write().unwrap();
        assert_eq!(
            serde_json::to_string(&data).unwrap(),
            serde_json::to_string(&before).unwrap(),
            "{kind}"
        );
        // And reads back as itself.
        assert_eq!(PoolEvent::read(&event(kind, data)), Some(typed), "{kind}");
    }
}

#[test]
fn old_payloads_read_with_what_they_lack_left_out() {
    // A plan without `basis` (older releases), an admission without `error`, a failed run's
    // `done` without `error`, a start without `pid`; unknown fields are ignored.
    let read = |kind: &str, data: Value| PoolEvent::read(&event(kind, data));
    let Some(PoolEvent::Planned(old)) = read(
        EV_POOL_PLANNED,
        json!({"repo": "acme/app", "number": 7, "paths": [], "source": "spec",
               "high_risk": false, "later": 1}),
    ) else {
        panic!("an old plan reads");
    };
    assert_eq!((old.basis, old.error), (None, None));
    let Some(PoolEvent::Admitted(admitted)) = read(
        EV_POOL_ADMITTED,
        json!({"repo": "acme/app", "number": 7, "worker": 1, "paths": ["a"], "source": "plan",
               "high_risk": false}),
    ) else {
        panic!("an old admission reads");
    };
    assert_eq!(admitted.error, None);
    assert_eq!(admitted.plan().paths, ["a"]);
    let Some(PoolEvent::Worker(done)) = read(
        EV_POOL_WORKER,
        json!({"repo": "acme/app", "worker": 1, "number": 7, "stage": "done", "step": null,
               "outcome": "error"}),
    ) else {
        panic!("an old done reads");
    };
    assert_eq!((done.outcome.as_deref(), done.error), (Some("error"), None));
    assert!(matches!(
        read(EV_POOL_STARTED, json!({"repo": "acme/app", "workers": 2})),
        Some(PoolEvent::Started(Started { pid: None, .. }))
    ));
}

#[test]
fn other_kinds_and_unreadable_payloads_are_no_pool_event() {
    let read = |kind: &str, data: Value| PoolEvent::read(&event(kind, data));
    assert_eq!(read("run.step", json!({"repo": "acme/app"})), None);
    // Read as `run.merging` in land.rs, not here.
    assert_eq!(read("pool.merging", json!({"repo": "acme/app"})), None);
    assert_eq!(read(EV_POOL_WORKERS, json!({"repo": "acme/app"})), None);
    assert_eq!(
        read(
            EV_POOL_WORKER,
            json!({"repo": "a", "worker": 1, "number": 2,
                                           "stage": "lunch", "step": null})
        ),
        None
    );
    assert_eq!(read(EV_POOL_STOPPED, json!("stopped")), None);
    let events = [
        event(EV_POOL_STOPPED, json!("stopped")),
        event(EV_POOL_STOPPED, json!({"repo": "acme/app"})),
    ];
    assert_eq!(replay(&events).len(), 1);
}
