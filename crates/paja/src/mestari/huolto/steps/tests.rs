//! One axis's run on a scripted agent: the look, the compare and the record, with no `claude`,
//! git or GitHub. Each test reads what the run asked and what it wrote to a throwaway log.

use std::path::Path;

use serde_json::{json, Value};

use super::Sessions;
use crate::ahjo::Env;
use crate::events::Event;
use crate::home::Home;
use crate::mestari::huolto::axes::Axis;
use crate::mestari::huolto::record::{self, TOO_BIG};
use crate::mestari::huolto::run::Run;
use crate::mestari::session::scripted::Scripted;
use crate::mestari::session::{Answer, Ended};
use crate::mestari::{Models, StepUsage};

/// A checkout that is never touched: no step here runs git.
fn env() -> Env {
    Env {
        name: "app-survey".to_string(),
        repo: "repo".into(),
        path: "no-such-worktree".into(),
        branch: "paja/app-survey".to_string(),
        base_commit: "b1".to_string(),
        port_base: 0,
        port_count: 0,
        created_ms: 0,
    }
}

/// A session that finished, spent `cost` and answered `output`.
fn answered(cost: f64, output: Value) -> Answer {
    let spent = StepUsage {
        cost_usd: Some(cost),
        ..StepUsage::default()
    };
    Answer::new(Ended::Finished, "")
        .with_spent(spent)
        .with_output(output)
}

/// A look's answer listing a problem at each of `loci`, with no spec.
fn look(loci: &[&str]) -> Answer {
    let problems: Vec<Value> = loci
        .iter()
        .map(|l| json!({"class": "long-function", "locus": l, "summary": "too long", "rule": "6"}))
        .collect();
    answered(0.5, json!({"problems": problems, "findings": []}))
}

fn compare(same: Value, checked: Value) -> Answer {
    answered(0.25, json!({"same": same, "checked": checked}))
}

/// Run `acme/app`'s `design` axis at `base` on `agent`, with what its `measure command`
/// printed, and record it as a run does once its sessions are done.
fn check(home: &Home, base: &str, agent: &Scripted, measured: Option<f64>) -> anyhow::Result<()> {
    let (env, models) = (env(), Models::default());
    let sessions = Sessions {
        agent,
        env: &env,
        models: &models,
    };
    let run = Run {
        home,
        repo: Path::new("repo"),
        name: "acme/app",
        base: base.to_string(),
        axis: Axis::design(),
        model: None,
    };
    let ran = run.look_and_compare(&sessions, "PAJA-SURVEY.", measured);
    let checked = run.settle(Ok(ran))?;
    run.record_checked(&checked, Vec::new())?;
    Ok(())
}

fn events(home: &Home, kind: &str) -> Vec<Event> {
    let all = home.events().read_all().unwrap();
    all.into_iter().filter(|e| e.kind == kind).collect()
}

fn open(home: &Home) -> Vec<String> {
    let all = home.events().read_all().unwrap();
    let status = record::replay(&all, "acme/app").status(Some("design"));
    status.axes[0].open.iter().map(|p| p.id.clone()).collect()
}

fn home() -> (tempfile::TempDir, Home) {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::at(dir.path().join("home")).unwrap();
    (dir, home)
}

#[test]
fn an_axis_run_twice_records_what_is_new_seen_again_and_gone() {
    let (_dir, home) = home();
    // The first run has nothing to compare with: every problem is new, and no compare runs.
    let first = Scripted::new([look(&["a.rs:1", "b.rs:2"])]);
    check(&home, "b1", &first, None).unwrap();
    let asked = first.asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(
        (asked[0].role.as_str(), asked[0].read_only),
        ("survey", true)
    );
    assert_eq!(open(&home), ["design-1", "design-2"]);
    let ran = &events(&home, "huolto.ran")[0].data;
    assert_eq!((&ran["measure"], &ran["new"]), (&json!(2.0), &json!(2)));

    // The second repeats a.rs, drops b.rs and adds c.rs; the compare checked b.rs, now gone.
    let second = Scripted::new([
        look(&["a.rs:1", "c.rs:3"]),
        compare(
            json!([{"entry": 1, "id": "design-1"}]),
            json!([{"id": "design-2", "verdict": "gone"}]),
        ),
    ]);
    check(&home, "b2", &second, None).unwrap();
    let asked = second.asked();
    assert_eq!(asked.len(), 2);
    let comparer = &asked[1];
    assert_eq!(comparer.role, "huolto-compare");
    assert!(comparer.read_only && comparer.schema && comparer.start == "fresh");
    assert!(comparer.prompt.starts_with("PAJA-HUOLTO-COMPARE."));
    assert!(comparer.prompt.contains("1. [long-function] a.rs:1"));
    assert!(comparer
        .prompt
        .contains("- design-2: [long-function] b.rs:2"));
    for (kind, count) in [("huolto.found", 3), ("huolto.seen", 1), ("huolto.gone", 1)] {
        assert_eq!(events(&home, kind).len(), count, "{kind}");
    }
    assert_eq!(events(&home, "huolto.gone")[0].data["id"], "design-2");
    assert_eq!(open(&home), ["design-1", "design-3"]);
    let ran = &events(&home, "huolto.ran")[1].data;
    for key in ["new", "seen", "gone"] {
        assert_eq!(ran[key], 1, "{key} in {ran}");
    }
    assert_eq!(ran["steps"].as_array().unwrap().len(), 2, "{ran}");
}

#[test]
fn a_refused_compare_answer_is_asked_once_more_then_the_run_fails() {
    let (_dir, home) = home();
    check(&home, "b1", &Scripted::new([look(&["a.rs:1"])]), None).unwrap();
    let unknown = compare(json!([{"entry": 1, "id": "design-9"}]), json!([]));
    let twice = compare(
        json!([{"entry": 1, "id": "design-1"}]),
        json!([{"id": "design-1", "verdict": "gone"}]),
    );
    let agent = Scripted::new([look(&["a.rs:1"]), unknown, twice]);
    let err = check(&home, "b2", &agent, None).unwrap_err().to_string();
    assert!(
        err.contains("refused the compare step's answer twice"),
        "{err}"
    );
    assert!(err.contains("`design-1` is named twice"), "{err}");
    assert!(
        err.contains("try `paja huolto --axis design` again"),
        "{err}"
    );
    let asked = agent.asked();
    assert_eq!(asked.len(), 3);
    let retry = &asked[2].prompt;
    assert!(
        retry.contains("Your earlier answer was refused: `design-9` is no recorded problem"),
        "{retry}"
    );
    // Recorded as failed, with all three sessions' spend, and nothing else written.
    let ran = events(&home, "huolto.ran");
    assert_eq!(ran.len(), 2);
    assert_eq!(ran[1].data["failed"], true);
    assert_eq!(ran[1].data["steps"].as_array().unwrap().len(), 3);
    assert!(events(&home, "huolto.seen").is_empty());
    assert_eq!(events(&home, "huolto.found").len(), 1);

    // A retry Paja takes is the run's answer.
    let agent = Scripted::new([
        look(&["a.rs:1"]),
        compare(json!([{"entry": 1, "id": "design-9"}]), json!([])),
        compare(json!([{"entry": 1, "id": "design-1"}]), json!([])),
    ]);
    check(&home, "b3", &agent, None).unwrap();
    assert_eq!(events(&home, "huolto.seen").len(), 1);
}

#[test]
fn the_measure_is_recorded_on_a_run_that_found_nothing() {
    let (_dir, home) = home();
    check(&home, "b1", &Scripted::new([look(&[])]), None).unwrap();
    let ran = &events(&home, "huolto.ran")[0].data;
    assert_eq!(ran["measure"], json!(0.0), "{ran}");
    assert_eq!((&ran["new"], &ran["gone"]), (&json!(0), &json!(0)));
    // An axis that measures with a command records what it printed.
    check(&home, "b2", &Scripted::new([look(&[])]), Some(7.0)).unwrap();
    assert_eq!(events(&home, "huolto.ran")[1].data["measure"], json!(7.0));
}

#[test]
fn an_axis_too_big_to_look_at_records_no_problem_and_asks_no_compare() {
    let (_dir, home) = home();
    check(&home, "b1", &Scripted::new([look(&["a.rs:1"])]), None).unwrap();
    let too_big = json!({"class": TOO_BIG, "locus": "**", "summary": "4,000 files", "rule": "-"});
    let output = json!({"problems": [too_big], "findings": []});
    let agent = Scripted::new([answered(0.5, output)]);
    check(&home, "b2", &agent, None).unwrap();
    assert_eq!(agent.asked().len(), 1, "no compare");
    let ran = &events(&home, "huolto.ran")[1].data;
    assert_eq!(ran["too_big"], "4,000 files", "{ran}");
    assert_eq!(ran["measure"], Value::Null, "{ran}");
    assert_eq!(open(&home), ["design-1"], "nothing marked gone");
}

#[test]
fn a_look_without_a_list_fails_the_run_with_what_it_spent() {
    let (_dir, home) = home();
    let agent = Scripted::new([answered(0.5, json!({"findings": []}))]);
    let err = check(&home, "b1", &agent, None).unwrap_err().to_string();
    assert!(
        err.contains("gave no list of problems and findings"),
        "{err}"
    );
    let ran = &events(&home, "huolto.ran")[0].data;
    assert_eq!(ran["failed"], true);
    assert_eq!(ran["steps"][0]["cost_usd"], 0.5);
}
