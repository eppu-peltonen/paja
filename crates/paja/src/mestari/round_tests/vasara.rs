//! What Vasara's checks do in a round, on the in-memory branch: the structure rules first, then
//! the check commands, a failure of either sent back to the builder, a failed command repeated
//! once, and a resumed run that skips checks that already passed.

use serde_json::{json, Value};

use super::{
    finished, landed_in, lands, table, Bench, Table, Work, Working, BASE, EV_CHECKED, EV_ROUND,
    EV_STARTED,
};
use crate::mestari::session::Answer;
use crate::mestari::vcs::fake::FakeVcs;
use crate::run::EV_PROBLEM;

/// The verdict of each round recorded so far.
fn verdicts(table: &Table) -> Vec<String> {
    let rounds = table.events(EV_ROUND);
    let words = rounds
        .iter()
        .map(|r| r["verdict"].as_str().unwrap().to_string());
    words.collect()
}

/// What the run reported as problems, as `(role, round, text)`.
fn problems(table: &Table) -> Vec<(String, u64, String)> {
    let text = |p: &Value, key: &str| p[key].as_str().unwrap().to_string();
    let problems = table.events(EV_PROBLEM);
    let each = problems.iter().map(|p| {
        let round = p["round"].as_u64().unwrap();
        (text(p, "role"), round, text(p, "text"))
    });
    each.collect()
}

/// A run of the checks where `cargo test` fails on a test that depends on timing.
const FLAKY: Option<(&str, &str)> = Some(("cargo test", "timing::waits ... FAILED"));

/// One scripted session: its answer, and what it does to the branch.
type Session = (Answer, Option<Work>);

/// The builder's session that commits a change, and after it `then`.
fn built(then: Vec<Session>) -> Vec<Session> {
    let mut sessions = vec![(
        finished("s-1", 1.0, "Built it."),
        Some(Work::Commit(&["src/config.rs"])),
    )];
    sessions.extend(then);
    sessions
}

#[test]
fn a_check_that_fails_once_and_passes_when_repeated_goes_on_to_review_and_is_reported() {
    let table = table();
    let vcs = FakeVcs::new(BASE);
    let agent = Working::new(&vcs, built(vec![(lands("r-1"), None)]));
    let bench = Bench::default();
    bench.failures.borrow_mut().push_back(FLAKY);
    let report = table.run(&agent, &vcs, &bench, false).unwrap();
    assert_eq!(landed_in(&report), 1);
    assert_eq!(verdicts(&table), ["land"]);
    // The same command ran twice on the same commit, which passed.
    assert_eq!(*bench.commands.borrow(), ["cargo test", "cargo test"]);
    let checked = table.events(EV_CHECKED);
    assert_eq!(checked.len(), 1);
    assert_eq!(checked[0]["commit"], "c1");
    let problems = problems(&table);
    assert_eq!(problems.len(), 1, "{problems:?}");
    let (role, round, text) = &problems[0];
    assert_eq!((role.as_str(), *round), ("checks", 1));
    assert!(
        text.starts_with(
            "Vasara's check `cargo test` failed once and passed when run again on the same \
             commit."
        ),
        "{text}"
    );
    assert!(text.ends_with("timing::waits ... FAILED"), "{text}");
    // The reviewer was told, and asked to block the change if it could be the cause.
    let asked = agent.agent.asked();
    assert_eq!(asked[1].role, "review");
    let prompt = &asked[1].prompt;
    assert!(
        prompt.contains("`cargo test` failed the first time it ran on this commit"),
        "{prompt}"
    );
    assert!(prompt.contains("timing::waits ... FAILED"), "{prompt}");
    assert_eq!(*bench.landed.borrow(), ["c1"]);
}

#[test]
fn a_resumed_review_that_skips_the_checks_is_still_told_of_the_repeated_check() {
    let table = table();
    let vcs = FakeVcs::new(BASE);
    // The review stops at the usage limit after the checks passed on the repeat.
    let limit = crate::mestari::session::UsageLimit {
        result: None,
        error: None,
        resets_at: None,
        nearly: None,
        nearly_rejected: false,
    };
    let stopped = Answer::new(crate::mestari::session::Ended::UsageLimit(limit), "");
    let agent = Working::new(&vcs, built(vec![(stopped, None)]));
    let bench = Bench::default();
    bench.failures.borrow_mut().push_back(FLAKY);
    let report = table.run(&agent, &vcs, &bench, false).unwrap();
    assert!(
        matches!(report, super::RunReport::UsageLimit { .. }),
        "{report:?}"
    );
    assert_eq!(
        table.events(EV_CHECKED)[0]["repeated"]["command"],
        "cargo test"
    );
    // The resumed run skips the checks, and its reviewer hears of the repeat all the same.
    let agent = Working::new(&vcs, vec![(lands("r-2"), None)]);
    let report = table.run(&agent, &vcs, &bench, true).unwrap();
    assert_eq!(landed_in(&report), 1);
    assert_eq!(bench.checks_run.get(), 2);
    let asked = agent.agent.asked();
    assert_eq!(asked.len(), 1);
    let prompt = &asked[0].prompt;
    assert!(
        prompt.contains("`cargo test` failed the first time it ran on this commit"),
        "{prompt}"
    );
    assert!(prompt.contains("timing::waits ... FAILED"), "{prompt}");
}

#[test]
fn a_check_that_fails_again_when_repeated_fails_the_round_with_the_second_output() {
    let table = table();
    let vcs = FakeVcs::new(BASE);
    let fix = (
        finished("s-1", 1.5, "Fixed it."),
        Some(Work::Commit(&["src/config.rs"])),
    );
    let agent = Working::new(&vcs, built(vec![fix, (lands("r-1"), None)]));
    let bench = Bench::default();
    bench.failures.borrow_mut().extend([
        Some(("cargo test", "first run: parses ... FAILED")),
        Some(("cargo test", "second run: parses ... FAILED")),
    ]);
    let report = table.run(&agent, &vcs, &bench, false).unwrap();
    assert_eq!(landed_in(&report), 2);
    assert_eq!(verdicts(&table), ["checks_failed", "land"]);
    let rounds = table.events(EV_ROUND);
    let feedback = rounds[0]["next"]["feedback"].as_str().unwrap();
    assert!(
        feedback.contains("`cargo test` failed:\n\nsecond run: parses ... FAILED"),
        "{feedback}"
    );
    assert!(!feedback.contains("first run"), "{feedback}");
    // Twice in round 1, once on the fix.
    assert_eq!(bench.checks_run.get(), 3);
    assert!(problems(&table).is_empty());
}

#[test]
fn only_the_failed_check_is_repeated_and_the_checks_after_it_go_on() {
    let mut table = table();
    table.config.checks = ["cargo fmt --check", "cargo test", "cargo doc"]
        .map(String::from)
        .to_vec();
    let vcs = FakeVcs::new(BASE);
    let fix = (
        finished("s-1", 1.5, "Fixed it."),
        Some(Work::Commit(&["src/config.rs"])),
    );
    let agent = Working::new(&vcs, built(vec![fix, (lands("r-1"), None)]));
    let bench = Bench::default();
    // `cargo test` passes when repeated, then `cargo doc` fails: that isn't repeated.
    let doc = Some(("cargo doc", "unresolved link"));
    bench.failures.borrow_mut().extend([FLAKY, doc]);
    let report = table.run(&agent, &vcs, &bench, false).unwrap();
    assert_eq!(landed_in(&report), 2);
    assert_eq!(verdicts(&table), ["checks_failed", "land"]);
    let commands = bench.commands.borrow();
    let round_1 = [
        "cargo fmt --check",
        "cargo test",
        "cargo doc",
        "cargo test",
        "cargo doc",
    ];
    assert_eq!(commands[..5], round_1);
    let rounds = table.events(EV_ROUND);
    let feedback = rounds[0]["next"]["feedback"].as_str().unwrap();
    assert!(
        feedback.ends_with("`cargo doc` failed:\n\nunresolved link"),
        "{feedback}"
    );
    // The repeat that passed is still reported.
    let problems = problems(&table);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].2.contains("`cargo test` failed once"));
}

#[test]
fn a_failed_check_that_changed_the_tree_is_not_repeated() {
    let table = table();
    let vcs = FakeVcs::new(BASE);
    let fix = (
        finished("s-1", 1.5, "Fixed it."),
        Some(Work::Commit(&["src/config.rs"])),
    );
    let agent = Working::new(&vcs, built(vec![fix, (lands("r-1"), None)]));
    let bench = Bench {
        strays_in: Some(&vcs),
        ..Bench::default()
    };
    let fails = Some(("cargo test", "parses ... FAILED"));
    bench.failures.borrow_mut().push_back(fails);
    let report = table.run(&agent, &vcs, &bench, false).unwrap();
    assert_eq!(landed_in(&report), 2);
    assert_eq!(verdicts(&table), ["checks_failed", "land"]);
    let rounds = table.events(EV_ROUND);
    let feedback = rounds[0]["next"]["feedback"].as_str().unwrap();
    assert!(feedback.contains("parses ... FAILED"), "{feedback}");
    // Once in round 1, once on the fix: the run that wrote to the tree wasn't repeated.
    assert_eq!(bench.checks_run.get(), 2);
    assert!(problems(&table).is_empty());
}

#[test]
fn a_check_at_the_turn_to_land_that_passes_when_repeated_lands_and_is_reported() {
    let table = table();
    let vcs = FakeVcs::new(BASE);
    // While the review runs, main moves on cleanly: the turn to land merges it in and checks
    // the merge, where the check fails once.
    let review = (lands("r-1"), Some(Work::Moves("b1", &[])));
    let agent = Working::new(&vcs, built(vec![review]));
    let bench = Bench::default();
    bench.failures.borrow_mut().extend([None, FLAKY]);
    let report = table.run(&agent, &vcs, &bench, false).unwrap();
    assert_eq!(landed_in(&report), 1);
    assert_eq!(bench.checks_run.get(), 3);
    let checked = table.events(EV_CHECKED);
    let merge = checked.last().unwrap()["commit"].as_str().unwrap();
    assert_eq!(checked.last().unwrap()["base"], "b1");
    assert_eq!(*bench.landed.borrow(), [merge]);
    let problems = problems(&table);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert_eq!((problems[0].0.as_str(), problems[0].1), ("checks", 1));
}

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
    // It fails again when repeated.
    let fails = Some(("cargo test", "config::parses ... FAILED"));
    bench.failures.borrow_mut().extend([fails, fails]);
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
        .contains("`cargo test` failed:\n\nconfig::parses ... FAILED"));
    assert_eq!(bench.checks_run.get(), 3);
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
    leima::kaava::structure::parse("file-lines 10 src/**", "s", "main").unwrap()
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
