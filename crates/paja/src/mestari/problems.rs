//! Owns how an agent reports a problem with its environment, and what becomes of the report.
//! Every agent's prompt carries [`report_problems`]: a free-text agent writes `PAJA-PROBLEM:`
//! lines ([`problems_in`]), one that answers in a schema lists them under a key of it. Each
//! report is recorded as `run.problem` for the step that made it (with its item and round when
//! it has them), Mestari adds one when the hook refused several of a step's commands, and Posti
//! tells the person once per item's run, or once per session outside one. A report changes no
//! verdict. Also which reported problems keep coming back, for `paja run --check`.
//!
//! Used by: `mod`, `arbiter`, `detect`, `environment`, `huolto`, `interview`, `plan`, `ready`,
//! `review`, `spec`, `survey`, `triage`, and `init` for its agents' prompts.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::{json, Value};

use super::session::Answer;
use super::Scene;
use crate::events::Event;
use crate::home::Home;
use crate::jono::WorkItem;
use crate::posti::Notice;
use crate::run::{Problem, RunEvent, StepUsage, EV_PROBLEM, EV_STARTED};

/// How a free-text agent reports a problem: a line of its final message starting with this,
/// followed by what is broken and what it tried.
pub(super) const PROBLEM: &str = "PAJA-PROBLEM:";
/// How many commands the hook refuses in one step before Mestari reports it itself.
const REFUSALS: usize = 3;
/// The most characters of one report kept in the log.
const KEPT_CHARS: usize = 2_000;
/// How far back `paja run --check` looks for a problem reported again.
const WEEK_MS: u64 = 7 * 24 * 60 * 60 * 1000;

/// How an agent reports: in its final message, or under a key of its schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reports {
    /// `PAJA-PROBLEM:` lines in its final message.
    Line,
    /// A list of strings under this key of its answer.
    Schema(&'static str),
}

/// The sentence every agent is told about reporting a problem with its environment.
pub(crate) fn report_problems(how: Reports) -> String {
    let how = match how {
        Reports::Line => format!(
            "put a line in your final message that starts with `{PROBLEM}` followed by what is \
             broken and what you tried, one line per problem"
        ),
        Reports::Schema(key) => format!(
            "list it in `{key}`, one string per problem saying what is broken and what you tried"
        ),
    };
    format!(
        "When something in your environment (a tool, a file, a permission, a check) is broken or \
         missing and stands in your way, {how}, and carry on with what can still be done; this is \
         not for questions about the issue and not for findings about the change."
    )
}

/// The optional schema property a schema agent lists its problems in.
pub(crate) fn property() -> Value {
    json!({"type": "array", "items": {"type": "string"}})
}

/// The problems an agent's final message `text` reports: each line that starts with
/// [`PROBLEM`], its text after it, trimmed; a line with nothing after it reports nothing.
pub(crate) fn problems_in(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.trim_start().strip_prefix(PROBLEM))
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect()
}

/// The problems `answer` reports, as `how` says it reports them.
pub(super) fn said(answer: &Answer, how: Reports) -> Vec<String> {
    match how {
        Reports::Line => problems_in(&answer.text),
        Reports::Schema(key) => {
            let output = answer.output::<Value>().and_then(Result::ok);
            let listed = output.as_ref().and_then(|o| o[key].as_array());
            let texts = listed.into_iter().flatten().filter_map(Value::as_str);
            texts.map(str::to_string).collect()
        }
    }
}

/// The step a report is of: its item and round when it has them.
pub(super) struct At<'a> {
    pub(super) home: &'a Home,
    /// The checkout, for Posti's push URL.
    pub(super) checkout: &'a Path,
    /// The repository as `owner/name`, when known.
    pub(super) repo: Option<&'a str>,
    pub(super) item: Option<&'a WorkItem>,
    pub(super) round: Option<u32>,
    pub(super) role: &'a str,
    pub(super) reviewer: Option<u32>,
}

/// Record what the step of `role` (`reviewer`, for a review) in `round` of the scene's item
/// reported: the problems it `said`, and its hook refusals in `spent`.
pub(super) fn report(
    scene: &Scene,
    (round, role, reviewer): (u32, &str, Option<u32>),
    said: &[String],
    spent: &StepUsage,
) {
    let at = At {
        home: scene.home,
        checkout: scene.repo,
        repo: Some(&scene.item.repo),
        item: Some(scene.item),
        round: Some(round),
        role,
        reviewer,
    };
    report_at(&at, said, spent);
}

/// Record what an agent session of `role` outside an item reported, in the repository `repo`
/// (none for a project not yet on GitHub), and tell the person once for the session.
pub(super) fn report_outside(
    home: &Home,
    checkout: &Path,
    repo: Option<&str>,
    role: &str,
    said: &[String],
    spent: Option<&StepUsage>,
) {
    let at = At {
        home,
        checkout,
        repo,
        item: None,
        round: None,
        role,
        reviewer: None,
    };
    report_at(&at, said, spent.unwrap_or(&StepUsage::default()));
}

/// Record what the step `at` reported. Never fails the step: a write that fails says so on
/// stderr.
pub(super) fn report_at(at: &At, said: &[String], spent: &StepUsage) {
    let problems = reported(said, spent);
    if problems.is_empty() {
        return;
    }
    let told = match at.item {
        Some(item) => at.home.events().read_all().is_ok_and(|events| {
            reported_in_run(&events, &item.repo, item.number, at.role == "plan")
        }),
        None => false,
    };
    let (events, notice) = to_record(at, &problems, told);
    for event in events {
        if let Err(err) = event.record(at.home) {
            super::progress(&format!("recording a reported problem failed: {err:#}"));
        }
    }
    if let Some(notice) = notice {
        crate::posti::send(at.home, at.checkout, &notice);
    }
}

/// What the step reports: the problems it `said`, those its stop hook met (in `spent`), and one
/// for the hook's refusals in `spent` when there were [`REFUSALS`] or more.
fn reported(said: &[String], spent: &StepUsage) -> Vec<String> {
    let mut all: Vec<String> = said
        .iter()
        .map(|p| p.trim().chars().take(KEPT_CHARS).collect::<String>())
        .filter(|p| !p.is_empty())
        .collect();
    all.extend(spent.stop_problems.iter().cloned());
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

/// The `run.problem` events for `problems` reported at `at`, and the notice to send: one for
/// the first report of an item's run (`told`: the run reported one already), one for every
/// session outside an item.
fn to_record(at: &At, problems: &[String], told: bool) -> (Vec<RunEvent>, Option<Notice>) {
    let events = problems
        .iter()
        .map(|text| {
            RunEvent::Problem(Problem {
                repo: at.repo.map(str::to_string),
                number: at.item.map(|i| i.number),
                round: at.round,
                role: at.role.to_string(),
                reviewer: at.reviewer,
                text: text.clone(),
            })
        })
        .collect();
    let notice = match at.item {
        Some(_) if told => None,
        Some(item) => Some(Notice::problem(
            &item.repo,
            item.number,
            &item.title,
            at.round,
        )),
        None => Some(Notice::problem_outside(at.repo, at.role)),
    };
    (events, notice)
}

/// Whether item `number` of `repo` reported a problem in its latest run ([`latest_run_start`]).
/// `planning`: the report is the planning agent's, made before the run it plans starts, so
/// that run has reported only when its plan did since the latest `run.started`.
fn reported_in_run(events: &[Event], repo: &str, number: u64, planning: bool) -> bool {
    let mine: Vec<&Event> = events
        .iter()
        .filter(|e| e.data["repo"] == repo && e.data["number"] == number)
        .collect();
    if planning {
        let after = mine
            .iter()
            .rposition(|e| e.kind == EV_STARTED)
            .map_or(0, |at| at + 1);
        return mine[after..]
            .iter()
            .any(|e| e.kind == EV_PROBLEM && e.data["role"] == "plan");
    }
    mine[latest_run_start(&mine)..]
        .iter()
        .any(|e| e.kind == EV_PROBLEM)
}

/// Where the latest run of an item begins among its events `mine`, oldest first: at its latest
/// `run.started`, or earlier at the first problem the planning agent reported after the run
/// before it, since the pool plans an item before its run starts. 0 when it never started.
pub(super) fn latest_run_start(mine: &[&Event]) -> usize {
    let mut starts = mine
        .iter()
        .enumerate()
        .filter(|(_, e)| e.kind == EV_STARTED)
        .map(|(at, _)| at)
        .rev();
    let Some(latest) = starts.next() else {
        return 0;
    };
    let after = starts.next().map_or(0, |before| before + 1);
    (after..latest)
        .find(|&at| mine[at].kind == EV_PROBLEM && mine[at].data["role"] == "plan")
        .unwrap_or(latest)
}

/// One problem's latest wording, and the runs that reported it: `(repo, number, run)`, the run
/// the `run.started` of the item's run by its sequence number, or for a report with no item
/// the report's own (its session is its run).
type Runs = (String, BTreeSet<(String, Option<u64>, u64)>);

/// A plan's reports waiting for the run it plans, by item: `(key, text, the report's seq)`.
type Pending = BTreeMap<(String, u64), Vec<(String, String, u64)>>;

/// The problems two or more runs reported within the week before `now_ms`, as the latest
/// report worded them, with how many runs did. The same problem is the same first line after
/// trimming and lower-casing, and is quoted by it: the lines after it (the output a repeated
/// check printed) differ from run to run.
pub(super) fn repeated(events: &[Event], now_ms: u64) -> Vec<(String, usize)> {
    let mut run_of: BTreeMap<(String, u64), u64> = BTreeMap::new();
    let mut runs: BTreeMap<String, Runs> = BTreeMap::new();
    // The pool plans an item before its run starts: a plan's reports wait for that run.
    let mut pending: Pending = BTreeMap::new();
    let mut add = |key: String, text: String, by: (String, Option<u64>, u64)| {
        let entry = runs.entry(key).or_default();
        entry.0 = text;
        entry.1.insert(by);
    };
    for event in events {
        let repo = event.data["repo"].as_str().unwrap_or_default().to_string();
        if event.kind == EV_STARTED {
            let number = event.data["number"].as_u64().unwrap_or(0);
            run_of.insert((repo.clone(), number), event.seq);
            for (key, text, _) in pending.remove(&(repo.clone(), number)).unwrap_or_default() {
                add(key, text, (repo.clone(), Some(number), event.seq));
            }
            continue;
        }
        let Some(RunEvent::Problem(problem)) = RunEvent::read(event) else {
            continue;
        };
        if event.ts_ms + WEEK_MS < now_ms {
            continue;
        }
        let first = problem
            .text
            .trim()
            .lines()
            .next()
            .unwrap_or_default()
            .trim();
        let (key, text) = (first.to_lowercase(), first.to_string());
        let run = match problem.number {
            Some(number) if problem.role == "plan" => {
                let waiting = pending.entry((repo, number)).or_default();
                waiting.push((key, text, event.seq));
                continue;
            }
            Some(number) => run_of.get(&(repo.clone(), number)).copied().unwrap_or(0),
            None => event.seq,
        };
        add(key, text, (repo, problem.number, run));
    }
    // A plan whose run never started is a run of its own.
    for ((repo, number), waiting) in pending {
        for (key, text, seq) in waiting {
            add(key, text, (repo.clone(), Some(number), seq));
        }
    }
    runs.into_values()
        .filter(|(_, by)| by.len() >= 2)
        .map(|(text, by)| (text, by.len()))
        .collect()
}

#[cfg(test)]
mod tests;
