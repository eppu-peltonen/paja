//! One axis's run on a scripted agent: the look, the compare and the record, with no `claude`,
//! git or GitHub. Each test reads what the run asked and what it wrote to a throwaway log.

use std::path::Path;

use serde_json::{json, Value};

use std::collections::HashSet;

use super::{Brief, Checked, Sessions};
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
    check_citing(home, base, agent, measured, &HashSet::new()).map(|_| ())
}

/// [`check`], with `cited` the ids open issues cite; what the steps checked.
fn check_citing(
    home: &Home,
    base: &str,
    agent: &Scripted,
    measured: Option<f64>,
    cited: &HashSet<String>,
) -> anyhow::Result<Checked> {
    check_in(home, Path::new("repo"), base, agent, measured, cited)
}

/// [`check_citing`], in the checkout at `repo`.
fn check_in(
    home: &Home,
    repo: &Path,
    base: &str,
    agent: &Scripted,
    measured: Option<f64>,
    cited: &HashSet<String>,
) -> anyhow::Result<Checked> {
    let (env, models) = (env(), Models::default());
    let sessions = Sessions {
        agent,
        env: &env,
        models: &models,
    };
    let run = Run {
        home,
        repo,
        name: "acme/app",
        base: base.to_string(),
        axis: Axis::design(),
        model: None,
    };
    let brief = Brief {
        prompt: "PAJA-SURVEY.",
        measured,
        cited,
        open_issues: &[],
    };
    let ran = run.check(&sessions, &brief);
    let checked = run.settle(Ok(ran))?;
    run.record_checked(&checked, Vec::new())?;
    Ok(checked)
}

/// A propose step's answer.
fn propose(proposals: Value) -> Answer {
    answered(0.125, json!({ "proposals": proposals }))
}

fn proposal(title: &str, ids: &[&str]) -> Value {
    json!({"kind": "fix", "title": title, "why": "w", "spec": "## Goal\n\nG.", "problems": ids})
}

fn events(home: &Home, kind: &str) -> Vec<Event> {
    let all = home.events().read_all().unwrap();
    all.into_iter().filter(|e| e.kind == kind).collect()
}

fn open(home: &Home) -> Vec<String> {
    let all = home.events().read_all().unwrap();
    let status = record::replay(&all, "acme/app").status(Some("design"), &[]);
    status.axes[0]
        .open
        .iter()
        .map(|p| p.problem.id.clone())
        .collect()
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
    let first = Scripted::new([look(&["a.rs:1", "b.rs:2"]), propose(json!([]))]);
    check(&home, "b1", &first, None).unwrap();
    let asked = first.asked();
    assert_eq!(asked.len(), 2, "the look, then the propose");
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
        propose(json!([])),
    ]);
    check(&home, "b2", &second, None).unwrap();
    let asked = second.asked();
    assert_eq!(asked.len(), 3);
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
    assert_eq!(ran["steps"].as_array().unwrap().len(), 3, "{ran}");
}

#[test]
fn a_refused_compare_answer_is_asked_once_more_then_the_run_fails() {
    let (_dir, home) = home();
    check(
        &home,
        "b1",
        &Scripted::new([look(&["a.rs:1"]), propose(json!([]))]),
        None,
    )
    .unwrap();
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
        propose(json!([])),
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
    check(
        &home,
        "b1",
        &Scripted::new([look(&["a.rs:1"]), propose(json!([]))]),
        None,
    )
    .unwrap();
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
    let agent = Scripted::new([answered(0.5, json!({"title": "x"}))]);
    let err = check(&home, "b1", &agent, None).unwrap_err().to_string();
    assert!(err.contains("gave no list of problems"), "{err}");
    let ran = &events(&home, "huolto.ran")[0].data;
    assert_eq!(ran["failed"], true);
    assert_eq!(ran["steps"][0]["cost_usd"], 0.5);
}

/// `answer`, from the session `id`.
fn from_session(mut answer: Answer, id: &str) -> Answer {
    answer.session_id = Some(id.to_string());
    answer
}

#[test]
fn the_propose_step_resumes_the_session_holding_the_result_and_cites_only_free_problems() {
    let (_dir, home) = home();
    let first = Scripted::new([
        from_session(look(&["a.rs:1"]), "look-1"),
        propose(json!([])),
    ]);
    check(&home, "b1", &first, None).unwrap();
    let asked = first.asked();
    assert_eq!(
        asked[1].start, "resume look-1",
        "nothing compared: the look's session"
    );
    assert_eq!(
        (asked[1].role.as_str(), asked[1].step.as_str()),
        ("survey", "huolto-propose")
    );

    // design-2 is cited by an open issue: never offered, and a proposal citing it is refused,
    // as is one citing an id the axis doesn't have.
    let agent = Scripted::new([
        look(&["a.rs:1", "b.rs:2", "c.rs:3"]),
        from_session(
            compare(json!([{"entry": 1, "id": "design-1"}]), json!([])),
            "compare-1",
        ),
        propose(json!([
            proposal("Split a", &["design-1"]),
            proposal("Split b", &["design-2"]),
            proposal("Split z", &["design-9"]),
        ])),
    ]);
    let cited = HashSet::from(["design-2".to_string()]);
    let checked = check_citing(&home, "b2", &agent, None, &cited).unwrap();
    let asked = agent.asked();
    let proposer = &asked[2];
    assert_eq!(proposer.start, "resume compare-1");
    assert_eq!(proposer.role, "huolto-compare");
    assert!(
        proposer.prompt.starts_with("PAJA-HUOLTO-PROPOSE."),
        "{}",
        proposer.prompt
    );
    assert!(proposer
        .prompt
        .contains("- design-3: [long-function] c.rs:3"));
    assert!(
        !proposer.prompt.contains("- design-2:"),
        "{}",
        proposer.prompt
    );
    let titles: Vec<&str> = checked.proposals.iter().map(|p| p.title.as_str()).collect();
    assert_eq!(titles, ["Split a"]);
    let refused: Vec<&str> = checked.refused.iter().map(|r| r.title.as_str()).collect();
    assert_eq!(refused, ["Split b", "Split z"]);
    assert!(checked.refused[1]
        .why
        .contains("`design-9` is no open problem"));
    let ran = &events(&home, "huolto.ran")[1].data;
    assert_eq!(ran["refused"][0]["title"], "Split b", "{ran}");

    // With nothing free to cite, no propose session runs.
    let cited: HashSet<String> = (1..=3).map(|n| format!("design-{n}")).collect();
    let agent = Scripted::new([
        look(&["a.rs:1"]),
        compare(json!([{"entry": 1, "id": "design-1"}]), json!([])),
    ]);
    check_citing(&home, "b3", &agent, None, &cited).unwrap();
    assert_eq!(agent.asked().len(), 2);
}

/// Record a run of the `design` axis that filed issue `number` citing `ids`.
fn filed(home: &Home, number: u64, ids: &[&str]) {
    let data = json!({"repo": "acme/app", "axis": "design", "base": "b", "new": 0,
                      "proposals": [{"kind": "fix", "title": "t", "number": number,
                                     "problems": ids, "issue": {"state": "filed"}}]});
    crate::mestari::record(home, "huolto.ran", data).unwrap();
}

#[test]
fn a_problem_still_there_after_its_fix_landed_is_regressed_and_shown_first() {
    let (_dir, home) = home();
    check(
        &home,
        "b1",
        &Scripted::new([look(&["a.rs:1", "b.rs:2"]), propose(json!([]))]),
        None,
    )
    .unwrap();
    filed(&home, 40, &["design-2"]);
    let landed = json!({"repo": "acme/app", "number": 40});
    crate::mestari::record(&home, crate::run::EV_LANDED, landed).unwrap();
    let all = home.events().read_all().unwrap();
    assert_eq!(record::replay(&all, "acme/app").fixed("design").len(), 1);
    // The compare is told what the change should have fixed; it is still there.
    let agent = Scripted::new([
        look(&["a.rs:1", "b.rs:2"]),
        compare(
            json!([{"entry": 1, "id": "design-1"}, {"entry": 2, "id": "design-2"}]),
            json!([]),
        ),
        propose(json!([])),
    ]);
    check(&home, "b2", &agent, None).unwrap();
    let comparer = &agent.asked()[1].prompt;
    assert!(
        comparer.contains(
            "should have fixed these open problems; check each of them at its \
                           place, unless an entry is the same as it:\n- design-2:"
        ),
        "{comparer}"
    );
    let seen = events(&home, "huolto.seen");
    assert_eq!(
        (
            seen[0].data["regressed"].clone(),
            seen[1].data["regressed"].clone()
        ),
        (json!(false), json!(true))
    );
    assert_eq!(open(&home), ["design-2", "design-1"], "regressed first");
    assert!(agent.asked()[2]
        .prompt
        .contains("design-2: [long-function] b.rs:2: too long (rule: 6). REGRESSED"));
}

/// Commit `text` as `f.txt` in the repository at `dir`; the commit.
fn commit(dir: &Path, text: &str) -> String {
    let git = |args: &[&str]| {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}");
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    };
    std::fs::write(dir.join("f.txt"), text).unwrap();
    git(&["add", "f.txt"]);
    git(&["commit", "-qm", "c"]);
    git(&["rev-parse", "HEAD"])
}

#[test]
fn each_new_problem_records_the_commit_that_brought_it_in_and_the_run_that_landed_it() {
    let (dir, home) = home();
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    let init = std::process::Command::new("git")
        .args(["init", "-q"])
        .arg(&repo)
        .status()
        .unwrap();
    assert!(init.success());
    // The first commit isn't Paja's; items 1 and 2 each landed one more line.
    let outside = commit(&repo, "a\n");
    let first = commit(&repo, "a\nb\n");
    let second = commit(&repo, "a\nb\nc\n");
    for (number, merge) in [(1, &first), (2, &second)] {
        let landed = json!({"repo": "acme/app", "number": number, "pr": format!("u/{number}"),
                            "rounds": number + 1, "merge_commit": merge});
        crate::mestari::record(&home, crate::run::EV_LANDED, landed).unwrap();
    }
    let agent = Scripted::new([
        look(&["f.txt:3", "f.txt:1", "run_loop"]),
        propose(json!([])),
    ]);
    check_in(&home, &repo, &second, &agent, None, &HashSet::new()).unwrap();
    let found = events(&home, "huolto.found");
    assert_eq!(found[0].data["introduced"], json!({ "commit": second }));
    assert_eq!(found[1].data["introduced"], json!({ "commit": outside }));
    assert_eq!(found[2].data["introduced"], Value::Null, "no line: none");

    let all = home.events().read_all().unwrap();
    let status = record::replay(&all, "acme/app").status(Some("design"), &[]);
    let open = serde_json::to_value(&status.axes[0].open).unwrap();
    assert_eq!(
        open[0]["introduced"],
        json!({"commit": second, "run": {"number": 2, "pr": "u/2", "rounds": 3}})
    );
    assert_eq!(
        open[1]["introduced"],
        json!({"commit": outside, "run": null})
    );
    assert_eq!(open[2]["introduced"], Value::Null);
    // The propose step is told, per kind, how many came in through Paja's runs, and which.
    let proposer = &agent.asked()[1].prompt;
    assert!(
        proposer.contains(
            "- long-function: 1 of 3 came in through Paja's runs: #2 (3 review round(s))"
        ),
        "{proposer}"
    );
}

#[test]
fn a_declined_problem_is_not_proposed_again() {
    let (_dir, home) = home();
    check(
        &home,
        "b1",
        &Scripted::new([look(&["a.rs:1"]), propose(json!([]))]),
        None,
    )
    .unwrap();
    filed(&home, 41, &["design-1"]);
    let all = home.events().read_all().unwrap();
    let record = record::replay(&all, "acme/app");
    assert_eq!(record.pending("design")[0].number, 41);
    let declined = record::cites::declined("acme/app", "design", record.pending("design")[0]);
    crate::mestari::record(&home, declined.0, declined.1).unwrap();
    let all = home.events().read_all().unwrap();
    let record = record::replay(&all, "acme/app");
    assert!(record.pending("design").is_empty());
    assert!(record.proposable("design", &HashSet::new()).is_empty());
    assert_eq!(
        record.open("design").len(),
        1,
        "a decline leaves the problem open"
    );
    // No propose session runs for it.
    let agent = Scripted::new([
        look(&["a.rs:1"]),
        compare(json!([{"entry": 1, "id": "design-1"}]), json!([])),
    ]);
    check(&home, "b2", &agent, None).unwrap();
    assert_eq!(agent.asked().len(), 2);
}
