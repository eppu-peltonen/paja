//! Following a run from outside its terminal: where an item's latest run is (its round of
//! its [`round_limit`], the step it is in and since when, each finished round's steps and spend, the
//! pull request once open), rebuilt from the event log alone. `paja work show`, its MCP tool
//! and Paja Desk's run view all read it from here.

use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::Value;

use super::decide::round_limit;
use super::resume::{back_for_a_conflict, merge_rounds_reached};
use super::{StepUsage, EV_ROUND, EV_STARTED, EV_STEP};
use crate::events::Event;
use crate::home::Home;
use crate::jono::{self, Status, WorkItem};

/// An item's latest run, as far as the log tells it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Live {
    /// `running` while a `paja run` holds the item's run lock, `interrupted` when the item is
    /// still active but no run holds it (the run stopped or was killed), `claimed` when the
    /// item was claimed by hand (`paja work claim`, which no `paja run` resumes) since its last
    /// run and no run holds it, else the item's status (`queued`, `landed`, `escalated`).
    pub state: String,
    /// The run's Ahjo environment, while it exists.
    pub env: Option<LiveEnv>,
    /// The round the run is in, or the last one it reached; 0 before the first starts.
    pub round: u32,
    /// The last round the run may reach: [`super::MAX_ROUNDS`], plus a round for each that went back
    /// to the builder for a conflict with the default branch, up to a cap.
    pub max_rounds: u32,
    /// The step that started last and hasn't finished with its round, if any.
    pub step: Option<LiveStep>,
    /// Every step of the run so far, oldest first.
    pub steps: Vec<LiveStep>,
    /// The run's finished rounds, oldest first, with what each step spent.
    pub rounds: Vec<LiveRound>,
    /// The pull request, once the run opened one.
    pub pr: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LiveEnv {
    pub name: String,
    pub path: std::path::PathBuf,
    pub branch: String,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LiveStep {
    pub round: u32,
    /// A `.paja/models` role (`build`, `fix`, `review`, ...), `checks`, `ci` or `land`.
    pub role: String,
    pub model: Option<String>,
    pub reviewer: Option<u32>,
    /// When it started, in milliseconds since the Unix epoch.
    pub started_ms: u64,
    /// Whether the step's transcript was published to `paja-records` (`run.transcript`), once
    /// the step ended; None while it runs, for a step with no agent, or without `sessions = full`.
    pub transcript: Option<StepTranscript>,
}

/// Whether an agent step's transcript was published (`run.transcript`): where it is, or why not.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct StepTranscript {
    pub published: bool,
    /// The file on `paja-records`, at `commit`.
    pub path: Option<String>,
    pub commit: Option<String>,
    /// Why it was not published.
    pub reason: Option<String>,
}

impl StepTranscript {
    /// A `run.transcript`'s data.
    pub fn of(data: &Value) -> Self {
        let text = |v: &Value| v.as_str().map(str::to_string);
        StepTranscript {
            published: data["published"] == true,
            path: text(&data["path"]),
            commit: text(&data["commit"]),
            reason: text(&data["reason"]),
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LiveRound {
    pub round: u32,
    /// How the round ended: its [`super::RoundVerdict`], as `run.round` wrote it.
    pub verdict: String,
    pub detail: String,
    /// What each agent step spent; a step whose record can't be read is left out.
    pub steps: Vec<StepUsage>,
}

/// The latest run of item `number` of `repo`, or None when no run has started it. Whether the
/// run is live comes from its run lock, which this tries and lets go of at once, without
/// creating it. It does so holding the home lock, under which `paja run` claims items, so a
/// claim never meets the probe's hold and skips the item.
pub fn live(home: &Home, repo: &str, number: u64) -> Result<Option<Live>> {
    let events = home.events().read_all()?;
    let item = jono::replay_repo(&events, repo)?
        .remove(&number)
        .with_context(|| {
            format!("no work item #{number} in {repo}; run `paja work sync` in its checkout")
        })?;
    live_of(home, &events, &item)
}

/// One item as `paja work show` and its MCP tool print it: Jono's item, plus `run` (its latest
/// run's round, step and finished rounds, see [`live`]) while it is active.
pub fn show(home: &Home, repo: &str, number: u64) -> Result<Value> {
    let events = home.events().read_all()?;
    let item = jono::item_in(&events, repo, number)?;
    let mut shown = serde_json::to_value(&item)?;
    if item.status == Status::Active {
        shown["run"] = serde_json::to_value(live_of(home, &events, &item)?)?;
    }
    Ok(shown)
}

/// [`live`] for an item already replayed from `events`.
pub fn live_of(home: &Home, events: &[Event], item: &WorkItem) -> Result<Option<Live>> {
    let held = item.status == Status::Active && {
        let _home = home.lock()?;
        home.run_held(&item.repo, item.number)?
    };
    let envs = crate::ahjo::replay(events)?;
    Ok(from_events(events, item, held, |name| {
        envs.get(name).map(|env| LiveEnv {
            name: env.name.clone(),
            path: env.path.clone(),
            branch: env.branch.clone(),
        })
    }))
}

/// The round limit of the item's latest runs: what their conflict rounds since the item was
/// last queued or answered raised it to, also once they landed or escalated, and at least what
/// the shown run's own (`run`) did, which an answer since doesn't take back.
fn max_rounds(events: &[Event], item: &WorkItem, run: &[&Event]) -> u32 {
    let own = run.iter().filter(|e| back_for_a_conflict(e)).count();
    let own = u32::try_from(own).unwrap_or(u32::MAX);
    round_limit(merge_rounds_reached(events, &item.repo, item.number).max(own))
}

/// [`live`] over events already read; `held` says whether a live run holds the item, and
/// `env` looks an environment up by name.
#[expect(clippy::too_many_lines, reason = "split: find the run, fold its steps")]
pub fn from_events(
    events: &[Event],
    item: &WorkItem,
    held: bool,
    env: impl Fn(&str) -> Option<LiveEnv>,
) -> Option<Live> {
    let mine: Vec<&Event> = jono::item_events(events, &item.repo, item.number).collect();
    let start = mine.iter().rposition(|e| e.kind == EV_STARTED)?;
    // A claim since that run started: by a new `paja run` that hasn't recorded `run.started`
    // yet, or by hand. Either way the earlier run's steps aren't this one's. While a run holds
    // the item only a run's claim counts: a hand claim under a live run (the item put back and
    // claimed by hand) doesn't hide the steps of the run still working on it.
    let claim = mine[start..]
        .iter()
        .rposition(|e| {
            e.kind == jono::EV_STATUS
                && e.data["status"] == "active"
                && (!held || e.data["run"] == true)
        })
        .map(|at| mine[start + at]);
    let state = match item.status {
        Status::Active if held => "running".to_string(),
        Status::Active if claim.is_some_and(|c| c.data["run"] != true) => "claimed".to_string(),
        Status::Active => "interrupted".to_string(),
        other => other.as_str().to_string(),
    };
    let run: &[&Event] = match (item.status, claim) {
        (Status::Active, Some(_)) => &[],
        _ => &mine[start..],
    };
    let mut live = Live {
        state,
        env: run
            .first()
            .and_then(|e| e.data["env"].as_str())
            .and_then(&env),
        round: 0,
        max_rounds: max_rounds(events, item, run),
        step: None,
        steps: Vec::new(),
        rounds: Vec::new(),
        pr: None,
    };
    let number = |v: &Value| v.as_u64().map(|n| n as u32);
    for event in run {
        let data = &event.data;
        match event.kind.as_str() {
            EV_STEP => {
                let step = LiveStep {
                    round: number(&data["round"]).unwrap_or(0),
                    role: data["role"].as_str().unwrap_or("unknown").to_string(),
                    model: data["model"].as_str().map(str::to_string),
                    reviewer: number(&data["reviewer"]),
                    started_ms: event.ts_ms,
                    transcript: None,
                };
                if let Some(pr) = data["pr"].as_str() {
                    live.pr = Some(pr.to_string());
                }
                live.round = live.round.max(step.round);
                live.step = Some(step.clone());
                live.steps.push(step);
            }
            EV_ROUND => {
                let round = number(&data["round"]).unwrap_or(0);
                let steps = match &data["steps"] {
                    Value::Array(steps) => steps
                        .iter()
                        .filter_map(|s| serde_json::from_value(s.clone()).ok())
                        .collect(),
                    _ => Vec::new(),
                };
                let verdict = data["verdict"].as_str().unwrap_or_default().to_string();
                let detail = data["detail"].as_str().unwrap_or_default().to_string();
                // A later `run.round` for the same round is how that round ended: a round approved
                // for landing is recorded when its review ends, and again if it then fails at the
                // turn to land (a conflict, the checks on the latest default branch, CI) or errors.
                // Its verdict and detail replace the earlier ones, and the steps of both are kept.
                // Such a repeat always follows the earlier record directly, and `run` holds only
                // the latest run, so only the last round shown can be the one repeated.
                match live.rounds.last_mut().filter(|r| r.round == round) {
                    Some(earlier) => {
                        earlier.verdict = verdict;
                        earlier.detail = detail;
                        earlier.steps.extend(steps);
                    }
                    None => live.rounds.push(LiveRound {
                        round,
                        verdict,
                        detail,
                        steps,
                    }),
                }
                live.round = live.round.max(round);
                // The round is over: its steps are finished.
                live.step = None;
            }
            super::EV_LANDED => {
                if let Some(pr) = data["pr"].as_str() {
                    live.pr = Some(pr.to_string());
                }
                live.step = None;
            }
            super::EV_TRANSCRIPT => {
                // The latest step it is of; the step itself goes on until its round ends.
                let (round, reviewer) = (number(&data["round"]), number(&data["reviewer"]));
                let role = data["role"].as_str();
                let of = |s: &LiveStep| {
                    Some(s.round) == round
                        && Some(s.role.as_str()) == role
                        && s.reviewer == reviewer
                };
                let transcript = StepTranscript::of(data);
                if let Some(step) = live.steps.iter_mut().rev().find(|s| of(s)) {
                    step.transcript = Some(transcript.clone());
                }
                if let Some(step) = live.step.as_mut().filter(|s| of(s)) {
                    step.transcript = Some(transcript);
                }
            }
            super::EV_ESCALATED => live.step = None,
            _ => {}
        }
    }
    // A run that is over, or an item claimed by hand, has no current step.
    if live.state != "running" && live.state != "interrupted" {
        live.step = None;
    }
    Some(live)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn event(seq: u64, kind: &str, data: Value) -> Event {
        Event {
            v: 1,
            seq,
            ts_ms: seq * 1000,
            kind: kind.to_string(),
            data,
        }
    }

    fn item(status: Status) -> WorkItem {
        serde_json::from_value(json!({
            "repo": "acme/app", "number": 7, "title": "t", "body": "", "url": "u",
            "open": true, "status": status,
        }))
        .unwrap()
    }

    fn run() -> Vec<Event> {
        let at = |n: u64| json!({"repo": "acme/app", "number": 7, "round": n});
        let step = |n: u64, role: &str| {
            let mut d = at(n);
            d["role"] = json!(role);
            d
        };
        vec![
            event(
                1,
                EV_STARTED,
                json!({"repo": "acme/app", "number": 7, "env": "app-1"}),
            ),
            event(2, EV_STEP, step(1, "build")),
            event(3, EV_STEP, step(1, "checks")),
            event(4, EV_STEP, {
                let mut d = step(1, "review");
                d["reviewer"] = json!(1);
                d["model"] = json!("opus");
                d
            }),
            event(5, EV_ROUND, {
                let mut d = at(1);
                d["verdict"] = json!("changes");
                d["detail"] = json!("fix the test");
                d["steps"] = json!([{"step": "build", "input_tokens": 10, "output_tokens": 2,
                    "cache_read_input_tokens": null, "cache_creation_input_tokens": null,
                    "cost_usd": 0.5, "num_turns": 3, "duration_ms": 60000, "session_id": "s"}]);
                d
            }),
            event(6, EV_STEP, step(2, "fix")),
        ]
    }

    #[test]
    fn a_running_item_shows_its_round_step_and_finished_rounds() {
        let env = |name: &str| {
            Some(LiveEnv {
                name: name.to_string(),
                path: "/w/app-1".into(),
                branch: "paja/app-1".to_string(),
            })
        };
        let live = from_events(&run(), &item(Status::Active), true, env).unwrap();
        assert_eq!(live.state, "running");
        assert_eq!(live.round, 2);
        assert_eq!(live.env.unwrap().branch, "paja/app-1");
        let step = live.step.unwrap();
        assert_eq!((step.role.as_str(), step.started_ms), ("fix", 6000));
        let roles: Vec<&str> = live.steps.iter().map(|s| s.role.as_str()).collect();
        assert_eq!(roles, ["build", "checks", "review", "fix"]);
        assert_eq!(live.steps[2].model.as_deref(), Some("opus"));
        assert_eq!(live.steps[2].reviewer, Some(1));
        assert_eq!(live.rounds.len(), 1);
        assert_eq!(live.rounds[0].verdict, "changes");
        assert_eq!(live.rounds[0].steps[0].input_tokens, Some(10));
        assert!(live.steps.iter().all(|s| s.transcript.is_none()));
    }

    #[test]
    fn a_round_verdict_a_newer_paja_wrote_shows_as_written() {
        let mut events = run();
        events[4].data["verdict"] = json!("a_newer_verdict");
        let live = from_events(&events, &item(Status::Active), true, |_| None).unwrap();
        let rounds = serde_json::to_value(&live.rounds).unwrap();
        assert_eq!(rounds[0]["verdict"], "a_newer_verdict");
        assert_eq!(rounds[0]["detail"], "fix the test");
        assert_eq!(live.state, "running");
        assert_eq!(live.round, 2);
        assert_eq!(live.step.unwrap().role, "fix");
    }

    #[test]
    fn each_agent_step_shows_whether_its_transcript_was_published() {
        let transcript = |seq: u64, round: u64, role: &str, reviewer: Option<u64>, extra: Value| {
            let mut data = json!({"repo": "acme/app", "number": 7, "round": round, "role": role,
                "reviewer": reviewer});
            for (k, v) in extra.as_object().unwrap() {
                data[k] = v.clone();
            }
            event(seq, super::super::EV_TRANSCRIPT, data)
        };
        let mut events = run();
        events.insert(
            2,
            transcript(
                20,
                1,
                "build",
                None,
                json!({"published": true, "path": "records/7/1-build.md", "commit": "abc"}),
            ),
        );
        events.insert(
            5,
            transcript(
                21,
                1,
                "review",
                Some(1),
                json!({"published": false, "reason": "pushing failed"}),
            ),
        );
        events.push(transcript(
            22,
            2,
            "fix",
            None,
            json!({"published": true, "path": "records/7/2-fix.md", "commit": "def"}),
        ));
        let live = from_events(&events, &item(Status::Active), true, |_| None).unwrap();
        let shown: Vec<(&str, Option<bool>)> = live
            .steps
            .iter()
            .map(|s| (s.role.as_str(), s.transcript.as_ref().map(|t| t.published)))
            .collect();
        assert_eq!(
            shown,
            [
                ("build", Some(true)),
                ("checks", None),
                ("review", Some(false)),
                ("fix", Some(true)),
            ]
        );
        let build = live.steps[0].transcript.as_ref().unwrap();
        assert_eq!(build.path.as_deref(), Some("records/7/1-build.md"));
        assert_eq!(build.commit.as_deref(), Some("abc"));
        let review = live.steps[2].transcript.as_ref().unwrap();
        assert_eq!(review.reason.as_deref(), Some("pushing failed"));
        // The current step has it too.
        let step = live.step.unwrap();
        assert_eq!(
            step.transcript.unwrap().path.as_deref(),
            Some("records/7/2-fix.md")
        );
    }

    #[test]
    fn a_round_that_fails_at_the_turn_to_land_shows_once_with_how_it_ended() {
        let mut events = run();
        let round = |seq: u64, verdict: &str, detail: &str, steps: Value| {
            event(
                seq,
                EV_ROUND,
                json!({"repo": "acme/app", "number": 7, "round": 2, "verdict": verdict,
                    "detail": detail, "steps": steps}),
            )
        };
        let review = json!([{"step": "review", "reviewer": 1, "cost_usd": 0.2}]);
        events.push(round(7, "land", "fake review", review));
        let fix = json!([{"step": "build", "cost_usd": 0.1}]);
        events.push(round(8, "conflict", "feature.txt", fix));
        let live = from_events(&events, &item(Status::Active), true, |_| None).unwrap();
        let rounds: Vec<(u32, &str, &str)> = live
            .rounds
            .iter()
            .map(|r| (r.round, r.verdict.as_str(), r.detail.as_str()))
            .collect();
        assert_eq!(
            rounds,
            [
                (1, "changes", "fix the test"),
                (2, "conflict", "feature.txt")
            ]
        );
        let spent: Vec<Option<f64>> = live.rounds[1].steps.iter().map(|s| s.cost_usd).collect();
        assert_eq!(spent, [Some(0.2), Some(0.1)], "{:?}", live.rounds[1]);
        assert_eq!(live.round, 2);
        assert!(live.step.is_none(), "{:?}", live.step);
    }

    #[test]
    fn an_active_item_no_run_holds_is_interrupted() {
        let live = from_events(&run(), &item(Status::Active), false, |_| None).unwrap();
        assert_eq!(live.state, "interrupted");
        assert!(live.env.is_none());
        assert_eq!(live.step.unwrap().role, "fix");
    }

    #[test]
    fn a_claim_since_the_last_run_hides_that_runs_steps() {
        let claimed = |by_run: bool| {
            let mut events = run();
            let mut data = json!({"repo": "acme/app", "number": 7, "status": "active"});
            if by_run {
                data["run"] = json!(true);
            }
            events.push(event(7, jono::EV_STATUS, data));
            events
        };
        // A new `paja run` claimed it and hasn't started yet: running, with nothing to show.
        let live = from_events(&claimed(true), &item(Status::Active), true, |_| None).unwrap();
        assert_eq!(live.state, "running");
        assert_eq!((live.round, live.steps.len(), live.rounds.len()), (0, 0, 0));
        assert!(live.step.is_none());
        // Claimed by hand after the run stopped: no `paja run` resumes it.
        let live = from_events(&claimed(false), &item(Status::Active), false, |_| None).unwrap();
        assert_eq!(live.state, "claimed");
        assert!(live.steps.is_empty() && live.step.is_none());
        // Claimed by hand while the run still holds it (put back, then claimed): the run is
        // still at work, so the view keeps its steps rather than show it running with none.
        let held = from_events(&claimed(false), &item(Status::Active), true, |_| None).unwrap();
        let ran = from_events(&run(), &item(Status::Active), true, |_| None).unwrap();
        assert_eq!(held.state, "running");
        assert_eq!(held.steps, ran.steps);
        assert_eq!(held.step, ran.step);
        assert!(!held.steps.is_empty());
        // A new `paja run` claimed it, then it was put back and claimed by hand while that run
        // holds it: the new run's claim still hides the earlier run's steps.
        let mut events = claimed(true);
        events.push(event(
            7,
            jono::EV_STATUS,
            json!({"repo": "acme/app", "number": 7, "status": "active"}),
        ));
        let live = from_events(&events, &item(Status::Active), true, |_| None).unwrap();
        assert_eq!(live.state, "running");
        assert_eq!((live.round, live.steps.len(), live.rounds.len()), (0, 0, 0));
        assert!(live.step.is_none());
    }

    #[test]
    fn a_landed_run_has_its_pull_request_and_no_current_step() {
        let mut events = run();
        let pr = "https://github.com/acme/app/pull/9";
        events.push(event(
            7,
            EV_STEP,
            json!({"repo": "acme/app", "number": 7, "round": 2, "role": "ci", "pr": pr}),
        ));
        events.push(event(
            8,
            super::super::EV_LANDED,
            json!({"repo": "acme/app", "number": 7, "pr": pr, "rounds": 2}),
        ));
        let live = from_events(&events, &item(Status::Landed), false, |_| None).unwrap();
        assert_eq!(live.state, "landed");
        assert_eq!(live.pr.as_deref(), Some(pr));
        assert!(live.step.is_none());
    }

    #[test]
    fn an_item_no_run_started_has_no_live_view() {
        let events = vec![event(
            1,
            "work.imported",
            json!({"repo": "acme/app", "number": 7}),
        )];
        assert!(from_events(&events, &item(Status::Queued), false, |_| None).is_none());
    }

    #[test]
    fn a_log_from_before_run_step_still_reads() {
        let events = vec![
            event(
                1,
                EV_STARTED,
                json!({"repo": "acme/app", "number": 7, "env": "app-1"}),
            ),
            event(
                2,
                EV_ROUND,
                json!({"repo": "acme/app", "number": 7, "round": 1, "verdict": "changes",
                       "detail": "", "steps": "not a list"}),
            ),
        ];
        let live = from_events(&events, &item(Status::Active), true, |_| None).unwrap();
        assert_eq!((live.round, live.steps.len()), (1, 0));
        assert!(live.step.is_none());
        assert!(live.rounds[0].steps.is_empty());
    }
}
