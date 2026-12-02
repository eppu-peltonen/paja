//! The weekly survey an idle `paja run --every` or pool starts on its own: due once a week, when
//! at least ten changes have landed since the last one, `.paja/queue` doesn't say `survey =
//! off` and no usage window holds builds back. Built like the daily triage.

use std::path::Path;

use anyhow::Result;
use serde::Deserialize;
use serde_json::json;

use super::{survey_holding, Survey, EV_SURVEYED};
use crate::events::Event;
use crate::home::Home;
use crate::jono::{self, QueueRules};
use crate::mestari::{is_fatal, record, usage_pause};
use crate::run::RunEvent;

/// A survey an idle pass started failed: `{repo, error}`. It counts as the week's attempt, so a
/// survey that keeps failing doesn't spend a long agent session every few minutes.
const EV_SURVEY_FAILED: &str = "survey.failed";
/// An idle pass surveys at most once in this long.
const INTERVAL_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// The fewest landings since the last survey worth a new one: a codebase that hasn't changed
/// has nothing new to say.
const MIN_LANDINGS: usize = 10;

/// The repository a `survey.ran` or `survey.failed` event is of.
#[derive(Deserialize)]
struct Of {
    repo: String,
}

/// Whether an idle pass surveys `repo` at `now_ms`, by `rules` and the log's `events`.
fn is_due(rules: &QueueRules, events: &[Event], repo: &str, now_ms: u64) -> bool {
    if !rules.survey || usage_pause(events, now_ms).is_some() {
        return false;
    }
    let last = events.iter().rfind(|e| {
        matches!(e.kind.as_str(), EV_SURVEYED | EV_SURVEY_FAILED)
            && Of::deserialize(&e.data).is_ok_and(|of| of.repo == repo)
    });
    if last.is_some_and(|e| now_ms.saturating_sub(e.ts_ms) < INTERVAL_MS) {
        return false;
    }
    let since = last.map_or(0, |e| e.seq);
    let landed = events
        .iter()
        .filter(|e| e.seq > since)
        .filter(|e| {
            matches!(RunEvent::read(e), Some(RunEvent::Landed(landed))
                if landed.repo.as_deref() == Some(repo))
        })
        .count();
    landed >= MIN_LANDINGS
}

/// A survey for an idle `paja run --every` pass or pool: none when it isn't due ([`is_due`]) or
/// one is already running. A failed survey is recorded as the week's attempt and returned.
pub fn survey_if_due(home: &Home, repo: &Path) -> Result<Option<Survey>> {
    let repo = std::path::absolute(repo)?;
    let name = jono::repo_name(home, &repo)?;
    let rules = QueueRules::of_default_branch(&crate::ahjo::untampered(home, &repo)?)?;
    let due = || -> Result<bool> {
        let events = home.events().read_all()?;
        Ok(is_due(&rules, &events, &name, crate::events::now_ms()))
    };
    if !due()? {
        return Ok(None);
    }
    // A survey already running (a `paja survey` by hand, say) is this week's: skip it, unrecorded.
    let Some(_lock) = home.try_survey_lock(&name)? else {
        return Ok(None);
    };
    // Asked again under the lock: a survey that finished in between was this week's.
    if !due()? {
        return Ok(None);
    }
    // The lock is held until a failure is recorded too, so no other pass sees the week as due.
    match survey_holding(home, &repo, name.clone()) {
        Ok(survey) => Ok(Some(survey)),
        Err(err) => {
            if !is_fatal(&err) {
                let error = crate::gh::clip(&format!("{err:#}"));
                let _ = record(
                    home,
                    EV_SURVEY_FAILED,
                    json!({ "repo": name, "error": error }),
                );
            }
            Err(err)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const NOW: u64 = 100 * INTERVAL_MS;

    fn event(seq: u64, ts_ms: u64, kind: &str, data: Value) -> Event {
        Event {
            v: 1,
            seq,
            ts_ms,
            kind: kind.into(),
            data,
        }
    }

    /// A survey of `acme/app` `ago` before [`NOW`], then `landed` landings of it.
    fn log(kind: &str, ago: u64, landed: u64) -> Vec<Event> {
        let mut events = vec![event(1, NOW - ago, kind, json!({"repo": "acme/app"}))];
        for i in 0..landed {
            let data = json!({"repo": "acme/app", "number": 10 + i});
            events.push(event(2 + i, NOW - 1, crate::run::EV_LANDED, data));
        }
        events
    }

    fn due(events: &[Event]) -> bool {
        is_due(&QueueRules::default(), events, "acme/app", NOW)
    }

    #[test]
    fn a_survey_is_due_a_week_and_ten_landings_after_the_last() {
        assert!(!due(&log(EV_SURVEYED, INTERVAL_MS - 1, 30)), "under a week");
        assert!(!due(&log(EV_SURVEYED, INTERVAL_MS, 9)), "nine landings");
        assert!(due(&log(EV_SURVEYED, INTERVAL_MS, 10)), "ten landings");
        assert!(
            !due(&log(EV_SURVEY_FAILED, 1000, 10)),
            "a failure is the week's"
        );
        assert!(due(&log(EV_SURVEY_FAILED, INTERVAL_MS, 10)));
        // Only this repository's surveys and landings count.
        let mut other = log(EV_SURVEYED, INTERVAL_MS, 10);
        other.push(event(20, NOW - 1, EV_SURVEYED, json!({"repo": "acme/lib"})));
        assert!(due(&other));
        let elsewhere = log(EV_SURVEYED, INTERVAL_MS, 10);
        assert!(!is_due(&QueueRules::default(), &elsewhere, "acme/lib", NOW));
        // Never surveyed: ten landings are enough.
        assert!(due(&log(EV_SURVEYED, INTERVAL_MS, 10)[1..]));
        assert!(!due(&log(EV_SURVEYED, INTERVAL_MS, 9)[1..]));
    }

    #[test]
    fn survey_off_or_a_usage_hold_keeps_it_from_starting() {
        let events = log(EV_SURVEYED, INTERVAL_MS, 10);
        let off = QueueRules {
            survey: false,
            ..QueueRules::default()
        };
        assert!(!is_due(&off, &events, "acme/app", NOW));
        let mut held = events.clone();
        held.push(event(
            30,
            NOW - 1,
            crate::mestari::EV_USAGE_CHECKED,
            json!({"held": true, "resets_at": NOW + 60_000, "why": "the weekly window is 97% used"}),
        ));
        assert!(!due(&held), "a usage hold is in force");
        assert!(due(&events));
    }
}
