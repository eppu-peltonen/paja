//! The board's feed: the newest status changes of a repository's items, and the problems their
//! agents reported with their environment.

use std::collections::BTreeMap;

use serde::Serialize;

use super::FEED_SHOWN;
use crate::events::Event;
use crate::jono;
use crate::run::EV_PROBLEM;

/// One status change of an item, or a problem one of its agents reported.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FeedLine {
    pub ts_ms: u64,
    pub number: u64,
    /// The status before; None when the item was imported, and for a problem.
    pub from: Option<String>,
    /// The status after, or `problem` for a problem an agent reported (`run.problem`).
    pub to: String,
    /// What the agent reported, for a `problem` line.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// The repository's latest status changes and reported problems, newest first.
pub(super) fn feed(events: &[Event], repo: &str, legacy: &str) -> Vec<FeedLine> {
    let mut now: BTreeMap<u64, String> = BTreeMap::new();
    let mut lines = Vec::new();
    for event in events {
        if !matches!(
            event.kind.as_str(),
            jono::EV_IMPORTED | jono::EV_STATUS | EV_PROBLEM
        ) || jono::event_repo(event, legacy) != repo
        {
            continue;
        }
        let Some(number) = event.data["number"].as_u64() else {
            continue;
        };
        if event.kind == EV_PROBLEM {
            let Some(text) = event.data["text"].as_str() else {
                continue;
            };
            lines.push(FeedLine {
                ts_ms: event.ts_ms,
                number,
                from: None,
                to: "problem".to_string(),
                problem: Some(text.to_string()),
            });
            continue;
        }
        let to = if event.kind == jono::EV_IMPORTED {
            if now.contains_key(&number) {
                continue;
            }
            "queued".to_string()
        } else {
            match event.data["status"].as_str() {
                Some(status) => status.to_string(),
                None => continue,
            }
        };
        let from = now.insert(number, to.clone());
        lines.push(FeedLine {
            ts_ms: event.ts_ms,
            number,
            from,
            to,
            problem: None,
        });
    }
    lines.reverse();
    lines.truncate(FEED_SHOWN);
    lines
}
