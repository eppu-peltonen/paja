//! The board: a repository's work items as cards, each in the column of its state (backlog,
//! ready, needs you, running, done), with the stages of its latest run, what it spent and how
//! long it took; and beside them what the factory spent today and yesterday, the usage windows
//! the latest step reported, each worker's recent activity and the newest status changes.
//! Everything is read back from the event log: `paja pool board`, its MCP tool and Paja Desk's
//! board show the same JSON.

use std::collections::BTreeMap;

use anyhow::Result;
use serde::Serialize;

use super::plan::EV_POOL_PLANNED;
use super::pool::{
    self, PoolStatus, EV_POOL_PLANNING, EV_POOL_STARTED, EV_POOL_STOPPED, EV_POOL_WORKER,
};
use super::usage::{window_is_session, window_steps};
use super::{RoundVerdict, StepUsage, EV_ARBITRATED, EV_LANDED, EV_ROUND, EV_STARTED, EV_STEP};
use crate::events::Event;
use crate::home::Home;
use crate::jono::{self, Status, WorkItem};

/// How many landed items the done column shows, newest first; `done_total` counts them all.
pub const DONE_SHOWN: usize = 30;
/// How many status changes the feed shows, newest first.
pub const FEED_SHOWN: usize = 40;
/// How many slots a worker's recent activity has, oldest first, and how long each one is.
pub const ACTIVITY_SLOTS: usize = 12;
pub const SLOT_MS: u64 = 5 * 60 * 1000;
const DAY_MS: u64 = 24 * 60 * 60 * 1000;

/// `paja pool board`.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Board {
    pub repo: String,
    /// Open items not ready to start: waiting on another item, planning, overlapping a worker's
    /// files, claimed elsewhere, or set waiting. Queue order.
    pub backlog: Vec<Card>,
    /// Open queued items nothing holds back but a free worker, or a pool to run them. Queue order.
    pub ready: Vec<Card>,
    /// Open items Mestari escalated: they wait on the person's answer.
    pub needs_you: Vec<Card>,
    /// Escalated items whose issue was closed: their question can still be read, and no run
    /// takes them. Shown folded under the needs you column; not counted as needing the person.
    pub needs_you_closed: Vec<Card>,
    /// Items a run is working on (or was, when it stopped without putting them back).
    pub running: Vec<Card>,
    /// The latest landed items, newest first, at most [`DONE_SHOWN`].
    pub done: Vec<Card>,
    /// How many items have landed in all.
    pub done_total: usize,
    /// The pool's workers: whether each is up, what it is on and its recent activity.
    pub workers: Vec<Worker>,
    /// `workers` again under the board's old name for it, `runners`, kept for one release so
    /// what reads that keeps working; a later release drops it (see the CHANGELOG).
    #[serde(rename = "runners")]
    pub old_workers: Vec<Worker>,
    /// What the repository's agent steps spent today and yesterday (UTC dates, as `paja usage`).
    pub spend: BoardSpend,
    /// The usage windows the latest step to report them named, those not yet reset. They are
    /// the account's, shared by every repository.
    pub windows: Vec<Window>,
    /// The newest status changes of the repository's items, newest first.
    pub feed: Vec<FeedLine>,
}

/// One work item on the board.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Card {
    pub number: u64,
    pub title: String,
    pub url: String,
    /// For a backlog item, what holds it back (`waits on #12`, `planning which files it touches`).
    pub blocked: Option<String>,
    /// The latest run's stages in order, see [`Stage`].
    pub stages: Vec<Stage>,
    /// For a running item, the stage it is in now (`starting`, `plan`, `build`, `fix`, `checks`,
    /// `review` or `land`), once one is known.
    pub stage: Option<String>,
    /// For a running item, the pool worker it is on; None for a run of its own (`paja run`).
    pub worker: Option<u32>,
    /// What every step of the item spent so far, in US dollars (Claude Code's estimate).
    pub cost_usd: f64,
    /// The tokens those steps used: input, output and cache.
    pub tokens: u64,
    /// When the item's first run started, in milliseconds since the Unix epoch.
    pub started_ms: Option<u64>,
    /// When it landed.
    pub landed_ms: Option<u64>,
    /// From its first run's start to its landing.
    pub took_ms: Option<u64>,
}

/// One step of Mestari's loop on a card: `plan`, then per review round `build` (or `fix`),
/// `checks`, `review` and, once reached, `land`.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Stage {
    pub name: String,
    /// The review round it belongs to; None for `plan`.
    pub round: Option<u32>,
    /// `done`, `now` (in progress), `failed` (the round went back, or the run stopped on it)
    /// or `todo` (not started).
    pub state: String,
}

/// One worker of the pool.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Worker {
    pub worker: u32,
    /// Whether a running pool keeps this worker.
    pub up: bool,
    /// The item it is on.
    pub number: Option<u64>,
    /// That item's stage, as `paja pool status` names it.
    pub stage: Option<String>,
    /// Whether it worked on an item in each of the last [`ACTIVITY_SLOTS`] slots of
    /// [`SLOT_MS`], oldest first.
    pub activity: Vec<bool>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct BoardSpend {
    pub today: DaySpend,
    pub yesterday: DaySpend,
}

/// What a day's agent steps spent. A step whose figure is unknown adds nothing to it.
#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct DaySpend {
    /// UTC date, `YYYY-MM-DD`.
    pub date: String,
    pub cost_usd: f64,
    /// Tokens read: input, cache read and cache creation.
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub steps: u64,
}

/// A usage window as the latest step that reported it saw it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Window {
    /// Claude Code's name for it (`five_hour`, `seven_day`, ...).
    pub name: String,
    /// `session` or `weekly`: which usage limit in Paja's settings applies to it.
    pub kind: String,
    pub used_percent: f64,
    /// When it resets, in milliseconds since the Unix epoch.
    pub resets_at: u64,
}

/// One status change of an item.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FeedLine {
    pub ts_ms: u64,
    pub number: u64,
    /// The status before; None when the item was imported.
    pub from: Option<String>,
    pub to: String,
}

/// The board of `repo`, rebuilt from the log.
pub fn board(home: &Home, repo: &str) -> Result<Board> {
    let events = home.events().read_all()?;
    let items = jono::list(home, repo)?;
    let running = pool::pool_running(home, repo)?;
    let now = crate::events::now_ms();
    let status = pool::from_events(&events, repo, running, &items, now);
    Ok(from_events(&events, repo, &items, &status, now))
}

/// [`board`] over events already read: `items` in queue order, `status` the pool rebuilt from
/// the same events, `now_ms` the clock today, yesterday and the recent activity are read from.
pub fn from_events(
    events: &[Event],
    repo: &str,
    items: &[WorkItem],
    status: &PoolStatus,
    now_ms: u64,
) -> Board {
    let legacy = jono::legacy_repo(events, repo);
    let mut by_item: BTreeMap<u64, Vec<&Event>> = BTreeMap::new();
    for event in events {
        if jono::event_repo(event, legacy) != repo {
            continue;
        }
        if let Some(number) = event.data["number"].as_u64() {
            by_item.entry(number).or_default().push(event);
        }
    }
    let none: Vec<&Event> = Vec::new();
    let card = |item: &WorkItem| {
        let mine = by_item.get(&item.number).unwrap_or(&none);
        card_of(item, mine)
    };
    let on_worker: BTreeMap<u64, &pool::WorkerStatus> =
        status.workers.iter().map(|l| (l.number, l)).collect();

    let mut running: Vec<Card> = items
        .iter()
        .filter(|i| i.status == Status::Active || on_worker.contains_key(&i.number))
        .map(|item| {
            let mut card = card(item);
            match on_worker.get(&item.number) {
                Some(worker) => {
                    card.worker = Some(worker.worker);
                    card.stage = Some(match worker.step.as_deref() {
                        Some("fix") => "fix".to_string(),
                        _ => worker.stage.clone(),
                    });
                }
                None => {
                    card.stage = card
                        .stages
                        .iter()
                        .find(|s| s.state == "now")
                        .map(|s| s.name.clone())
                }
            }
            card
        })
        .collect();
    running.sort_by_key(|c| (c.worker.unwrap_or(u32::MAX), c.number));

    let needs_you = items
        .iter()
        .filter(|i| i.open && i.status == Status::Escalated)
        .map(&card)
        .collect();
    let needs_you_closed = items
        .iter()
        .filter(|i| !i.open && i.status == Status::Escalated)
        .map(&card)
        .collect();

    let item_of = |number: u64| items.iter().find(|i| i.number == number);
    let (mut ready, mut backlog) = (Vec::new(), Vec::new());
    for waiting in &status.waiting {
        let Some(item) = item_of(waiting.number) else {
            continue;
        };
        let mut card = card(item);
        if waiting.ready || waiting.why == pool::NO_POOL {
            ready.push(card);
        } else {
            card.blocked = Some(waiting.why.clone());
            backlog.push(card);
        }
    }

    let mut done: Vec<Card> = items
        .iter()
        .filter(|i| i.status == Status::Landed)
        .map(&card)
        .collect();
    done.sort_by(|a, b| b.landed_ms.cmp(&a.landed_ms).then(b.number.cmp(&a.number)));
    let done_total = done.len();
    done.truncate(DONE_SHOWN);
    let workers = workers(events, repo, status, now_ms);

    Board {
        repo: repo.to_string(),
        backlog,
        ready,
        needs_you,
        needs_you_closed,
        running,
        done,
        done_total,
        old_workers: workers.clone(),
        workers,
        spend: BoardSpend {
            today: day_spend(events, repo, legacy, now_ms),
            yesterday: day_spend(events, repo, legacy, now_ms.saturating_sub(DAY_MS)),
        },
        windows: windows(events, now_ms),
        feed: feed(events, repo, legacy),
    }
}

/// The card of `item`, from its own events `mine`, oldest first.
fn card_of(item: &WorkItem, mine: &[&Event]) -> Card {
    let started_ms = mine.iter().find(|e| e.kind == EV_STARTED).map(|e| e.ts_ms);
    let landed_ms = (item.status == Status::Landed)
        .then(|| {
            mine.iter()
                .rev()
                .find(|e| e.kind == EV_LANDED)
                .map(|e| e.ts_ms)
        })
        .flatten();
    let (cost_usd, tokens) = item.usage.as_ref().map_or((0.0, 0), |u| {
        (
            u.cost_usd,
            u.input_tokens
                + u.output_tokens
                + u.cache_read_input_tokens
                + u.cache_creation_input_tokens,
        )
    });
    Card {
        number: item.number,
        title: item.title.clone(),
        url: item.url.clone(),
        blocked: None,
        stages: stages(mine, item.status),
        stage: None,
        worker: None,
        cost_usd,
        tokens,
        started_ms,
        landed_ms,
        took_ms: started_ms.zip(landed_ms).map(|(s, l)| l.saturating_sub(s)),
    }
}

/// The segment of the loop a `run.step` role belongs to; None for a step outside it (the
/// arbiter).
fn segment_of(role: &str) -> Option<&'static str> {
    match role {
        "build" => Some("build"),
        "fix" => Some("fix"),
        "checks" => Some("checks"),
        "ci" | "land" => Some("land"),
        r if r.contains("review") => Some("review"),
        _ => None,
    }
}

fn stage(name: &str, round: Option<u32>, state: &str) -> Stage {
    Stage {
        name: name.to_string(),
        round,
        state: state.to_string(),
    }
}

/// The stages of an item's latest run, from its events `mine`, oldest first, and its status.
#[expect(clippy::too_many_lines, reason = "split: plan, one fn per event")]
fn stages(mine: &[&Event], status: Status) -> Vec<Stage> {
    let start = mine.iter().rposition(|e| e.kind == EV_STARTED);
    let plan = match mine
        .iter()
        .rev()
        .find(|e| e.kind == EV_POOL_PLANNING || e.kind == EV_POOL_PLANNED)
    {
        Some(e) if e.kind == EV_POOL_PLANNING && start.is_none_or(|s| e.seq > mine[s].seq) => "now",
        Some(_) => "done",
        None if start.is_some() || status == Status::Landed => "done",
        None => "todo",
    };
    let mut out = vec![stage("plan", None, plan)];
    let Some(start) = start else {
        let state = if status == Status::Landed {
            "done"
        } else {
            "todo"
        };
        for name in ["build", "checks", "review", "land"] {
            out.push(stage(name, Some(1), state));
        }
        return out;
    };
    // The segment the latest step opened, until its round is recorded.
    let mut open = false;
    let mut approved: Option<u32> = None;
    let mut landed = false;
    for event in &mine[start..] {
        let data = &event.data;
        let round = data["round"].as_u64().unwrap_or(1).max(1) as u32;
        match event.kind.as_str() {
            EV_STEP => {
                let Some(name) = data["role"].as_str().and_then(segment_of) else {
                    continue;
                };
                // Each reviewer of a round, and CI then the merge, is one segment.
                if !out.iter().any(|s| s.round == Some(round) && s.name == name) {
                    out.push(stage(name, Some(round), "done"));
                }
                open = true;
            }
            EV_ROUND => {
                open = false;
                use RoundVerdict as V;
                // The stage the round failed in, or else the state the last stage shown takes.
                let (failed, last) = match RoundVerdict::read(data) {
                    Some(verdict) if verdict.approved() => {
                        approved = Some(round);
                        continue;
                    }
                    Some(V::Reviewed(_)) => (Some("review"), ""),
                    Some(V::ChecksFailed | V::Structure) => (Some("checks"), ""),
                    Some(V::CiFailed) => (Some("land"), ""),
                    Some(V::Conflict) if approved == Some(round) => (Some("land"), ""),
                    // A run stopped by hand or by a usage limit takes the step up again later.
                    Some(V::Stopped | V::UsageLimit) => (None, "todo"),
                    Some(V::Conflict | V::NoChange | V::IndexFlags) => (None, "failed"),
                    Some(V::TurnLimit | V::Question | V::Error) => (None, "failed"),
                    Some(V::Other(_)) | None => (None, "failed"),
                };
                let at = |s: &&mut Stage| s.round == Some(round);
                match failed {
                    Some(name) => match out.iter_mut().rev().find(|s| at(s) && s.name == name) {
                        Some(s) => s.state = "failed".to_string(),
                        None => out.push(stage(name, Some(round), "failed")),
                    },
                    None => {
                        if let Some(s) = out.last_mut().filter(at) {
                            s.state = last.to_string();
                        }
                    }
                }
            }
            EV_LANDED => {
                open = false;
                landed = true;
            }
            super::EV_ESCALATED => open = false,
            _ => {}
        }
    }
    if open && status == Status::Active {
        if let Some(last) = out.last_mut() {
            last.state = "now".to_string();
        }
    }
    if landed || status == Status::Landed {
        match out.iter_mut().rev().find(|s| s.name == "land") {
            Some(land) => land.state = "done".to_string(),
            None => {
                let round = out.last().and_then(|s| s.round);
                out.push(stage("land", round, "done"));
            }
        }
        return out;
    }
    // What is left of the last round, unless it went back or stopped there.
    let last = out.last().cloned();
    if let Some(Stage {
        name,
        round: Some(round),
        state,
    }) = last
    {
        if state != "failed" {
            let order = ["build", "checks", "review", "land"];
            let at = order
                .iter()
                .position(|n| *n == name || (name == "fix" && *n == "build"))
                .unwrap_or(0);
            for name in &order[at + 1..] {
                out.push(stage(name, Some(round), "todo"));
            }
        }
    }
    out
}

/// What `repo`'s agent steps recorded on the UTC date of `day_ms` spent, counted as `paja usage`
/// does: only events that name an item, and a figure a step doesn't know adds nothing.
fn day_spend(events: &[Event], repo: &str, legacy: &str, day_ms: u64) -> DaySpend {
    let date = crate::usage::date_of(day_ms);
    let mut spend = DaySpend {
        date: date.clone(),
        ..DaySpend::default()
    };
    for event in events {
        if !matches!(
            event.kind.as_str(),
            EV_ROUND | EV_ARBITRATED | jono::EV_DISCUSSED
        ) || event.data["number"].as_u64().is_none()
            || jono::event_repo(event, legacy) != repo
            || crate::usage::date_of(event.ts_ms) != date
        {
            continue;
        }
        for step in event.data["steps"].as_array().into_iter().flatten() {
            let Ok(step) = serde_json::from_value::<StepUsage>(step.clone()) else {
                continue;
            };
            spend.steps += 1;
            spend.cost_usd += step.cost_usd.unwrap_or(0.0);
            spend.input_tokens += step.input_tokens.unwrap_or(0)
                + step.cache_read_input_tokens.unwrap_or(0)
                + step.cache_creation_input_tokens.unwrap_or(0);
            spend.output_tokens += step.output_tokens.unwrap_or(0);
        }
    }
    spend
}

/// The windows the latest step that reported any named, those that reset after `now_ms`.
fn windows(events: &[Event], now_ms: u64) -> Vec<Window> {
    // The same readings the usage holds judge by: agent steps and usage checks.
    let latest = window_steps(events)
        .filter(|(_, s)| !s.windows.is_empty() || s.window_used_percent.is_some())
        .last();
    let Some((recorded_at, step)) = latest else {
        return Vec::new();
    };
    let mut all: Vec<(String, f64, u64)> = step
        .windows
        .iter()
        .map(|(name, w)| (name.clone(), w.used_percent, w.resets_at))
        .collect();
    if all.is_empty() {
        if let (Some(used), Some(resets)) = (step.window_used_percent, step.window_resets_at) {
            all.push(("window".to_string(), used, resets));
        }
    }
    all.into_iter()
        .filter(|(_, _, resets_at)| *resets_at > now_ms)
        .map(|(name, used_percent, resets_at)| Window {
            kind: if window_is_session(&name, resets_at, recorded_at) {
                "session"
            } else {
                "weekly"
            }
            .to_string(),
            name,
            used_percent,
            resets_at,
        })
        .collect()
}

/// The pool's workers, each with whether it worked in the recent slots.
fn workers(events: &[Event], repo: &str, status: &PoolStatus, now_ms: u64) -> Vec<Worker> {
    let up = status.state == "running";
    // Each worker's busy spans: from a `pool.worker` that puts an item on it to the one that frees
    // it, or the pool's stop or next start.
    let mut spans: BTreeMap<u32, Vec<(u64, Option<u64>)>> = BTreeMap::new();
    let close =
        |spans: &mut BTreeMap<u32, Vec<(u64, Option<u64>)>>, worker: Option<u32>, at: u64| {
            for (l, list) in spans.iter_mut() {
                if worker.is_none_or(|n| n == *l) {
                    if let Some(last) = list.last_mut().filter(|s| s.1.is_none()) {
                        last.1 = Some(at);
                    }
                }
            }
        };
    let legacy = jono::legacy_repo(events, repo);
    for event in events
        .iter()
        .filter(|e| jono::event_repo(e, legacy) == repo)
    {
        match event.kind.as_str() {
            EV_POOL_STARTED | EV_POOL_STOPPED => close(&mut spans, None, event.ts_ms),
            EV_POOL_WORKER => {
                let Some(worker) = event.data["worker"].as_u64().map(|n| n as u32) else {
                    continue;
                };
                if event.data["stage"] == "done" {
                    close(&mut spans, Some(worker), event.ts_ms);
                } else {
                    let list = spans.entry(worker).or_default();
                    if list.last().is_none_or(|s| s.1.is_some()) {
                        list.push((event.ts_ms, None));
                    }
                }
            }
            _ => {}
        }
    }
    let busy_workers: BTreeMap<u32, &pool::WorkerStatus> =
        status.workers.iter().map(|l| (l.worker, l)).collect();
    let highest = busy_workers.keys().max().copied().unwrap_or(0);
    let count = status.target.max(highest);
    let from = now_ms.saturating_sub(ACTIVITY_SLOTS as u64 * SLOT_MS);
    (1..=count)
        .map(|worker| {
            let mine = spans.get(&worker).map_or(&[][..], |s| &s[..]);
            let activity = (0..ACTIVITY_SLOTS as u64)
                .map(|i| {
                    let (a, b) = (from + i * SLOT_MS, from + (i + 1) * SLOT_MS);
                    mine.iter().any(|(s, e)| {
                        // A span left open ends now while the pool runs, else where it began.
                        let e = e.unwrap_or(if up { now_ms } else { *s });
                        *s < b && e >= a && (e > *s || (a..b).contains(s))
                    })
                })
                .collect();
            let on = busy_workers.get(&worker).filter(|_| up);
            Worker {
                worker,
                up: up && (worker <= status.target || on.is_some()),
                number: on.map(|l| l.number),
                stage: on.map(|l| l.stage.clone()),
                activity,
            }
        })
        .collect()
}

/// The repository's latest status changes, newest first.
fn feed(events: &[Event], repo: &str, legacy: &str) -> Vec<FeedLine> {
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

/// `paja pool board` as text: a line per column, then the spend.
pub fn describe(board: &Board) -> String {
    let column = |name: &str, cards: &[Card], total: usize| {
        let numbers: Vec<String> = cards.iter().map(|c| format!("#{}", c.number)).collect();
        format!(
            "{name} ({total}): {}",
            if numbers.is_empty() {
                "-".to_string()
            } else {
                numbers.join(" ")
            }
        )
    };
    let day = |d: &DaySpend| {
        format!(
            "{} ${:.2}, {} tokens in, {} out",
            d.date, d.cost_usd, d.input_tokens, d.output_tokens
        )
    };
    [
        format!("board of {}", board.repo),
        column("needs you", &board.needs_you, board.needs_you.len()),
        column("running", &board.running, board.running.len()),
        column("ready", &board.ready, board.ready.len()),
        column("backlog", &board.backlog, board.backlog.len()),
        column("done", &board.done, board.done_total),
        format!("spent today {}", day(&board.spend.today)),
        format!("spent yesterday {}", day(&board.spend.yesterday)),
    ]
    .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn event(seq: u64, kind: &str, data: Value) -> Event {
        let mut data = data;
        data["repo"] = json!("acme/app");
        Event {
            v: 1,
            seq,
            ts_ms: seq * 1000,
            kind: kind.to_string(),
            data,
        }
    }

    fn states(stages: &[Stage]) -> Vec<String> {
        stages
            .iter()
            .map(|s| match s.round {
                Some(r) => format!("{}{r}:{}", s.name, s.state),
                None => format!("{}:{}", s.name, s.state),
            })
            .collect()
    }

    fn step(seq: u64, round: u64, role: &str) -> Event {
        event(
            seq,
            EV_STEP,
            json!({"number": 7, "round": round, "role": role}),
        )
    }

    fn round(seq: u64, round: u64, verdict: &str) -> Event {
        event(
            seq,
            EV_ROUND,
            json!({"number": 7, "round": round, "verdict": verdict, "steps": []}),
        )
    }

    fn started(seq: u64) -> Event {
        event(seq, EV_STARTED, json!({"number": 7}))
    }

    #[test]
    fn an_item_no_run_started_shows_every_stage_to_do() {
        assert_eq!(
            states(&stages(&[], Status::Queued)),
            [
                "plan:todo",
                "build1:todo",
                "checks1:todo",
                "review1:todo",
                "land1:todo"
            ]
        );
        let planning = event(1, EV_POOL_PLANNING, json!({"number": 7}));
        assert_eq!(states(&stages(&[&planning], Status::Queued))[0], "plan:now");
    }

    #[test]
    fn a_round_sent_back_by_review_shows_the_failed_review_then_the_fix() {
        let events = [
            started(1),
            step(2, 1, "build"),
            step(3, 1, "checks"),
            step(4, 1, "review"),
            step(5, 1, "review-2"),
            round(6, 1, "land,changes"),
            step(7, 2, "fix"),
        ];
        let mine: Vec<&Event> = events.iter().collect();
        assert_eq!(
            states(&stages(&mine, Status::Active)),
            [
                "plan:done",
                "build1:done",
                "checks1:done",
                "review1:failed",
                "fix2:now",
                "checks2:todo",
                "review2:todo",
                "land2:todo"
            ]
        );
    }

    #[test]
    fn a_structure_failure_fails_the_checks_stage() {
        let events = [
            started(1),
            step(2, 1, "build"),
            step(3, 1, "checks"),
            round(4, 1, "structure"),
        ];
        let mine: Vec<&Event> = events.iter().collect();
        let shown = states(&stages(&mine, Status::Active));
        assert!(shown.contains(&"checks1:failed".to_string()), "{shown:?}");
        assert!(!shown.contains(&"build1:failed".to_string()), "{shown:?}");
    }

    #[test]
    fn a_landed_run_is_done_end_to_end_and_failed_checks_stay_red() {
        let events = [
            started(1),
            step(2, 1, "build"),
            step(3, 1, "checks"),
            round(4, 1, "checks_failed"),
            step(5, 2, "fix"),
            step(6, 2, "checks"),
            step(7, 2, "review"),
            round(8, 2, "land"),
            step(9, 2, "ci"),
            step(10, 2, "land"),
            event(11, EV_LANDED, json!({"number": 7})),
        ];
        let mine: Vec<&Event> = events.iter().collect();
        assert_eq!(
            states(&stages(&mine, Status::Landed)),
            [
                "plan:done",
                "build1:done",
                "checks1:failed",
                "fix2:done",
                "checks2:done",
                "review2:done",
                "land2:done"
            ]
        );
    }

    #[test]
    fn a_failure_at_the_turn_to_land_marks_land_and_a_stop_leaves_the_step_to_do() {
        let events = [
            started(1),
            step(2, 1, "build"),
            step(3, 1, "checks"),
            step(4, 1, "review"),
            round(5, 1, "land"),
            round(6, 1, "conflict"),
            step(7, 2, "fix"),
            round(8, 2, "stopped"),
        ];
        let mine: Vec<&Event> = events.iter().collect();
        assert_eq!(
            states(&stages(&mine, Status::Queued)),
            [
                "plan:done",
                "build1:done",
                "checks1:done",
                "review1:done",
                "land1:failed",
                "fix2:todo",
                "checks2:todo",
                "review2:todo",
                "land2:todo"
            ]
        );
    }

    fn item(number: u64, status: &str, open: bool) -> WorkItem {
        serde_json::from_value(json!({
            "repo": "acme/app", "number": number, "title": format!("item {number}"), "body": "",
            "url": format!("u/{number}"), "open": open, "status": status,
        }))
        .unwrap()
    }

    #[test]
    fn each_item_sits_in_the_column_of_its_state() {
        let items = [
            item(1, "queued", true),
            item(2, "queued", true),
            item(3, "escalated", true),
            item(4, "active", true),
            item(5, "landed", false),
            item(6, "landed", false),
            item(7, "escalated", false),
        ];
        let mut items = items.to_vec();
        items[1].waiting_on = vec![1];
        let events = [
            event(1, EV_STARTED, json!({"number": 5})),
            event(5, EV_LANDED, json!({"number": 5})),
            event(6, EV_STARTED, json!({"number": 6})),
            event(9, EV_LANDED, json!({"number": 6})),
            event(10, jono::EV_IMPORTED, json!({"number": 1})),
            event(
                11,
                jono::EV_STATUS,
                json!({"number": 1, "status": "active"}),
            ),
        ];
        let now = 20_000;
        let status = pool::from_events(&events, "acme/app", false, &items, now);
        let board = from_events(&events, "acme/app", &items, &status, now);
        let numbers = |cards: &[Card]| cards.iter().map(|c| c.number).collect::<Vec<_>>();
        // A stopped pool: item 1 waits only for a pool, so it is ready.
        assert_eq!(numbers(&board.ready), [1]);
        assert_eq!(numbers(&board.backlog), [2]);
        assert_eq!(board.backlog[0].blocked.as_deref(), Some("waits on #1"));
        assert_eq!(numbers(&board.needs_you), [3]);
        // Closed, but its question can still be read.
        assert_eq!(numbers(&board.needs_you_closed), [7]);
        assert_eq!(numbers(&board.running), [4]);
        assert_eq!(numbers(&board.done), [6, 5]);
        assert_eq!(board.done_total, 2);
        assert_eq!(
            (board.done[0].took_ms, board.done[1].took_ms),
            (Some(3000), Some(4000))
        );
        let feed: Vec<(u64, Option<&str>, &str)> = board
            .feed
            .iter()
            .map(|l| (l.number, l.from.as_deref(), l.to.as_str()))
            .collect();
        assert_eq!(feed, [(1, Some("queued"), "active"), (1, None, "queued")]);
    }

    #[test]
    fn spend_is_split_by_day_and_workers_show_recent_work() {
        let day = DAY_MS;
        let steps = json!([{"step": "build", "input_tokens": 10, "output_tokens": 2,
            "cache_read_input_tokens": 5, "cache_creation_input_tokens": 1, "cost_usd": 0.5}]);
        let mut a = event(
            1,
            EV_ROUND,
            json!({"number": 7, "round": 1, "steps": steps}),
        );
        a.ts_ms = day + 1000;
        let mut b = a.clone();
        b.seq = 2;
        b.ts_ms = 2 * day + 1000;
        let mut c = b.clone();
        c.seq = 3;
        c.data["repo"] = json!("other/app");
        let now = 2 * day + 50 * 60 * 1000;
        let mut start = event(4, EV_POOL_STARTED, json!({}));
        start.ts_ms = now - 30 * 60 * 1000;
        let mut worker = event(
            5,
            EV_POOL_WORKER,
            json!({"worker": 1, "number": 7, "stage": "build"}),
        );
        worker.ts_ms = now - 12 * 60 * 1000;
        // A step event that names no item isn't counted, as `paja usage` doesn't.
        let mut loose = b.clone();
        loose.seq = 6;
        loose.data["number"] = Value::Null;
        let events = [a, b, c, start, worker, loose];
        let items = [item(7, "active", true)];
        let status = pool::from_events(&events, "acme/app", true, &items, now);
        let board = from_events(&events, "acme/app", &items, &status, now);
        assert_eq!(board.spend.today.date, crate::usage::date_of(now));
        assert_eq!(
            (
                board.spend.today.steps,
                board.spend.today.input_tokens,
                board.spend.today.output_tokens
            ),
            (1, 16, 2)
        );
        assert_eq!(board.spend.yesterday.cost_usd, 0.5);
        assert_eq!(board.workers.len(), 1);
        let worker = &board.workers[0];
        assert!(worker.up);
        assert_eq!(
            (worker.number, worker.stage.as_deref()),
            (Some(7), Some("build"))
        );
        let busy: Vec<bool> = worker.activity.clone();
        assert_eq!(busy.len(), ACTIVITY_SLOTS);
        assert_eq!(busy.iter().filter(|b| **b).count(), 3, "{busy:?}");
        assert!(busy[ACTIVITY_SLOTS - 1]);
        assert_eq!(board.running[0].worker, Some(1));
    }

    #[test]
    fn windows_come_from_the_latest_step_that_named_them() {
        let now = 1_000_000;
        let steps = json!([{"step": "build", "windows": {
            "five_hour": {"used_percent": 40.0, "resets_at": now + 1000},
            "seven_day": {"used_percent": 70.0, "resets_at": now + 5 * DAY_MS},
            "old": {"used_percent": 99.0, "resets_at": now - 1}
        }}]);
        let events = [event(
            1,
            EV_ROUND,
            json!({"number": 7, "round": 1, "steps": steps}),
        )];
        let got: Vec<(String, String, f64)> = windows(&events, now)
            .into_iter()
            .map(|w| (w.name, w.kind, w.used_percent))
            .collect();
        assert_eq!(
            got,
            [
                ("five_hour".to_string(), "session".to_string(), 40.0),
                ("seven_day".to_string(), "weekly".to_string(), 70.0)
            ]
        );
    }
}
