//! The factory as text, for `paja factory status` and `paja factory check-usage` without
//! `--json`.

use super::super::{format_utc, UsageCheck};
use super::{open_cost, PoolStatus};

/// `paja factory check-usage` as text: each window's use, then whether it still holds work back.
pub fn describe_check(check: &UsageCheck) -> String {
    let mut out: Vec<String> = check
        .windows
        .iter()
        .map(|(name, w)| {
            format!(
                "{name}: {:.0}% used, resets at {}",
                w.used_percent,
                format_utc(w.resets_at)
            )
        })
        .collect();
    out.push(match &check.hold {
        Some(hold) => format!(
            "still paused until {}: {}",
            format_utc(hold.resets_at),
            hold.why
        ),
        None => "the usage window allows work: a usage pause is released".to_string(),
    });
    out.join("\n")
}

/// `paja factory status` as text: a line for the factory, a table of its workers, then what waits
/// and what landed. `now_ms` is the clock the times in step are read against.
pub fn describe(status: &PoolStatus, now_ms: u64) -> String {
    let target = format!("{} workers", status.target);
    let mut out = vec![format!(
        "factory of {}: {}, {} busy of {target}",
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
            format_utc(pause.until_ms),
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
