//! The fold, one kind at a time: a queue, a fact, the queue after.

use super::super::events::{
    Answered, Checkout, ClaimSeen, Closed, Discussed, Drafted, Fact, Listed, Placed, Reopened,
    Reply, Spent, StatusChange, Steps, Synced, Talked, Waiting, WorkEvent,
};
use super::Queue;
use crate::jono::{Answer, Claim, Issue, Priority, Status};
use crate::run::StepUsage;

const R: &str = "a/b";

fn at(fact: Fact) -> Placed {
    Placed {
        seq: 9,
        ts_ms: 9,
        repo: R.to_string(),
        fact,
    }
}

fn work(event: WorkEvent) -> Placed {
    at(Fact::Work(event))
}

fn listed(number: u64, title: &str) -> Listed {
    Listed {
        repo: None,
        issue: Issue {
            number,
            title: title.into(),
            body: "Depends on #2".into(),
            url: "u".into(),
            priority: Priority::Work,
        },
    }
}

/// A queue holding item 1, queued.
fn one() -> Queue {
    Queue::default().after(&work(WorkEvent::Imported(listed(1, "T"))))
}

fn key() -> (String, u64) {
    (R.to_string(), 1)
}

fn spend(cost: f64) -> StepUsage {
    StepUsage {
        cost_usd: Some(cost),
        ..StepUsage::default()
    }
}

#[test]
fn imported_queues_an_open_item() {
    let item = &one().items[&key()];
    assert_eq!(
        (item.open, item.status, item.title.as_str()),
        (true, Status::Queued, "T")
    );
}

#[test]
fn changed_updates_the_issue() {
    let queue = one().after(&work(WorkEvent::Changed(listed(1, "New"))));
    assert_eq!(queue.items[&key()].title, "New");
}

#[test]
fn closed_closes_and_marks_a_follow_up_hidden() {
    let closed = Closed {
        repo: None,
        number: 1,
        follow_ups_off: true,
    };
    let queue = one().after(&work(WorkEvent::Closed(closed)));
    assert!(!queue.items[&key()].open);
    assert!(queue.hidden.contains(&key()));
}

#[test]
fn reopened_queues_a_landed_item_unless_it_was_only_hidden() {
    let landed = StatusChange::new(R, 1, Status::Landed, None);
    let hide = Closed {
        repo: None,
        number: 1,
        follow_ups_off: true,
    };
    let hidden = one()
        .after(&work(WorkEvent::Status(landed)))
        .after(&work(WorkEvent::Closed(hide)));
    let back = |on_github| {
        let reopened = Reopened {
            repo: None,
            number: 1,
            reopened_on_github: on_github,
        };
        hidden
            .clone()
            .after(&work(WorkEvent::Reopened(reopened)))
            .items[&key()]
            .status
    };
    assert_eq!(back(false), Status::Landed);
    assert_eq!(back(true), Status::Queued);
}

#[test]
fn status_sets_the_status_and_ends_a_talk() {
    let change = StatusChange::new(R, 1, Status::Escalated, Some("Q?"));
    let item = &one().after(&work(WorkEvent::Status(change))).items[&key()];
    assert_eq!(
        (item.status, item.note.as_deref()),
        (Status::Escalated, Some("Q?"))
    );
}

#[test]
fn answered_keeps_the_answer() {
    let answer = Answer {
        question: None,
        answer: "A".into(),
        by: None,
    };
    let answered = Answered {
        repo: None,
        number: 1,
        answer: answer.clone(),
    };
    let queue = one().after(&work(WorkEvent::Answered(answered)));
    assert_eq!(queue.items[&key()].answers, [answer]);
}

#[test]
fn waiting_sets_the_dependencies_and_marks_them_judged() {
    let waiting = Waiting {
        repo: None,
        number: 1,
        on: vec![],
        person: vec![],
    };
    let queue = one().after(&work(WorkEvent::Waiting(waiting))).finish();
    assert!(queue.items[&key()].waiting_on.is_empty());
    // Never judged: it waits on every dependency its body names.
    assert_eq!(one().finish().items[&key()].waiting_on, [2]);
}

#[test]
fn claim_records_the_holder() {
    let seen = ClaimSeen {
        repo: None,
        number: 1,
        factory: Some("f".into()),
        stale_after: None,
    };
    let queue = one().after(&work(WorkEvent::Claim(seen)));
    let held = Claim {
        factory: "f".into(),
        stale_after: None,
    };
    assert_eq!(queue.items[&key()].claim, Some(held));
}

#[test]
fn discussed_joins_the_talk_and_counts_its_spend() {
    let reply = Reply {
        reply: "r".into(),
        answer: None,
    };
    let talked = Talked::replied("s", reply, None, spend(0.5));
    let talk = Discussed {
        repo: None,
        number: 1,
        talked,
    };
    let item = &one().after(&work(WorkEvent::Discussed(talk))).items[&key()];
    assert_eq!((item.talk.len(), item.talk[0].cost_usd), (1, Some(0.5)));
    assert_eq!(item.usage.as_ref().unwrap().steps, 1);
}

#[test]
fn spent_adds_up_and_names_what_it_cant_read() {
    let mut steps = Steps::one(spend(0.5));
    steps.0.push(super::Step::Unreadable { cost_usd: None });
    let queue = one().after(&at(Fact::Spent(Spent { number: 1, steps })));
    let usage = queue.items[&key()].usage.clone().unwrap();
    assert_eq!(
        (usage.steps, usage.unknown_steps, usage.unreadable_events),
        (2, 2, vec![9])
    );
}

#[test]
fn synced_checkout_and_drafted_change_nothing() {
    let drafted = Drafted {
        repo: None,
        said: String::new(),
        title: None,
        model: None,
        steps: Steps::default(),
        failed: true,
        from: None,
    };
    for event in [
        WorkEvent::Synced(Synced { repo: R.into() }),
        WorkEvent::Checkout(Checkout {
            repo: R.into(),
            path: "/x".into(),
        }),
        WorkEvent::Drafted(drafted),
    ] {
        assert_eq!(one().after(&work(event)), one());
    }
}
