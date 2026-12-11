//! The builder session an earlier run of an item left, which the next run resumes, and the ids
//! Mestari gives the sessions it names itself.
//!
//! Used by: `mod`, `decide`, `resume`. It reads the event log and the sandbox, so it sits beside
//! the `Agent` interface rather than in it.

use anyhow::Result;

use crate::home::Home;
use crate::jono::{self, WorkItem};
use crate::mestari::builder::show_answer;
use crate::mestari::progress::progress;
use crate::mestari::usage::recorded_totals;
use crate::run::{StepUsage, EV_LANDED, EV_STEP_DISCARDED, EV_STEP_STARTED};

/// A builder session of an earlier run of the item, which the next run may resume.
pub(in crate::mestari) struct Carried {
    pub(in crate::mestari) session_id: String,
    /// The short prompt the resumed session gets instead of the whole issue.
    pub(in crate::mestari) prompt: String,
    /// What the recorded steps of that session add up to, to take off its running totals.
    pub(in crate::mestari) totals: Option<StepUsage>,
}

/// Whether `id` is safe to hand to `claude --resume` (and to a sandbox shell): a UUID-like word.
fn is_session_id(id: &str) -> bool {
    !id.is_empty()
        && !id.starts_with('-')
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

/// A new version 4 UUID, for a session Mestari names itself.
pub(in crate::mestari) fn new_session_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    static COUNT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let mut bytes = [0u8; 16];
    for chunk in bytes.chunks_mut(8) {
        // `RandomState` is seeded by the operating system; time, process and a counter keep two
        // ids apart even if it were not.
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u64(crate::events::now_ms());
        hasher.write_u32(std::process::id());
        hasher.write_u64(COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
        chunk.copy_from_slice(&hasher.finish().to_le_bytes());
    }
    bytes[6] = bytes[6] & 0x0f | 0x40;
    bytes[8] = bytes[8] & 0x3f | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..]
    )
}

/// The builder session an earlier run left for the item on `branch`, from the event log: the
/// last one started, unless its work was discarded or the item landed since. `answered` says an
/// answer (the person's or the arbiter's) was recorded after that session started, which the
/// session hasn't seen, however the run before ended: by escalating, by the arbiter answering
/// it, or stopped and answered by hand.
fn earlier_session(
    events: &[crate::events::Event],
    repo: &str,
    number: u64,
    branch: &str,
) -> Option<(String, bool)> {
    let mut last: Option<(String, bool)> = None;
    for event in jono::item_events(events, repo, number) {
        match event.kind.as_str() {
            EV_STEP_STARTED => {
                let id = event.data["session_id"]
                    .as_str()
                    .filter(|id| is_session_id(id));
                last = match (id, event.data["branch"].as_str()) {
                    (Some(id), Some(b)) if b == branch => Some((id.to_string(), false)),
                    _ => None,
                };
            }
            EV_STEP_DISCARDED => {
                if last
                    .as_ref()
                    .is_some_and(|(id, _)| event.data["session_id"].as_str() == Some(id))
                {
                    last = None;
                }
            }
            jono::EV_ANSWERED => {
                if let Some((_, answered)) = &mut last {
                    *answered = true;
                }
            }
            EV_LANDED => last = None,
            _ => {}
        }
    }
    last
}

/// The earlier builder session to resume in this run, with the short prompt it gets. Nothing
/// when the log holds none, or when the sandbox lost its transcript.
pub(in crate::mestari) fn carried_session(
    home: &Home,
    item: &WorkItem,
    branch: &str,
) -> Result<Option<Carried>> {
    let events = home.events().read_all()?;
    let Some((session_id, answered)) = earlier_session(&events, &item.repo, item.number, branch)
    else {
        return Ok(None);
    };
    if !crate::sandbox::current().has_transcript(&session_id) {
        progress(&format!(
            "the builder's earlier session {session_id} has no transcript in the sandbox; \
             starting a fresh one"
        ));
        return Ok(None);
    }
    let prompt = match (answered, item.answers.last()) {
        (true, Some(answer)) => format!(
            "This issue was answered after your earlier session stopped. Check `git status` and \
             `git log` first.\n{}\nWhere this answer differs from what you were doing or planned, \
             it wins: finish the issue as it says, and commit. Continue with that.",
            show_answer(answer)
        ),
        _ => "Your earlier session was interrupted. Check `git status` and `git log`, finish the \
              issue, and commit."
            .to_string(),
    };
    progress("resuming the builder's own session from the earlier run");
    Ok(Some(Carried {
        totals: recorded_totals(&events, &item.repo, item.number, &session_id),
        session_id,
        prompt,
    }))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::earlier_session;
    use crate::events::Event;

    const SESSION: &str = "13cc1ab0-9b88-42dd-969e-e12fcacea65b";

    fn event(seq: u64, kind: &str, mut data: serde_json::Value) -> Event {
        data["repo"] = json!("acme/app");
        data["number"] = json!(15);
        Event {
            v: 1,
            seq,
            ts_ms: seq,
            kind: kind.into(),
            data,
        }
    }

    fn started(seq: u64) -> Event {
        event(
            seq,
            crate::run::EV_STEP_STARTED,
            json!({"session_id": SESSION, "branch": "paja/work-15", "role": "build"}),
        )
    }

    fn answered(seq: u64) -> Event {
        event(seq, crate::jono::EV_ANSWERED, json!({"answer": "Do less."}))
    }

    #[test]
    fn a_session_stopped_and_then_answered_by_hand_is_resumed_with_the_answer() {
        // No `run.escalated`: the person stopped the run, set it queued and answered it.
        let events = [answered(1), started(2), answered(3)];
        let found = earlier_session(&events, "acme/app", 15, "paja/work-15");
        assert_eq!(found, Some((SESSION.to_string(), true)));
    }

    #[test]
    fn an_answer_from_before_the_session_started_is_not_news_to_it() {
        let events = [answered(1), started(2)];
        let found = earlier_session(&events, "acme/app", 15, "paja/work-15");
        assert_eq!(found, Some((SESSION.to_string(), false)));
    }

    #[test]
    fn a_session_on_another_branch_is_not_resumed() {
        let events = [started(1), answered(2)];
        assert_eq!(
            earlier_session(&events, "acme/app", 15, "paja/work-16"),
            None
        );
    }
}
