//! The pool's admission choice: from the runnable queue, the plans, the running plans, the items
//! being planned, how many workers are free and the sandbox's free space, which items to admit
//! and which to plan. Data in, data out; the pool reads the log and the disk, starts planners and
//! workers and records what it admitted.

use std::collections::{BTreeMap, BTreeSet};

use crate::mestari::decide::disk::BUILD_ROOM;
use crate::mestari::plan::{blocked_by, Plan};

/// With every worker busy, the items of the runnable `queue` to start planning, so that the first
/// `target` items a worker that frees could take, in queue order, have a plan ready or on its way.
/// One that would still wait whichever one worker ends (two `running` workers block it: an overlap
/// or a failed plan) isn't counted among them; one that a single worker blocks
/// counts, though another worker may end first and plan its next item then. A look scans at most
/// twice `target` items, so items that wait on each other never get the whole queue planned, and at
/// most `target` plans run at once, counting the `in_flight` ones.
pub(super) fn plan_ahead(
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
pub(super) fn choose<'p>(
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

/// How many of `free` workers the sandbox's disk lets the pool start, with `running` items on
/// workers, `starting` of them started too recently for their builds to show on the disk: one
/// per [`BUILD_ROOM`] of the disk's `free_space` (bytes; None where the disk isn't Paja's to keep
/// clear, which never holds one back) once a `BUILD_ROOM` is set aside for each of those, and
/// always one when nothing runs, so a pool never stands still.
pub(super) fn disk_allows(
    free: usize,
    free_space: Option<u64>,
    running: usize,
    starting: usize,
) -> usize {
    let Some(space) = free_space else {
        return free;
    };
    let reserved = BUILD_ROOM.saturating_mul(u64::try_from(starting).unwrap_or(u64::MAX));
    let fits = usize::try_from(space.saturating_sub(reserved) / BUILD_ROOM).unwrap_or(usize::MAX);
    let fits = if running == 0 { fits.max(1) } else { fits };
    free.min(fits)
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::{choose, disk_allows, plan_ahead, BUILD_ROOM};

    #[test]
    fn the_disk_admits_one_item_per_build_it_has_room_for_and_an_empty_pool_one() {
        // Too little space for another build: no second item.
        assert_eq!(disk_allows(3, Some(BUILD_ROOM - 1), 1, 0), 0);
        // An empty pool still admits one, however full the disk.
        assert_eq!(disk_allows(3, Some(0), 0, 0), 1);
        // Room for two more builds: two of three free workers.
        assert_eq!(disk_allows(3, Some(2 * BUILD_ROOM + 1), 1, 0), 2);
        // Never more than the free workers, and no disk to keep clear holds none back.
        assert_eq!(disk_allows(1, Some(10 * BUILD_ROOM), 0, 0), 1);
        assert_eq!(disk_allows(4, None, 2, 2), 4);
        assert_eq!(disk_allows(0, Some(0), 0, 0), 0);
    }

    #[test]
    fn a_build_just_started_keeps_its_room_until_the_disk_shows_it() {
        // Room for exactly one build, one item running and one admitted since: none more.
        assert_eq!(disk_allows(3, Some(BUILD_ROOM), 1, 1), 0);
        // Room for two, one of them taken by a build just started: one more.
        assert_eq!(disk_allows(3, Some(2 * BUILD_ROOM), 1, 1), 1);
        // A build that has had time to grow shows in the reading itself.
        assert_eq!(disk_allows(3, Some(BUILD_ROOM), 1, 0), 1);
    }
    use crate::mestari::plan::Plan;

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
}
