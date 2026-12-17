use super::{
    problems_in, property, repeated, report_problems, reported, reported_in_run, to_record, At,
    Event, Home, Path, Problem, Reports, RunEvent, StepUsage, EV_PROBLEM, EV_STARTED,
};
use serde_json::json;

fn event(seq: u64, ts_ms: u64, kind: &str, number: Option<u64>, text: &str) -> Event {
    let mut data = json!({"repo": "acme/app", "role": "build", "text": text});
    if let Some(number) = number {
        data["number"] = json!(number);
        data["round"] = json!(1);
    }
    Event {
        v: 1,
        seq,
        ts_ms,
        kind: kind.to_string(),
        data,
    }
}

const DAY: u64 = 24 * 60 * 60 * 1000;

#[test]
fn problems_are_read_from_lines_of_their_own() {
    assert!(problems_in("Done.").is_empty());
    assert_eq!(
        problems_in("Done.\nPAJA-PROBLEM: `jq` isn't installed; tried `jq --version`"),
        ["`jq` isn't installed; tried `jq --version`"]
    );
    assert_eq!(
        problems_in("PAJA-PROBLEM: a\n  PAJA-PROBLEM: b \nPAJA-PROBLEM:\nok"),
        ["a", "b"]
    );
    // The word mid-sentence is no report.
    assert!(problems_in("I could have written PAJA-PROBLEM: x but didn't.").is_empty());
}

#[test]
fn the_sentence_names_how_each_kind_of_agent_reports() {
    assert!(report_problems(Reports::Line).contains("`PAJA-PROBLEM:`"));
    let schema = report_problems(Reports::Schema("environment_problems"));
    assert!(
        schema.contains("list it in `environment_problems`"),
        "{schema}"
    );
    assert_eq!(property()["items"]["type"], "string");
}

#[test]
fn a_problem_two_runs_reported_within_a_week_is_repeated() {
    let now = 30 * DAY;
    let one = vec![
        event(1, now - DAY, EV_STARTED, Some(5), ""),
        event(2, now - DAY, EV_PROBLEM, Some(5), "jq is missing"),
        event(3, now - DAY, EV_PROBLEM, Some(5), "jq is missing"),
    ];
    assert!(repeated(&one, now).is_empty());
    let mut two = one.clone();
    two.push(event(4, now - DAY, EV_STARTED, Some(6), ""));
    two.push(event(5, now - DAY, EV_PROBLEM, Some(6), "  JQ is missing "));
    assert_eq!(repeated(&two, now), [("JQ is missing".to_string(), 2)]);
    // A second run of the same item counts too.
    let mut again = one.clone();
    again.push(event(4, now - DAY, EV_STARTED, Some(5), ""));
    again.push(event(5, now - DAY, EV_PROBLEM, Some(5), "jq is missing"));
    assert_eq!(repeated(&again, now).len(), 1);
    // Eight days apart, only one of them is in the week.
    let apart = vec![
        event(1, now - 8 * DAY, EV_STARTED, Some(5), ""),
        event(2, now - 8 * DAY, EV_PROBLEM, Some(5), "jq is missing"),
        event(3, now, EV_STARTED, Some(6), ""),
        event(4, now, EV_PROBLEM, Some(6), "jq is missing"),
    ];
    assert!(repeated(&apart, now).is_empty());
    // A plan reports before its run starts: with a later step's report it is one run.
    let mut plan = event(1, now - DAY, EV_PROBLEM, Some(5), "jq is missing");
    plan.data["role"] = json!("plan");
    let mut one_run = vec![
        plan,
        event(2, now - DAY, EV_STARTED, Some(5), ""),
        event(3, now - DAY, EV_PROBLEM, Some(5), "jq is missing"),
    ];
    assert!(repeated(&one_run, now).is_empty());
    one_run.push(event(4, now - DAY, EV_STARTED, Some(6), ""));
    one_run.push(event(5, now - DAY, EV_PROBLEM, Some(6), "jq is missing"));
    assert_eq!(repeated(&one_run, now), [("jq is missing".to_string(), 2)]);
}

#[test]
fn a_problem_is_the_same_by_its_first_line_and_is_quoted_by_it() {
    let now = 30 * DAY;
    let flaky = "Vasara's check `cargo test` failed once and passed when run again on the same \
                 commit.";
    let two = vec![
        event(1, now - DAY, EV_STARTED, Some(5), ""),
        event(
            2,
            now - DAY,
            EV_PROBLEM,
            Some(5),
            &format!("{flaky}\n\na ... FAILED"),
        ),
        event(3, now - DAY, EV_STARTED, Some(6), ""),
        event(
            4,
            now - DAY,
            EV_PROBLEM,
            Some(6),
            &format!("{flaky}\n\nb ... FAILED"),
        ),
    ];
    assert_eq!(repeated(&two, now), [(flaky.to_string(), 2)]);
}

#[test]
fn each_session_outside_an_item_counts_as_a_run_of_its_own() {
    let now = 30 * DAY;
    let one = vec![event(1, now, EV_PROBLEM, None, "gh is signed out")];
    assert!(repeated(&one, now).is_empty());
    let mut two = one.clone();
    two.push(event(2, now, EV_PROBLEM, None, "gh is signed out"));
    assert_eq!(repeated(&two, now), [("gh is signed out".to_string(), 2)]);
}

#[test]
fn a_report_with_no_item_leaves_out_the_number_and_round_and_reads_back() {
    let problem = Problem {
        repo: Some("acme/app".into()),
        number: None,
        round: None,
        role: "triage".into(),
        reviewer: None,
        text: "gh is signed out".into(),
    };
    let (kind, data) = RunEvent::Problem(problem.clone()).write().unwrap();
    assert_eq!(kind, EV_PROBLEM);
    assert!(
        data.get("number").is_none() && data.get("round").is_none(),
        "{data}"
    );
    let read = RunEvent::read(&Event {
        v: 1,
        seq: 1,
        ts_ms: 0,
        kind: kind.to_string(),
        data,
    });
    assert_eq!(read, Some(RunEvent::Problem(problem)));
}

#[test]
fn reports_outside_an_item_are_recorded_without_it_and_told_once_per_session() {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::at(dir.path()).unwrap();
    let at = At {
        home: &home,
        checkout: Path::new("."),
        repo: Some("acme/app"),
        item: None,
        round: None,
        role: "triage",
        reviewer: None,
    };
    let (events, notice) = to_record(&at, &["a".into(), "b".into()], false);
    assert_eq!(events.len(), 2);
    for event in &events {
        let (_, data) = event.write().unwrap();
        assert!(data.get("number").is_none(), "{data}");
        assert_eq!(data["role"], "triage");
    }
    let notice = notice.unwrap();
    assert_eq!((notice.kind, notice.number), ("problem", None));
    assert!(notice.title.contains("triage"), "{}", notice.title);
}

#[test]
fn three_refusals_in_a_step_are_reported_naming_the_programs() {
    let spent = |refused: &[&str]| StepUsage {
        refused: refused.iter().map(|r| r.to_string()).collect(),
        ..StepUsage::default()
    };
    assert!(reported(&[], &spent(&["curl", "rm"])).is_empty());
    let three = reported(&["a".into(), " ".into()], &spent(&["rm", "curl", "rm"]));
    assert_eq!(
        three,
        [
            "a".to_string(),
            "Paja's deny-list hook refused 3 commands in this session: `curl`, `rm`".to_string()
        ]
    );
}

#[test]
fn a_plan_reporting_before_its_run_starts_is_told_once_for_that_run() {
    let mut events = vec![
        event(1, 0, EV_STARTED, Some(5), ""),
        event(2, 0, EV_PROBLEM, Some(5), "old"),
    ];
    // The previous run reported; the plan of the next one hasn't yet.
    assert!(!reported_in_run(&events, "acme/app", 5, true));
    assert!(reported_in_run(&events, "acme/app", 5, false));
    let mut planned = event(3, 0, EV_PROBLEM, Some(5), "jq is missing");
    planned.data["role"] = json!("plan");
    events.push(planned);
    assert!(reported_in_run(&events, "acme/app", 5, true));
}

#[test]
fn a_run_has_reported_once_it_records_a_problem_after_it_started() {
    // The planning agent's report, made before the run started, is the run's.
    let mut planned = event(1, 0, EV_PROBLEM, Some(5), "jq is missing");
    planned.data["role"] = json!("plan");
    assert!(reported_in_run(
        &[planned, event(2, 0, EV_STARTED, Some(5), "")],
        "acme/app",
        5,
        false
    ));
    let events = vec![
        event(1, 0, EV_PROBLEM, Some(5), "old"),
        event(2, 0, EV_STARTED, Some(5), ""),
    ];
    assert!(!reported_in_run(&events, "acme/app", 5, false));
    let mut later = events.clone();
    later.push(event(3, 0, EV_PROBLEM, Some(5), "new"));
    assert!(reported_in_run(&later, "acme/app", 5, false));
    assert!(!reported_in_run(&later, "acme/app", 6, false));
}
