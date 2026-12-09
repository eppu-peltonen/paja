//! The board's feed: the newest status changes of a repository's items.

use std::collections::BTreeMap;

use serde::Serialize;

use super::FEED_SHOWN;
use crate::events::Event;
use crate::jono;

/// One status change of an item.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FeedLine {
    pub ts_ms: u64,
    pub number: u64,
    /// The status before; None when the item was imported.
    pub from: Option<String>,
    pub to: String,
}

/// The repository's latest status changes, newest first.
pub(super) fn feed(events: &[Event], repo: &str, legacy: &str) -> Vec<FeedLine> {
    let mut now: BTreeMap<u64, String> = BTreeMap::new();
    let mut lines = Vec::new();
    for event in events {
        if !matches!(event.kind.as_str(), jono::EV_IMPORTED | jono::EV_STATUS)
            || jono::event_repo(event, legacy) != repo
        {
            continue;
        }
        let Some(number) = event.data["number"].as_u64() else {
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
            number,
            from,
            to,
        });
    }
    lines.reverse();
    lines.truncate(FEED_SHOWN);
    lines
}
