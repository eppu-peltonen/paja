//! Owns what becomes of a problem an agent reports with its environment: each is recorded as
//! `run.problem` for the step that reported it, Mestari adds one when the hook refused several
//! of a step's commands, and Posti tells the person once per run. A report changes no verdict.
//! Also which reported problems keep coming back, for `paja run --check`.
//!
//! Used by: `mod`, `ready`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::Scene;
use crate::events::Event;
use crate::home::Home;
use crate::jono::WorkItem;
use crate::posti::Notice;
use crate::run::{Problem, RunEvent, StepUsage, EV_PROBLEM, EV_STARTED};

/// How many commands the hook refuses in one step before Mestari reports it itself.
const REFUSALS: usize = 3;
/// The most characters of one report kept in the log.
const KEPT_CHARS: usize = 2_000;
/// How far back `paja run --check` looks for a problem reported again.
const WEEK_MS: u64 = 7 * 24 * 60 * 60 * 1000;

/// The step a report is of.
struct Reporter<'a> {
    home: &'a Home,
    /// The checkout, for Posti's push URL.
    repo: &'a Path,
    item: &'a WorkItem,
    round: u32,
    role: &'a str,
    reviewer: Option<u32>,
}

/// Record what the step of `role` (`reviewer`, for a review) in `round` reported: the problems
/// it `said`, and its hook refusals in `spent` ([`reported`]).
pub(super) fn report(
    scene: &Scene,
    (round, role, reviewer): (u32, &str, Option<u32>),
    said: &[String],
    spent: &StepUsage,
) {
    let at = Reporter {
        home: scene.home,
        repo: scene.repo,
        item: scene.item,
        round,
        role,
        reviewer,
    };
    record(&at, &reported(said, spent));
}

/// What the step reports: the problems it `said`, and one for the hook's refusals in `spent`
/// when there were [`REFUSALS`] or more.
fn reported(said: &[String], spent: &StepUsage) -> Vec<String> {
    let mut all: Vec<String> = said
        .iter()
        .map(|p| p.trim().chars().take(KEPT_CHARS).collect::<String>())
        .filter(|p| !p.is_empty())
        .collect();
    if spent.refused.len() >= REFUSALS {
        let programs: BTreeSet<&str> = spent.refused.iter().map(String::as_str).collect();
        let named: Vec<String> = programs.iter().map(|p| format!("`{p}`")).collect();
        all.push(format!(
            "Paja's deny-list hook refused {} commands in this session: {}",
            spent.refused.len(),
            named.join(", ")
        ));
    }
    all
}

/// Record each of `problems` as `run.problem`, and tell the person when it is the first of the
/// item's run. Never fails the run: a write that fails says so on stderr.
fn record(at: &Reporter, problems: &[String]) {
    if problems.is_empty() {
        return;
    }
    let first = at
        .home
        .events()
        .read_all()
        .map(|events| !reported_in_run(&events, &at.item.repo, at.item.number))
        .unwrap_or(true);
    for text in problems {
        if let Err(err) = event(at, text).record(at.home) {
            super::progress(&format!("recording a reported problem failed: {err:#}"));
        }
    }
    if first {
        let notice = Notice::problem(&at.item.repo, at.item.number, &at.item.title, at.round);
        crate::posti::send(at.home, at.repo, &notice);
    }
}

fn event(at: &Reporter, text: &str) -> RunEvent {
    RunEvent::Problem(Problem {
        repo: Some(at.item.repo.clone()),
        number: at.item.number,
        round: at.round,
        role: at.role.to_string(),
        reviewer: at.reviewer,
        text: text.to_string(),
    })
}

/// Whether item `number` of `repo` reported a problem since its latest `run.started`.
fn reported_in_run(events: &[Event], repo: &str, number: u64) -> bool {
    let mine = |e: &&Event| e.data["repo"] == repo && e.data["number"] == number;
    let start = events
        .iter()
        .rposition(|e| e.kind == EV_STARTED && mine(&e))
        .unwrap_or(0);
    events[start..]
        .iter()
        .any(|e| e.kind == EV_PROBLEM && mine(&e))
}

/// One problem's latest wording, and the runs that reported it: `(repo, number, run.started seq)`.
type Reports = (String, BTreeSet<(String, u64, u64)>);

/// The problems two or more runs reported within the week before `now_ms`, as the latest
/// report worded them, with how many runs did. The same problem is the same text after
/// trimming and lower-casing.
pub(super) fn repeated(events: &[Event], now_ms: u64) -> Vec<(String, usize)> {
    // The `run.started` each item's events since belong to, by its sequence number.
    let mut run_of: BTreeMap<(String, u64), u64> = BTreeMap::new();
    let mut runs: BTreeMap<String, Reports> = BTreeMap::new();
    for event in events {
        let key = |e: &Event| {
            let repo = e.data["repo"].as_str().unwrap_or_default().to_string();
            (repo, e.data["number"].as_u64().unwrap_or(0))
        };
        if event.kind == EV_STARTED {
            run_of.insert(key(event), event.seq);
            continue;
        }
        let Some(RunEvent::Problem(problem)) = RunEvent::read(event) else {
            continue;
        };
        if event.ts_ms + WEEK_MS < now_ms {
            continue;
        }
        let (repo, number) = key(event);
        let run = run_of.get(&(repo.clone(), number)).copied().unwrap_or(0);
        let same = problem.text.trim().to_lowercase();
        let entry = runs.entry(same).or_default();
        entry.0 = problem.text.trim().to_string();
        entry.1.insert((repo, number, run));
    }
    runs.into_values()
        .filter(|(_, by)| by.len() >= 2)
        .map(|(text, by)| (text, by.len()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn event(seq: u64, ts_ms: u64, kind: &str, number: u64, text: &str) -> Event {
        Event {
            v: 1,
            seq,
            ts_ms,
            kind: kind.to_string(),
            data: json!({"repo": "acme/app", "number": number, "round": 1, "role": "build",
                "text": text}),
        }
    }

    const DAY: u64 = 24 * 60 * 60 * 1000;

    #[test]
    fn a_problem_two_runs_reported_within_a_week_is_repeated() {
        let now = 30 * DAY;
        let one = vec![
            event(1, now - DAY, EV_STARTED, 5, ""),
            event(2, now - DAY, EV_PROBLEM, 5, "jq is missing"),
            event(3, now - DAY, EV_PROBLEM, 5, "jq is missing"),
        ];
        assert!(repeated(&one, now).is_empty());
        let mut two = one.clone();
        two.push(event(4, now - DAY, EV_STARTED, 6, ""));
        two.push(event(5, now - DAY, EV_PROBLEM, 6, "  JQ is missing "));
        assert_eq!(repeated(&two, now), [("JQ is missing".to_string(), 2)]);
        // A second run of the same item counts too.
        let mut again = one.clone();
        again.push(event(4, now - DAY, EV_STARTED, 5, ""));
        again.push(event(5, now - DAY, EV_PROBLEM, 5, "jq is missing"));
        assert_eq!(repeated(&again, now).len(), 1);
        // Eight days apart, only one of them is in the week.
        let apart = vec![
            event(1, now - 8 * DAY, EV_STARTED, 5, ""),
            event(2, now - 8 * DAY, EV_PROBLEM, 5, "jq is missing"),
            event(3, now, EV_STARTED, 6, ""),
            event(4, now, EV_PROBLEM, 6, "jq is missing"),
        ];
        assert!(repeated(&apart, now).is_empty());
    }

    #[test]
    fn three_refusals_in_a_step_are_reported_naming_the_programs() {
        let spent = |refused: &[&str]| StepUsage {
            refused: refused.iter().map(|r| r.to_string()).collect(),
            ..StepUsage::default()
        };
        assert!(reported(&[], &spent(&["curl", "rm"])).is_empty());
        let three = reported(&["a".into(), " ".into()], &spent(&["rm", "curl", "rm"]));
        assert_eq!(
            three,
            [
                "a".to_string(),
                "Paja's deny-list hook refused 3 commands in this session: `curl`, `rm`"
                    .to_string()
            ]
        );
    }

    #[test]
    fn a_run_has_reported_once_it_records_a_problem_after_it_started() {
        let events = vec![
            event(1, 0, EV_PROBLEM, 5, "old"),
            event(2, 0, EV_STARTED, 5, ""),
        ];
        assert!(!reported_in_run(&events, "acme/app", 5));
        let mut later = events.clone();
        later.push(event(3, 0, EV_PROBLEM, 5, "new"));
        assert!(reported_in_run(&later, "acme/app", 5));
        assert!(!reported_in_run(&later, "acme/app", 6));
    }
}
