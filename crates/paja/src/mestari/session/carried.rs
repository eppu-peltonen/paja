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
use crate::run::{StepUsage, EV_ESCALATED, EV_LANDED, EV_STEP_DISCARDED, EV_STEP_STARTED};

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
/// last one started, unless its work was discarded or the item landed since. `escalated` says
/// the run after it ended by asking a person.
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
            EV_ESCALATED => {
                if let Some((_, escalated)) = &mut last {
                    *escalated = true;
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
    let Some((session_id, escalated)) = earlier_session(&events, &item.repo, item.number, branch)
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
    let prompt = match (escalated, item.answers.last()) {
        (true, Some(answer)) => format!(
            "A person answered Paja's question about this issue.\n{}\nContinue with that.",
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
