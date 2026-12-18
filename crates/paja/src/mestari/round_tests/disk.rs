//! A check that fails because the sandbox's disk is full, on the in-memory branch: Vasara
//! prunes and runs the checks again on the same commit, waits for space when that isn't
//! enough, and parks the item past the wait, all without a round or a builder step.

use super::{finished, landed_in, lands, table, Bench, Work, Working, BASE, EV_CHECKED, EV_ROUND};
use crate::mestari::decide::disk::{BUILD_ROOM, FULL_FLOOR, WAIT_LIMIT};
use crate::mestari::session::Answer;
use crate::mestari::vcs::fake::FakeVcs;
use crate::mestari::RunReport;

/// A run of the checks that fails because the disk is full.
const FULL: Option<(&str, &str)> = Some((
    "cargo test",
    "error: failed to write target/debug/deps/x.rlib: No space left on device (os error 28)",
));

/// The builder's session that commits a change, and after it `then`.
fn built(then: Vec<(Answer, Option<Work>)>) -> Vec<(Answer, Option<Work>)> {
    let mut sessions = vec![(
        finished("s-1", 1.0, "Built it."),
        Some(Work::Commit(&["src/config.rs"])),
    )];
    sessions.extend(then);
    sessions
}

#[test]
fn a_check_that_fails_on_a_full_disk_and_passes_after_the_prune_goes_on_to_review() {
    let table = table();
    let vcs = FakeVcs::new(BASE);
    let agent = Working::new(&vcs, built(vec![(lands("r-1"), None)]));
    let bench = Bench::default();
    bench.free.set(Some(FULL_FLOOR / 2));
    bench.pruned_to.set(Some(BUILD_ROOM * 2));
    // The first run fails on the disk, and so does its repeat; after the prune it passes.
    bench.failures.borrow_mut().extend([FULL, FULL]);
    let report = table.run(&agent, &vcs, &bench, false).unwrap();
    assert_eq!(landed_in(&report), 1);
    assert_eq!(bench.prunes.get(), 1);
    assert_eq!(bench.waited.get(), std::time::Duration::ZERO);
    // Every run of the checks was on the commit the builder made, in the one round.
    assert_eq!(bench.checks_run.get(), 3);
    let rounds = table.events(EV_ROUND);
    assert_eq!(rounds.len(), 1, "{rounds:?}");
    assert_eq!(rounds[0]["verdict"], "land");
    assert_eq!(table.events(EV_CHECKED)[0]["commit"], "c1");
    // No builder step after the first: the next session was the reviewer's.
    let asked = agent.agent.asked();
    let roles: Vec<&str> = asked.iter().map(|a| a.role.as_str()).collect();
    assert_eq!(roles, ["build", "review"]);
}

#[test]
fn a_disk_that_stays_full_parks_the_item_naming_the_largest_directories_and_uses_no_round() {
    let table = table();
    // Parking asks the person about an item Jono knows.
    table.append(
        crate::jono::EV_IMPORTED,
        serde_json::json!({ "repo": "acme/app", "number": 9, "title": "Parse the config",
            "body": "Parse it.", "url": "u" }),
    );
    let vcs = FakeVcs::new(BASE);
    let agent = Working::new(&vcs, built(Vec::new()));
    let bench = Bench::default();
    bench.free.set(Some(FULL_FLOOR / 2));
    bench
        .failures
        .borrow_mut()
        .extend(std::iter::repeat_n(FULL, 4));
    let report = table.run(&agent, &vcs, &bench, false).unwrap();
    let RunReport::Escalated {
        question, rounds, ..
    } = &report
    else {
        panic!("the item wasn't parked: {report:?}");
    };
    assert_eq!(*rounds, 1);
    assert!(question.contains("disk is full"), "{question}");
    assert!(
        question.contains("/home/agent/.cache/paja-target/w-1"),
        "{question}"
    );
    assert_eq!(bench.prunes.get(), 1);
    // The directories are measured once, for the question.
    assert_eq!(bench.disk_reads.get(), 1);
    assert!(bench.waited.get() >= WAIT_LIMIT);
    // The checks ran before and after the prune (each with its own repeat), never while the
    // disk had no room, and no round went back to the builder.
    assert_eq!(bench.checks_run.get(), 4);
    let asked = agent.agent.asked();
    assert_eq!(asked.len(), 1);
    assert!(table
        .events(EV_ROUND)
        .iter()
        .all(|r| r["verdict"] != "checks_failed"));
    assert!(table.events(EV_CHECKED).is_empty());
}

#[test]
fn an_ordinary_failure_on_a_roomy_disk_still_goes_back_to_the_builder() {
    let table = table();
    let vcs = FakeVcs::new(BASE);
    let fix = (
        finished("s-2", 1.0, "Fixed it."),
        Some(Work::Commit(&["src/config.rs"])),
    );
    let agent = Working::new(&vcs, built(vec![fix, (lands("r-1"), None)]));
    let bench = Bench::default();
    bench.free.set(Some(BUILD_ROOM * 2));
    let failed = Some(("cargo test", "config::parses ... FAILED"));
    bench.failures.borrow_mut().extend([failed, failed]);
    let report = table.run(&agent, &vcs, &bench, false).unwrap();
    assert_eq!(landed_in(&report), 2);
    assert_eq!(bench.prunes.get(), 0);
    // An ordinary failure measures no directories.
    assert_eq!(bench.disk_reads.get(), 0);
    let rounds = table.events(EV_ROUND);
    assert_eq!(rounds[0]["verdict"], "checks_failed");
}

/// A real failure whose output says the disk is full (a test that prints those words), on a disk
/// with room or one that can't be read: pruned once, then it is the change's and goes to the
/// builder, with no wait for space.
#[test]
fn a_failure_that_says_full_on_a_disk_with_room_goes_back_to_the_builder_after_one_prune() {
    for free in [Some(BUILD_ROOM * 2), None] {
        let table = table();
        let vcs = FakeVcs::new(BASE);
        let fix = (
            finished("s-2", 1.0, "Fixed it."),
            Some(Work::Commit(&["src/config.rs"])),
        );
        let agent = Working::new(&vcs, built(vec![fix, (lands("r-1"), None)]));
        let bench = Bench::default();
        bench.free.set(free);
        // Every run of the first commit's checks fails with those words, its repeats too.
        bench.failures.borrow_mut().extend([FULL, FULL, FULL, FULL]);
        let report = table.run(&agent, &vcs, &bench, false).unwrap();
        assert_eq!(landed_in(&report), 2, "{free:?}");
        assert_eq!(bench.prunes.get(), 1, "{free:?}");
        assert_eq!(bench.waited.get(), std::time::Duration::ZERO, "{free:?}");
        assert_eq!(bench.disk_reads.get(), 0, "{free:?}");
        // Before and after the prune, each with its own repeat; then the fix's run.
        assert_eq!(bench.checks_run.get(), 5, "{free:?}");
        let rounds = table.events(EV_ROUND);
        assert_eq!(rounds[0]["verdict"], "checks_failed", "{free:?}");
        let roles: Vec<String> = agent.agent.asked().iter().map(|a| a.role.clone()).collect();
        assert_eq!(roles, ["build", "fix", "review"], "{free:?}");
    }
}
