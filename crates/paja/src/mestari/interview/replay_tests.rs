//! A log written before milestones, replayed: its flat `issues` plan and its `interview.filed`
//! events with no `milestone`.

use serde_json::json;

use super::plan::ItemRef;
use super::tree::{Tree, EV_FILED, EV_MADE, EV_PLANNED, EV_STARTED};
use crate::events::{Event, EVENT_VERSION};

fn event(seq: u64, kind: &str, data: serde_json::Value) -> Event {
    Event {
        v: EVENT_VERSION,
        seq,
        ts_ms: seq,
        kind: kind.to_string(),
        data,
    }
}

#[test]
fn an_older_log_replays_its_flat_plan_as_one_milestone_and_its_filings_as_milestone_one() {
    let plan = json!({
        "summary": "A reading list.", "users": "Readers", "stories": ["Add a book"],
        "out_of_scope": [], "decisions": [], "stacks": ["rust"],
        "issues": [
            {"title": "Skeleton", "body": "Set it up.", "depends_on": []},
            {"title": "Add a book", "body": "Add one.", "depends_on": [1]},
            {"title": "List books", "body": "List them.", "depends_on": [1, 2]}
        ]
    });
    let filed = |seq, issue, number: u64| {
        let url = format!("https://github.com/acme/books/issues/{number}");
        let data = json!({"interview": 1, "issue": issue, "number": number, "url": url});
        event(seq, EV_FILED, data)
    };
    let started = json!({"name": "books", "dir": "/work/books", "about": "books", "spec": null,
        "prefer": []});
    let log = [
        event(1, EV_STARTED, started),
        event(
            2,
            EV_PLANNED,
            json!({"interview": 1, "plan": plan, "step": null}),
        ),
        event(3, EV_MADE, json!({"interview": 1})),
        filed(4, 1, 11),
        filed(5, 2, 12),
        filed(6, 3, 13),
    ];
    let tree = Tree::named(&log, "books").unwrap();

    let plan = tree.plan.as_ref().unwrap();
    assert_eq!(plan.milestones.len(), 1);
    let items = &plan.milestones[0].items;
    let titles: Vec<&str> = items.iter().map(|i| i.title.as_str()).collect();
    assert_eq!(titles, ["Skeleton", "Add a book", "List books"]);
    let at = |item| ItemRef { milestone: 1, item };
    assert_eq!(items[2].depends_on, [at(1), at(2)]);

    let numbers: Vec<(ItemRef, u64)> = tree.filed.iter().map(|(k, f)| (*k, f.number)).collect();
    assert_eq!(numbers, [(at(1), 11), (at(2), 12), (at(3), 13)]);
    assert!(tree.plan_filed.is_empty());
}
