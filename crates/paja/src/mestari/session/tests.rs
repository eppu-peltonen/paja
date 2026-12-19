//! The steps' own logic on a scripted agent: no `claude`, no git, no process at all. Each
//! test runs a step through the [`Agent`] interface and reads what it asked and what it kept.

use serde_json::json;

use super::scripted::Scripted;
use super::{Access, Answer, Ended, Request};
use crate::ahjo::Env;
use crate::home::Home;
use crate::jono::WorkItem;
use crate::mestari::turns::limit;
use crate::mestari::{
    ask_reviewer, build, decide, read_change, Allowed, Build, Gate, Happened, Models, Resumable,
    Reviewed, Round, RunState, Scene, Sessions, Then,
};
use crate::run::{ReviewVerdict, StepUsage};

fn item() -> WorkItem {
    WorkItem {
        repo: "acme/app".into(),
        number: 9,
        title: "Parse the config".into(),
        body: "Parse it.".into(),
        url: String::new(),
        open: true,
        status: crate::jono::Status::Active,
        note: None,
        usage: None,
        answers: Vec::new(),
        waiting_on: Vec::new(),
        waiting_on_person: Vec::new(),
        priority: Default::default(),
        claim: None,
        brief: None,
        talk: Vec::new(),
    }
}

/// A worktree that is never touched: no step here runs git.
fn env() -> Env {
    Env {
        name: "acme-9".to_string(),
        repo: "repo".into(),
        path: "no-such-worktree".into(),
        branch: "paja/acme-9".to_string(),
        base_commit: "base1".to_string(),
        port_base: 0,
        port_count: 0,
        created_ms: 0,
    }
}

/// What a session spent: `cost` US dollars, in `session`.
fn spent(session: &str, cost: f64) -> StepUsage {
    StepUsage {
        session_id: Some(session.to_string()),
        cost_usd: Some(cost),
        ..StepUsage::default()
    }
}

/// Everything a step's scene borrows, kept alive for the test.
struct World {
    _dir: tempfile::TempDir,
    home: Home,
    env: Env,
    item: WorkItem,
    models: Models,
}

fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let home = Home::at(dir.path().join("home")).unwrap();
    World {
        _dir: dir,
        home,
        env: env(),
        item: item(),
        models: Models::default(),
    }
}

impl World {
    fn scene<'a>(&'a self, agent: &'a Scripted) -> Scene<'a> {
        Scene {
            home: &self.home,
            repo: std::path::Path::new("repo"),
            env: &self.env,
            base: "base1",
            item: &self.item,
            models: &self.models,
            open: Sessions::Summary,
            agent,
        }
    }
}

/// Build round `round` as `role`, with `feedback`, able to resume `last`; what it gave, and what
/// it spent besides.
fn built(
    scene: &Scene,
    role: &str,
    feedback: &str,
    last: Option<&StepUsage>,
) -> (
    anyhow::Result<crate::mestari::builder::Built>,
    Vec<StepUsage>,
) {
    let checks = ["cargo test".to_string()];
    let gate = Gate {
        checks: &checks,
        structure: &[],
        structure_file: ".paja/structure",
        branch: "main",
    };
    let allowed = Allowed {
        programs: &[],
        gate: &gate,
    };
    let resumable = Resumable {
        last,
        carried: None,
    };
    let mut spent = Vec::new();
    let built = build(scene, 1, role, feedback, &resumable, &mut spent, &allowed);
    (built, spent)
}

#[test]
fn every_roles_prompt_states_that_roles_turn_limit() {
    let world = world();
    // Caps set in `.paja/models` for some roles; the rest take the defaults.
    let models =
        Models::parse("max-turns build 50\nmax-turns review-2 12\nmax-turns plan 15\n").unwrap();
    let caps = [
        ("build", 50),
        ("fix", 80),
        ("review", 30),
        ("re-review", 30),
        ("review-2", 12),
        ("arbiter", 30),
        ("plan", 15),
        ("spec", 30),
        ("survey", 30),
        ("triage", 30),
    ];
    for (role, cap) in caps {
        let request = Request::new(&world.env, "base1", &models, role, "Do it.", Access::Read);
        let told = request.told();
        assert!(told.starts_with("Do it."), "{role}: {told}");
        assert!(told.contains(&limit(cap)), "{role}: {told}");
        // The role's cap, which Claude Code's implementation passes on as its turn limit.
        assert_eq!(request.max_turns(), cap, "{role}");
    }
    // An agent with no tools answers in one turn and isn't told a limit.
    let interview = Request::new(
        &world.env,
        "base1",
        &models,
        "interview",
        "Ask.",
        Access::Prompt,
    );
    assert_eq!(interview.told(), "Ask.");
}

#[test]
fn a_builders_question_escalates_with_no_checks_run() {
    let world = world();
    let said = "The issue doesn't say which format.\nPAJA-QUESTION: TOML or YAML? I'd pick TOML.";
    let agent = Scripted::new([Answer::new(Ended::Finished, said).with_spent(spent("s-1", 0.2))]);
    let (built, spent) = built(&world.scene(&agent), "build", "", None);
    let built = built.unwrap();
    assert!(spent.is_empty());
    let question = built.question.expect("the builder asked");
    assert_eq!(question, "TOML or YAML? I'd pick TOML.");
    assert_eq!(built.step.cost_usd, Some(0.2));
    // The question is what the build found: the round escalates instead of going on to
    // Vasara's checks.
    let state = RunState::new("base1", "main");
    let (then, _) = decide(state, 1, Happened::Build(Build::Asked(question)));
    assert!(matches!(then, Then::Escalate(_)));
    // One fresh, named builder session ran, and nothing else.
    let asked = agent.asked();
    assert_eq!(asked.len(), 1);
    assert_eq!(
        (asked[0].role.as_str(), asked[0].step.as_str()),
        ("build", "build")
    );
    assert!(asked[0].start.starts_with("named "), "{}", asked[0].start);
    assert!(!asked[0].read_only);
    assert!(asked[0].prompt.contains("Issue #9: Parse the config"));
}

#[test]
fn a_failed_resume_starts_a_fresh_session_and_counts_what_it_spent() {
    let world = world();
    let earlier = spent("s-old", 1.0);
    let failed = Answer::new(Ended::Failed, "")
        .with_spent(spent("s-old", 1.5))
        .with_failure("`claude -p` failed: no conversation found".into(), None);
    let fresh = Answer::new(Ended::Finished, "Fixed it.").with_spent(spent("s-new", 0.7));
    let agent = Scripted::new([failed, fresh]);
    let scene = world.scene(&agent);
    let (built, spent) = built(&scene, "fix", "Fix the parser.", Some(&earlier));
    let built = built.unwrap();
    // The failed attempt's own share of the session counts, beside the fresh session's.
    assert_eq!(spent.len(), 1);
    assert_eq!(spent[0].cost_usd, Some(0.5));
    assert!(spent[0].resumed);
    assert_eq!(built.step.cost_usd, Some(0.7));
    assert_eq!(built.totals.session_id.as_deref(), Some("s-new"));
    assert_eq!(built.question, None);
    let asked = agent.asked();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[0].start, "resume s-old");
    // The resumed session hears only the feedback; the fresh one gets the whole issue too.
    assert!(asked[0].prompt.contains("Fix the parser."));
    assert!(!asked[0].prompt.contains("Issue #9"));
    assert!(asked[1].start.starts_with("named "), "{}", asked[1].start);
    assert!(asked[1].prompt.contains("Issue #9") && asked[1].prompt.contains("Fix the parser."));
}

#[test]
fn a_reviewer_at_its_turn_limit_gets_one_focused_retry_and_the_other_verdict_stays() {
    let world = world();
    let verdict = |summary: &str| json!({"verdict": "land", "summary": summary});
    let agent = Scripted::new([
        Answer::new(Ended::Finished, "")
            .with_spent(spent("r-1", 0.1))
            .with_output(verdict("first reviewer")),
        Answer::new(Ended::TurnLimit, "").with_spent(spent("r-2", 0.3)),
        Answer::new(Ended::Finished, "")
            .with_spent(spent("r-3", 0.2))
            .with_output(verdict("second reviewer, focused")),
    ]);
    let scene = world.scene(&agent);
    let mut state = RunState::new("base1", "main");
    state.checked = "head1".into();
    state.risky = true;
    let mut steps = Vec::new();
    let mut now = Round {
        number: 1,
        steps: &mut steps,
        reused: None,
        skip_build: false,
        repeated: None,
    };
    let mut one = |reviewer, role, focused| {
        ask_reviewer(&scene, &[], "Review it.".into(), reviewer, role, focused)
    };
    let reviewed = read_change(&scene, &state, &mut now, &mut one).unwrap();
    let Reviewed::Verdicts(reviews) = reviewed else {
        panic!("no verdicts");
    };
    let summaries: Vec<&str> = reviews.iter().map(|r| r.summary.as_str()).collect();
    assert_eq!(summaries, ["first reviewer", "second reviewer, focused"]);
    assert!(reviews.iter().all(|r| r.verdict == ReviewVerdict::Land));
    // Every session's spend counts, the capped one's included.
    let costs: Vec<Option<f64>> = steps.iter().map(|s| s.cost_usd).collect();
    assert_eq!(costs, [Some(0.1), Some(0.3), Some(0.2)]);
    // Only the capped reviewer ran again, told to stay focused.
    let asked = agent.asked();
    let who: Vec<Option<u32>> = asked.iter().map(|a| a.reviewer).collect();
    assert_eq!(who, [Some(1), Some(2), Some(2)]);
    assert!(asked
        .iter()
        .all(|a| a.read_only && a.schema && a.step == "review"));
    assert!(!asked[1].prompt.contains("Stay focused"));
    assert!(
        asked[2].prompt.contains("Stay focused"),
        "{}",
        asked[2].prompt
    );
    assert_eq!(
        (asked[0].role.as_str(), asked[2].role.as_str()),
        ("review", "review-2")
    );
}
