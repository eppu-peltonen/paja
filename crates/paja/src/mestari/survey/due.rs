//! When Huolto checks each axis on its own: an idle `paja run --every` pass or pool runs the
//! first due axis, and `paja huolto` without an axis runs every due one. An axis is due a week
//! after its own last run, when at least ten landings since touched its paths or the item of a
//! proposal citing its problems landed since, `.paja/queue` doesn't say `survey = off` and no
//! usage window holds builds back. Never sooner: a landed fix waits for the weekly run to be
//! checked, so the person hears from Huolto at most once a week per axis. Built like the daily
//! triage. A `survey.ran` or `survey.failed` event, from before Huolto had axes, is a run of the
//! `design` axis.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::Deserialize;
use serde_json::json;

use super::{already_running, survey_holding, AxisRun, Huolto, Ran, Survey};
use super::{EV_HUOLTO_RAN, EV_SURVEYED};
use crate::events::Event;
use crate::home::Home;
use crate::jono::{self, QueueRules};
use crate::mestari::huolto::axes::{self, Axis, DESIGN};
use crate::mestari::huolto::record as problems;
use crate::mestari::{is_fatal, record, usage_pause};
use crate::run::RunEvent;

/// A survey an idle pass started failed, before Huolto had axes: `{repo, error}`. No longer
/// written; read as a failed run of the `design` axis.
const EV_SURVEY_FAILED: &str = "survey.failed";
/// A due axis's run failed: `{repo, axis, error}`. It counts as the week's attempt, so an axis
/// that keeps failing doesn't spend a long agent session every few minutes.
const EV_HUOLTO_FAILED: &str = "huolto.failed";
/// An axis runs on its own at most once in this long.
const INTERVAL_MS: u64 = 7 * 24 * 60 * 60 * 1000;
/// The fewest landings touching an axis's paths since its last run worth a new one: code that
/// hasn't changed has nothing new to say.
const MIN_LANDINGS: usize = 10;

/// The repository and axis a run event is of.
#[derive(Deserialize)]
struct Of {
    repo: String,
    #[serde(default)]
    axis: Option<String>,
}

/// The repository and axis `event` is a run or failed run of, if it is one.
fn run_of(event: &Event) -> Option<(String, String)> {
    let of = Of::deserialize(&event.data).ok()?;
    match event.kind.as_str() {
        EV_SURVEYED | EV_SURVEY_FAILED => Some((of.repo, DESIGN.to_string())),
        EV_HUOLTO_RAN | EV_HUOLTO_FAILED => Some((of.repo, of.axis?)),
        _ => None,
    }
}

/// Whether `axis` of `repo` is due at `now_ms`, by `rules` and the log's `events`.
fn is_due(rules: &QueueRules, events: &[Event], repo: &str, axis: &Axis, now_ms: u64) -> bool {
    if !rules.survey || usage_pause(events, now_ms).is_some() {
        return false;
    }
    let last = events
        .iter()
        .rfind(|e| run_of(e).is_some_and(|(r, a)| r == repo && a == axis.slug));
    if last.is_some_and(|e| now_ms.saturating_sub(e.ts_ms) < INTERVAL_MS) {
        return false;
    }
    let since = last.map_or(0, |e| e.seq);
    problems::replay(events, repo).fix_landed_after(&axis.slug, since)
        || landings_touching(events, repo, since, axis) >= MIN_LANDINGS
}

/// How many landings of `repo` after the event numbered `since` changed a file `axis` covers,
/// by the files the item's last `run.changed` named; a landing whose files the log doesn't have
/// counts.
fn landings_touching(events: &[Event], repo: &str, since: u64, axis: &Axis) -> usize {
    let mut changed: HashMap<u64, Vec<String>> = HashMap::new();
    let mut landed = 0;
    for event in events {
        match RunEvent::read(event) {
            Some(RunEvent::Changed(c)) if c.repo.as_deref() == Some(repo) => {
                changed.insert(c.number, c.paths);
            }
            Some(RunEvent::Landed(l)) if event.seq > since && l.repo.as_deref() == Some(repo) => {
                let paths = changed.get(&l.number);
                if paths.is_none_or(|paths| paths.iter().any(|p| axis.covers(p))) {
                    landed += 1;
                }
            }
            _ => {}
        }
    }
    landed
}

/// A repository's due check: its checkout, name, queue rules and axes, read once.
struct Due {
    repo: PathBuf,
    name: String,
    rules: QueueRules,
    axes: Vec<Axis>,
}

impl Due {
    fn read(home: &Home, repo: &Path) -> Result<Due> {
        let repo = std::path::absolute(repo)?;
        let name = jono::repo_name(home, &repo)?;
        let ok = crate::ahjo::untampered(home, &repo)?;
        Ok(Due {
            rules: QueueRules::of_default_branch(&ok)?,
            axes: axes::on_default_branch(&ok)?,
            repo,
            name,
        })
    }

    /// Whether `axis` is due now, by the log as it is.
    fn is_due(&self, home: &Home, axis: &Axis) -> Result<bool> {
        let events = home.events().read_all()?;
        let now = crate::events::now_ms();
        Ok(is_due(&self.rules, &events, &self.name, axis, now))
    }

    /// Run `axis`, holding the lock; a failure is recorded as its week's attempt.
    fn run(&self, home: &Home, axis: &Axis) -> Result<Survey> {
        let ran = survey_holding(home, &self.repo, self.name.clone(), &axis.slug);
        if let Err(err) = &ran {
            if !is_fatal(err) {
                let error = crate::gh::clip(&format!("{err:#}"));
                let _ = record(
                    home,
                    EV_HUOLTO_FAILED,
                    json!({ "repo": self.name, "axis": axis.slug, "error": error }),
                );
            }
        }
        ran
    }
}

/// The first due axis's run for an idle `paja run --every` pass or pool: none when no axis is
/// due ([`is_due`]) or a run is already going. A failed run is recorded as the week's attempt
/// and returned.
pub fn survey_if_due(home: &Home, repo: &Path) -> Result<Option<Survey>> {
    let due = Due::read(home, repo)?;
    // A run already going (a `paja huolto` by hand, say) is this week's: skip it, unrecorded.
    let Some(_lock) = home.try_survey_lock(&due.name)? else {
        return Ok(None);
    };
    for axis in &due.axes {
        // Asked under the lock, so a run that finished just before was this week's.
        if due.is_due(home, axis)? {
            return due.run(home, axis).map(Some);
        }
    }
    Ok(None)
}

/// `paja huolto` without an axis: every due axis of the repository checked out at `repo`, one
/// after the other, in the file's order. An axis whose run fails is listed with its error and
/// the rest go on, unless the failure stops Paja (a tamper stop, an interrupt).
pub fn huolto_due(home: &Home, repo: &Path) -> Result<Huolto> {
    let due = Due::read(home, repo)?;
    let Some(_lock) = home.try_survey_lock(&due.name)? else {
        anyhow::bail!("{}", already_running(&due.name));
    };
    let mut runs = Vec::new();
    for axis in &due.axes {
        if !due.is_due(home, axis)? {
            continue;
        }
        let ran = match due.run(home, axis) {
            Ok(survey) => Ran::Surveyed { survey },
            Err(err) if is_fatal(&err) => return Err(err),
            Err(err) => Ran::Failed {
                error: format!("{err:#}"),
            },
        };
        runs.push(AxisRun {
            axis: axis.slug.clone(),
            ran,
        });
    }
    Ok(Huolto {
        repo: due.name,
        runs,
    })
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

    /// A run of `acme/app` (`data` added) `ago` before [`NOW`], then `landed` landings of it.
    fn log(kind: &str, data: Value, ago: u64, landed: u64) -> Vec<Event> {
        let mut run = json!({"repo": "acme/app"});
        run.as_object_mut()
            .unwrap()
            .extend(data.as_object().unwrap().clone());
        let mut events = vec![event(1, NOW - ago, kind, run)];
        for i in 0..landed {
            let data = json!({"repo": "acme/app", "number": 10 + i});
            events.push(event(2 + i, NOW - 1, crate::run::EV_LANDED, data));
        }
        events
    }

    fn desk() -> Axis {
        axes::parse(
            Some("axis desk\npaths desk/ui/**\nrules docs/design/desk.md\nmeasure findings\n"),
            "main",
        )
        .unwrap()
        .remove(0)
    }

    fn due_for(events: &[Event], axis: &Axis) -> bool {
        is_due(&QueueRules::default(), events, "acme/app", axis, NOW)
    }

    fn due(events: &[Event]) -> bool {
        due_for(events, &Axis::design())
    }

    #[test]
    fn an_axis_is_due_a_week_and_ten_landings_after_its_own_last_run() {
        let design = json!({"axis": "design"});
        assert!(!due(&log(
            EV_HUOLTO_RAN,
            design.clone(),
            INTERVAL_MS - 1,
            30
        )));
        assert!(!due(&log(EV_HUOLTO_RAN, design.clone(), INTERVAL_MS, 9)));
        assert!(due(&log(EV_HUOLTO_RAN, design.clone(), INTERVAL_MS, 10)));
        assert!(
            !due(&log(EV_HUOLTO_FAILED, design.clone(), 1000, 10)),
            "a failure is the week's"
        );
        assert!(due(&log(EV_HUOLTO_FAILED, design.clone(), INTERVAL_MS, 10)));
        // Another axis's run doesn't count as this one's.
        let recent_desk = log(EV_HUOLTO_RAN, json!({"axis": "desk"}), 1000, 10);
        assert!(
            due(&recent_desk),
            "design never ran: ten landings are enough"
        );
        assert!(!due_for(&recent_desk, &desk()), "desk ran an hour ago");
        // Only this repository's runs and landings count.
        let mut other = log(EV_HUOLTO_RAN, design.clone(), INTERVAL_MS, 10);
        other.push(event(
            20,
            NOW - 1,
            EV_HUOLTO_RAN,
            json!({"repo": "acme/lib", "axis": "design"}),
        ));
        assert!(due(&other));
        let elsewhere = log(EV_HUOLTO_RAN, design, INTERVAL_MS, 10);
        assert!(!is_due(
            &QueueRules::default(),
            &elsewhere,
            "acme/lib",
            &Axis::design(),
            NOW
        ));
    }

    #[test]
    fn a_landed_proposal_waits_for_the_week_but_not_for_ten_landings() {
        let found = json!({"repo": "acme/app", "axis": "design", "id": "design-1",
                           "class": "c", "locus": "a.rs:1", "summary": "s", "rule": "6"});
        let ran = json!({"repo": "acme/app", "axis": "design", "new": 1,
                         "proposals": [{"number": 40, "problems": ["design-1"]}]});
        let mut events = vec![
            event(1, NOW - 2000, "huolto.found", found),
            event(2, NOW - 2000, EV_HUOLTO_RAN, ran),
        ];
        assert!(!due(&events), "ran a moment ago");
        let landed = json!({"repo": "acme/app", "number": 40});
        events.push(event(3, NOW - 1000, crate::run::EV_LANDED, landed));
        assert!(
            !due(&events),
            "its fix landed, but the axis ran a moment ago"
        );
        let week_old: Vec<Event> = events
            .iter()
            .map(|e| Event {
                ts_ms: e.ts_ms.saturating_sub(INTERVAL_MS),
                ..e.clone()
            })
            .collect();
        assert!(due(&week_old), "a week on, one landed fix is enough");
        assert!(!due_for(&week_old, &desk()), "another axis's fix");
        let mut checked = week_old;
        let again = json!({"repo": "acme/app", "axis": "design", "new": 0});
        checked.push(event(4, NOW - INTERVAL_MS - 10, EV_HUOLTO_RAN, again));
        assert!(!due(&checked), "the run after the landing checked it");
    }

    #[test]
    fn old_survey_events_count_as_runs_of_the_design_axis() {
        assert!(!due(&log(EV_SURVEYED, json!({}), 1000, 10)));
        assert!(!due(&log(EV_SURVEY_FAILED, json!({}), 1000, 10)));
        assert!(due(&log(EV_SURVEYED, json!({}), INTERVAL_MS, 10)));
        // They aren't another axis's.
        assert!(due_for(&log(EV_SURVEYED, json!({}), 1000, 10), &desk()));
    }

    #[test]
    fn only_landings_that_touched_an_axiss_paths_count_for_it() {
        let mut events = log(EV_HUOLTO_RAN, json!({"axis": "desk"}), INTERVAL_MS, 0);
        for i in 0..10 {
            let number = 10 + i;
            let paths = if i < 9 {
                json!(["crates/paja/src/main.rs"])
            } else {
                json!(["desk/ui/desk.css"])
            };
            events.push(event(
                2 + 2 * i,
                NOW - 2,
                crate::run::EV_CHANGED,
                json!({"repo": "acme/app", "number": number, "round": 1, "paths": paths}),
            ));
            events.push(event(
                3 + 2 * i,
                NOW - 1,
                crate::run::EV_LANDED,
                json!({"repo": "acme/app", "number": number}),
            ));
        }
        assert_eq!(landings_touching(&events, "acme/app", 1, &desk()), 1);
        assert!(!due_for(&events, &desk()), "one landing touched desk/ui");
        assert!(due(&events), "every landing is in the design axis's paths");
        // A landing whose files the log doesn't have counts for every axis.
        let unknown = log(EV_HUOLTO_RAN, json!({"axis": "desk"}), INTERVAL_MS, 10);
        assert!(due_for(&unknown, &desk()));
    }

    #[test]
    fn survey_off_or_a_usage_hold_keeps_every_axis_from_starting() {
        let events = log(EV_HUOLTO_RAN, json!({"axis": "design"}), INTERVAL_MS, 10);
        let off = QueueRules {
            survey: false,
            ..QueueRules::default()
        };
        assert!(!is_due(&off, &events, "acme/app", &Axis::design(), NOW));
        assert!(!is_due(&off, &events, "acme/app", &desk(), NOW));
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
