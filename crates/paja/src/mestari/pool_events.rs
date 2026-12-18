//! The `pool.*` events the pool and its planner record: one type per kind, each exactly the
//! payload it is written as, and [`PoolEvent`] over them, whose [`PoolEvent::read`] and
//! [`PoolEvent::write`] are the only code that turns one into JSON or back. Everything else
//! reads a pool event's fields through these types, never by key.
//!
//! Logs older releases wrote stay readable: a field a release didn't write yet is an `Option`
//! or has a default, a field a type doesn't know is ignored, and old kinds and keys
//! (`pool.lanes`, `lane`) are read as today's by [`crate::events::compat::upgrade`] before any of this.
//! The legacy `pool.merging` and `pool.landing` are read as `run.*` events in `land.rs`.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::events::Event;

/// [`Started`].
pub const EV_POOL_STARTED: &str = "pool.started";
/// [`WorkerCount`].
pub const EV_POOL_WORKERS: &str = "pool.workers";
/// [`WorkerChange`].
pub const EV_POOL_WORKER: &str = "pool.worker";
/// [`Stopped`].
pub const EV_POOL_STOPPED: &str = "pool.stopped";
/// [`Planning`].
pub const EV_POOL_PLANNING: &str = "pool.planning";
/// [`Plan`].
pub const EV_POOL_PLANNED: &str = "pool.planned";
/// [`Admitted`].
pub const EV_POOL_ADMITTED: &str = "pool.admitted";
/// [`Drift`].
pub const EV_POOL_DRIFT: &str = "pool.drift";
/// [`HighRisk`].
pub const EV_POOL_HIGH_RISK: &str = "pool.high_risk";
/// [`DiskSpace`].
pub const EV_POOL_DISK: &str = "pool.disk";

/// A pool started: `{repo, workers, pid}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Started {
    pub repo: String,
    /// The workers it started with, and the pool's process: read by nothing, so a log that
    /// leaves them out still says a pool started.
    pub workers: Option<u32>,
    pub pid: Option<u32>,
}

/// The number of workers a repository's pool keeps busy: `{repo, workers}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkerCount {
    pub repo: String,
    pub workers: u32,
}

/// Where a worker's run is: `starting` until its first step, then the stage of its latest step,
/// and `done` once it ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Stage {
    Starting,
    /// Building or fixing.
    Build,
    Checks,
    Review,
    /// Waiting for CI and merging.
    Land,
    Done,
}

impl Stage {
    pub fn as_str(self) -> &'static str {
        match self {
            Stage::Starting => "starting",
            Stage::Build => "build",
            Stage::Checks => "checks",
            Stage::Review => "review",
            Stage::Land => "land",
            Stage::Done => "done",
        }
    }
}

/// A worker's item or stage changed: `{repo, worker, number, stage, step}`, with `outcome` once
/// `stage` is `done`; with `error` too when the outcome is `error` (none in logs of older
/// releases), and `resets_at` and `why` when it is `paused`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkerChange {
    pub repo: String,
    pub worker: u32,
    pub number: u64,
    pub stage: Stage,
    /// The run's step (`build`, `fix`, `checks`, `review-1`, `ci`, `land`, ...), once one started.
    pub step: Option<String>,
    /// How the run ended: `landed`, `escalated`, `error`, `paused`, or what else its report said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// When the usage window a paused run found used up resets, in milliseconds since the Unix
    /// epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<u64>,
    /// Why that window holds work back, for the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// A pool stopped: `{repo}`, with `error` when it stopped on one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stopped {
    pub repo: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The pool started planning an item: `{repo, number}`. Its plan follows as `pool.planned`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Planning {
    pub repo: String,
    pub number: u64,
}

/// A plan of an item: `{repo, number, paths, source, high_risk, basis?, error?}`. `source` is
/// `spec` (its `Touches:` line), `plan` (the planning agent) or `failed`, which the pool treats
/// as touching everything.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Plan {
    pub repo: String,
    pub number: u64,
    /// Repository-relative paths, `/`-separated; a path ending in `/` is a directory.
    pub paths: Vec<String>,
    pub source: String,
    /// Whether any path is under `.paja/high-risk`, as main had it when the plan was made; a pool
    /// judges it again by the list main has now. Every release wrote it; a hand-made plan without
    /// it is not high risk.
    #[serde(default)]
    pub high_risk: bool,
    /// What the plan was made from: [`super::plan::text_basis`] of the item's title and text as
    /// the plan read them, so a pool can tell a plan of the item as it is now from one of older
    /// text. Absent from a plan that failed before it read the item, and from plans older
    /// releases recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// An item was admitted to a worker for the files its plan names:
/// `{repo, number, worker, paths, source, high_risk, error}`, `error` the failed plan's (`null`
/// for a plan that didn't fail; absent in logs of older releases).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Admitted {
    pub repo: String,
    pub number: u64,
    pub worker: u32,
    pub paths: Vec<String>,
    pub source: String,
    pub high_risk: bool,
    pub error: Option<String>,
}

impl Admitted {
    /// The plan the item was admitted for, as its worker holds it.
    pub fn plan(&self) -> Plan {
        Plan {
            repo: self.repo.clone(),
            number: self.number,
            paths: self.paths.clone(),
            source: self.source.clone(),
            high_risk: self.high_risk,
            basis: None,
            error: self.error.clone(),
        }
    }
}

/// A worker's change touched files outside the ones it was admitted for:
/// `{repo, number, worker, outside, admitted}`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Drift {
    pub repo: String,
    pub number: u64,
    pub worker: u32,
    pub outside: Vec<String>,
    pub admitted: Vec<String>,
}

/// The pool read main's `.paja/high-risk` and it differs from the list it recorded last (or it
/// is the first read): `{repo, base, paths}`, `base` the commit read. The pool judges plans by
/// it, and `paja pool status` does the same from the log.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HighRisk {
    pub repo: String,
    pub base: String,
    pub paths: Vec<String>,
}

/// The pool began or stopped holding queued items back because the sandbox's disk has no room
/// for another build: `{repo, waits, free, needed}`, the free space and the room one more build
/// needs, in bytes. `paja pool status` says the items wait for disk space while the latest one
/// since the pool started `waits`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DiskSpace {
    pub repo: String,
    pub waits: bool,
    pub free: u64,
    pub needed: u64,
}

/// A `pool.*` event, typed.
#[derive(Debug, Clone, PartialEq)]
pub enum PoolEvent {
    Started(Started),
    Workers(WorkerCount),
    Worker(WorkerChange),
    Stopped(Stopped),
    Planning(Planning),
    Planned(Plan),
    Admitted(Admitted),
    Drift(Drift),
    HighRisk(HighRisk),
    DiskSpace(DiskSpace),
}

impl PoolEvent {
    /// `event` as a pool event: None for a kind that isn't the pool's, and for a payload that
    /// can't be read as its kind's, which a replay skips.
    pub fn read(event: &Event) -> Option<PoolEvent> {
        let data = &event.data;
        let read = match event.kind.as_str() {
            EV_POOL_STARTED => Deserialize::deserialize(data).map(PoolEvent::Started),
            EV_POOL_WORKERS => Deserialize::deserialize(data).map(PoolEvent::Workers),
            EV_POOL_WORKER => Deserialize::deserialize(data).map(PoolEvent::Worker),
            EV_POOL_STOPPED => Deserialize::deserialize(data).map(PoolEvent::Stopped),
            EV_POOL_PLANNING => Deserialize::deserialize(data).map(PoolEvent::Planning),
            EV_POOL_PLANNED => Deserialize::deserialize(data).map(PoolEvent::Planned),
            EV_POOL_ADMITTED => Deserialize::deserialize(data).map(PoolEvent::Admitted),
            EV_POOL_DRIFT => Deserialize::deserialize(data).map(PoolEvent::Drift),
            EV_POOL_HIGH_RISK => Deserialize::deserialize(data).map(PoolEvent::HighRisk),
            EV_POOL_DISK => Deserialize::deserialize(data).map(PoolEvent::DiskSpace),
            _ => return None,
        };
        read.ok()
    }

    /// The repository and item the event is about, for the kinds that are about one item.
    pub fn item(&self) -> Option<(&str, u64)> {
        match self {
            PoolEvent::Worker(e) => Some((&e.repo, e.number)),
            PoolEvent::Planning(e) => Some((&e.repo, e.number)),
            PoolEvent::Planned(e) => Some((&e.repo, e.number)),
            PoolEvent::Admitted(e) => Some((&e.repo, e.number)),
            PoolEvent::Drift(e) => Some((&e.repo, e.number)),
            PoolEvent::Started(_)
            | PoolEvent::Workers(_)
            | PoolEvent::Stopped(_)
            | PoolEvent::HighRisk(_)
            | PoolEvent::DiskSpace(_) => None,
        }
    }

    /// The event's kind and payload, to record.
    pub fn write(&self) -> Result<(&'static str, Value)> {
        let (kind, data) = match self {
            PoolEvent::Started(e) => (EV_POOL_STARTED, serde_json::to_value(e)),
            PoolEvent::Workers(e) => (EV_POOL_WORKERS, serde_json::to_value(e)),
            PoolEvent::Worker(e) => (EV_POOL_WORKER, serde_json::to_value(e)),
            PoolEvent::Stopped(e) => (EV_POOL_STOPPED, serde_json::to_value(e)),
            PoolEvent::Planning(e) => (EV_POOL_PLANNING, serde_json::to_value(e)),
            PoolEvent::Planned(e) => (EV_POOL_PLANNED, serde_json::to_value(e)),
            PoolEvent::Admitted(e) => (EV_POOL_ADMITTED, serde_json::to_value(e)),
            PoolEvent::Drift(e) => (EV_POOL_DRIFT, serde_json::to_value(e)),
            PoolEvent::HighRisk(e) => (EV_POOL_HIGH_RISK, serde_json::to_value(e)),
            PoolEvent::DiskSpace(e) => (EV_POOL_DISK, serde_json::to_value(e)),
        };
        Ok((kind, data?))
    }
}

/// A pool event as the log holds it: where, when, and what.
#[derive(Debug, Clone, PartialEq)]
pub struct Logged {
    pub seq: u64,
    pub ts_ms: u64,
    pub event: PoolEvent,
}

/// The pool events of `events`, in order, each read once; the rest, and any that can't be read,
/// are left out.
pub fn replay(events: &[Event]) -> Vec<Logged> {
    events
        .iter()
        .filter_map(|e| {
            PoolEvent::read(e).map(|event| Logged {
                seq: e.seq,
                ts_ms: e.ts_ms,
                event,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests;
