//! The `work.*` events: one type per kind, each exactly the payload it is written as, and
//! [`WorkEvent`] over them, whose [`WorkEvent::read`] and [`WorkEvent::write`] are the only code
//! that turns one into JSON or back. Also where an event belongs: [`placed`] reads the log into
//! typed events, each given its repository, which is where the repository migration happens.
//!
//! Logs older releases wrote stay readable: a field a release didn't write yet is an `Option`
//! or has a default, and a field a type doesn't know is ignored. The claim's old `runner` key is
//! read as `factory` by [`crate::events::compat::upgrade`] before any of this. Events from before
//! work items carried a repository have no `repo`: [`placed`] gives them [`legacy_repo`]'s.

use anyhow::{Context, Result};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

use super::{Answer, Brief, Issue, PersonItem, Status};
use crate::events::{Event, EventLog};
use crate::home::{Home, HomeLock};
use crate::run::StepUsage;

/// [`Listed`]: an issue imported into the queue.
pub const EV_IMPORTED: &str = "work.imported";
/// [`Listed`]: an imported issue's title, body, URL or label changed.
pub const EV_CHANGED: &str = "work.changed";
/// [`Closed`].
pub const EV_CLOSED: &str = "work.closed";
/// [`Reopened`].
pub const EV_REOPENED: &str = "work.reopened";
/// The key [`Reopened::reopened_on_github`] is written as.
pub const REOPENED_ON_GITHUB: &str = "reopened_on_github";
/// [`StatusChange`].
pub const EV_STATUS: &str = "work.status";
/// [`Answered`]: a person, or the arbiter agent, answered an escalated item's question.
pub const EV_ANSWERED: &str = "work.answered";
/// [`Waiting`]: a sync found which of an item's dependencies are still open.
pub const EV_WAITING: &str = "work.waiting";
/// [`Synced`]: a repository's first appearance in a log that holds events from before work
/// items carried one. It pins those older events to that repository (see [`legacy_repo`]).
pub const EV_SYNCED: &str = "work.synced";
/// [`Checkout`]: a sync ran in a checkout of the repository, recorded when the path differs
/// from the last one recorded, so Paja Desk knows where to run `gh` and `paja run`.
pub const EV_CHECKOUT: &str = "work.checkout";
/// [`ClaimSeen`]: what GitHub says about an item's claim, recorded when it changes.
pub const EV_CLAIM: &str = "work.claim";
/// [`Discussed`]: the person talked an escalated item's question through with Mestari.
pub const EV_DISCUSSED: &str = "work.discussed";
/// [`Drafted`]: a spec was drafted, or a draft failed after its agent ran.
pub const EV_DRAFTED: &str = "work.drafted";

/// An issue as a sync lists it, `work.imported` or `work.changed`: `{repo, number, title, body,
/// url}`, with `priority` for a follow-up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(flatten)]
    pub issue: Issue,
}

/// A sync no longer lists an item's issue: `{repo, number}`, with `follow_ups_off` when the
/// item is a follow-up the sync left out only because `.paja/queue` says `follow-ups = off`, so
/// a landed one stays landed when they come back on.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Closed {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub number: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub follow_ups_off: bool,
}

/// A sync lists a closed item's issue again: `{repo, number}`, with `reopened_on_github` for a
/// follow-up hidden by `follow-ups = off` that GitHub reopened while it was hidden (a revert,
/// say), or a landed item GitHub reopened since: a real reopen, so a landed one is queued.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reopened {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub number: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reopened_on_github: bool,
}

/// An item's status changed: `{repo, number, status, note}`, with an escalation's `brief`, and
/// `run` when `paja run` claimed the item, so a run that stopped can be told apart from a
/// person's or another worker's claim.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StatusChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub number: u64,
    pub status: Status,
    /// Written `null` when there is none.
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief: Option<Brief>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub run: bool,
}

impl StatusChange {
    pub fn new(repo: &str, number: u64, status: Status, note: Option<&str>) -> Self {
        StatusChange {
            repo: Some(repo.to_string()),
            number,
            status,
            note: note.map(str::to_string),
            brief: None,
            run: false,
        }
    }

    /// `paja run` claimed the item: active, with `run`.
    pub fn by_run(repo: &str, number: u64) -> Self {
        StatusChange {
            run: true,
            ..StatusChange::new(repo, number, Status::Active, None)
        }
    }
}

/// An answer to an escalated item's question: `{repo, number, question, answer}`, with `by`
/// for the arbiter's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Answered {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub number: u64,
    #[serde(flatten)]
    pub answer: Answer,
}

/// Which of an item's dependencies a sync found still open: `{repo, number, on, person}`, where
/// `person` are those of `on` that are open issues outside the queue, each with its title and
/// URL (absent when none is, and in older logs).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Waiting {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub number: u64,
    pub on: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub person: Vec<PersonItem>,
}

/// [`EV_SYNCED`]: `{repo}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Synced {
    pub repo: String,
}

/// [`EV_CHECKOUT`]: `{repo, path}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Checkout {
    pub repo: String,
    pub path: String,
}

/// What GitHub says about an item's claim: `{repo, number, factory, stale_after}`, `factory`
/// `null` once the claim is gone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClaimSeen {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub number: u64,
    #[serde(default)]
    pub factory: Option<String>,
    #[serde(default)]
    pub stale_after: Option<String>,
}

/// An exchange of the person's talk with Mestari about an escalated item: `{repo, number}` and
/// what [`Talked`] says.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Discussed {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    pub number: u64,
    #[serde(flatten)]
    pub talked: Talked,
}

/// What the person said and Mestari replied: `{said, reply, answer, model, steps}`, `answer`
/// the answer Mestari drew from it, if any, and `steps` what the call spent, as a round's are.
/// A message Mestari gave no reply to has `failed` and no `reply` or `answer`: its spend counts,
/// but it joins no talk.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Talked {
    #[serde(default)]
    pub said: String,
    /// Absent when the reply can't be read as one, which joins no talk.
    #[serde(flatten)]
    pub reply: Option<Reply>,
    #[serde(default, deserialize_with = "or_none")]
    pub model: Option<String>,
    #[serde(default)]
    pub steps: Steps,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
}

/// Mestari's reply in a talk, and the answer it drew from it (written `null` when none).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    pub reply: String,
    #[serde(default)]
    pub answer: Option<String>,
}

impl Talked {
    /// A reply to what the person `said`.
    pub fn replied(said: &str, reply: Reply, model: Option<String>, used: StepUsage) -> Self {
        Talked {
            said: said.to_string(),
            reply: Some(reply),
            model,
            steps: Steps::one(used),
            failed: false,
        }
    }

    /// A message Mestari gave no reply to, which spent `used`.
    pub fn failed(said: &str, model: Option<String>, used: StepUsage) -> Self {
        Talked {
            said: said.to_string(),
            reply: None,
            model,
            steps: Steps::one(used),
            failed: true,
        }
    }

    /// A talk whose parts can't be read: its spend still counts, as a failed message's does.
    fn unread(steps: Steps) -> Self {
        Talked {
            said: String::new(),
            reply: None,
            model: None,
            steps,
            failed: true,
        }
    }
}

impl TryFrom<Value> for Talked {
    type Error = serde_json::Error;

    fn try_from(value: Value) -> Result<Self, Self::Error> {
        serde_json::from_value(value)
    }
}

/// A spec drafted for the person: `{repo, said, title, model, steps}`, `from` being the issue a
/// `--from` draft started from; a failed draft has `failed` and no `title`. Kept for what the
/// agent spent; no state is derived from it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Drafted {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(default)]
    pub said: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub steps: Steps,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<u64>,
}

/// The agent steps an event records, each read on its own, so one Paja can't read doesn't stop
/// the queue. Steps that aren't a list read as one step that can't be read; no steps as none.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Steps(pub Vec<Step>);

impl Steps {
    /// The one step an agent call spent.
    pub fn one(used: StepUsage) -> Self {
        Steps(vec![Step::Read(Box::new(used))])
    }
}

/// One recorded agent step.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Read(Box<StepUsage>),
    /// A step Paja can't read, with the cost it names, if it names one.
    Unreadable {
        cost_usd: Option<f64>,
    },
}

impl Step {
    pub fn cost_usd(&self) -> Option<f64> {
        match self {
            Step::Read(step) => step.cost_usd,
            Step::Unreadable { cost_usd } => *cost_usd,
        }
    }
}

impl<'de> Deserialize<'de> for Steps {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let step = |value: Value| match serde_json::from_value::<StepUsage>(value.clone()) {
            Ok(step) => Step::Read(Box::new(step)),
            Err(_) => Step::Unreadable {
                cost_usd: value.get("cost_usd").and_then(Value::as_f64),
            },
        };
        Ok(Steps(match Value::deserialize(deserializer)? {
            Value::Null => Vec::new(),
            Value::Array(steps) => steps.into_iter().map(step).collect(),
            _ => vec![Step::Unreadable { cost_usd: None }],
        }))
    }
}

impl Serialize for Steps {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let read: Vec<Option<&StepUsage>> = self
            .0
            .iter()
            .map(|step| match step {
                Step::Read(step) => Some(&**step),
                Step::Unreadable { .. } => None,
            })
            .collect();
        read.serialize(serializer)
    }
}

/// The part of a `run.round` or `run.arbitrated` the queue reads: `{number, steps}`, what the
/// round's agent steps spent (none in rounds recorded before usage was kept).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Spent {
    pub number: u64,
    #[serde(default)]
    pub steps: Steps,
}

/// A `work.*` event, typed.
#[derive(Debug, Clone, PartialEq)]
pub enum WorkEvent {
    Imported(Listed),
    Changed(Listed),
    Closed(Closed),
    Reopened(Reopened),
    Status(StatusChange),
    Answered(Answered),
    Waiting(Waiting),
    Synced(Synced),
    Checkout(Checkout),
    Claim(ClaimSeen),
    Discussed(Discussed),
    Drafted(Drafted),
}

impl WorkEvent {
    /// `event` as a work event: None for a kind that isn't one, and for a `work.synced`,
    /// `work.checkout` or `work.drafted` that can't be read, which the queue reads nothing
    /// from. Any other payload that can't be read as its kind's is an error naming the event.
    /// A talk whose parts can't be read is read as a failed message, so its spend still counts.
    pub fn read(event: &Event) -> Result<Option<WorkEvent>> {
        let data = &event.data;
        let read = match event.kind.as_str() {
            EV_IMPORTED => Deserialize::deserialize(data).map(WorkEvent::Imported),
            EV_CHANGED => Deserialize::deserialize(data).map(WorkEvent::Changed),
            EV_CLOSED => Deserialize::deserialize(data).map(WorkEvent::Closed),
            EV_REOPENED => Deserialize::deserialize(data).map(WorkEvent::Reopened),
            EV_STATUS => Deserialize::deserialize(data).map(WorkEvent::Status),
            EV_ANSWERED => Deserialize::deserialize(data).map(WorkEvent::Answered),
            EV_WAITING => Deserialize::deserialize(data).map(WorkEvent::Waiting),
            EV_CLAIM => Deserialize::deserialize(data).map(WorkEvent::Claim),
            EV_DISCUSSED => Discussed::deserialize(data)
                .or_else(|_| {
                    Spent::deserialize(data).map(|spent| Discussed {
                        repo: data.get("repo").and_then(Value::as_str).map(str::to_string),
                        number: spent.number,
                        talked: Talked::unread(spent.steps),
                    })
                })
                .map(WorkEvent::Discussed),
            EV_SYNCED => return Ok(Synced::deserialize(data).ok().map(WorkEvent::Synced)),
            EV_CHECKOUT => return Ok(Checkout::deserialize(data).ok().map(WorkEvent::Checkout)),
            EV_DRAFTED => return Ok(Drafted::deserialize(data).ok().map(WorkEvent::Drafted)),
            _ => return Ok(None),
        };
        read.map(Some).with_context(|| unexpected(event))
    }

    /// The event's kind and payload, to record.
    pub fn write(&self) -> Result<(&'static str, Value)> {
        let (kind, data) = match self {
            WorkEvent::Imported(e) => (EV_IMPORTED, serde_json::to_value(e)),
            WorkEvent::Changed(e) => (EV_CHANGED, serde_json::to_value(e)),
            WorkEvent::Closed(e) => (EV_CLOSED, serde_json::to_value(e)),
            WorkEvent::Reopened(e) => (EV_REOPENED, serde_json::to_value(e)),
            WorkEvent::Status(e) => (EV_STATUS, serde_json::to_value(e)),
            WorkEvent::Answered(e) => (EV_ANSWERED, serde_json::to_value(e)),
            WorkEvent::Waiting(e) => (EV_WAITING, serde_json::to_value(e)),
            WorkEvent::Synced(e) => (EV_SYNCED, serde_json::to_value(e)),
            WorkEvent::Checkout(e) => (EV_CHECKOUT, serde_json::to_value(e)),
            WorkEvent::Claim(e) => (EV_CLAIM, serde_json::to_value(e)),
            WorkEvent::Discussed(e) => (EV_DISCUSSED, serde_json::to_value(e)),
            WorkEvent::Drafted(e) => (EV_DRAFTED, serde_json::to_value(e)),
        };
        Ok((kind, data?))
    }

    /// Append the event to the home's log, taking the home lock.
    pub fn record(&self, home: &Home) -> Result<Event> {
        self.append(&home.events(), &home.lock()?)
    }

    /// Append the event to `log` under `lock`, the home lock the caller holds.
    pub fn append(&self, log: &EventLog, lock: &HomeLock) -> Result<Event> {
        let (kind, data) = self.write()?;
        log.append(lock, kind, data)
    }
}

fn unexpected(event: &Event) -> String {
    format!("event {} ({}) has unexpected data", event.seq, event.kind)
}

/// What the queue is rebuilt from: a `work.*` event, or what a run's agent steps spent.
#[derive(Debug, Clone, PartialEq)]
pub enum Fact {
    Work(WorkEvent),
    /// A `run.round` or `run.arbitrated`.
    Spent(Spent),
}

/// A [`Fact`] of the log, with where it is in the log and the repository it belongs to, which
/// every one has: the one it names, else [`legacy_repo`]'s.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub seq: u64,
    pub ts_ms: u64,
    pub repo: String,
    pub fact: Fact,
}

/// The log's facts about the queue, each placed in its repository. Events from before items
/// carried one belong to [`legacy_repo`] (`fallback` is the checkout's repository). An event of
/// a kind the queue reads whose payload can't be read is an error naming it.
pub fn placed(events: &[Event], fallback: &str) -> Result<Vec<Placed>> {
    let legacy = legacy_repo(events, fallback);
    let mut facts = Vec::new();
    for event in events {
        let fact = match event.kind.as_str() {
            crate::run::EV_ROUND | crate::run::EV_ARBITRATED => {
                Fact::Spent(Spent::deserialize(&event.data).with_context(|| unexpected(event))?)
            }
            _ => match WorkEvent::read(event)? {
                Some(work) => Fact::Work(work),
                None => continue,
            },
        };
        facts.push(Placed {
            seq: event.seq,
            ts_ms: event.ts_ms,
            repo: event_repo(event, legacy).to_string(),
            fact,
        });
    }
    Ok(facts)
}

/// The checkouts the log recorded, oldest first.
pub fn checkouts(events: &[Event]) -> impl DoubleEndedIterator<Item = Checkout> + '_ {
    events
        .iter()
        .filter(|e| e.kind == EV_CHECKOUT)
        .filter_map(|e| match WorkEvent::read(e) {
            Ok(Some(WorkEvent::Checkout(checkout))) => Some(checkout),
            _ => None,
        })
}

/// The path of the newest checkout a sync recorded, of any repository; None before the first.
pub fn newest_checkout(home: &Home) -> Result<Option<std::path::PathBuf>> {
    let events = home.events().read_all()?;
    let newest = checkouts(&events).next_back();
    Ok(newest.map(|c| c.path.into()))
}

/// Whether `event` is one of the queue's or a run's, which carry a `repo` (the tamper events
/// use that name for a git directory instead, and belong to the checkout, not an item).
fn is_item_event(event: &Event) -> bool {
    (event.kind.starts_with("work.") || event.kind.starts_with("run."))
        && event.kind != crate::run::EV_TAMPERED
        && event.kind != crate::run::EV_TAMPER_CHECKED
}

/// The repository an event names, if it names one.
fn named_repo(event: &Event) -> Option<&str> {
    event.data["repo"].as_str()
}

/// Whether the log holds events from before items carried a repository and no `work.*` event
/// yet says which repository those belong to: a reader then needs the checkout's (see
/// [`legacy_repo`]), and the first writer pins them to its own with [`EV_SYNCED`].
pub fn unplaced(events: &[Event]) -> bool {
    let unkeyed = events
        .iter()
        .any(|e| is_item_event(e) && named_repo(e).is_none());
    unkeyed && !events.iter().any(|e| pins(e).is_some())
}

/// The repository a `work.*` event names, which events written before items carried one
/// belong to when it is the log's first.
fn pins(event: &Event) -> Option<&str> {
    event
        .kind
        .starts_with("work.")
        .then(|| named_repo(event))
        .flatten()
}

/// The repository the events written before work items carried one belong to: the first
/// repository a `work.*` event names (the first `paja work sync` the log records writes one),
/// or `fallback`, the repository of the checkout the command runs in, when none does yet.
/// Replay applies this; nothing in `events.jsonl` is rewritten.
pub fn legacy_repo<'a>(events: &'a [Event], fallback: &'a str) -> &'a str {
    events.iter().find_map(pins).unwrap_or(fallback)
}

/// The repository `event` belongs to: the one it names, else `legacy` (see [`legacy_repo`]).
pub fn event_repo<'a>(event: &'a Event, legacy: &'a str) -> &'a str {
    named_repo(event).unwrap_or(legacy)
}

/// The events of item `number` of `repo` (`fallback` as in [`legacy_repo`] is `repo` itself).
pub fn item_events<'a>(
    events: &'a [Event],
    repo: &'a str,
    number: u64,
) -> impl Iterator<Item = &'a Event> {
    let legacy = legacy_repo(events, repo);
    let named = crate::events::repos::current(events, repo);
    events
        .iter()
        .filter(move |e| e.data["number"] == number && event_repo(e, legacy) == named)
}

/// A part of a payload its readers take as absent when it can't be read.
fn or_none<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Option<String>, D::Error> {
    Ok(serde_json::from_value(Value::deserialize(deserializer)?).unwrap_or_default())
}

#[cfg(test)]
mod tests;
