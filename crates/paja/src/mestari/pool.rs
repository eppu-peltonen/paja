//! A pool of workers: `paja run --every M --workers N`. One process keeps up to N workers busy, each
//! a `paja run --item` of its own (today's build, check, review and land loop for one item, in
//! its own Ahjo environment), so the workers share nothing but the home and its locks.
//!
//! The pool syncs Jono once for all workers, at the start, after a worker finishes and every M
//! minutes while a worker is free, and each tick hands every free worker the next item a run could
//! take ([`jono::runnable`]). The number of workers is the latest `pool.workers` event, so
//! `paja pool workers <N>` changes it while the pool runs. Every change of a worker is a `pool.worker`
//! event, and [`status`] rebuilds the pool from the log alone.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use serde::Serialize;
use serde_json::{json, Value};

use super::land::{turn_kind, EV_LANDING, EV_MERGING};
use super::plan::{blocked_by, judge_high_risk, overlap, text_basis, Plan};
use super::pool_events::{self as ev, Logged, PoolEvent, Stage};
pub use super::pool_events::{
    EV_POOL_ADMITTED, EV_POOL_DRIFT, EV_POOL_HIGH_RISK, EV_POOL_PLANNING, EV_POOL_STARTED,
    EV_POOL_STOPPED, EV_POOL_WORKER, EV_POOL_WORKERS,
};
use super::{progress, ReviewVerdict, EV_CHANGED, EV_LANDED, EV_ROUND, EV_STEP};
use crate::events::Event;
use crate::home::Home;
use crate::jono::{self, Status, WorkItem};

/// The most workers one pool runs.
pub const MAX_WORKERS: u32 = 32;

/// How often the pool looks at its workers and the worker count.
const TICK: Duration = Duration::from_millis(500);

/// How long [`Pool::stop_all`] waits for its workers after `stop now` before it ends the ones
/// still going: longer than a worker's own run takes to stop at once, so only a stuck one is
/// ended.
const STOP_GRACE: Duration = Duration::from_secs(30);

/// How long a planner told to stop now has to end its agent and exit before it is killed.
const PLANNER_GRACE: Duration = Duration::from_secs(5);

/// How long a `pool plan` may take before the pool ends it and counts the plan as failed, so a
/// hung planner can't hold up planning and admission.
const PLAN_LIMIT: Duration = Duration::from_secs(10 * 60);

/// How often a pool whose every worker is busy looks for items to plan ahead, so the next free
/// worker has its plan waiting. Less often than a tick: each look reads the queue under the
/// home lock.
const AHEAD_EVERY: Duration = Duration::from_secs(5);

/// [`AHEAD_EVERY`], or in debug builds `PAJA_TEST_AHEAD_MS`, so a test can watch several looks
/// go by without waiting seconds for each.
fn ahead_every() -> Duration {
    std::env::var("PAJA_TEST_AHEAD_MS")
        .ok()
        .filter(|_| cfg!(debug_assertions))
        .and_then(|ms| ms.parse().ok())
        .map_or(AHEAD_EVERY, Duration::from_millis)
}

pub struct PoolOptions<'a> {
    /// Any path inside the repository's main checkout.
    pub repo: &'a Path,
    /// The workers to start with (`--workers`).
    pub workers: u32,
    /// Sync again this many minutes after the last sync while a worker is free (`--every`).
    pub every: u64,
    /// Print each worker's report as JSON (`--json`) rather than text.
    pub json: bool,
}

/// One busy worker: the `paja run` working on its item.
struct Worker {
    number: u64,
    /// The plan the worker was admitted for.
    plan: Plan,
    /// The `pool.worker` event that started it.
    started_seq: u64,
    child: Child,
    stdin: Option<ChildStdin>,
    report: mpsc::Receiver<String>,
    /// The last event this worker's stage was read from: at first the `pool.worker` event that
    /// started it, as the item's steps after it are this worker's.
    seen_seq: u64,
    stage: Stage,
    step: Option<String>,
}

impl Worker {
    /// Pass a stop on to the worker's run, as Ctrl-C or a `stop` line did to the pool.
    fn tell(&mut self, line: &str) {
        if let Some(stdin) = self.stdin.as_mut() {
            let _ = writeln!(stdin, "{line}").and_then(|()| stdin.flush());
        }
    }
}

/// Run the pool until Ctrl-C (or a `stop` line) and its workers' current steps are done, or a
/// repository's git configuration is tampered with. Prints one value per finished item on
/// stdout, as `paja run --every` does, with its worker.
pub fn run(home: &Home, opts: PoolOptions<'_>) -> Result<()> {
    if opts.workers == 0 || opts.workers > MAX_WORKERS {
        bail!("--workers takes 1 to {MAX_WORKERS} workers");
    }
    let repo = std::path::absolute(opts.repo)?;
    let (name, base) = super::sync_queue_on(home, &repo)?;
    // The key the tamper lock uses for this checkout, read once: the pool looks for a tamper
    // stop on every tick without running git.
    let key = crate::ahjo::repo_key(&repo)?;
    // Under the home lock, as `paja pool status` probes it, so a probe never makes a starting
    // pool think another one runs.
    let pool_lock = {
        let _home = home.lock()?;
        home.try_pool_lock(&name)?
    };
    let Some(_pool) = pool_lock else {
        bail!(
            "a pool is already running for {name} (see `paja pool status`); change its workers \
             with `paja pool workers <N>`, or stop it first"
        );
    };
    // Chosen once, for every worker and planner and the pool's own triage: one that chose for
    // itself could run on the host after another ran in the sandbox.
    let backend = crate::sandbox::choose()?;
    crate::sandbox::pin(&backend);
    // Nobody confirms a pool: on the host it starts only by the person's choice, decided here
    // once for its workers, planners and triage.
    super::may_run_here(home, false, backend.why)?;
    record(home, &ev_workers(name.clone(), opts.workers))?;
    let started = ev::Started {
        repo: name.clone(),
        workers: Some(opts.workers),
        pid: Some(std::process::id()),
    };
    let since = record(home, &PoolEvent::Started(started))?.seq;
    progress(&format!(
        "pool of {name}: up to {} workers, {} (`paja pool workers <N>` changes it; Ctrl+C \
         stops)",
        opts.workers,
        backend.describe()
    ));
    let mut pool = Pool {
        home,
        repo: &repo,
        backend: &backend,
        name: &name,
        key: &key,
        opts: &opts,
        workers: BTreeMap::new(),
        planners: BTreeMap::new(),
        elsewhere: BTreeMap::new(),
        stopped: Vec::new(),
        since,
        high_risk: None,
        base,
        held_back: BTreeSet::new(),
        retry_failed_to: 0,
        retried: BTreeSet::new(),
        checking: None,
        check_started: None,
    };
    pool.read_high_risk();
    let outcome = pool.run();
    // A pool that ends on an error leaves no worker running unsupervised.
    if outcome.is_err() {
        pool.stop_all();
    }
    pool.end_planners();
    let stopped = ev::Stopped {
        repo: name.clone(),
        error: outcome.as_ref().err().map(|err| format!("{err:#}")),
    };
    record(home, &PoolEvent::Stopped(stopped))?;
    progress(&format!("pool of {name} stopped"));
    outcome
}

struct Pool<'a> {
    home: &'a Home,
    repo: &'a Path,
    /// Where workers and planners run agents and checks ([`crate::sandbox::pass_to`]).
    backend: &'a crate::sandbox::Choice,
    name: &'a str,
    /// The checkout's key in the tamper lock.
    key: &'a str,
    opts: &'a PoolOptions<'a>,
    workers: BTreeMap<u32, Worker>,
    /// The `pool plan` runs going, by item, with the seq they started after and when.
    planners: BTreeMap<u64, (Child, u64, Instant)>,
    /// Items another `paja pool plan` (one started by hand) was planning at the last tick, with
    /// when the pool first saw it: the pool waits for that plan instead of starting one, counts
    /// the item as being planned, isn't idle meanwhile, and stops waiting after `PLAN_LIMIT`.
    elsewhere: BTreeMap<u64, Instant>,
    /// Planners told `stop now`, with when, until they end or are killed.
    stopped: Vec<(Child, Instant)>,
    /// The seq of this pool's `pool.started`: a failed plan or a `pool.planning` before it is an
    /// earlier pool's (a good plan from before it is reused while its item's text is unchanged).
    since: u64,
    /// Main's `.paja/high-risk`, read at the start and at each sync, by which a plan made against
    /// an older one is judged again; `None` while it can't be read (a plan's own judgement holds).
    high_risk: Option<Vec<String>>,
    /// The commit of the default branch's tip the latest sync fetched: `.paja/high-risk` is read
    /// from it, as the sync read the labels and queue rules, never from a ref that can move.
    base: String,
    /// Items whose worker ended on an error: not handed out again until the next timed sync, as
    /// `paja run --every` waits after a failed pass.
    held_back: BTreeSet<u64>,
    /// Failed plans recorded at or before this seq are planned again: set at each timed sync,
    /// so a planner's passing error doesn't keep its item waiting for an idle pool.
    retry_failed_to: u64,
    /// The items planned again that way: once each per pool run, so a plan that keeps failing
    /// doesn't start a planner every sync.
    retried: BTreeSet<u64>,
    /// The usage check running on its own thread, if one is.
    checking: Option<std::thread::JoinHandle<Result<super::UsageCheck>>>,
    /// When the latest usage check started.
    check_started: Option<Instant>,
}

impl Pool<'_> {
    #[expect(clippy::too_many_lines, reason = "split: stops, reap, sync, admit")]
    fn run(&mut self) -> Result<()> {
        let every = Duration::from_secs(self.opts.every.saturating_mul(60));
        // The first sync was the one that named the repository.
        let mut last_sync = Instant::now();
        let mut last_ahead = Instant::now();
        let mut need_sync = false;
        let mut said_idle = false;
        let mut said_paused: Option<u64> = None;
        let mut forwarded = 0;
        let mut fatal: Option<anyhow::Error> = None;
        let mut told_fatal = false;
        loop {
            let level = crate::platform::interrupts();
            if level > forwarded {
                let line = if level >= 2 { "stop now" } else { "stop" };
                for worker in self.workers.values_mut() {
                    worker.tell(line);
                }
                forwarded = level;
            }
            let done: Vec<u32> = self
                .workers
                .iter_mut()
                .filter_map(|(&n, worker)| {
                    (!matches!(worker.child.try_wait(), Ok(None))).then_some(n)
                })
                .collect();
            for n in done {
                if let Some(worker) = self.workers.remove(&n) {
                    self.finish(n, worker)?;
                    need_sync = true;
                }
            }
            let events = self.home.events().read_all()?;
            // A worker's run that found the repository's git configuration changed recorded a
            // tamper stop: no worker may run git or gh there again, so all of them stop now.
            if fatal.is_none() && tampered(&events, self.key) {
                let err = crate::ahjo::ensure_untampered(self.home, self.repo)
                    .err()
                    .unwrap_or_else(|| anyhow::anyhow!("a worker's run stopped on a tamper"));
                fatal = Some(err);
            }
            // However the pool learnt of it (this check, or its own sync refusing), every worker
            // is told once.
            if fatal.is_some() && !told_fatal {
                for worker in self.workers.values_mut() {
                    worker.tell("stop now");
                }
                told_fatal = true;
            }
            let stopping = level > 0 || fatal.is_some();
            if stopping {
                // A plan is only worth having for a worker that may start. Stopped before they
                // are reaped, so one that the same Ctrl-C ended isn't counted as failed.
                self.stop_planners();
            }
            self.reap_planners()?;
            reap_stopped(&mut self.stopped, PLANNER_GRACE);
            if stopping && self.workers.is_empty() {
                return fatal.map_or(Ok(()), Err);
            }
            self.follow_stages(&events)?;
            if !stopping {
                let target =
                    target_workers(&ev::replay(&events), self.name).unwrap_or(self.opts.workers);
                let free = (target as usize).saturating_sub(self.workers.len());
                // The usage window is the account's: until it resets, no worker or planner starts.
                let pause = pause_why(&events, self.name, crate::events::now_ms());
                let paused = pause.as_ref().map(|(ms, _)| *ms);
                if let (Some((ms, why)), true) = (&pause, said_paused != paused) {
                    progress(&format!(
                        "starting nothing until {}: {why}",
                        super::format_utc(*ms)
                    ));
                }
                said_paused = paused;
                // Only a session tells Paja how much of the window is used, and a window can be
                // reset early: while paused, check it now and then, so the pool goes on as soon as
                // the window allows.
                self.reap_usage_check();
                if paused.is_some()
                    && super::usage::usage_check_due(&events, crate::events::now_ms())
                {
                    self.start_usage_check();
                }
                if free > 0 && paused.is_none() {
                    let timed = last_sync.elapsed() >= every;
                    if need_sync || timed {
                        need_sync = false;
                        last_sync = Instant::now();
                        said_idle = false;
                        if timed {
                            self.held_back.clear();
                            self.retry_failed_to = events.last().map_or(0, |e| e.seq);
                        }
                        match super::sync_queue_on(self.home, self.repo) {
                            Ok((_, base)) => {
                                self.base = base;
                                self.read_high_risk();
                            }
                            // The next tick tells the workers and stops, after the usual sleep.
                            Err(err) if super::is_fatal(&err) => fatal = Some(err),
                            Err(err) => self.say_error(&err),
                        }
                    }
                }
                // With every worker busy, the next items are planned ahead now and then: only when
                // the next worker to end frees one (not while `pool workers` shrinks the pool), and
                // not while as many plans are on their way as the pool has workers.
                // (`pool workers 0` leaves no worker busy, and nothing to plan ahead for.)
                let ahead = !self.workers.is_empty()
                    && self.workers.len() == target as usize
                    && self.planners.len() + self.elsewhere.len() < target as usize
                    && last_ahead.elapsed() >= ahead_every();
                if (free > 0 || ahead) && paused.is_none() && fatal.is_none() {
                    // A look of either kind plans ahead too, so the next is AHEAD_EVERY later.
                    last_ahead = Instant::now();
                    let admitted = self.admit(free, target as usize)?;
                    if admitted == 0
                        && self.workers.is_empty()
                        && self.planners.is_empty()
                        && self.elsewhere.is_empty()
                        && !said_idle
                    {
                        said_idle = true;
                        self.idle()?;
                    }
                }
            }
            std::thread::sleep(TICK);
        }
    }

    /// Hand up to `free` workers the next items a run could take whose files don't overlap a
    /// running item's, planning each first, and plan ahead for a pool of `target` workers.
    /// Returns how many started.
    #[expect(clippy::too_many_lines, reason = "split: choose, plan, start workers")]
    fn admit(&mut self, free: usize, target: usize) -> Result<usize> {
        let busy: BTreeSet<u64> = self.workers.values().map(|worker| worker.number).collect();
        let next: Vec<WorkItem> = match jono::runnable(self.home, self.name) {
            Ok(items) => items,
            Err(err) => {
                self.say_error(&err);
                return Ok(0);
            }
        };
        let (home, name) = (self.home, self.name);
        // Probed before the log is read, as `reap` does. A probe that can't read the lock
        // counts as free: the pool's own planner then says what is wrong.
        let queued: BTreeSet<u64> = next.iter().map(|item| item.number).collect();
        keep_waiting(&mut self.elsewhere, &queued, |n| {
            home.plan_held(name, n).unwrap_or(false)
        });
        let events = self.home.events().read_all()?;
        let at = plans_at(&events, self.name, self.since);
        let failed = failed_of(&at, self.retry_failed_to);
        let mut plans: BTreeMap<u64, Plan> =
            at.into_iter().map(|(n, (_, plan))| (n, plan)).collect();
        if let Some(high_risk) = &self.high_risk {
            judge_again(&mut plans, high_risk);
        }
        for number in give_up(&mut self.elsewhere, &plans, PLAN_LIMIT) {
            let why = format!(
                "the other `paja pool plan {number}` took longer than {} minutes",
                PLAN_LIMIT.as_secs() / 60
            );
            // Seen by this tick's choice too, so the item isn't planned again at once.
            let failed = self.plan_failed(number, &why)?;
            plans.insert(number, failed);
        }
        let retry: BTreeSet<u64> = failed
            .into_iter()
            .filter(|n| !self.retried.contains(n))
            .collect();
        for number in &retry {
            plans.remove(number);
        }
        // A waiting item an earlier run left on its branch holds that branch's files too, as it
        // will once it runs. Only compared by: what is recorded and stored is its own plan.
        let held = waiting_now(&events, self.name, &plans);
        let queue: Vec<u64> = next
            .iter()
            .map(|item| item.number)
            .filter(|n| !busy.contains(n) && !self.held_back.contains(n))
            .collect();
        // A running worker also holds the files its checked rounds have touched, not only its plan's.
        let worker_plans = workers_now(
            &events,
            self.name,
            self.workers
                .values()
                .map(|worker| (worker.started_seq, &worker.plan)),
        );
        let running: Vec<&Plan> = worker_plans.values().collect();
        let planning: BTreeSet<u64> = self
            .planners
            .keys()
            .chain(self.elsewhere.keys())
            .copied()
            .collect();
        let in_flight = self.planners.len() + self.elsewhere.len();
        // At most as many plans at once as there are free workers to use them.
        let room = free.saturating_sub(in_flight);
        let (chosen, mut to_plan) = choose(&queue, &held, &running, &planning, free, room);
        if free == 0 {
            to_plan = plan_ahead(&queue, &held, &running, &planning, in_flight, target);
        }
        // Recorded and kept as the item's own plan, so `pool.admitted` and `pool.drift` say what
        // the planner named; the worker holds its earlier branch's files through `workers_now`.
        let chosen: Vec<Plan> = chosen
            .into_iter()
            .map(|plan| plans.get(&plan.number).unwrap_or(plan).clone())
            .collect();
        for number in to_plan {
            if retry.contains(&number) {
                self.retried.insert(number);
            }
            self.start_planner(number)?;
        }
        let mut started = 0;
        for plan in chosen {
            let Some(item) = next.iter().find(|item| item.number == plan.number) else {
                continue;
            };
            let worker = (1..).find(|n| !self.workers.contains_key(n)).unwrap_or(1);
            let starting = worker_change(self.name, worker, item.number, Stage::Starting, None);
            let start = record(self.home, &PoolEvent::Worker(starting))?;
            let admitted = ev::Admitted {
                repo: self.name.to_string(),
                number: item.number,
                worker,
                paths: plan.paths.clone(),
                source: plan.source.clone(),
                high_risk: plan.high_risk,
                error: plan.error.clone(),
            };
            record(self.home, &PoolEvent::Admitted(admitted))?;
            match spawn(self.repo, self.backend, worker, item.number) {
                Ok((child, stdin, report)) => {
                    progress(&format!("worker {worker}: #{} {}", item.number, item.title));
                    self.workers.insert(
                        worker,
                        Worker {
                            number: item.number,
                            plan: plan.clone(),
                            started_seq: start.seq,
                            child,
                            stdin,
                            report,
                            seen_seq: start.seq,
                            stage: Stage::Starting,
                            step: None,
                        },
                    );
                    started += 1;
                }
                Err(err) => {
                    let mut done = worker_change(self.name, worker, item.number, Stage::Done, None);
                    done.outcome = Some("error".to_string());
                    done.error = Some(format!("{err:#}"));
                    record(self.home, &PoolEvent::Worker(done))?;
                    self.held_back.insert(item.number);
                    self.say_error(&err);
                }
            }
        }
        Ok(started)
    }

    /// Read main's `.paja/high-risk` again, as the workers' runs and planners do, at the start and
    /// after each sync, from the commit that sync fetched: no more network. One that can't be
    /// read is said, and the list read last holds (the plans' own judgement, before any read has
    /// worked) until a later sync reads it.
    fn read_high_risk(&mut self) {
        let before = self.high_risk.clone();
        let read = high_risk_at(self.repo, &self.base);
        if let Some(said) = take_list(&mut self.high_risk, read) {
            progress(&format!(
                "{said}; check that {} on the default branch is a plain text file",
                super::HIGH_RISK_FILE
            ));
        } else if let Some(paths) = self.high_risk.clone().filter(|_| self.high_risk != before) {
            // Recorded, so `paja pool status` judges plans by the same list.
            let (repo, base) = (self.name.to_string(), self.base.clone());
            let read = ev::HighRisk { repo, base, paths };
            if let Err(err) = record(self.home, &PoolEvent::HighRisk(read)) {
                self.say_error(&err);
            }
        }
    }

    /// Plan item `number` in a `paja pool plan` of its own, so the pool's ticks go on meanwhile.
    /// A plan of the item already running (one started by hand) is left to finish: the pool
    /// takes the plan it records, and starts none of its own meanwhile.
    fn start_planner(&mut self, number: u64) -> Result<()> {
        if self.home.plan_held(self.name, number).unwrap_or(false) {
            if let std::collections::btree_map::Entry::Vacant(seen) = self.elsewhere.entry(number) {
                seen.insert(Instant::now());
                // Recorded, so `paja pool status` says the item is being planned.
                record(self.home, &ev_planning(self.name, number))?;
                progress(&format!(
                    "#{number} is being planned by another `paja pool plan`; using its plan"
                ));
            }
            return Ok(());
        }
        let at = record(self.home, &ev_planning(self.name, number))?.seq;
        progress(&format!("planning which files #{number} touches"));
        match spawn_planner(self.repo, self.backend, number) {
            Ok(child) => {
                self.planners.insert(number, (child, at, Instant::now()));
            }
            Err(err) => {
                self.plan_failed(number, &format!("{err:#}"))?;
            }
        }
        Ok(())
    }

    /// Free the plans that ended; one that ended without recording a plan failed.
    fn reap_planners(&mut self) -> Result<()> {
        for (number, why) in reap(
            self.home,
            self.name,
            &mut self.planners,
            &mut self.elsewhere,
            PLAN_LIMIT,
            PLANNER_GRACE,
        )? {
            self.plan_failed(number, &why)?;
        }
        Ok(())
    }

    /// Record a failed plan, which the pool admits only to an otherwise idle pool.
    fn plan_failed(&mut self, number: u64, error: &str) -> Result<Plan> {
        progress(&format!(
            "could not plan #{number} ({error}); it runs only when no other worker is busy"
        ));
        let failed = Plan {
            repo: self.name.to_string(),
            number,
            paths: Vec::new(),
            source: "failed".to_string(),
            high_risk: false,
            basis: None,
            error: Some(error.to_string()),
        };
        record(self.home, &PoolEvent::Planned(failed.clone()))?;
        Ok(failed)
    }

    /// End the plans going: they are read-only, and an item left unplanned is planned again. Each
    /// is told `stop now`, which ends its agent and records no plan, and is killed if it still
    /// runs [`PLANNER_GRACE`] later: on a later tick ([`reap_stopped`]), or when the pool
    /// ends ([`Pool::end_planners`]), so the pool never waits on one while workers need it.
    fn stop_planners(&mut self) {
        for (_, (mut child, _, _)) in std::mem::take(&mut self.planners) {
            tell_planner(&mut child);
            self.stopped.push((child, Instant::now()));
        }
    }

    /// Stop every planner and wait for each to end, up to [`PLANNER_GRACE`]: the pool is ending,
    /// and leaves none running unsupervised.
    fn end_planners(&mut self) {
        self.stop_planners();
        let deadline = Instant::now() + PLANNER_GRACE;
        while !self.stopped.is_empty() && Instant::now() < deadline {
            reap_stopped(&mut self.stopped, PLANNER_GRACE);
            std::thread::sleep(Duration::from_millis(100));
        }
        reap_stopped(&mut self.stopped, Duration::ZERO);
    }

    /// Record each step a busy worker's run started since the last tick.
    fn follow_stages(&mut self, events: &[Event]) -> Result<()> {
        for (&n, worker) in self.workers.iter_mut() {
            follow_worker(self.home, self.name, n, worker, events)?;
        }
        Ok(())
    }

    /// A worker's run is over: print its report and free the worker.
    fn finish(&mut self, n: u32, mut worker: Worker) -> Result<()> {
        let status = worker.child.wait().ok();
        // The steps it started since the last tick, landing included, before it is done.
        let events = self.home.events().read_all()?;
        follow_worker(self.home, self.name, n, &mut worker, &events)?;
        let out = worker
            .report
            .recv_timeout(Duration::from_secs(10))
            .unwrap_or_default();
        let mut report: Value = serde_json::from_str(out.trim()).unwrap_or_else(|_| {
            json!({
                "error": format!(
                    "worker {n}'s run of #{} ended ({}) without a report",
                    worker.number,
                    status.map_or("unknown".to_string(), |s| s.to_string())
                )
            })
        });
        let outcome = if report.get("error").is_some() {
            "error".to_string()
        } else {
            report["outcome"].as_str().unwrap_or("unknown").to_string()
        };
        if outcome == "error" {
            self.held_back.insert(worker.number);
        }
        if let Some(drift) = drift(&events, self.name, n, &worker) {
            record(self.home, &PoolEvent::Drift(drift))?;
        }
        let mut done = worker_change(self.name, n, worker.number, Stage::Done, None);
        // Why it failed, so `paja pool status` and Paja Desk can say it, not only stderr.
        if outcome == "error" {
            done.error = report["error"].as_str().map(str::to_string);
        }
        // A run that found a usage window used up to its share started nothing and recorded
        // nothing: the pool keeps its hold, so it doesn't admit the item again every tick.
        if outcome == "paused" {
            done.resets_at = report["resets_at"].as_u64();
            done.why = report["why"].as_str().map(str::to_string);
        }
        done.outcome = Some(outcome);
        record(self.home, &PoolEvent::Worker(done))?;
        if let Some(fields) = report.as_object_mut() {
            fields.insert("worker".to_string(), json!(n));
            fields
                .entry("number".to_string())
                .or_insert(json!(worker.number));
        }
        if self.opts.json {
            let report = crate::events::compat::with_old_keys(report);
            crate::platform::print_line(format_args!("{report}"));
        } else {
            crate::platform::print_line(describe_report(n, worker.number, &report));
        }
        Ok(())
    }

    /// Start a usage check ([`check_usage_on`]) on a thread of its own, so the pool's ticks
    /// (workers, stops, Ctrl-C) go on while it runs, unless one is running or started in the last
    /// minute (a backstop for a check that couldn't even be recorded).
    fn start_usage_check(&mut self) {
        let recent = self
            .check_started
            .is_some_and(|at| at.elapsed() < USAGE_CHECK_RETRY);
        if self.checking.is_some() || recent {
            return;
        }
        progress("checking the usage window, which may have been reset early");
        self.check_started = Some(Instant::now());
        let (home, repo) = (self.home.clone(), self.repo.to_path_buf());
        let (name, base) = (self.name.to_string(), self.base.clone());
        self.checking = Some(std::thread::spawn(move || {
            check_usage_on(&home, &name, &repo, &base)
        }));
    }

    /// Say what a usage check that ended found.
    fn reap_usage_check(&mut self) {
        if !self.checking.as_ref().is_some_and(|c| c.is_finished()) {
            return;
        }
        let Some(checking) = self.checking.take() else {
            return;
        };
        // The log this tick read may predate the check's record: no new check for a while.
        self.check_started = Some(Instant::now());
        let found = checking
            .join()
            .unwrap_or_else(|_| Err(anyhow::anyhow!("the usage check's thread panicked")));
        match found {
            Ok(check) => match check.hold {
                Some(hold) => progress(&format!(
                    "the usage window still holds new work: {}",
                    hold.why
                )),
                None => progress("the usage window allows work again; starting the queue"),
            },
            // Recorded in the log with its error; not the pool's error, which would stop
            // nothing: the pause holds and the next check waits its turn.
            Err(err) => progress(&format!(
                "checking the usage window failed, so the pause holds: {err:#}"
            )),
        }
    }

    /// Nothing to start and no worker busy: the time for the daily triage, as for `--every`.
    fn idle(&mut self) -> Result<()> {
        if let Some(waiting) = jono::waiting(self.home, self.name)? {
            progress(&format!("nothing is ready: {waiting}"));
        }
        match super::triage_if_due(self.home, self.repo) {
            Ok(Some(report)) => {
                if self.opts.json {
                    crate::platform::print_line(json!({ "outcome": "triage", "triage": report }));
                } else {
                    crate::platform::print_line(format_args!(
                        "triage: {}",
                        serde_json::to_string(&report)?
                    ));
                }
            }
            Ok(None) => {}
            Err(err) if super::is_fatal(&err) => return Err(err),
            // Tagged, so a reader of the pool's lines can tell it from a worker's error.
            Err(err) if self.opts.json => {
                crate::platform::print_line(
                    json!({ "outcome": "triage", "error": format!("{err:#}") }),
                );
            }
            Err(err) => self.say_error(&err),
        }
        let minutes = self.opts.every;
        progress(&format!(
            "nothing to do right now; checking again in {minutes} minute{} (Ctrl+C stops)",
            if minutes == 1 { "" } else { "s" }
        ));
        Ok(())
    }

    /// Stop every worker's run at once and wait for it to end.
    fn stop_all(&mut self) {
        for worker in self.workers.values_mut() {
            worker.tell("stop now");
        }
        self.stop_planners();
        stop_children(
            self.workers.values_mut().map(|worker| &mut worker.child),
            STOP_GRACE,
        );
        self.workers.clear();
    }

    fn say_error(&self, err: &anyhow::Error) {
        if self.opts.json {
            crate::platform::print_line(json!({ "error": format!("{err:#}") }));
        } else {
            crate::platform::print_line(format_args!("error: {err:#}"));
        }
    }
}

/// Wait for `children`, told to stop, to end, up to `grace` in all, then end the ones still
/// going, so a run that never ends can't hang the pool.
fn stop_children<'c>(children: impl Iterator<Item = &'c mut Child>, grace: Duration) {
    let mut children: Vec<&mut Child> = children.collect();
    let deadline = Instant::now() + grace;
    loop {
        children.retain_mut(|child| matches!(child.try_wait(), Ok(None)));
        if children.is_empty() || Instant::now() >= deadline {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    for child in children {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Forget the stopped planners in `stopped` that ended, and kill ([`crate::platform::kill_tree`])
/// the ones still going `grace` after they were told to stop. A planner ends its own agent on
/// `stop now`; this is for one wedged before it could.
fn reap_stopped(stopped: &mut Vec<(Child, Instant)>, grace: Duration) {
    stopped.retain_mut(|(child, told)| {
        if !matches!(child.try_wait(), Ok(None)) {
            return false;
        }
        if told.elapsed() < grace {
            return true;
        }
        crate::platform::kill_tree(child);
        let _ = child.wait();
        false
    });
}

/// Keep waiting in `elsewhere` only on items still queued whose other plan still holds its lock.
fn keep_waiting(
    elsewhere: &mut BTreeMap<u64, Instant>,
    queued: &BTreeSet<u64>,
    held: impl Fn(u64) -> bool,
) {
    elsewhere.retain(|&n, _| queued.contains(&n) && held(n));
}

/// Take out of `elsewhere` the items waited on for longer than `limit`, and return the ones
/// whose plan failed for it: not one the other plan recorded just now, before letting go.
fn give_up(
    elsewhere: &mut BTreeMap<u64, Instant>,
    plans: &BTreeMap<u64, Plan>,
    limit: Duration,
) -> Vec<u64> {
    let gone: Vec<u64> = elsewhere
        .iter()
        .filter(|(_, seen)| seen.elapsed() > limit)
        .map(|(&n, _)| n)
        .collect();
    for number in &gone {
        elsewhere.remove(number);
    }
    gone.into_iter()
        .filter(|n| !plans.get(n).is_some_and(|plan| plan.source != "failed"))
        .collect()
}

/// Take out of `planners` the plans that ended, ending first any going longer than `limit`, and
/// return each that recorded no plan with why. A plan killed for its time may still have
/// recorded one in the instant before, which counts like any other.
fn reap(
    home: &Home,
    repo: &str,
    planners: &mut BTreeMap<u64, (Child, u64, Instant)>,
    elsewhere: &mut BTreeMap<u64, Instant>,
    limit: Duration,
    grace: Duration,
) -> Result<Vec<(u64, String)>> {
    let overdue = end_overdue(planners, limit, grace);
    let ended: Vec<(u64, u64)> = planners
        .iter_mut()
        .filter_map(|(&n, (child, at, _))| {
            (!matches!(child.try_wait(), Ok(None))).then_some((n, *at))
        })
        .collect();
    if ended.is_empty() {
        return Ok(Vec::new());
    }
    // Probed before the log is read: a plan by another `paja pool plan` is recorded before
    // its lock is let go, so one that let go meanwhile is in the log read after.
    let held: BTreeSet<u64> = ended
        .iter()
        .filter(|(n, _)| home.plan_held(repo, *n).unwrap_or(false))
        .map(|(n, _)| *n)
        .collect();
    // The plan may have been recorded after this tick read the log.
    let events = home.events().read_all()?;
    let mut failed = Vec::new();
    for (number, at) in ended {
        let kept = planners.remove(&number);
        let planned = events.iter().filter(|e| e.seq > at).any(|e| {
            matches!(PoolEvent::read(e), Some(PoolEvent::Planned(plan))
                if plan.repo == repo && plan.number == number)
        });
        if planned {
            continue;
        }
        drop(kept);
        // Refused because another plan of the item is running (one started by hand): that one
        // records the plan, so the pool waits for it as it does when it finds the lock held
        // before starting a planner, under the same rules and time limit.
        if !overdue.contains(&number) && held.contains(&number) {
            elsewhere.entry(number).or_insert_with(Instant::now);
            continue;
        }
        let why = if overdue.contains(&number) {
            format!(
                "the plan of #{number} took longer than {} minutes",
                limit.as_secs() / 60
            )
        } else {
            format!("the plan of #{number} ended without one")
        };
        failed.push((number, why));
    }
    Ok(failed)
}

/// End the planners in `planners` that have run longer than `limit`, and return their items,
/// ended or not. One still going is told `stop now` on each tick, and killed once it has run
/// `grace` past the limit, so the pool never waits on it. They stay in the map, for [`reap`] to
/// take out once they have ended.
fn end_overdue(
    planners: &mut BTreeMap<u64, (Child, u64, Instant)>,
    limit: Duration,
    grace: Duration,
) -> Vec<u64> {
    let mut overdue = Vec::new();
    for (&number, (child, _, started)) in planners.iter_mut() {
        let age = started.elapsed();
        if age <= limit {
            continue;
        }
        overdue.push(number);
        if matches!(child.try_wait(), Ok(None)) {
            if age > limit + grace {
                crate::platform::kill_tree(child);
                let _ = child.wait();
            } else {
                tell_planner(child);
            }
        }
    }
    overdue
}

/// Record each step worker `n`'s run started after the last one read, in order, as the worker's
/// stage and step.
fn follow_worker(
    home: &Home,
    repo: &str,
    n: u32,
    worker: &mut Worker,
    events: &[Event],
) -> Result<()> {
    let steps: Vec<&Event> = events
        .iter()
        .filter(|e| {
            e.seq > worker.seen_seq
                && e.kind == EV_STEP
                && e.data["repo"] == repo
                && e.data["number"] == worker.number
        })
        .collect();
    for step in steps {
        worker.seen_seq = step.seq;
        let role = step.data["role"].as_str().unwrap_or("unknown").to_string();
        let stage = stage_of(&role);
        if worker.stage != stage || worker.step.as_deref() != Some(role.as_str()) {
            let change = worker_change(repo, n, worker.number, stage, Some(&role));
            record(home, &PoolEvent::Worker(change))?;
            worker.stage = stage;
            worker.step = Some(role);
        }
    }
    Ok(())
}

/// With every worker busy, the items of the runnable `queue` to start planning, so that the first
/// `target` items a worker that frees could take, in queue order, have a plan ready or on its way.
/// One that would still wait whichever one worker ends (two `running` workers block it: an overlap
/// or a failed plan) isn't counted among them; one that a single worker blocks
/// counts, though another worker may end first and plan its next item then. A look scans at most
/// twice `target` items, so items that wait on each other never get the whole queue planned, and at
/// most `target` plans run at once, counting the `in_flight` ones.
fn plan_ahead(
    queue: &[u64],
    plans: &BTreeMap<u64, Plan>,
    running: &[&Plan],
    planning: &BTreeSet<u64>,
    in_flight: usize,
    target: usize,
) -> Vec<u64> {
    let mut covered = 0;
    let mut to_plan = Vec::new();
    for number in queue.iter().take(2 * target) {
        if covered >= target || in_flight + to_plan.len() >= target {
            break;
        }
        if planning.contains(number) {
            covered += 1;
            continue;
        }
        match plans.get(number) {
            None => {
                to_plan.push(*number);
                covered += 1;
            }
            Some(plan) => {
                let blocking = running
                    .iter()
                    .filter(|worker| blocked_by(plan, &[worker]).is_some())
                    .count();
                if blocking < 2 {
                    covered += 1;
                }
            }
        }
    }
    to_plan
}

/// The items to admit this tick and the ones to start planning, from the runnable `queue` in
/// order. An item is admitted only once every item before it has a plan, so a plan that
/// finishes first never puts a later item ahead of an earlier one; an item whose plan overlaps
/// a `running` plan, or one admitted before it in the same tick, is skipped and the next that
/// doesn't overlap is admitted instead. At most `free` are admitted and `room` plans started.
fn choose<'p>(
    queue: &[u64],
    plans: &'p BTreeMap<u64, Plan>,
    running: &[&'p Plan],
    planning: &BTreeSet<u64>,
    free: usize,
    room: usize,
) -> (Vec<&'p Plan>, Vec<u64>) {
    let mut chosen: Vec<&Plan> = Vec::new();
    let mut to_plan = Vec::new();
    let mut unplanned_before = false;
    for number in queue {
        // An item being planned again has only its old, failed plan: it waits for the new one.
        let plan = plans.get(number).filter(|_| !planning.contains(number));
        match plan {
            None => {
                unplanned_before = true;
                if !planning.contains(number) && to_plan.len() < room {
                    to_plan.push(*number);
                }
            }
            Some(_) if unplanned_before || chosen.len() >= free => {}
            Some(plan) => {
                let mut busy: Vec<&Plan> = running.to_vec();
                busy.extend(chosen.iter().copied());
                if blocked_by(plan, &busy).is_none() {
                    chosen.push(plan);
                }
            }
        }
    }
    (chosen, to_plan)
}

/// The plan of each item of `repo` a pool that started at `since` admits it on, with the seq
/// it was recorded at: the item's latest plan, if it is a plan of the item as it is now. A plan
/// records the item's title and text it read (`basis`), so one made of older text (an edited
/// `Touches:` line, or a sync that recorded the edit while the plan ran) is no plan, and the
/// item is planned again; a `work.changed` of only its link or priority leaves the plan be. A
/// plan from before `since` (an earlier pool run, or a `paja pool plan` by hand) is reused, but
/// not one that failed, which a new pool run tries again, nor one without a `basis` (an older
/// release's), which holds only for the run that made it and until its item next changes.
fn plans_at(events: &[Event], repo: &str, since: u64) -> BTreeMap<u64, (u64, Plan)> {
    // Work events of an older release name no repository: they are the legacy one's.
    let legacy = jono::legacy_repo(events, repo);
    // Per item: its title and text now, and the seq they last changed at.
    let mut text: BTreeMap<u64, (&str, &str, u64)> = BTreeMap::new();
    let mut latest: BTreeMap<u64, (u64, Plan)> = BTreeMap::new();
    for e in events {
        if let Some(PoolEvent::Planned(plan)) = PoolEvent::read(e) {
            if plan.repo == repo {
                latest.insert(plan.number, (e.seq, plan));
            }
            continue;
        }
        let kind = e.kind.as_str();
        if kind != jono::EV_CHANGED && kind != jono::EV_IMPORTED {
            continue;
        }
        let belongs = jono::event_repo(e, legacy) == repo;
        let Some(number) = e.data["number"].as_u64().filter(|_| belongs) else {
            continue;
        };
        let now = (
            e.data["title"].as_str().unwrap_or_default(),
            e.data["body"].as_str().unwrap_or_default(),
        );
        // A change of an item never imported is nothing, as in Jono's replay.
        let applies = kind == jono::EV_IMPORTED || text.contains_key(&number);
        let differs = text.get(&number).is_none_or(|(t, b, _)| (*t, *b) != now);
        if applies && differs {
            text.insert(number, (now.0, now.1, e.seq));
        }
    }
    latest.retain(|number, (seq, plan)| {
        let (now, changed) = text
            .get(number)
            .map_or((None, 0), |(t, b, at)| (Some(text_basis(t, b)), *at));
        let fits = match &plan.basis {
            Some(basis) => now.as_ref() == Some(basis),
            None => changed < *seq,
        };
        // A failed plan is tried again by a new pool run.
        fits && ((plan.source != "failed" && plan.basis.is_some()) || *seq > since)
    });
    latest
}

/// The `.paja/high-risk` list a pool of `repo` read last ([`EV_POOL_HIGH_RISK`]), if any.
fn high_risk_read(pool: &[Logged], repo: &str) -> Option<Vec<String>> {
    pool.iter().rev().find_map(|e| match &e.event {
        PoolEvent::HighRisk(read) if read.repo == repo => Some(read.paths.clone()),
        _ => None,
    })
}

/// `.paja/high-risk` as commit `base` (a sync's fetched tip of main) has it. No file is an
/// empty list.
fn high_risk_at(repo: &Path, base: &str) -> Result<Vec<String>> {
    let text = super::read_from_base(repo, base, super::HIGH_RISK_FILE)?;
    Ok(super::lines(&text.unwrap_or_default()))
}

/// Take a list just `read` into `list`, or keep the one read last when the read failed: then
/// what to say, naming the list the plans are judged by meanwhile.
fn take_list(list: &mut Option<Vec<String>>, read: Result<Vec<String>>) -> Option<String> {
    match read {
        Ok(read) => {
            *list = Some(read);
            None
        }
        Err(err) => Some(format!(
            "couldn't read main's .paja/high-risk ({err:#}); plans are judged by {} until a \
             later sync reads it",
            if list.is_some() {
                "the list read last"
            } else {
                "the list they were made with"
            }
        )),
    }
}

/// The plans [`plans_at`] gives, without their seqs.
fn current_plans(events: &[Event], repo: &str, since: u64) -> BTreeMap<u64, Plan> {
    plans_at(events, repo, since)
        .into_iter()
        .map(|(number, (_, plan))| (number, plan))
        .collect()
}

/// The running workers' plans, by item, each widened by the files its change has touched: every
/// path the plan doesn't already cover that a `run.changed` of its item since `begun` (the
/// worker's start) names, or the latest one from before it, since a resumed item keeps its branch
/// and its earlier rounds' files. A round records `run.changed` once its checks pass, so a worker
/// holds the files of its latest checked round; landing's merge and checks stay the backstop.
/// So a plan that guessed too few files still keeps out an item that would edit one its worker
/// edits. A failed plan is left as it is: it overlaps everything anyway.
fn workers_now<'p>(
    events: &[Event],
    repo: &str,
    workers: impl Iterator<Item = (u64, &'p Plan)>,
) -> BTreeMap<u64, Plan> {
    // One pass over the log: each item's `run.changed` events, in order.
    let mut changed: BTreeMap<u64, Vec<&Event>> = BTreeMap::new();
    for e in events
        .iter()
        .filter(|e| e.kind == EV_CHANGED && e.data["repo"] == repo)
    {
        if let Some(number) = e.data["number"].as_u64() {
            changed.entry(number).or_default().push(e);
        }
    }
    workers
        .map(|(begun, plan)| {
            let mut plan = plan.clone();
            if plan.source != "failed" {
                let of_item = changed.get(&plan.number).map_or(&[][..], Vec::as_slice);
                let before = of_item.iter().rev().find(|e| e.seq <= begun);
                let since = of_item.iter().filter(|e| e.seq > begun);
                for path in before
                    .into_iter()
                    .chain(since)
                    .flat_map(|e| e.data["paths"].as_array().cloned().unwrap_or_default())
                    .filter_map(|path| path.as_str().map(str::to_string))
                {
                    if !plan.paths.iter().any(|p| overlap(p, &path)) {
                        plan.paths.push(path);
                    }
                }
            }
            (plan.number, plan)
        })
        .collect()
}

/// The waiting items' plans, each widened as [`workers_now`] widens a worker's by its item's latest
/// `run.changed`: an item an earlier run left active resumes on its branch, whose files it then
/// edits beside whatever its plan names.
fn waiting_now(events: &[Event], repo: &str, plans: &BTreeMap<u64, Plan>) -> BTreeMap<u64, Plan> {
    workers_now(events, repo, plans.values().map(|plan| (u64::MAX, plan)))
}

/// Judge each plan's `high_risk` again by main's `.paja/high-risk` now, since one made before
/// the list last changed was judged by the old list. A failed plan stays as it is: it overlaps
/// everything anyway.
fn judge_again(plans: &mut BTreeMap<u64, Plan>, high_risk: &[String]) {
    for plan in plans.values_mut().filter(|plan| plan.source != "failed") {
        plan.high_risk = judge_high_risk(&plan.paths, high_risk);
    }
}

/// The items of `repo` whose current plan ([`plans_at`]) failed in the pool run that started at
/// `since` and was recorded at or before `to`: the ones to plan again. An item edited since its
/// plan failed has no current plan, so it is planned for the edit and keeps its retry.
#[cfg(test)]
fn failed_by(events: &[Event], repo: &str, since: u64, to: u64) -> BTreeSet<u64> {
    failed_of(&plans_at(events, repo, since), to)
}

/// The items of `plans` ([`plans_at`]) whose current plan failed and was recorded at or before
/// `to`.
fn failed_of(plans: &BTreeMap<u64, (u64, Plan)>, to: u64) -> BTreeSet<u64> {
    plans
        .iter()
        .filter(|(_, (seq, plan))| plan.source == "failed" && *seq <= to)
        .map(|(&number, _)| number)
        .collect()
}

/// The files worker `n`'s change touched, by its latest `run.changed`, that its plan didn't name:
/// the `pool.drift` to record, if any. A failed plan named nothing to drift from.
fn drift(events: &[Event], repo: &str, n: u32, worker: &Worker) -> Option<ev::Drift> {
    if worker.plan.source == "failed" {
        return None;
    }
    let changed = events.iter().rev().find(|e| {
        e.seq > worker.started_seq
            && e.kind == EV_CHANGED
            && e.data["repo"] == repo
            && e.data["number"] == worker.number
    })?;
    let outside: Vec<String> = changed.data["paths"]
        .as_array()?
        .iter()
        .filter_map(Value::as_str)
        .filter(|path| !worker.plan.paths.iter().any(|p| overlap(p, path)))
        .map(str::to_string)
        .collect();
    (!outside.is_empty()).then(|| ev::Drift {
        repo: repo.to_string(),
        number: worker.number,
        worker: n,
        outside,
        admitted: worker.plan.paths.clone(),
    })
}

/// Tell a planner to stop now: it ends its planning agent, with every process the agent
/// started, and exits.
fn tell_planner(child: &mut Child) {
    if let Some(stdin) = child.stdin.as_mut() {
        let _ = writeln!(stdin, "stop now").and_then(|()| stdin.flush());
    }
}

/// `paja pool plan <number>` as a child of the pool, reading `stop now` on stdin; its progress
/// lines go to the pool's stderr.
fn spawn_planner(repo: &Path, backend: &crate::sandbox::Choice, number: u64) -> Result<Child> {
    let exe = std::env::current_exe().context("finding the paja program to plan with")?;
    let mut cmd = crate::platform::command(exe);
    crate::sandbox::pass_to(backend, &mut cmd);
    // Only the pool stops a planner: a terminal's Ctrl-C would end it at once and leave its
    // agent, which runs in a process group of its own, going. A planner whose pool is gone
    // stops anyway, when its stdin closes.
    crate::platform::own_process_group(&mut cmd);
    let mut child = cmd
        .args(["--json", "pool", "plan", "--stop-on-stdin"])
        .arg(number.to_string())
        .arg("--repo")
        .arg(repo)
        .current_dir(repo)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("starting `paja pool plan {number}`"))?;
    if let Some(stderr) = child.stderr.take() {
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines() {
                let Ok(line) = line else { break };
                // Not `eprintln!`: on a closed stderr it panics, this thread stops reading,
                // and the child blocks once its stderr pipe is full.
                let _ = writeln!(std::io::stderr(), "plan #{number}: {line}");
            }
        });
    }
    Ok(child)
}

/// Start worker `worker`'s run of item `number`: `paja --json run --item <number>` in the checkout,
/// which skips the sync the pool did and reads `stop` lines on stdin. Its progress lines are
/// passed on to stderr with the worker in front; its report comes back on the channel.
fn spawn(
    repo: &Path,
    backend: &crate::sandbox::Choice,
    worker: u32,
    number: u64,
) -> Result<(Child, Option<ChildStdin>, mpsc::Receiver<String>)> {
    let exe = std::env::current_exe().context("finding the paja program to start a worker with")?;
    let mut cmd = crate::platform::command(exe);
    crate::sandbox::pass_to(backend, &mut cmd);
    let mut child = cmd
        .args(["--json", "run", "--yes", "--stop-on-stdin", "--worker"])
        .arg("--item")
        .arg(number.to_string())
        .arg("--repo")
        .arg(repo)
        .current_dir(repo)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("starting worker {worker}'s `paja run --item {number}`"))?;
    let stdin = child.stdin.take();
    if let Some(stderr) = child.stderr.take() {
        std::thread::spawn(move || {
            for line in BufReader::new(stderr).lines() {
                let Ok(line) = line else { break };
                // Not `eprintln!`: on a closed stderr it panics, this thread stops reading,
                // and the child blocks once its stderr pipe is full.
                let _ = writeln!(std::io::stderr(), "worker {worker} #{number}: {line}");
            }
        });
    }
    let (tx, rx) = mpsc::channel();
    if let Some(mut stdout) = child.stdout.take() {
        std::thread::spawn(move || {
            let mut out = String::new();
            let _ = stdout.read_to_string(&mut out);
            let _ = tx.send(out);
        });
    }
    Ok((child, stdin, rx))
}

/// The stage a run's step belongs to: `build` (building or fixing), `checks`, `review` or
/// `land` (waiting for CI and merging).
fn stage_of(role: &str) -> Stage {
    match role {
        "checks" => Stage::Checks,
        "ci" | "land" => Stage::Land,
        "re-review" => Stage::Review,
        role if role.starts_with("review") => Stage::Review,
        _ => Stage::Build,
    }
}

fn describe_report(worker: u32, number: u64, report: &Value) -> String {
    if let Some(error) = report["error"].as_str() {
        return format!("worker {worker}: #{number} error: {error}");
    }
    let outcome = report["outcome"].as_str().unwrap_or("finished");
    match report["pr"].as_str() {
        Some(pr) => format!("worker {worker}: #{number} {outcome} ({pr})"),
        None => format!("worker {worker}: #{number} {outcome}"),
    }
}

fn record(home: &Home, event: &PoolEvent) -> Result<Event> {
    let (kind, data) = event.write()?;
    let lock = home.lock()?;
    home.events().append(&lock, kind, data)
}

/// Worker `worker` of `repo` is at `stage` and `step` of item `number`; nothing more until done.
fn worker_change(
    repo: &str,
    worker: u32,
    number: u64,
    stage: Stage,
    step: Option<&str>,
) -> ev::WorkerChange {
    ev::WorkerChange {
        repo: repo.to_string(),
        worker,
        number,
        stage,
        step: step.map(str::to_string),
        outcome: None,
        error: None,
        resets_at: None,
        why: None,
    }
}

fn ev_workers(repo: String, workers: u32) -> PoolEvent {
    PoolEvent::Workers(ev::WorkerCount { repo, workers })
}

fn ev_planning(repo: &str, number: u64) -> PoolEvent {
    let repo = repo.to_string();
    PoolEvent::Planning(ev::Planning { repo, number })
}

/// Whether the latest tamper event for the checkout `key` is a stop, not a person's check.
fn tampered(events: &[Event], key: &str) -> bool {
    events
        .iter()
        .rev()
        .find(|e| {
            (e.kind == crate::ahjo::EV_TAMPERED || e.kind == crate::ahjo::EV_TAMPER_CHECKED)
                && e.data["repo"] == key
        })
        .is_some_and(|e| e.kind == crate::ahjo::EV_TAMPERED)
}

/// The worker count `repo`'s pool keeps: its latest `pool.workers`, or None when none was set.
fn target_workers(pool: &[Logged], repo: &str) -> Option<u32> {
    pool.iter().rev().find_map(|e| match &e.event {
        PoolEvent::Workers(count) if count.repo == repo => Some(count.workers),
        _ => None,
    })
}

/// What `paja pool workers` reports.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Workers {
    pub repo: String,
    /// The worker count the pool keeps; None when none was ever set.
    pub workers: Option<u32>,
    /// Whether a pool of `repo` is running now.
    pub running: bool,
}

/// Set the worker count of `repo`'s pool to `workers`, or with None show it. A running pool reads
/// it on its next tick: more workers start then; fewer let the running items finish and start no
/// new ones until the busy workers are under the count. Without a running pool, it is the count
/// the next pool's `--workers` replaces.
pub fn workers(home: &Home, repo: &str, workers: Option<u32>) -> Result<Workers> {
    if let Some(n) = workers {
        if n > MAX_WORKERS {
            bail!(
                "a pool runs 0 to {MAX_WORKERS} workers; 0 lets the busy workers finish and starts none"
            );
        }
        record(home, &ev_workers(repo.to_string(), n))?;
    }
    let pool = ev::replay(&home.events().read_all()?);
    Ok(Workers {
        repo: repo.to_string(),
        workers: target_workers(&pool, repo),
        running: pool_running(home, repo)?,
    })
}

/// Whether a live pool holds `repo`'s pool lock: taken and let go of at once, under the home
/// lock, under which a pool takes it too.
pub(super) fn pool_running(home: &Home, repo: &str) -> Result<bool> {
    let _home = home.lock()?;
    Ok(home.try_pool_lock(repo)?.is_none())
}

/// `paja pool status`.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PoolStatus {
    pub repo: String,
    /// `running` or `stopped`.
    pub state: String,
    /// The worker count the pool keeps: the latest set with `paja pool workers`, or 1 for a
    /// repository that never recorded one.
    pub target: u32,
    /// How many workers are working on an item.
    pub busy: usize,
    pub workers: Vec<WorkerStatus>,
    /// The items on a worker.
    pub admitted: Vec<u64>,
    /// The queued items not on a worker, with why, then the items set `waiting`, with what they
    /// wait for.
    pub waiting: Vec<WaitingItem>,
    /// The latest landings of the repository, newest first.
    pub landed: Vec<Landing>,
    /// When the running pool started, in milliseconds since the Unix epoch; None while stopped.
    pub started_ms: Option<u64>,
    /// What the repository's finished rounds spent since the running pool started, in US
    /// dollars (Claude Code's estimate).
    pub spent_usd: f64,
    /// What those rounds used in tokens: input, output and cache, as `paja usage` counts them.
    /// Both figures also count what the busy workers' agents spent so far in rounds not recorded
    /// yet.
    pub tokens: u64,
    /// The part of `tokens` whose cost isn't in `spent_usd` yet: agent sessions still running,
    /// or resumed ones, whose cost is known once their round is recorded.
    pub uncosted_tokens: u64,
    /// The latest items that left a worker, newest first.
    pub out: Vec<WorkerExit>,
    /// How many items landed since the running pool started.
    pub landed_since_start: usize,
    /// How many items of the repository landed in the last 24 hours, running or not.
    pub landed_last_day: usize,
    /// How many items left a worker since the running pool started without landing and without
    /// being held: failed, or closed.
    pub retired_since_start: usize,
    /// How many open items are held, escalated and waiting on the person's answer.
    pub held: usize,
    /// How many waiting items are ready and wait only for a free worker.
    pub ready: usize,
    /// The item whose worker holds the repository's turn to land, if one does.
    pub landing: Option<u64>,
    /// The merging queue: items whose workers wait for that turn, longest waiting first.
    pub merging: Vec<u64>,
    /// Ahjo: the repository's environments Paja made (work, plan and triage), oldest first.
    pub envs: Vec<PoolEnv>,
    /// Why a pool starts nothing now and until when: a usage window is used up to its share, or
    /// Claude Code's own limit was hit. None while nothing holds the queue back.
    pub paused: Option<PoolPause>,
}

/// A usage window holds a pool back: no worker or planner starts until `until_ms`.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PoolPause {
    /// When the window resets, in milliseconds since the Unix epoch.
    pub until_ms: u64,
    /// What holds it, for the person: `the weekly usage window is 97% used (...)`.
    pub why: String,
}

/// Check the account's usage window now for the repository whose checkout `repo` is in, by
/// the shares its runs judge by (the settings, else `.paja/models` on the default branch's tip,
/// fetched now), and record it ([`super::check_usage`]). A window that allows work again
/// releases the holds recorded before, so a paused pool goes on at its next tick.
pub fn check_usage_now(home: &Home, repo: &Path) -> Result<super::UsageCheck> {
    let repo = std::path::absolute(repo)?;
    let name = jono::repo_name(home, &repo)?;
    let branch = super::repo_settings(home, &repo)?.branch;
    let base = super::fetch_tip(&repo, &branch).with_context(|| {
        format!("fetching origin/{branch}; check the network and that `origin` is the GitHub repository")
    })?;
    check_usage_on(home, &name, &repo, &base)
}

/// The shortest time between two usage checks a pool starts, whatever the log says.
const USAGE_CHECK_RETRY: Duration = Duration::from_secs(60);

/// [`super::check_usage`] for `repo` (named `name`, its default branch's tip at `base`): by the
/// shares its runs judge by, and where its agents run, in the sandbox they use when there is
/// one (which has its own sign-in). A failure before the check (the limits, the sandbox) is
/// recorded too, so a paused pool's next check waits its turn.
fn check_usage_on(home: &Home, name: &str, repo: &Path, base: &str) -> Result<super::UsageCheck> {
    let ready = super::shares_on(home, name, repo, base)
        .and_then(|shares| Ok((shares, super::agent::start_sandbox(home, repo, base)?)));
    let (shares, sandbox) = match ready {
        Ok(ready) => ready,
        Err(err) => {
            let lock = home.lock()?;
            let data = json!({ "error": format!("{err:#}") });
            home.events().append(&lock, super::EV_USAGE_CHECKED, data)?;
            return Err(err);
        }
    };
    let _sandbox = crate::sandbox::enter(sandbox);
    super::check_usage(home, shares)
}

/// Why `repo`'s pool starts nothing now, and until when: a usage limit a round stopped on (see
/// [`super::usage_pause_why`]), or a worker's run that found a window used up to its share and so
/// started nothing. The worker's hold lasts until its window resets, unless a later worker of the
/// repository ended otherwise, or the person changed the session or weekly limit, or a usage
/// check found no window over its share, since that worker started. Like a recorded hold, it holds back an item left active too.
pub fn pause_why(events: &[Event], repo: &str, now_ms: u64) -> Option<(u64, String)> {
    if let Some(pause) = super::usage_pause_why(events, now_ms) {
        return Some(pause);
    }
    let changed = crate::settings::limits_changed_at(events);
    let pool = ev::replay(events);
    let changes = pool.iter().rev().filter_map(|e| match &e.event {
        PoolEvent::Worker(change) if change.repo == repo => Some((e.seq, change)),
        _ => None,
    });
    let (at, last) = changes.clone().find(|(_, c)| c.stage == Stage::Done)?;
    if last.outcome.as_deref() != Some("paused") {
        return None;
    }
    // The worker's run read the settings once it started, so a change since its `starting` event
    // may not be the one it judged by: that change releases the hold too.
    let started = changes
        .filter(|(seq, _)| *seq < at)
        .find(|(_, c)| {
            c.worker == last.worker && c.number == last.number && c.stage == Stage::Starting
        })
        .map_or(at, |(seq, _)| seq);
    // So does a usage check since then that found nothing over its share.
    let cleared = super::usage::cleared_at(events);
    if changed.is_some_and(|seq| seq > started) || cleared.is_some_and(|seq| seq > started) {
        return None;
    }
    let until = last.resets_at.filter(|&ms| ms > now_ms)?;
    let why = last
        .why
        .as_deref()
        .unwrap_or("a usage window is used up to the share Paja stops at");
    Some((until, why.to_string()))
}

/// One of the repository's Ahjo environments, as Paja Desk's factory strip shows it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct PoolEnv {
    pub name: String,
    /// `work`, `plan`, `talk` (Mestari replying to the person about an item), `triage` or
    /// `draft` (a spec being drafted for the person).
    pub kind: String,
    /// The item it is for; None for triage and a draft.
    pub number: Option<u64>,
    pub port_base: u16,
    pub port_count: u16,
    pub created_ms: u64,
}

/// The environments of `repo` among `envs`: those whose name is the one Paja gives `repo`'s
/// work, plan, talk, triage or draft environment, oldest first.
fn repo_envs(envs: impl IntoIterator<Item = crate::ahjo::Env>, repo: &str) -> Vec<PoolEnv> {
    let mut mine: Vec<PoolEnv> = envs
        .into_iter()
        .filter_map(|env| {
            let (kind, number) = if env.name.ends_with("-triage") {
                ("triage", None)
            } else if env.name.ends_with("-draft") {
                ("draft", None)
            } else {
                let (head, n) = env.name.rsplit_once('-')?;
                let n: u64 = n.parse().ok()?;
                let kind = ["work", "plan", "talk"]
                    .into_iter()
                    .find(|k| head.ends_with(&format!("-{k}")))?;
                (kind, Some(n))
            };
            let what = number.map_or(kind.to_string(), |n| format!("{kind}-{n}"));
            (jono::env_name_for(repo, &what) == env.name).then(|| PoolEnv {
                name: env.name,
                kind: kind.to_string(),
                number,
                port_base: env.port_base,
                port_count: env.port_count,
                created_ms: env.created_ms,
            })
        })
        .collect();
    mine.sort_by_key(|e| e.created_ms);
    mine
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct WorkerStatus {
    pub worker: u32,
    pub number: u64,
    pub title: String,
    /// `starting`, `build`, `checks`, `review` or `land`.
    pub stage: String,
    /// The run's step (`build`, `fix`, `checks`, `review`, `ci`, `land`, ...), once one started.
    pub step: Option<String>,
    /// When the worker entered this stage and step, in milliseconds since the Unix epoch.
    pub since_ms: u64,
    /// What the item's finished rounds on this worker spent, in US dollars (Claude Code's
    /// estimate).
    pub spent_usd: f64,
    /// What those rounds used in tokens (input, output and cache). Both figures also count what
    /// the item's agents spent so far in the round under way, as they recorded it while running.
    pub tokens: u64,
    /// The part of `tokens` whose cost isn't in `spent_usd` yet: agent sessions still running,
    /// or resumed ones, whose cost is known once their round is recorded.
    pub uncosted_tokens: u64,
    /// The files the worker holds: the ones it was admitted for, from its `pool.admitted`, and any
    /// other its checked rounds have touched (`run.changed`), sorted.
    pub paths: Vec<String>,
    /// The item's main folder: the longest directory its `paths` share, else the first path's top
    /// folder; empty without paths.
    pub area: String,
    /// The review round the item is in, 1 up to the most rounds a change gets.
    pub round: u32,
    /// When the worker took the item, in milliseconds since the Unix epoch.
    pub admitted_ms: u64,
    /// For an item in `review`: one entry per reviewer of the round, `pending`, `pass` or
    /// `block`.
    pub reviews: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct WaitingItem {
    pub number: u64,
    pub title: String,
    pub why: String,
    /// Whether it waits outside the factory: set `waiting`, here or from another machine (its
    /// issue has the waiting label). Paja Desk lists these apart from the queue.
    pub outside: bool,
    /// Whether nothing holds it back but a busy pool (`why` is `no free worker`).
    pub ready: bool,
    /// The files it holds once it has a plan: the ones its plan names, and those of its latest
    /// `run.changed` from an earlier run whose branch it will resume on, sorted.
    pub paths: Vec<String>,
    /// The item's main folder, as [`WorkerStatus::area`].
    pub area: String,
}

/// An item that left a worker.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct WorkerExit {
    pub number: u64,
    pub title: String,
    /// `landed`, `held` (escalated), `failed`, or `retired` (closed without landing).
    pub outcome: String,
    pub ts_ms: u64,
}

/// The longest directory all of `paths` share; when they share none, the first path's top
/// folder; empty when there are no paths or the first is a file at the root.
fn area(paths: &[String]) -> String {
    let dirs: Vec<Vec<String>> = paths
        .iter()
        .map(|p| {
            let p = p.replace('\\', "/");
            let mut parts: Vec<String> = p
                .split('/')
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            parts.pop();
            parts
        })
        .collect();
    let Some(first) = dirs.first() else {
        return String::new();
    };
    let common = first
        .iter()
        .enumerate()
        .take_while(|(i, part)| dirs.iter().all(|d| d.get(*i) == Some(*part)))
        .count();
    if common > 0 {
        first[..common].join("/")
    } else {
        first.first().cloned().unwrap_or_default()
    }
}

/// The mark after a cost that still grows: a running agent's cost is known only once it ends.
fn open_cost(uncosted_tokens: u64) -> &'static str {
    if uncosted_tokens > 0 {
        "+"
    } else {
        ""
    }
}

/// The tokens a round event's steps used; a step whose figures are partly missing adds nothing,
/// as in `paja usage`.
fn round_tokens(event: &Event) -> u64 {
    event.data["steps"]
        .as_array()
        .map(|steps| {
            steps
                .iter()
                .filter_map(|step| {
                    [
                        "input_tokens",
                        "output_tokens",
                        "cache_read_input_tokens",
                        "cache_creation_input_tokens",
                    ]
                    .iter()
                    .map(|key| step[key].as_u64())
                    .sum::<Option<u64>>()
                })
                .sum()
        })
        .unwrap_or(0)
}

/// The review round an item's events say it is in, capped at the rounds a change gets.
fn worker_round(mine: &[&Event]) -> u32 {
    let mut round = 1;
    for e in mine {
        let n = e.data["round"].as_u64().unwrap_or(0) as u32;
        match e.kind.as_str() {
            EV_STEP => round = round.max(n),
            // A round that goes on leaves the next one to start.
            EV_ROUND if e.data.get("next").is_some_and(|next| !next.is_null()) => {
                round = round.max(n + 1)
            }
            _ => {}
        }
    }
    round.min(super::MAX_ROUNDS)
}

/// Where each reviewer of the round in progress stands, from the item's events in order.
fn worker_reviews(mine: &[&Event], high_risk: bool) -> Vec<String> {
    let mut reviews: Vec<String> = Vec::new();
    for e in mine {
        match e.kind.as_str() {
            EV_STEP => match e.data["reviewer"].as_u64() {
                Some(reviewer) => {
                    let count = e.data["reviewers"]
                        .as_u64()
                        .unwrap_or(if high_risk { 2 } else { 1 })
                        .max(reviewer) as usize;
                    if reviews.len() < count {
                        reviews.resize(count, "pending".to_string());
                    }
                    reviews[reviewer as usize - 1] = "pending".to_string();
                }
                None => reviews.clear(),
            },
            super::EV_REVIEWED => {
                let reviewer = e.data["reviewer"].as_u64().unwrap_or(0) as usize;
                if (1..=reviews.len()).contains(&reviewer) {
                    reviews[reviewer - 1] = match ReviewVerdict::read(&e.data) {
                        Some(ReviewVerdict::Land) => "pass",
                        Some(ReviewVerdict::Changes | ReviewVerdict::Escalate) => "block",
                        Some(ReviewVerdict::Unknown(_)) | None => "block",
                    }
                    .to_string();
                }
            }
            EV_ROUND => reviews.clear(),
            _ => {}
        }
    }
    if reviews.is_empty() {
        reviews = vec!["pending".to_string(); if high_risk { 2 } else { 1 }];
    }
    reviews
}

/// [`WaitingItem::why`] for an item that waits only for a pool to run it: the board counts it
/// as ready.
pub(super) const NO_POOL: &str = "no pool is running";

/// Why a queued item isn't in a worker, which [`WaitingItem::why`] says in words.
enum Why {
    /// It waits on these other items.
    WaitsOn(Vec<u64>),
    NoPool,
    /// Another factory holds it on GitHub, under this factory id.
    HeldBy(String),
    /// Its files overlap this worker's item's, for this reason.
    Overlaps(u64, String),
    Planning,
    /// Its last worker ended on this error (none in logs of older releases); it waits for the next
    /// timed sync or a new pool run.
    WorkerErrored(Option<String>),
    /// Nothing but a busy pool: it is ready.
    NoFreeWorker,
    /// The pool starts nothing until a usage window resets at this time.
    Paused(u64),
}

impl std::fmt::Display for Why {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Why::WaitsOn(on) => {
                let on: Vec<String> = on.iter().map(|n| format!("#{n}")).collect();
                write!(f, "waits on {}", on.join(", "))
            }
            Why::HeldBy(factory) if factory == jono::WAITING_HOLDER => {
                write!(
                    f,
                    "set waiting from another machine (its issue has the waiting label)"
                )
            }
            Why::HeldBy(factory) => write!(f, "claimed by factory {factory} on GitHub"),
            Why::NoPool => f.write_str(NO_POOL),
            Why::Overlaps(other, why) => write!(f, "overlaps #{other}: {why}"),
            Why::Planning => f.write_str("planning which files it touches"),
            Why::WorkerErrored(error) => {
                match error {
                    Some(error) => {
                        write!(f, "its last run failed: {}. ", error.trim_end_matches('.'))?
                    }
                    None => f.write_str(
                        "its last run failed (the pool's output says why: Paja Desk keeps it in \
                         the `desk` folder of Paja's home). ",
                    )?,
                }
                f.write_str(
                    "Fix that (`paja run --check` checks the setup), then stop and start the pool \
                     to try it again now; otherwise it is tried again at the next timed sync",
                )
            }
            Why::NoFreeWorker => f.write_str("no free worker"),
            Why::Paused(until) => write!(
                f,
                "paused until a usage window resets at {}",
                super::format_utc(*until)
            ),
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Landing {
    pub number: u64,
    pub pr: Option<String>,
    pub ts_ms: u64,
}

/// The pool of `repo`, rebuilt from the log.
pub fn status(home: &Home, repo: &str) -> Result<PoolStatus> {
    let events = home.events().read_all()?;
    let items = jono::list(home, repo)?;
    let running = pool_running(home, repo)?;
    let mut status = from_events(&events, repo, running, &items, crate::events::now_ms());
    status.envs = repo_envs(crate::ahjo::replay(&events)?.into_values(), repo);
    Ok(status)
}

/// Which of `workers` holds the repository's turn to land, and which wait for it, longest first.
/// A worker's latest `run.merging`, `run.landing`, `run.round` or `run.landed` since its item
/// started says: a round or a landing after the turn ends it.
fn land_turns(
    events: &[Event],
    repo: &str,
    workers: &[WorkerStatus],
    begun: &[u64],
) -> (Option<u64>, Vec<u64>) {
    let mut landing = None;
    let mut merging: Vec<(u64, u64)> = Vec::new();
    for (worker, begun) in workers.iter().zip(begun) {
        let latest = events
            .iter()
            .rev()
            .take_while(|e| e.seq > *begun)
            .find(|e| {
                e.data["repo"] == repo
                    && e.data["number"] == worker.number
                    && [EV_MERGING, EV_LANDING, EV_ROUND, EV_LANDED].contains(&turn_kind(e))
            });
        match latest {
            Some(e) if turn_kind(e) == EV_LANDING => landing = Some(worker.number),
            Some(e) if turn_kind(e) == EV_MERGING => merging.push((e.seq, worker.number)),
            _ => {}
        }
    }
    merging.sort();
    (landing, merging.into_iter().map(|(_, n)| n).collect())
}

/// The items that left a worker of `repo`, newest first, each with the seq of the event that
/// freed the worker. A worker's `done` says how its run ended: `landed`, `escalated` (held), or
/// `error` (failed); any other end of a run that left the item closed is `retired`. An item
/// that went back to the queue (stopped, usage limit) did not leave.
fn worker_exits(
    events: &[Event],
    repo: &str,
    title: &dyn Fn(u64) -> String,
) -> Vec<(u64, WorkerExit)> {
    let mut closed: BTreeSet<u64> = BTreeSet::new();
    let mut exits = Vec::new();
    for e in events {
        if let Some(PoolEvent::Worker(done)) = PoolEvent::read(e) {
            if done.repo != repo || done.stage != Stage::Done {
                continue;
            }
            let number = done.number;
            let outcome = match done.outcome.as_deref() {
                Some("landed") => "landed",
                Some("escalated") => "held",
                Some("error") => "failed",
                _ if closed.contains(&number) => "retired",
                _ => continue,
            };
            exits.push((
                e.seq,
                WorkerExit {
                    number,
                    title: title(number),
                    outcome: outcome.to_string(),
                    ts_ms: e.ts_ms,
                },
            ));
            continue;
        }
        let Some(number) = e.data["number"].as_u64().filter(|_| e.data["repo"] == repo) else {
            continue;
        };
        match e.kind.as_str() {
            jono::EV_CLOSED => closed.insert(number),
            jono::EV_REOPENED => closed.remove(&number),
            _ => continue,
        };
    }
    exits.reverse();
    exits
}

/// How many landings [`status`] shows.
const LANDINGS: usize = 5;
/// A day in milliseconds, for what landed in the last one.
const DAY_MS: u64 = 24 * 60 * 60 * 1000;

/// [`status`] over events already read; `running` says whether a live pool holds the lock, and
/// `items` are the repository's work items in queue order.
/// `now_ms` is the clock `landed_last_day` is counted back from. `envs` is left empty:
/// [`status`] fills it from Ahjo's replay, which can fail.
#[expect(clippy::too_many_lines, reason = "split: workers, files, queue")]
pub fn from_events(
    events: &[Event],
    repo: &str,
    running: bool,
    items: &[WorkItem],
    now_ms: u64,
) -> PoolStatus {
    let pool = ev::replay(events);
    let start_seq = pool.iter().rev().find_map(|e| match &e.event {
        PoolEvent::Started(started) if started.repo == repo => Some(e.seq),
        _ => None,
    });
    let started = start_seq.map(|seq| events.partition_point(|e| e.seq < seq));
    let since_start = |e: &&Logged| start_seq.is_some_and(|seq| e.seq >= seq);
    let stopped_after = pool
        .iter()
        .filter(since_start)
        .any(|e| matches!(&e.event, PoolEvent::Stopped(stopped) if stopped.repo == repo));
    let running = running && started.is_some() && !stopped_after;
    // Each worker's latest change, and the seq that started its item, since the pool started.
    let mut workers: BTreeMap<u32, (&Logged, &ev::WorkerChange, u64)> = BTreeMap::new();
    for e in pool.iter().filter(since_start).filter(|_| running) {
        let PoolEvent::Worker(change) = &e.event else {
            continue;
        };
        if change.repo != repo {
            continue;
        }
        let begun = if change.stage == Stage::Starting {
            e.seq
        } else {
            workers.get(&change.worker).map_or(e.seq, |(_, _, s)| *s)
        };
        workers.insert(change.worker, (e, change, begun));
    }
    let title = |number: u64| {
        items
            .iter()
            .find(|item| item.number == number)
            .map(|item| item.title.clone())
            .unwrap_or_default()
    };
    type Worker = (WorkerStatus, Option<Plan>, super::LiveSpend);
    let (workers, begun): (Vec<Worker>, Vec<u64>) = workers
        .into_iter()
        .filter(|(_, (_, change, _))| change.stage != Stage::Done)
        .map(|(worker, (event, change, begun))| {
            let number = change.number;
            let rounds = || {
                events.iter().filter(|e| {
                    e.seq > begun
                        && e.kind == EV_ROUND
                        && e.data["repo"] == repo
                        && e.data["number"] == number
                })
            };
            // The round under way: what its agents spent so far, recorded as they ran.
            let live = super::live_spend(
                events,
                repo,
                number,
                rounds().map(|e| e.seq).max().unwrap_or(begun),
            );
            let tokens = rounds().map(round_tokens).sum::<u64>() + live.tokens;
            let spent_usd = rounds()
                .flat_map(|e| e.data["steps"].as_array().cloned().unwrap_or_default())
                .filter_map(|step| step["cost_usd"].as_f64())
                .sum::<f64>()
                + live.cost_usd
                // An empty sum is -0.0, which JSON shows as such.
                + 0.0;
            let admitted = pool
                .iter()
                .rev()
                .take_while(|e| e.seq >= begun)
                .find_map(|e| match &e.event {
                    PoolEvent::Admitted(admitted)
                        if admitted.repo == repo && admitted.number == number =>
                    {
                        Some((e.ts_ms, admitted.plan()))
                    }
                    _ => None,
                });
            let admitted_ms = admitted.as_ref().map_or_else(
                || {
                    pool.iter()
                        .find(|e| e.seq == begun)
                        .map_or(event.ts_ms, |e| e.ts_ms)
                },
                |(ts_ms, _)| *ts_ms,
            );
            let plan = admitted.map(|(_, plan)| plan);
            let mine: Vec<&Event> = events
                .iter()
                .filter(|e| e.seq > begun && e.data["repo"] == repo && e.data["number"] == number)
                .collect();
            let stage = change.stage.as_str().to_string();
            let high_risk = plan.as_ref().is_some_and(|p| p.high_risk);
            let paths = plan.as_ref().map(|p| p.paths.clone()).unwrap_or_default();
            let worker = WorkerStatus {
                tokens,
                uncosted_tokens: live.uncosted_tokens,
                area: area(&paths),
                round: worker_round(&mine),
                admitted_ms,
                reviews: if stage == "review" {
                    worker_reviews(&mine, high_risk)
                } else {
                    Vec::new()
                },
                worker,
                number,
                title: title(number),
                stage,
                step: change.step.clone(),
                since_ms: event.ts_ms,
                spent_usd,
                paths,
            };
            ((worker, plan, live), begun)
        })
        .unzip();
    // The busy workers' rounds under way, which the pool's figures count too.
    let live = workers
        .iter()
        .fold(super::LiveSpend::default(), |mut sum, (_, _, live)| {
            sum.tokens += live.tokens;
            sum.cost_usd += live.cost_usd;
            sum.uncosted_tokens += live.uncosted_tokens;
            sum
        });
    let (mut workers, worker_plans): (Vec<WorkerStatus>, Vec<Option<Plan>>) = workers
        .into_iter()
        .map(|(worker, plan, _)| (worker, plan))
        .unzip();
    let since = start_seq.unwrap_or(u64::MAX);
    // As a pool admits them: each worker with the files its checked rounds have touched.
    let worker_plans = workers_now(
        events,
        repo,
        begun
            .iter()
            .zip(&worker_plans)
            .filter_map(|(begun, plan)| plan.as_ref().map(|plan| (*begun, plan))),
    );
    // A worker shows those files too, so an item it keeps off one can be seen to overlap it.
    for worker in &mut workers {
        if let Some(plan) = worker_plans.get(&worker.number) {
            worker.paths.clone_from(&plan.paths);
            worker.paths.sort();
            worker.area = area(&worker.paths);
        }
    }
    let worker_plans: Vec<&Plan> = worker_plans.values().collect();
    let mut plans = current_plans(events, repo, since);
    // Judged by main's `.paja/high-risk` as the pool last read it.
    if let Some(high_risk) = &high_risk_read(&pool, repo) {
        judge_again(&mut plans, high_risk);
    }
    let plans = waiting_now(events, repo, &plans);
    // The item's latest event since the pool started of the kinds `of` picks.
    let latest = |of: fn(&PoolEvent) -> bool, number: u64| {
        pool.iter()
            .rev()
            .take_while(|e| e.seq > since)
            .map(|e| &e.event)
            .find(|e| of(e) && e.item() == Some((repo, number)))
    };
    let planning = |number: u64| {
        let plan = |e: &PoolEvent| matches!(e, PoolEvent::Planning(_) | PoolEvent::Planned(_));
        matches!(latest(plan, number), Some(PoolEvent::Planning(_)))
    };
    // The item's latest worker since the pool started ended on an error: it waits for the next
    // timed sync, as `--every` waits after a failed pass.
    // `Some(error)` when it did, the error `None` in logs of older releases.
    let errored = |number: u64| {
        let change = |e: &PoolEvent| matches!(e, PoolEvent::Worker(_));
        match latest(change, number) {
            Some(PoolEvent::Worker(done))
                if done.stage == Stage::Done && done.outcome.as_deref() == Some("error") =>
            {
                Some(done.error.clone())
            }
            _ => None,
        }
    };
    let admitted: Vec<u64> = workers.iter().map(|worker| worker.number).collect();
    let paused = pause_why(events, repo, now_ms).map(|(until_ms, why)| PoolPause { until_ms, why });
    let (landing, merging) = land_turns(events, repo, &workers, &begun);
    let why_waiting = |item: &WorkItem| {
        if !item.waiting_on.is_empty() {
            Why::WaitsOn(item.waiting_on.clone())
        } else if let Some(factory) = jono::held_by_other(events, item, jono::now_secs()) {
            Why::HeldBy(factory.to_string())
        } else if !running {
            Why::NoPool
        } else if let Some(pause) = &paused {
            Why::Paused(pause.until_ms)
        } else if let Some((other, why)) = plans
            .get(&item.number)
            .and_then(|plan| blocked_by(plan, &worker_plans))
        {
            Why::Overlaps(other, why)
        } else if planning(item.number) {
            Why::Planning
        } else if let Some(error) = errored(item.number) {
            Why::WorkerErrored(error)
        } else {
            Why::NoFreeWorker
        }
    };
    let queued: Vec<(&WorkItem, Why)> = items
        .iter()
        .filter(|item| item.open && item.status == Status::Queued)
        .filter(|item| !admitted.contains(&item.number))
        .map(|item| (item, why_waiting(item)))
        .collect();
    // Ready: nothing holds it back but a busy pool.
    let ready = queued
        .iter()
        .filter(|(_, why)| matches!(why, Why::NoFreeWorker))
        .count();
    let waiting: Vec<WaitingItem> = queued
        .into_iter()
        .map(|(item, why)| {
            let mut paths = plans
                .get(&item.number)
                .map(|plan| plan.paths.clone())
                .unwrap_or_default();
            paths.sort();
            WaitingItem {
                number: item.number,
                title: item.title.clone(),
                why: why.to_string(),
                outside: matches!(&why, Why::HeldBy(factory) if factory == jono::WAITING_HOLDER),
                ready: matches!(why, Why::NoFreeWorker),
                area: area(&paths),
                paths,
            }
        })
        // Then the items set `waiting`: they wait on something outside the factory, not on a
        // worker or the person.
        .chain(
            items
                .iter()
                .filter(|item| item.open && item.status == Status::Waiting)
                .map(|item| WaitingItem {
                    number: item.number,
                    title: item.title.clone(),
                    why: format!(
                        "waits for {}",
                        item.note
                            .as_deref()
                            .unwrap_or("something outside the factory")
                    ),
                    outside: true,
                    ready: false,
                    paths: Vec::new(),
                    area: String::new(),
                }),
        )
        .collect();
    let landed = events
        .iter()
        .rev()
        .filter(|e| e.kind == EV_LANDED && e.data["repo"] == repo)
        .filter_map(|e| {
            Some(Landing {
                number: e.data["number"].as_u64()?,
                pr: e.data["pr"].as_str().map(str::to_string),
                ts_ms: e.ts_ms,
            })
        })
        .take(LANDINGS)
        .collect();
    let since = started.filter(|_| running).map(|start| &events[start..]);
    let spent_usd = since
        .unwrap_or_default()
        .iter()
        .filter(|e| e.kind == EV_ROUND && e.data["repo"] == repo)
        .flat_map(|e| e.data["steps"].as_array().cloned().unwrap_or_default())
        .filter_map(|step| step["cost_usd"].as_f64())
        .sum::<f64>()
        + 0.0;
    let tokens = since
        .unwrap_or_default()
        .iter()
        .filter(|e| e.kind == EV_ROUND && e.data["repo"] == repo)
        .map(round_tokens)
        .sum::<u64>();
    let tokens = tokens + live.tokens;
    let spent_usd = spent_usd + live.cost_usd;
    let landed_since_start = since
        .unwrap_or_default()
        .iter()
        .filter(|e| e.kind == EV_LANDED && e.data["repo"] == repo)
        .count();
    let day_ago = now_ms.saturating_sub(DAY_MS);
    let landed_last_day = events
        .iter()
        .filter(|e| e.kind == EV_LANDED && e.data["repo"] == repo && e.ts_ms >= day_ago)
        .count();
    let exits = worker_exits(events, repo, &title);
    let retired_since_start = since.map_or(0, |since| {
        exits
            .iter()
            .filter(|(seq, exit)| {
                *seq > since[0].seq && matches!(exit.outcome.as_str(), "retired" | "failed")
            })
            .count()
    });
    let out = exits
        .into_iter()
        .map(|(_, exit)| exit)
        .take(LANDINGS)
        .collect();
    let held = items
        .iter()
        .filter(|item| item.open && item.status == Status::Escalated)
        .count();
    PoolStatus {
        repo: repo.to_string(),
        state: if running { "running" } else { "stopped" }.to_string(),
        target: target_workers(&pool, repo).unwrap_or(1),
        busy: workers.len(),
        admitted,
        workers,
        waiting,
        landed,
        started_ms: since.map(|events| events[0].ts_ms),
        spent_usd,
        tokens,
        uncosted_tokens: live.uncosted_tokens,
        out,
        landed_since_start,
        landed_last_day,
        retired_since_start,
        held,
        ready,
        landing,
        merging,
        envs: Vec::new(),
        paused,
    }
}

/// `paja pool check-usage` as text: each window's use, then whether it still holds work back.
pub fn describe_check(check: &super::UsageCheck) -> String {
    let mut out: Vec<String> = check
        .windows
        .iter()
        .map(|(name, w)| {
            format!(
                "{name}: {:.0}% used, resets at {}",
                w.used_percent,
                super::format_utc(w.resets_at)
            )
        })
        .collect();
    out.push(match &check.hold {
        Some(hold) => format!(
            "still paused until {}: {}",
            super::format_utc(hold.resets_at),
            hold.why
        ),
        None => "the usage window allows work: a usage pause is released".to_string(),
    });
    out.join("\n")
}

/// `paja pool status` as text: a line for the pool, a table of its workers, then what waits and
/// what landed. `now_ms` is the clock the times in step are read against.
pub fn describe(status: &PoolStatus, now_ms: u64) -> String {
    let target = format!("{} workers", status.target);
    let mut out = vec![format!(
        "pool of {}: {}, {} busy of {target}",
        status.repo, status.state, status.busy
    )];
    if let Some(started) = status.started_ms {
        let minutes = now_ms.saturating_sub(started) / 60_000;
        out.push(format!(
            "running {}h{:02}m: spent ${:.2}{}, landed {}, {} ready, {} held for an answer",
            minutes / 60,
            minutes % 60,
            status.spent_usd,
            open_cost(status.uncosted_tokens),
            status.landed_since_start,
            status.ready,
            status.held
        ));
    }
    if let Some(pause) = status.paused.as_ref().filter(|_| status.state == "running") {
        out.push(format!(
            "paused until {}: {}",
            super::format_utc(pause.until_ms),
            pause.why
        ));
    }
    if !status.workers.is_empty() {
        out.push("worker  item    stage     step      in step  spent".to_string());
        for worker in &status.workers {
            let secs = now_ms.saturating_sub(worker.since_ms) / 1000;
            out.push(format!(
                "{:<5} {:<7} {:<9} {:<9} {:>7}  ${:.2}{}",
                worker.worker,
                format!("#{}", worker.number),
                worker.stage,
                worker.step.as_deref().unwrap_or("-"),
                format!("{}m{:02}s", secs / 60, secs % 60),
                worker.spent_usd,
                open_cost(worker.uncosted_tokens)
            ));
        }
    }
    for worker in status
        .workers
        .iter()
        .filter(|worker| !worker.paths.is_empty())
    {
        out.push(format!(
            "worker {} touches: {}",
            worker.worker,
            worker.paths.join(", ")
        ));
    }
    if let Some(number) = status.landing {
        out.push(format!("landing: #{number}"));
    }
    if !status.merging.is_empty() {
        let queue: Vec<String> = status.merging.iter().map(|n| format!("#{n}")).collect();
        out.push(format!("waiting to land: {}", queue.join(", ")));
    }
    for item in &status.waiting {
        out.push(format!(
            "waiting: #{} {} ({})",
            item.number, item.title, item.why
        ));
    }
    for landing in &status.landed {
        out.push(format!(
            "landed: #{}{}",
            landing.number,
            landing
                .pr
                .as_deref()
                .map(|pr| format!(" ({pr})"))
                .unwrap_or_default()
        ));
    }
    out.join("\n")
}

#[cfg(test)]
mod replay_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mestari::plan::EV_POOL_PLANNED;
    use std::process::Command;

    /// Record an event as given, so a test can write any payload, old shapes included. Only the
    /// planner tests, which run where `true` and `sleep` are programs, use it.
    #[cfg(unix)]
    fn record(home: &Home, kind: &str, data: Value) -> Result<Event> {
        let lock = home.lock()?;
        home.events().append(&lock, kind, data)
    }

    /// A `pool.worker` payload as the pool writes it.
    fn record_worker_data(
        repo: &str,
        worker: u32,
        number: u64,
        stage: &str,
        step: Option<&str>,
    ) -> Value {
        json!({ "repo": repo, "worker": worker, "number": number, "stage": stage, "step": step })
    }

    #[test]
    fn a_busy_pool_plans_ahead_the_items_a_freed_worker_would_take_next() {
        let plan = |number: u64, path: &str, source: &str| Plan {
            repo: "acme/app".into(),
            number,
            paths: vec![path.to_string()],
            source: source.into(),
            high_risk: false,
            basis: None,
            error: None,
        };
        let none = BTreeSet::new();
        // Two busy workers that no queued item overlaps.
        let (x, y) = (plan(3, "x.rs", "plan"), plan(4, "y.rs", "plan"));
        let busy = [&x, &y];
        // An unplanned item ahead of planned ones is planned: a freed worker takes it first.
        let plans = BTreeMap::from([(8, plan(8, "b.rs", "plan")), (9, plan(9, "c.rs", "plan"))]);
        assert_eq!(plan_ahead(&[7, 8, 9], &plans, &busy, &none, 0, 2), [7]);
        // The first `target` items have plans: nothing more is planned.
        assert!(plan_ahead(&[8, 9, 10], &plans, &busy, &none, 0, 2).is_empty());
        // One being planned (again, after a failed plan) counts once.
        let mut again = plans.clone();
        again.insert(7, plan(7, "", "failed"));
        let seven = BTreeSet::from([7]);
        assert!(plan_ahead(&[7, 8, 10], &again, &busy, &seven, 1, 2).is_empty());
        // One worker: the worker that ends is the one an overlapping or failed plan waits on, so the
        // next item is taken next whatever its plan, and nothing more is planned.
        let one = plan(5, "c.rs", "plan");
        let mut failed = plans.clone();
        failed.insert(7, plan(7, "", "failed"));
        assert!(plan_ahead(&[9, 10], &plans, &[&one], &none, 0, 1).is_empty());
        assert!(plan_ahead(&[7, 10], &failed, &[&one], &none, 0, 1).is_empty());
        let lost = plan(5, "", "failed");
        assert!(plan_ahead(&[8, 10], &plans, &[&lost], &none, 0, 1).is_empty());
        // Two workers: a plan still blocked after either ends (it overlaps both, or failed) isn't
        // one a freed worker takes next; one overlapping just one worker is.
        let two = plan(4, "b.rs", "plan");
        let mut waits = failed.clone();
        let mut on_both = plan(6, "b.rs", "plan");
        on_both.paths.push("c.rs".into());
        waits.insert(6, on_both);
        let workers = [&one, &two];
        assert_eq!(
            plan_ahead(&[6, 7, 9, 10], &waits, &workers, &none, 0, 2),
            [10]
        );
        // A look scans at most twice the workers: a queue of items that all wait is left alone.
        let mut stuck = BTreeMap::new();
        for n in 20..30 {
            stuck.insert(n, plan(n, "", "failed"));
        }
        let queue: Vec<u64> = (20..30).chain([40]).collect();
        assert!(plan_ahead(&queue, &stuck, &[&one, &two], &none, 0, 2).is_empty());
        // No more plans at once than the pool has workers.
        assert_eq!(plan_ahead(&[10, 11, 12], &plans, &busy, &none, 1, 2), [10]);
        assert!(plan_ahead(&[10, 11], &plans, &busy, &none, 2, 2).is_empty());
    }

    #[test]
    fn an_item_being_planned_again_waits_for_its_new_plan() {
        let failed = Plan {
            repo: "acme/app".into(),
            number: 5,
            paths: Vec::new(),
            source: "failed".into(),
            high_risk: false,
            basis: None,
            error: Some("network".into()),
        };
        let plans = BTreeMap::from([(5, failed)]);
        let planning = BTreeSet::from([5]);
        let (chosen, to_plan) = choose(&[5], &plans, &[], &planning, 1, 1);
        assert!(chosen.is_empty() && to_plan.is_empty());
        // Once its planner is done, the plan it recorded decides.
        let (chosen, _) = choose(&[5], &plans, &[], &BTreeSet::new(), 1, 1);
        assert_eq!(chosen.len(), 1);
    }

    #[test]
    fn a_failed_plan_from_before_the_last_timed_sync_is_planned_again() {
        let planned = |seq: u64, number: u64, source: &str| Event {
            v: 1,
            seq,
            ts_ms: seq,
            kind: EV_POOL_PLANNED.to_string(),
            data: json!({"repo": "acme/app", "number": number, "paths": [], "source": source,
                         "high_risk": false}),
        };
        let events = vec![
            planned(2, 3, "failed"),
            planned(3, 4, "failed"),
            planned(4, 4, "spec"),
            planned(6, 5, "failed"),
            planned(7, 6, "failed"),
        ];
        // #3 failed before the cutoff, #4 has a newer plan, and #5 and #6 failed after it.
        let again: Vec<u64> = failed_by(&events, "acme/app", 1, 5).into_iter().collect();
        assert_eq!(again, [3]);
        assert!(failed_by(&events, "acme/app", 1, 0).is_empty());
        assert_eq!(
            failed_by(&events, "acme/app", 2, 7)
                .into_iter()
                .collect::<Vec<_>>(),
            [5, 6]
        );
    }

    #[test]
    fn a_pool_reuses_a_plan_of_its_item_as_it_is_now() {
        // A plan of #n made from `text` (None: an older release's, with no basis).
        let planned = |seq: u64, number: u64, path: &str, source: &str, text: Option<&str>| {
            let mut data = json!({"repo": "acme/app", "number": number, "paths": [path],
                                  "source": source, "high_risk": false});
            if let Some(text) = text {
                data["basis"] = json!(text_basis("t", text));
            }
            event(seq, EV_POOL_PLANNED, data)
        };
        let synced = |seq: u64, kind: &str, number: u64, text: &str, priority: u64| {
            event(
                seq,
                kind,
                json!({"repo": "acme/app", "number": number, "title": "t", "body": text,
                       "priority": priority}),
            )
        };
        let imported = |seq, number, text| synced(seq, jono::EV_IMPORTED, number, text, 0);
        let changed = |seq, number, text| synced(seq, jono::EV_CHANGED, number, text, 0);
        let events = vec![
            imported(1, 3, "a"),
            imported(2, 4, "b"),
            imported(3, 5, "c"),
            imported(4, 6, "d"),
            imported(5, 8, "e"),
            imported(6, 9, "f"),
            // Before the pool started at 20:
            // #3 planned, then only its priority changed: reused.
            planned(7, 3, "a.rs", "plan", Some("a")),
            synced(8, jono::EV_CHANGED, 3, "a", 1),
            // #4 planned, then its text edited: planned again.
            planned(9, 4, "b.rs", "spec", Some("b")),
            changed(10, 4, "b2"),
            // #5 planned, then its plan failed: planned again.
            planned(11, 5, "c.rs", "plan", Some("c")),
            planned(12, 5, "", "failed", None),
            // #6 failed, then planned: reused.
            planned(13, 6, "", "failed", None),
            planned(14, 6, "d.rs", "plan", Some("d")),
            // An older release's plan of #9, with no basis: not reused.
            planned(15, 9, "f.rs", "plan", None),
            // Another repository's plan is not this one's, though it fits this one's #7, and
            // another repository's edit of its #3 leaves this one's #3 be.
            imported(16, 7, "g"),
            event(
                17,
                EV_POOL_PLANNED,
                json!({"repo": "acme/other", "number": 7, "paths": ["x"], "source": "plan",
                       "high_risk": false, "basis": text_basis("t", "g")}),
            ),
            event(
                18,
                jono::EV_CHANGED,
                json!({"repo": "acme/other", "number": 3, "title": "t", "body": "other"}),
            ),
            // In the run: #8's planner read "e", a sync recorded the edit to "e2" while it ran,
            // and then it recorded its plan: a plan of the old text.
            changed(21, 8, "e2"),
            planned(22, 8, "old.rs", "plan", Some("e")),
            // An older release's plan of #9 in this run holds, and so does a failed one of #4.
            planned(23, 9, "f2.rs", "plan", None),
            planned(24, 4, "", "failed", None),
        ];
        let plans = current_plans(&events, "acme/app", 20);
        let paths = |n: u64| plans.get(&n).map(|p| p.paths.join(" "));
        assert_eq!(paths(3).as_deref(), Some("a.rs"), "{plans:?}");
        assert_eq!(paths(5), None, "its latest plan failed before the run");
        assert_eq!(paths(6).as_deref(), Some("d.rs"));
        assert_eq!(paths(7), None);
        assert_eq!(paths(8), None, "a plan of text that changed while it ran");
        assert_eq!(paths(9).as_deref(), Some("f2.rs"));
        assert_eq!(
            plans.get(&4).map(|p| p.source.as_str()),
            Some("failed"),
            "a failed plan of this run holds"
        );
        assert_eq!(
            failed_by(&events, "acme/app", 20, 30)
                .into_iter()
                .collect::<Vec<_>>(),
            [4]
        );
        // An edit after a plan leaves its item to be planned again, and a failed plan's item is
        // then no longer one to retry: it is planned for the edit.
        let mut later = events.clone();
        later.extend([
            changed(25, 3, "a2"),
            changed(26, 9, "f2"),
            changed(27, 4, "b3"),
        ]);
        let plans = current_plans(&later, "acme/app", 20);
        assert!(
            [3, 4, 9].iter().all(|n| !plans.contains_key(n)),
            "{plans:?}"
        );
        assert!(failed_by(&later, "acme/app", 20, 30).is_empty());
        // Planned again from the edited text, the item has a plan again.
        later.push(planned(28, 3, "a2.rs", "spec", Some("a2")));
        assert_eq!(current_plans(&later, "acme/app", 20)[&3].paths, ["a2.rs"]);
    }

    #[test]
    fn a_plan_is_matched_to_its_item_through_old_events_and_edits_back() {
        let planned = |seq: u64, number: u64, text: &str| {
            event(
                seq,
                EV_POOL_PLANNED,
                json!({"repo": "acme/app", "number": number, "paths": ["a.rs"], "source": "plan",
                       "high_risk": false, "basis": text_basis("t", text)}),
            )
        };
        let work = |seq: u64, kind: &str, number: u64, text: &str, repo: Option<&str>| {
            let mut data = json!({"number": number, "title": "t", "body": text});
            if let Some(repo) = repo {
                data["repo"] = json!(repo);
            }
            event(seq, kind, data)
        };
        let events = vec![
            // An older release's import names no repository: it is the legacy one's.
            work(1, jono::EV_IMPORTED, 10, "x", None),
            work(2, jono::EV_IMPORTED, 12, "y", Some("acme/app")),
            planned(3, 10, "x"),
            // A plan of an item with no import of its own is of nothing the pool can take.
            planned(4, 11, "z"),
            // Edited and then edited back to the text the plan read: the plan fits again.
            planned(5, 12, "y"),
            work(6, jono::EV_CHANGED, 12, "y2", Some("acme/app")),
            work(7, jono::EV_CHANGED, 12, "y", Some("acme/app")),
        ];
        let plans = current_plans(&events, "acme/app", 20);
        let numbers: Vec<u64> = plans.keys().copied().collect();
        assert_eq!(numbers, [10, 12], "{plans:?}");
        // A failed plan of text a sync changed while it ran is no plan either: the item is
        // planned again at once, not after a timed sync.
        let mut failed = events.clone();
        failed.push(work(30, jono::EV_IMPORTED, 13, "w", Some("acme/app")));
        failed.push(work(31, jono::EV_CHANGED, 13, "w2", Some("acme/app")));
        failed.push(event(
            32,
            EV_POOL_PLANNED,
            json!({"repo": "acme/app", "number": 13, "paths": [], "source": "failed",
                   "high_risk": false, "basis": text_basis("t", "w")}),
        ));
        assert!(!current_plans(&failed, "acme/app", 20).contains_key(&13));
        // One of the text as it is holds for the run.
        failed.push(event(
            33,
            EV_POOL_PLANNED,
            json!({"repo": "acme/app", "number": 13, "paths": [], "source": "failed",
                   "high_risk": false, "basis": text_basis("t", "w2")}),
        ));
        assert_eq!(current_plans(&failed, "acme/app", 20)[&13].source, "failed");
        assert!(!current_plans(&failed, "acme/app", 40).contains_key(&13));
        // Without the edit back, #12's plan is of old text.
        let plans = current_plans(&events[..6], "acme/app", 20);
        assert!(!plans.contains_key(&12));
    }

    #[test]
    fn a_plan_is_judged_again_by_the_high_risk_list_main_has_now() {
        let plan = |number: u64, path: &str, source: &str, high_risk: bool| Plan {
            repo: "acme/app".into(),
            number,
            paths: vec![path.to_string()],
            source: source.into(),
            high_risk,
            basis: None,
            error: None,
        };
        let mut plans = BTreeMap::from([
            (5, plan(5, "crates/paja/src/mestari/plan.rs", "plan", false)),
            (6, plan(6, "docs/a.md", "spec", true)),
            (7, plan(7, "crates/", "plan", false)),
            (8, plan(8, "", "failed", false)),
        ]);
        judge_again(&mut plans, &["crates/paja/src/mestari/plan.rs".to_string()]);
        let risky: Vec<(u64, bool)> = plans.iter().map(|(n, p)| (*n, p.high_risk)).collect();
        // Newly listed, no longer listed, a directory holding a listed file, a failed plan.
        assert_eq!(risky, [(5, true), (6, false), (7, true), (8, false)]);
    }

    #[test]
    fn main_s_high_risk_list_is_read_from_the_commit_a_sync_fetched() {
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path();
        let git = |args: &[&str]| {
            // No user or system configuration (commit signing, say) and no outer repository.
            let out = Command::new("git")
                .args(args)
                .current_dir(repo)
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .env_remove("GIT_INDEX_FILE")
                .output()
                .unwrap();
            assert!(out.status.success(), "git {args:?}: {out:?}");
            String::from_utf8_lossy(&out.stdout).trim().to_string()
        };
        let commit = |list: &str| {
            std::fs::create_dir_all(repo.join(".paja")).unwrap();
            std::fs::write(repo.join(".paja/high-risk"), list).unwrap();
            git(&["add", "."]);
            git(&[
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.com",
                "commit",
                "-qm",
                "x",
            ]);
            git(&["rev-parse", "HEAD"])
        };
        git(&["init", "-q"]);
        let main = commit("src/hook.rs\n# a comment\n");
        let other = commit("");
        // The commit is read, whatever refs say: here the checkout has moved on to `other`.
        assert_eq!(high_risk_at(repo, &main).unwrap(), ["src/hook.rs"]);
        assert!(high_risk_at(repo, &other).unwrap().is_empty());
        let gone = "0".repeat(40);
        assert!(high_risk_at(repo, &gone).is_err());

        // A read that fails keeps the list read last, and says which list holds.
        let mut list = None;
        let said = take_list(&mut list, high_risk_at(repo, &gone)).unwrap();
        assert!(said.contains("the list they were made with"), "{said}");
        assert!(take_list(&mut list, high_risk_at(repo, &main)).is_none());
        let said = take_list(&mut list, Err(anyhow::anyhow!("gone"))).unwrap();
        assert!(said.contains("the list read last"), "{said}");
        assert_eq!(list.as_deref(), Some(&["src/hook.rs".to_string()][..]));
    }

    #[test]
    fn a_running_worker_holds_the_files_its_change_touched_beyond_its_plan() {
        let plan = |number: u64, paths: &[&str], source: &str| Plan {
            repo: "acme/app".into(),
            number,
            paths: paths.iter().map(|p| p.to_string()).collect(),
            source: source.into(),
            high_risk: false,
            basis: None,
            error: None,
        };
        let changed = |seq: u64, repo: &str, number: u64, paths: &[&str]| {
            event(
                seq,
                EV_CHANGED,
                json!({"repo": repo, "number": number, "round": 1, "paths": paths}),
            )
        };
        let events = [
            // Before the worker started: an earlier run of the item, whose branch a resumed run
            // keeps, so its latest is held too.
            changed(2, "acme/app", 5, &["older.rs"]),
            changed(3, "acme/app", 5, &["old.rs"]),
            changed(11, "acme/app", 5, &["src/a.rs", "src/b.rs"]),
            changed(12, "acme/app", 5, &["src/c.rs"]),
            // Another repository's #5, and another item.
            changed(13, "acme/other", 5, &["x.rs"]),
            changed(14, "acme/app", 6, &["y.rs"]),
        ];
        let worker = plan(5, &["src/a.rs"], "plan");
        let failed = plan(7, &[], "failed");
        let now = workers_now(
            &events,
            "acme/app",
            [(10, &worker), (10, &failed)].into_iter(),
        );
        assert_eq!(
            now[&5].paths,
            ["src/a.rs", "old.rs", "src/b.rs", "src/c.rs"]
        );
        assert!(now[&7].paths.is_empty());
        // So an item whose plan names a file the worker went on to edit waits for it, and one
        // that touches none of them doesn't.
        let running: Vec<&Plan> = now.values().collect();
        assert!(blocked_by(&plan(8, &["src/c.rs"], "plan"), &[&now[&5]]).is_some());
        assert!(blocked_by(&plan(8, &["y.rs", "older.rs"], "plan"), &[&now[&5]]).is_none());
        assert!(blocked_by(&plan(8, &["old.rs"], "plan"), &[&now[&5]]).is_some());
        assert!(blocked_by(&plan(8, &["y.rs"], "plan"), &running).is_some());
        // A waiting item holds its latest earlier change's files too, so it waits for a worker
        // editing one of them, as that worker would have kept it out had it run first.
        let waiting = BTreeMap::from([(5, plan(5, &["z.rs"], "plan"))]);
        let waiting = waiting_now(&events, "acme/app", &waiting);
        assert_eq!(waiting[&5].paths, ["z.rs", "src/c.rs"]);
        let worker = plan(9, &["src/c.rs"], "plan");
        assert_eq!(
            blocked_by(&waiting[&5], &[&worker]),
            Some((9, "src/c.rs".into()))
        );
    }

    #[test]
    fn a_text_basis_is_the_same_in_every_release() {
        // A fixed value: changing the function would make every recorded plan look stale.
        assert_eq!(text_basis("", ""), "af63bd4c8601b7df");
        assert_ne!(text_basis("a", "b"), text_basis("ab", ""));
    }

    #[cfg(unix)]
    #[test]
    fn stopping_ends_a_worker_that_never_stops() {
        let mut quick = Command::new("true").spawn().unwrap();
        let mut stuck = Command::new("sleep").arg("60").spawn().unwrap();
        let started = Instant::now();
        stop_children(
            [&mut quick, &mut stuck].into_iter(),
            Duration::from_millis(300),
        );
        assert!(started.elapsed() < Duration::from_secs(10));
        assert!(stuck.try_wait().unwrap().is_some());
        assert!(quick.try_wait().unwrap().is_some());
    }

    #[cfg(unix)]
    #[test]
    fn reaping_planners_fails_only_the_plans_that_recorded_none() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        let at = record(&home, "test.start", json!({})).unwrap().seq;
        let planned = |number: u64| {
            let plan = json!({"repo": "acme/app", "number": number, "paths": ["src/"],
                "source": "plan"});
            record(&home, EV_POOL_PLANNED, plan).unwrap();
        };
        let ended = || {
            let mut child = Command::new("true").spawn().unwrap();
            child.wait().unwrap();
            child
        };
        let long_ago = Instant::now() - Duration::from_secs(120);
        let sleep = || Command::new("sleep").arg("60").spawn().unwrap();
        let mut planners = BTreeMap::new();
        // Hung past the limit, with and without a plan recorded just before it was ended.
        planners.insert(1, (sleep(), at, long_ago));
        planners.insert(2, (sleep(), at, long_ago));
        // Ended by itself, with and without a plan.
        planners.insert(3, (ended(), at, Instant::now()));
        planners.insert(4, (ended(), at, Instant::now()));
        // Still going, within the limit.
        planners.insert(5, (sleep(), at, Instant::now()));
        planned(2);
        planned(3);
        let quick = Duration::from_millis(100);
        let failed = reap(
            &home,
            "acme/app",
            &mut planners,
            &mut BTreeMap::new(),
            Duration::from_secs(60),
            quick,
        )
        .unwrap();
        let numbers: Vec<u64> = failed.iter().map(|(n, _)| *n).collect();
        assert_eq!(numbers, [1, 4], "{failed:?}");
        assert!(failed[0].1.contains("took longer than"), "{failed:?}");
        assert_eq!(failed[1].1, "the plan of #4 ended without one");
        assert_eq!(planners.keys().copied().collect::<Vec<_>>(), [5]);
        let (mut going, _, _) = planners.remove(&5).unwrap();
        let _ = going.kill();
        let _ = going.wait();
    }

    /// A planner refused because another `paja pool plan` of the item holds its lock waits for
    /// that plan: no failure while the lock is held, the other plan's record counts, and with
    /// the lock let go and nothing recorded it failed.
    #[cfg(unix)]
    #[test]
    fn a_planner_refused_by_another_plan_waits_for_that_plan() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        let at = record(&home, "test.start", json!({})).unwrap().seq;
        let ended = || {
            let mut child = Command::new("true").spawn().unwrap();
            child.wait().unwrap();
            child
        };
        let long_ago = Instant::now() - Duration::from_secs(50);
        let (limit, grace) = (Duration::from_secs(60), Duration::from_millis(100));
        let mut planners = BTreeMap::new();
        planners.insert(5, (ended(), at, long_ago));
        planners.insert(6, (ended(), at, long_ago));
        let other5 = home.try_plan_lock("acme/app", 5).unwrap().unwrap();
        let other6 = home.try_plan_lock("acme/app", 6).unwrap().unwrap();
        let mut elsewhere = BTreeMap::new();
        let failed = reap(
            &home,
            "acme/app",
            &mut planners,
            &mut elsewhere,
            limit,
            grace,
        )
        .unwrap();
        assert!(failed.is_empty(), "{failed:?}");
        // Both now wait on the other plan, as an item the pool found held before starting one
        // does, with the wait counted from the refusal.
        assert!(planners.is_empty());
        assert_eq!(elsewhere.keys().copied().collect::<Vec<_>>(), [5, 6]);
        assert!(elsewhere[&5].elapsed() < Duration::from_secs(5));
        // Once the other plans let go, or an item leaves the queue, the wait on it ends.
        drop(other5);
        // Another test's child forked at that moment holds the lock until it execs.
        let deadline = Instant::now() + Duration::from_secs(5);
        while home.plan_held("acme/app", 5).unwrap() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        keep_waiting(&mut elsewhere, &BTreeSet::from([5, 6, 7]), |n| {
            home.plan_held("acme/app", n).unwrap_or(false)
        });
        assert_eq!(elsewhere.keys().copied().collect::<Vec<_>>(), [6]);
        keep_waiting(&mut elsewhere, &BTreeSet::from([5]), |_| true);
        assert!(elsewhere.is_empty());
        drop(other6);
        // Past the limit, the wait ends and the plan fails, unless a plan was recorded just
        // before; one not yet past it stays.
        let old = Instant::now() - Duration::from_secs(120);
        elsewhere.extend([(5, old), (6, old), (7, old), (8, Instant::now())]);
        let plan = |number: u64, source: &str| Plan {
            repo: "acme/app".into(),
            number,
            paths: vec!["src/".into()],
            source: source.into(),
            high_risk: false,
            basis: None,
            error: None,
        };
        let plans = BTreeMap::from([(5, plan(5, "plan")), (6, plan(6, "failed"))]);
        assert_eq!(give_up(&mut elsewhere, &plans, limit), [6, 7]);
        assert_eq!(elsewhere.keys().copied().collect::<Vec<_>>(), [8]);
    }

    #[cfg(unix)]
    #[test]
    fn a_planner_past_its_limit_is_ended() {
        let mut planners = BTreeMap::new();
        let long_ago = Instant::now() - Duration::from_secs(5);
        let hung = Command::new("sleep").arg("60").spawn().unwrap();
        let fresh = Command::new("sleep").arg("60").spawn().unwrap();
        planners.insert(3, (hung, 0, long_ago));
        planners.insert(4, (fresh, 0, Instant::now()));
        let quick = Duration::from_millis(100);
        assert_eq!(
            end_overdue(&mut planners, Duration::from_secs(1), quick),
            [3]
        );
        assert!(planners
            .get_mut(&3)
            .unwrap()
            .0
            .try_wait()
            .unwrap()
            .is_some());
        let young = &mut planners.get_mut(&4).unwrap().0;
        assert!(young.try_wait().unwrap().is_none());
        let _ = young.kill();
        let _ = young.wait();
    }

    /// A planner just past its limit is told `stop now` and left to end by itself: the pool
    /// doesn't wait for it, and once it has ended its plan failed for its time.
    #[cfg(unix)]
    #[test]
    fn an_overdue_planner_is_told_to_stop_without_the_pool_waiting() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        let at = record(&home, "test.start", json!({})).unwrap().seq;
        let told = dir.path().join("told");
        let planner = Command::new("sh")
            .arg("-c")
            .arg(format!("read line; echo \"$line\" > '{}'", told.display()))
            .stdin(Stdio::piped())
            .spawn()
            .unwrap();
        let mut planners = BTreeMap::new();
        planners.insert(3, (planner, at, Instant::now() - Duration::from_secs(2)));
        let started = Instant::now();
        let limit = Duration::from_secs(1);
        let grace = Duration::from_secs(60);
        assert!(reap(
            &home,
            "acme/app",
            &mut planners,
            &mut BTreeMap::new(),
            limit,
            grace
        )
        .unwrap()
        .is_empty());
        assert!(started.elapsed() < Duration::from_secs(5));
        let deadline = Instant::now() + Duration::from_secs(10);
        let failed = loop {
            let failed = reap(
                &home,
                "acme/app",
                &mut planners,
                &mut BTreeMap::new(),
                limit,
                grace,
            )
            .unwrap();
            if !failed.is_empty() || Instant::now() > deadline {
                break failed;
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        assert_eq!(std::fs::read_to_string(&told).unwrap().trim(), "stop now");
        assert_eq!(failed.len(), 1, "{failed:?}");
        assert!(failed[0].1.contains("took longer than"), "{failed:?}");
        assert!(planners.is_empty());
    }

    /// A stopped planner is left alone through its grace, then killed.
    #[cfg(unix)]
    #[test]
    fn a_stopped_planner_still_going_past_its_grace_is_killed() {
        let spawn = || {
            let mut cmd = Command::new("sleep");
            crate::platform::own_process_group(&mut cmd);
            cmd.arg("60").stdin(Stdio::piped()).spawn().unwrap()
        };
        let mut stopped = vec![
            (spawn(), Instant::now() - Duration::from_secs(10)),
            (spawn(), Instant::now()),
        ];
        let old = stopped[0].0.id().to_string();
        reap_stopped(&mut stopped, Duration::from_secs(5));
        assert_eq!(stopped.len(), 1);
        let alive = Command::new("kill").args(["-0", &old]).status().unwrap();
        assert!(
            !alive.success(),
            "the planner past its grace is still running"
        );
        let (mut young, _) = stopped.pop().unwrap();
        assert!(young.try_wait().unwrap().is_none());
        let _ = young.kill();
        let _ = young.wait();
    }

    fn event(seq: u64, kind: &str, data: Value) -> Event {
        Event {
            v: 1,
            seq,
            ts_ms: seq * 1000,
            kind: kind.to_string(),
            data,
        }
    }

    fn item(number: u64, waiting_on: &[u64]) -> WorkItem {
        serde_json::from_value(json!({
            "repo": "acme/app", "number": number, "title": format!("item {number}"), "body": "",
            "url": "u", "open": true, "status": "queued", "waiting_on": waiting_on,
        }))
        .unwrap()
    }

    fn worker(seq: u64, worker: u32, number: u64, stage: &str, step: Option<&str>) -> Event {
        event(
            seq,
            EV_POOL_WORKER,
            record_worker_data("acme/app", worker, number, stage, step),
        )
    }

    #[test]
    fn the_status_is_the_replayed_workers() {
        let events = vec![
            event(
                1,
                EV_POOL_WORKERS,
                json!({"repo": "acme/app", "workers": 2}),
            ),
            event(
                2,
                EV_POOL_STARTED,
                json!({"repo": "acme/app", "workers": 2}),
            ),
            worker(3, 1, 5, "starting", None),
            worker(4, 2, 6, "starting", None),
            worker(5, 1, 5, "build", Some("build")),
            event(
                6,
                EV_ROUND,
                json!({"repo": "acme/app", "number": 5, "round": 1,
                       "steps": [{"step": "build", "cost_usd": 0.25}, {"step": "review", "cost_usd": 0.5}]}),
            ),
            worker(7, 1, 5, "review", Some("review")),
            worker(8, 2, 6, "done", None),
            event(
                9,
                EV_LANDED,
                json!({"repo": "acme/app", "number": 6, "pr": "p/6"}),
            ),
            event(
                10,
                EV_POOL_WORKERS,
                json!({"repo": "acme/app", "workers": 3}),
            ),
            // Another repository's pool is not this one's.
            event(
                11,
                EV_POOL_WORKERS,
                json!({"repo": "acme/other", "workers": 9}),
            ),
        ];
        let items = [item(7, &[]), item(8, &[5])];
        let status = from_events(&events, "acme/app", true, &items, 0);
        assert_eq!(status.state, "running");
        assert_eq!(status.target, 3);
        assert_eq!(status.busy, 1);
        assert_eq!(status.admitted, vec![5]);
        let one = &status.workers[0];
        assert_eq!((one.worker, one.number), (1, 5));
        assert_eq!(
            (one.stage.as_str(), one.step.as_deref()),
            ("review", Some("review"))
        );
        assert_eq!(one.since_ms, 7000);
        assert!((one.spent_usd - 0.75).abs() < 1e-9);
        assert_eq!(status.waiting[0].why, "no free worker");
        assert_eq!(status.waiting[1].why, "waits on #5");
        assert!(!status.waiting[1].outside);
        assert!(status.waiting[0].ready && !status.waiting[1].ready);
        assert_eq!(status.landed[0].number, 6);
        assert_eq!(status.started_ms, Some(2000));
        assert!((status.spent_usd - 0.75).abs() < 1e-9);
        assert_eq!(status.landed_since_start, 1);
        assert_eq!((status.held, status.ready), (0, 1));
        let text = describe(&status, 67_000);
        assert!(text.contains("running, 1 busy of 3 workers"), "{text}");
        assert!(text.contains("1m00s"), "{text}");
    }

    #[test]
    fn a_worker_paused_by_a_used_up_window_holds_the_pool_until_it_resets() {
        let why = "the weekly usage window is 97% used (Paja stops at 95%)";
        let paused = |seq: u64, repo: &str| {
            let mut done = record_worker_data(repo, 1, 5, "done", None);
            done["outcome"] = json!("paused");
            done["resets_at"] = json!(90_000);
            done["why"] = json!(why);
            event(seq, EV_POOL_WORKER, done)
        };
        let mut events = vec![
            event(
                1,
                EV_POOL_STARTED,
                json!({"repo": "acme/app", "workers": 1}),
            ),
            worker(2, 1, 5, "starting", None),
            paused(3, "acme/app"),
        ];
        let held = pause_why(&events, "acme/app", 50_000);
        assert_eq!(held, Some((90_000, why.to_string())));
        // Another repository's pool, and the time after the reset, aren't held.
        assert_eq!(pause_why(&events, "acme/other", 50_000), None);
        assert_eq!(pause_why(&events, "acme/app", 90_000), None);
        // The status says so, and its queued items wait for the reset, not for a worker.
        let status = from_events(&events, "acme/app", true, &[item(5, &[])], 50_000);
        let pause = status.paused.clone().expect("paused");
        assert_eq!((pause.until_ms, pause.why.as_str()), (90_000, why));
        assert!(
            status.waiting[0]
                .why
                .starts_with("paused until a usage window resets at "),
            "{}",
            status.waiting[0].why
        );
        assert_eq!(status.ready, 0);
        assert!(describe(&status, 50_000).contains("paused until "));
        // Changing the weekly limit releases the hold: the next run judges the new share.
        events.push(event(
            4,
            crate::settings::EV_SET,
            json!({"key": "weekly-limit", "value": 99}),
        ));
        assert_eq!(pause_why(&events, "acme/app", 50_000), None);
        // So does a change made while the worker's run was starting, before it ended paused.
        events.truncate(2);
        events.push(event(
            3,
            crate::settings::EV_SET,
            json!({"key": "weekly-limit", "value": 99}),
        ));
        events.push(paused(4, "acme/app"));
        assert_eq!(pause_why(&events, "acme/app", 50_000), None);
        // So does a usage check since the worker started that found the window allows work.
        events.truncate(3);
        events.push(event(
            4,
            super::super::EV_USAGE_CHECKED,
            json!({"held": false, "step": {"step": "usage-check"}}),
        ));
        assert_eq!(pause_why(&events, "acme/app", 50_000), None);
        // A worker that ends otherwise later releases it too.
        events.truncate(2);
        events.push(paused(3, "acme/app"));
        let mut landed = record_worker_data("acme/app", 1, 6, "done", None);
        landed["outcome"] = json!("landed");
        events.push(event(5, EV_POOL_WORKER, landed));
        assert_eq!(pause_why(&events, "acme/app", 50_000), None);
    }

    #[test]
    fn landed_last_day_counts_every_landing_of_the_day_not_only_the_latest_five() {
        let now = 10 * DAY_MS;
        let landing = |seq: u64, number: u64, ts_ms: u64| Event {
            ts_ms,
            ..event(
                seq,
                EV_LANDED,
                json!({"repo": "acme/app", "number": number}),
            )
        };
        let mut events: Vec<Event> = (1..=7).map(|n| landing(n, n, now - n * 60_000)).collect();
        // Exactly a day ago still counts; a moment before it, and another repository's landing
        // today, don't.
        events.push(landing(8, 8, now - DAY_MS));
        events.push(landing(10, 10, now - DAY_MS - 1));
        events.push(Event {
            ts_ms: now,
            ..event(9, EV_LANDED, json!({"repo": "acme/other", "number": 9}))
        });
        let status = from_events(&events, "acme/app", false, &[], now);
        assert_eq!(status.landed.len(), LANDINGS);
        assert_eq!(status.landed_last_day, 8);
    }

    #[test]
    fn the_area_is_the_longest_shared_directory_or_the_first_top_folder() {
        let paths = |p: &[&str]| p.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(area(&[]), "");
        assert_eq!(area(&paths(&["crates/paja/src/a.rs"])), "crates/paja/src");
        assert_eq!(
            area(&paths(&["crates/paja/src/a.rs", "crates/paja/tests/b.rs"])),
            "crates/paja"
        );
        assert_eq!(area(&paths(&["docs/a.md", "crates/b.rs"])), "docs");
        assert_eq!(area(&paths(&["Cargo.toml"])), "");
    }

    #[test]
    fn a_worker_counts_what_its_running_round_spent_so_far_until_the_round_is_recorded() {
        let r = "acme/app";
        let live = |seq, number, call: &str, n: u64, cost: Option<f64>| {
            event(
                seq,
                super::super::EV_USAGE_LIVE,
                json!({"repo": r, "number": number, "round": 2, "role": "fix", "call": call,
                       "input_tokens": n, "output_tokens": n, "cache_read_input_tokens": n,
                       "cache_creation_input_tokens": n, "cost_usd": cost,
                       "done": cost.is_some()}),
            )
        };
        let round = |seq| {
            event(
                seq,
                EV_ROUND,
                json!({"repo": r, "number": 6, "round": 1, "next": {"feedback": "fix"},
                       "steps": [{"input_tokens": 10, "output_tokens": 10,
                                  "cache_read_input_tokens": 10,
                                  "cache_creation_input_tokens": 10, "cost_usd": 1.0}]}),
            )
        };
        let mut events = vec![
            event(1, EV_POOL_STARTED, json!({"repo": r, "workers": 2})),
            worker(2, 1, 6, "starting", None),
            // Round 1's own figures replace what its sessions recorded while they ran.
            live(3, 6, "a", 9, Some(0.9)),
            round(4),
            // Round 2: one session still running, its latest figures counted once, and one
            // that ended with its cost.
            live(5, 6, "b", 1, None),
            live(6, 6, "b", 2, None),
            live(7, 6, "c", 3, Some(0.5)),
            // Another item's sessions, not on a worker, count nowhere.
            live(8, 9, "d", 100, None),
            worker(9, 1, 6, "build", Some("fix")),
        ];
        let status = from_events(&events, r, true, &[], 0);
        let six = &status.workers[0];
        assert_eq!(six.tokens, 40 + 8 + 12);
        assert!((six.spent_usd - 1.5).abs() < 1e-9, "{}", six.spent_usd);
        assert_eq!(six.uncosted_tokens, 8);
        assert_eq!(status.tokens, 60);
        assert!(
            (status.spent_usd - 1.5).abs() < 1e-9,
            "{}",
            status.spent_usd
        );
        assert_eq!(status.uncosted_tokens, 8);
        // Once round 2 is recorded, its own figures are the worker's, and nothing is open.
        events.push(event(
            10,
            EV_ROUND,
            json!({"repo": r, "number": 6, "round": 2, "steps": [{"input_tokens": 5,
                   "output_tokens": 5, "cache_read_input_tokens": 5,
                   "cache_creation_input_tokens": 5, "cost_usd": 0.75}]}),
        ));
        let status = from_events(&events, r, true, &[], 0);
        let six = &status.workers[0];
        assert_eq!(six.tokens, 60);
        assert!((six.spent_usd - 1.75).abs() < 1e-9, "{}", six.spent_usd);
        assert_eq!((six.uncosted_tokens, status.uncosted_tokens), (0, 0));
        assert_eq!(status.tokens, 60);
    }

    #[test]
    fn workers_show_their_round_reviews_time_and_tokens_and_items_out_show_how_they_left() {
        let r = "acme/app";
        let admitted = |seq, worker, number, high_risk, paths: &[&str]| {
            event(
                seq,
                EV_POOL_ADMITTED,
                json!({"repo": r, "number": number, "worker": worker, "paths": paths,
                       "source": "spec", "high_risk": high_risk}),
            )
        };
        let tokens = |n: u64| {
            json!({"input_tokens": n, "output_tokens": n,
            "cache_read_input_tokens": n, "cache_creation_input_tokens": n})
        };
        let round = |seq, number, n, next: bool| {
            let mut data = json!({"repo": r, "number": number, "round": n,
                "steps": [tokens(10), {"input_tokens": 1}]});
            if next {
                data["next"] = json!({"feedback": "fix"});
            }
            event(seq, EV_ROUND, data)
        };
        let step = |seq, number, n, reviewer: Option<u32>, reviewers: Option<u32>| {
            event(
                seq,
                EV_STEP,
                json!({"repo": r, "number": number, "round": n,
                       "role": if reviewer.is_some() { "review" } else { "build" },
                       "reviewer": reviewer, "reviewers": reviewers}),
            )
        };
        let reviewed = |seq, number, n, reviewer, verdict| {
            event(
                seq,
                super::super::EV_REVIEWED,
                json!({"repo": r, "number": number, "round": n, "reviewer": reviewer,
                       "verdict": verdict}),
            )
        };
        let closed =
            |seq, number| event(seq, jono::EV_CLOSED, json!({"repo": r, "number": number}));
        let done = |seq, worker, number, outcome| {
            let mut data = record_worker_data(r, worker, number, "done", None);
            data["outcome"] = json!(outcome);
            event(seq, EV_POOL_WORKER, data)
        };
        let events = vec![
            event(1, EV_POOL_STARTED, json!({"repo": r, "workers": 3})),
            // Four items leave first: landed, held, failed and retired.
            worker(2, 1, 11, "starting", None),
            done(3, 1, 11, "landed"),
            worker(4, 1, 12, "starting", None),
            done(5, 1, 12, "escalated"),
            worker(6, 1, 13, "starting", None),
            done(7, 1, 13, "error"),
            worker(8, 1, 14, "starting", None),
            closed(9, 14),
            done(10, 1, 14, "idle"),
            // A stopped item went back to the queue: it did not leave.
            worker(11, 1, 15, "starting", None),
            done(12, 1, 15, "stopped"),
            // Worker 1: #5, first round, building.
            worker(20, 1, 5, "starting", None),
            admitted(21, 1, 5, false, &["docs/a.md", "docs/b.md"]),
            step(22, 5, 1, None, None),
            worker(23, 1, 5, "build", Some("build")),
            // Worker 2: #6, in its second round (rework 1), one reviewer still out.
            worker(30, 2, 6, "starting", None),
            admitted(31, 2, 6, false, &["crates/x/src/a.rs"]),
            round(32, 6, 1, true),
            step(33, 6, 2, None, None),
            step(34, 6, 2, Some(1), Some(1)),
            worker(35, 2, 6, "review", Some("review")),
            // Worker 3: #7, high risk, third round, one of two reviewers passed.
            worker(40, 3, 7, "starting", None),
            admitted(41, 3, 7, true, &["a.rs"]),
            round(42, 7, 1, true),
            round(43, 7, 2, true),
            step(44, 7, 3, Some(1), Some(2)),
            reviewed(45, 7, 3, 1, "land"),
            step(46, 7, 3, Some(2), Some(2)),
            worker(47, 3, 7, "review", Some("review")),
        ];
        let items = [item(11, &[]), item(14, &[])];
        let status = from_events(&events, r, true, &items, 0);
        let by = |n: u64| status.workers.iter().find(|l| l.number == n).unwrap();
        assert_eq!((by(5).round, by(6).round, by(7).round), (1, 2, 3));
        assert_eq!(by(5).admitted_ms, 21_000);
        assert_eq!(by(5).area, "docs");
        assert_eq!(by(5).tokens, 0);
        // A finished round's complete steps count; the step with figures missing adds nothing.
        assert_eq!(by(6).tokens, 40);
        assert_eq!(by(7).tokens, 80);
        assert!(by(5).reviews.is_empty());
        assert_eq!(by(6).reviews, ["pending"]);
        assert_eq!(by(7).reviews, ["pass", "pending"]);
        assert_eq!(status.tokens, 120);
        // No worker count was ever recorded: a new pool starts with one worker.
        assert_eq!(status.target, 1);
        let out: Vec<(u64, &str)> = status
            .out
            .iter()
            .map(|o| (o.number, o.outcome.as_str()))
            .collect();
        assert_eq!(
            out,
            [
                (14, "retired"),
                (13, "failed"),
                (12, "held"),
                (11, "landed")
            ]
        );
        assert_eq!(status.out[0].ts_ms, 10_000);
        assert_eq!(status.out[3].title, "item 11");
        // Failed (#13) and retired (#14) both left without landing or being held.
        assert_eq!(status.retired_since_start, 2);
        // A reviewer's block shows, and a stopped pool has no workers and none since its start.
        let mut more = events.clone();
        more.push(reviewed(48, 7, 3, 2, "changes"));
        let status = from_events(&more, r, true, &items, 0);
        assert_eq!(
            status
                .workers
                .iter()
                .find(|l| l.number == 7)
                .unwrap()
                .reviews,
            ["pass", "block"]
        );
        let stopped = from_events(&events, r, false, &items, 0);
        assert_eq!(stopped.retired_since_start, 0);
        assert_eq!(stopped.tokens, 0);
        // Only the latest five are out.
        let mut many = events.clone();
        many.extend([
            worker(50, 1, 16, "starting", None),
            done(51, 1, 16, "landed"),
            worker(52, 1, 17, "starting", None),
            done(53, 1, 17, "landed"),
        ]);
        let status = from_events(&many, r, true, &items, 0);
        assert_eq!(status.out.len(), 5);
        assert_eq!(status.out[0].number, 17);
    }

    #[test]
    fn a_waiting_item_holds_its_earlier_branch_s_files_in_the_status() {
        let planned = |seq: u64, number: u64, path: &str| {
            event(
                seq,
                EV_POOL_PLANNED,
                json!({"repo": "acme/app", "number": number, "paths": [path],
                       "source": "plan", "high_risk": false}),
            )
        };
        let events = vec![
            // An earlier run of #6 left its branch editing src/c.rs.
            event(
                1,
                EV_CHANGED,
                json!({"repo": "acme/app", "number": 6, "round": 1, "paths": ["src/c.rs"]}),
            ),
            event(
                2,
                EV_POOL_STARTED,
                json!({"repo": "acme/app", "workers": 2}),
            ),
            planned(3, 9, "src/c.rs"),
            planned(4, 6, "z.rs"),
            worker(5, 1, 9, "starting", None),
            event(
                6,
                EV_POOL_ADMITTED,
                json!({"repo": "acme/app", "number": 9, "worker": 1, "paths": ["src/c.rs"],
                       "source": "plan", "high_risk": false}),
            ),
            worker(7, 1, 9, "build", Some("build")),
        ];
        let status = from_events(&events, "acme/app", true, &[item(6, &[])], 0);
        let waiting = &status.waiting[0];
        assert_eq!(waiting.why, "overlaps #9: src/c.rs", "{waiting:?}");
        assert_eq!(waiting.paths, ["src/c.rs", "z.rs"]);
    }

    #[test]
    fn an_item_whose_worker_errored_says_why_and_what_to_do() {
        let mut done = worker(4, 1, 5, "done", None);
        done.data["outcome"] = json!("error");
        done.data["error"] = json!("no `claude` on PATH");
        let mut events = vec![
            event(
                1,
                EV_POOL_STARTED,
                json!({"repo": "acme/app", "workers": 1}),
            ),
            worker(2, 1, 5, "starting", None),
            worker(3, 1, 5, "build", Some("build")),
            done,
        ];
        let status = from_events(&events, "acme/app", true, &[item(5, &[]), item(6, &[])], 0);
        let why = &status.waiting[0].why;
        assert!(
            why.starts_with("its last run failed: no `claude` on PATH. Fix that")
                && why.contains("stop and start the pool")
                && why.contains("timed sync"),
            "{why}"
        );
        assert_eq!(status.waiting[1].why, "no free worker");
        // An error that ends in a full stop gets no second one.
        events[3].data["error"] = json!("no `claude` on PATH.");
        let status = from_events(&events, "acme/app", true, &[item(5, &[])], 0);
        let why = &status.waiting[0].why;
        assert!(
            why.starts_with("its last run failed: no `claude` on PATH. Fix"),
            "{why}"
        );
        // An older release's worker recorded no error: the pool's output has it.
        events[3].data.as_object_mut().unwrap().remove("error");
        let status = from_events(&events, "acme/app", true, &[item(5, &[])], 0);
        assert!(
            status.waiting[0]
                .why
                .starts_with("its last run failed (the pool's output says why"),
            "{:?}",
            status.waiting
        );
    }

    #[test]
    fn the_land_turn_and_the_merging_queue_come_from_the_workers_latest_turn_events() {
        let turn = |seq, kind, number| {
            event(
                seq,
                kind,
                json!({"repo": "acme/app", "number": number, "round": 1}),
            )
        };
        let round = |seq, number| {
            event(
                seq,
                EV_ROUND,
                json!({"repo": "acme/app", "number": number, "round": 1, "steps": []}),
            )
        };
        let mut events = vec![
            event(
                1,
                EV_POOL_STARTED,
                json!({"repo": "acme/app", "workers": 3}),
            ),
            worker(2, 1, 5, "starting", None),
            worker(3, 2, 6, "starting", None),
            worker(4, 3, 7, "starting", None),
            round(5, 5),
            round(6, 6),
            round(7, 7),
            turn(8, EV_LANDING, 5),
            turn(9, EV_MERGING, 7),
            turn(10, EV_MERGING, 6),
        ];
        let status = from_events(&events, "acme/app", true, &[], 0);
        assert_eq!(status.landing, Some(5));
        assert_eq!(status.merging, vec![7, 6]);
        let text = describe(&status, 10_000);
        assert!(
            text.contains("landing: #5\nwaiting to land: #7, #6"),
            "{text}"
        );
        // #5 went back for a round; #7 took the turn.
        events.extend([round(11, 5), turn(12, EV_LANDING, 7)]);
        let status = from_events(&events, "acme/app", true, &[], 0);
        assert_eq!((status.landing, status.merging), (Some(7), vec![6]));
        // A log written before the rename names them `pool.landing` and `pool.merging`.
        use super::super::land::{OLD_LANDING, OLD_MERGING};
        let mut old = events.clone();
        for e in &mut old {
            e.kind = match e.kind.as_str() {
                EV_LANDING => OLD_LANDING.to_string(),
                EV_MERGING => OLD_MERGING.to_string(),
                _ => e.kind.clone(),
            };
        }
        let status = from_events(&old, "acme/app", true, &[], 0);
        assert_eq!((status.landing, status.merging), (Some(7), vec![6]));
        // Upgraded midway: #5 took the turn and #6 began to wait under the old names, #7 began
        // to wait after the upgrade; then #6 takes the turn under the new name.
        events.truncate(7);
        events.extend([
            turn(8, OLD_LANDING, 5),
            turn(9, OLD_MERGING, 6),
            turn(10, EV_MERGING, 7),
        ]);
        let status = from_events(&events, "acme/app", true, &[], 0);
        assert_eq!((status.landing, status.merging), (Some(5), vec![6, 7]));
        events.extend([round(11, 5), turn(12, EV_LANDING, 6)]);
        let status = from_events(&events, "acme/app", true, &[], 0);
        assert_eq!((status.landing, status.merging), (Some(6), vec![7]));
    }

    #[test]
    fn items_are_admitted_in_queue_order_and_skipped_only_for_an_overlap() {
        let plan = |number, path: &str| Plan {
            repo: "acme/app".into(),
            number,
            paths: vec![path.to_string()],
            source: "spec".into(),
            high_risk: false,
            basis: None,
            error: None,
        };
        let numbers = |plans: Vec<&Plan>| plans.iter().map(|p| p.number).collect::<Vec<_>>();
        let none = BTreeSet::new();
        // #5 is still being planned when #6's plan is in: #6 waits for it.
        let plans: BTreeMap<u64, Plan> = [(6, plan(6, "b.rs")), (7, plan(7, "c.rs"))].into();
        let (chosen, to_plan) = choose(&[5, 6, 7], &plans, &[], &BTreeSet::from([5]), 2, 1);
        assert!(chosen.is_empty());
        assert!(to_plan.is_empty(), "#5 is already being planned");
        let (_, to_plan) = choose(&[5, 6, 8], &plans, &[], &none, 2, 2);
        assert_eq!(to_plan, [5, 8]);
        // Once planned, the first two go, in order.
        let plans: BTreeMap<u64, Plan> = [
            (5, plan(5, "a.rs")),
            (6, plan(6, "b.rs")),
            (7, plan(7, "c.rs")),
        ]
        .into();
        let (chosen, _) = choose(&[5, 6, 7], &plans, &[], &none, 2, 2);
        assert_eq!(numbers(chosen), [5, 6]);
        // One that overlaps a running plan, or one chosen before it, is skipped for the next.
        let running = plan(9, "b.rs");
        let (chosen, _) = choose(&[5, 6, 7], &plans, &[&running], &none, 2, 2);
        assert_eq!(numbers(chosen), [5, 7]);
        let plans: BTreeMap<u64, Plan> = [
            (5, plan(5, "src/")),
            (6, plan(6, "src/b.rs")),
            (7, plan(7, "c.rs")),
        ]
        .into();
        let (chosen, _) = choose(&[5, 6, 7], &plans, &[], &none, 2, 2);
        assert_eq!(numbers(chosen), [5, 7]);
    }

    #[test]
    fn a_pool_that_stopped_or_died_has_no_busy_workers() {
        let events = vec![
            event(
                1,
                EV_POOL_STARTED,
                json!({"repo": "acme/app", "workers": 2}),
            ),
            worker(2, 1, 5, "build", Some("build")),
            event(3, EV_POOL_STOPPED, json!({"repo": "acme/app"})),
        ];
        let stopped = from_events(&events, "acme/app", true, &[], 0);
        assert_eq!((stopped.state.as_str(), stopped.busy), ("stopped", 0));
        // No `pool.stopped`, but no live pool holds the lock: it was killed.
        let died = from_events(&events[..2], "acme/app", false, &[item(9, &[])], 0);
        assert_eq!((died.state.as_str(), died.busy), ("stopped", 0));
        assert_eq!(died.waiting[0].why, "no pool is running");
    }

    #[test]
    fn a_tamper_stop_counts_until_a_person_checked() {
        let stop = |seq| event(seq, crate::ahjo::EV_TAMPERED, json!({"repo": "/r/.git"}));
        let checked = |seq| {
            event(
                seq,
                crate::ahjo::EV_TAMPER_CHECKED,
                json!({"repo": "/r/.git"}),
            )
        };
        assert!(!tampered(&[], "/r/.git"));
        assert!(tampered(&[stop(1)], "/r/.git"));
        assert!(!tampered(&[stop(1)], "/other/.git"));
        assert!(!tampered(&[stop(1), checked(2)], "/r/.git"));
    }

    #[test]
    fn a_repositorys_envs_are_its_work_plan_talk_triage_and_draft_ones_only() {
        let env = |name: String, created_ms: u64| crate::ahjo::Env {
            name,
            repo: std::path::PathBuf::from("/r"),
            path: std::path::PathBuf::from("/r/w"),
            branch: "b".into(),
            base_commit: "c".into(),
            port_base: 41000,
            port_count: 100,
            created_ms,
        };
        let envs = vec![
            env(jono::env_name_for("acme/app", "work-7"), 2),
            env(jono::env_name_for("acme/app", "triage"), 3),
            env(jono::env_name_for("acme/app", "plan-9"), 1),
            env(jono::env_name_for("acme/app", "talk-5"), 4),
            env(jono::env_name_for("acme/app", "draft"), 5),
            env(jono::env_name_for("acme/site", "work-7"), 0),
            env("demo".into(), 0),
        ];
        let mine: Vec<(String, Option<u64>)> = repo_envs(envs, "acme/app")
            .into_iter()
            .map(|e| (e.kind, e.number))
            .collect();
        assert_eq!(
            mine,
            [
                ("plan".to_string(), Some(9)),
                ("work".to_string(), Some(7)),
                ("triage".to_string(), None),
                ("talk".to_string(), Some(5)),
                ("draft".to_string(), None)
            ]
        );
    }

    #[test]
    fn each_step_belongs_to_a_stage() {
        for (role, stage) in [
            ("build", "build"),
            ("fix", "build"),
            ("checks", "checks"),
            ("review", "review"),
            ("review-high-risk", "review"),
            ("re-review", "review"),
            ("arbiter", "build"),
            ("ci", "land"),
            ("land", "land"),
        ] {
            assert_eq!(stage_of(role).as_str(), stage, "{role}");
        }
    }
}
