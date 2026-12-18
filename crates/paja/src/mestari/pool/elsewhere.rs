//! The items another `paja factory plan` is planning, which the factory waits on rather than planning
//! them again: until their plan is in, their lock is let go, or the wait runs too long.

use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

use crate::mestari::plan::Plan;

/// Keep waiting in `elsewhere` only on items still queued whose other plan still holds its lock.
pub(super) fn keep_waiting(
    elsewhere: &mut BTreeMap<u64, Instant>,
    queued: &BTreeSet<u64>,
    held: impl Fn(u64) -> bool,
) {
    elsewhere.retain(|&n, _| queued.contains(&n) && held(n));
}

/// Take out of `elsewhere` the items waited on for longer than `limit`, and return the ones
/// whose plan failed for it: not one the other plan recorded just now, before letting go.
pub(super) fn give_up(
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
