//! What Vasara's checks do in a round, on the in-memory branch: the structure rules first, then
//! the check commands, a failure of either sent back to the builder, and a resumed run that
//! skips checks that already passed.

use serde_json::json;

use super::{
    finished, landed_in, lands, table, Bench, Work, Working, BASE, EV_CHECKED, EV_ROUND, EV_STARTED,
};
use crate::mestari::vcs::fake::FakeVcs;

#[test]
fn a_build_that_fails_the_checks_is_fixed_in_the_next_round_and_lands() {
    let table = table();
    let vcs = FakeVcs::new(BASE);
    let agent = Working::new(
        &vcs,
        vec![
            (
                finished("s-1", 1.0, "Built it."),
                Some(Work::Commit(&["src/config.rs"])),
            ),
            (
                finished("s-1", 1.5, "Fixed it."),
                Some(Work::Commit(&["src/config.rs"])),
            ),
            (lands("r-1"), None),
        ],
    );
    let bench = Bench::default();
    bench
        .failures
        .borrow_mut()
        .push_back("`cargo test` failed:\n\nconfig::parses ... FAILED".into());
    let report = table.run(&agent, &vcs, &bench, false).unwrap();
    assert_eq!(landed_in(&report), 2);
    // Round 1 went back to the builder with the failure; round 2's fix passed and landed.
    let rounds = table.events(EV_ROUND);
    let verdicts: Vec<&str> = rounds
        .iter()
        .map(|r| r["verdict"].as_str().unwrap())
        .collect();
    assert_eq!(verdicts, ["checks_failed", "land"]);
    assert!(rounds[0]["next"]["feedback"]
        .as_str()
        .unwrap()
        .contains("config::parses ... FAILED"));
    assert_eq!(bench.checks_run.get(), 2);
    let checked = table.events(EV_CHECKED);
    assert_eq!(checked.len(), 1);
    assert_eq!(checked[0]["commit"], "c2");
    assert_eq!(bench.claims_renewed.get(), 1);
    // The issue was read again before the build, before the fix and before landing.
    assert_eq!(bench.still_asked.get(), 3);
    // The fix resumed the builder's session with the failure; the reviewer read the whole
    // change; the commit the checks passed on is the one that landed.
    let asked = agent.agent.asked();
    let steps: Vec<(&str, &str)> = asked
        .iter()
        .map(|a| (a.role.as_str(), a.start.as_str()))
        .collect();
    assert_eq!(steps[1..], [("fix", "resume s-1"), ("review", "fresh")]);
    assert!(asked[1].prompt.contains("config::parses ... FAILED"));
    assert!(asked[2].prompt.contains("The diff since b0: src/config.rs"));
    assert_eq!(*bench.landed.borrow(), ["c2"]);
    assert_eq!(
        vcs.pushed(),
        [("c2".into(), "refs/heads/paja/acme-9".into())]
    );
}

#[test]
fn a_resumed_run_whose_checked_commit_is_unchanged_skips_the_checks() {
    let table = table();
    let vcs = FakeVcs::new(BASE);
    // An earlier run built c1 and its checks passed there, then it stopped in the review.
    let built = vcs.commit(&["src/config.rs"]);
    let (repo, number) = ("acme/app", 9);
    table.append(
        EV_STARTED,
        json!({ "repo": repo, "number": number, "env": "acme-9", "base": BASE }),
    );
    table.append(
        EV_CHECKED,
        json!({
            "repo": repo, "number": number, "round": 1, "commit": built, "base": BASE,
            "checks_passed": 1, "landing": false,
        }),
    );
    let agent = Working::new(&vcs, vec![(lands("r-1"), None)]);
    let bench = Bench::default();
    let report = table.run(&agent, &vcs, &bench, true).unwrap();
    assert_eq!(landed_in(&report), 1);
    // Neither the build nor the checks ran again: only the review.
    assert_eq!(bench.checks_run.get(), 0);
    let asked = agent.agent.asked();
    let roles: Vec<&str> = asked.iter().map(|a| a.role.as_str()).collect();
    assert_eq!(roles, ["review"]);
    assert_eq!(table.events(EV_CHECKED).len(), 1);
    assert_eq!(bench.claims_renewed.get(), 1);
    assert_eq!(*bench.landed.borrow(), [built]);
}

/// A file budget of ten lines on everything under `src/`, read from `main`.
fn ten_lines() -> Vec<crate::structure::Rule> {
    crate::structure::parse("file-lines 10 src/**", "main").unwrap()
}

#[test]
fn a_change_that_fails_the_structure_check_goes_back_before_any_check_command_runs() {
    let mut table = table();
    table.config.structure = ten_lines();
    let vcs = FakeVcs::new(BASE);
    let agent = Working::new(
        &vcs,
        vec![
            (
                finished("s-1", 1.0, "Built it."),
                Some(Work::Sized(&[("src/config.rs", 12)])),
            ),
            (
                finished("s-1", 1.5, "Split it."),
                Some(Work::Sized(&[("src/config.rs", 6), ("src/parse.rs", 6)])),
            ),
            (lands("r-1"), None),
        ],
    );
    let bench = Bench::default();
    let report = table.run(&agent, &vcs, &bench, false).unwrap();
    assert_eq!(landed_in(&report), 2);
    let rounds = table.events(EV_ROUND);
    let verdicts: Vec<&str> = rounds
        .iter()
        .map(|r| r["verdict"].as_str().unwrap())
        .collect();
    assert_eq!(verdicts, ["structure", "land"]);
    let feedback = rounds[0]["next"]["feedback"].as_str().unwrap();
    assert!(
        feedback.contains("src/config.rs: budget 10 lines; new, not on main; 12 now"),
        "{feedback}"
    );
    // Round 1 ran no check command; only round 2's split did, and only its commit was checked.
    assert_eq!(bench.checks_run.get(), 1);
    let checked = table.events(EV_CHECKED);
    assert_eq!(checked.len(), 1);
    assert_eq!(checked[0]["commit"], "c2");
    assert_eq!(*bench.landed.borrow(), ["c2"]);
}

#[test]
fn a_change_that_passes_the_structure_check_runs_every_check_command() {
    let mut table = table();
    table.config.structure = ten_lines();
    table.config.checks = vec!["cargo fmt --check".to_string(), "cargo test".to_string()];
    // Main already holds a file over the budget, which the change doesn't make longer.
    let vcs = FakeVcs::with_files(BASE, &[("src/old.rs", 40)]);
    let agent = Working::new(
        &vcs,
        vec![
            (
                finished("s-1", 1.0, "Built it."),
                Some(Work::Sized(&[("src/config.rs", 8)])),
            ),
            (lands("r-1"), None),
        ],
    );
    let bench = Bench::default();
    let report = table.run(&agent, &vcs, &bench, false).unwrap();
    assert_eq!(landed_in(&report), 1);
    assert_eq!(bench.checks_run.get(), 1);
    assert_eq!(*bench.commands.borrow(), table.config.checks);
    let checked = table.events(EV_CHECKED);
    assert_eq!(checked.len(), 1);
    assert_eq!(checked[0]["commit"], "c1");
    assert_eq!(checked[0]["checks_passed"], 2);
    assert_eq!(checked[0]["structure"], json!({"over": 0, "inherited": 1}));
}
