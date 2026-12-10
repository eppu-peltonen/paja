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
    /// The item; None for a problem an agent outside an item's run reported.
    pub number: Option<u64>,
    /// For a problem, the role of the agent that reported it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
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
        let number = event.data["number"].as_u64();
        if event.kind == EV_PROBLEM {
            let Some(text) = event.data["text"].as_str() else {
                continue;
            };
            lines.push(FeedLine {
                ts_ms: event.ts_ms,
                number,
                role: event.data["role"].as_str().map(str::to_string),
                from: None,
                to: "problem".to_string(),
                problem: Some(text.to_string()),
            });
            continue;
        }
        let Some(number) = number else {
            continue;
        };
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
            number: Some(number),
            role: None,
            from,
            to,
            problem: None,
        });
    }
    lines.reverse();
    lines.truncate(FEED_SHOWN);
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_problem_with_no_item_is_a_line_of_the_feed() {
        let event = |seq: u64, kind: &str, data: serde_json::Value| Event {
            v: 1,
            seq,
            ts_ms: seq,
            kind: kind.to_string(),
            data,
        };
        let events = [
            event(
                1,
                jono::EV_IMPORTED,
                json!({"repo": "acme/app", "number": 5}),
            ),
            event(
                2,
                EV_PROBLEM,
                json!({"repo": "acme/app", "role": "triage", "text": "gh is out"}),
            ),
            event(
                3,
                EV_PROBLEM,
                json!({"repo": "acme/other", "role": "triage", "text": "x"}),
            ),
            event(
                4,
                jono::EV_STATUS,
                json!({"repo": "acme/app", "status": "active"}),
            ),
        ];
        let lines = feed(&events, "acme/app", "");
        assert_eq!(lines.len(), 2, "{lines:?}");
        assert_eq!(lines[0].number, None);
        assert_eq!(lines[0].to, "problem");
        assert_eq!(lines[0].role.as_deref(), Some("triage"));
        assert_eq!(lines[0].problem.as_deref(), Some("gh is out"));
        assert_eq!(lines[1].number, Some(5));
    }
}
