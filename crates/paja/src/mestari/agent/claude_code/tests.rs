use anyhow::anyhow;
use serde_json::{json, Value};

use super::{
    allowed_tools, answer_of, checks_on_stop, defined_tools, model_args, ClaudeFailed, TurnLimit,
};
use crate::ahjo::Env;
use crate::mestari::agent::fold_stream;
use crate::mestari::session::{Access, Ended, Request};
use crate::mestari::Models;

fn env() -> Env {
    Env {
        name: "work-1".to_string(),
        repo: "repo".into(),
        path: "work-1".into(),
        branch: "paja/work-1".to_string(),
        base_commit: "base".to_string(),
        port_base: 0,
        port_count: 0,
        created_ms: 0,
    }
}

/// What `claude_with` gives for a run that failed, with Claude Code's result when it printed one.
fn failed(text: &str, result: Option<Value>) -> anyhow::Result<Value> {
    Err(anyhow::Error::new(ClaudeFailed(text.to_string(), result)))
}

/// The real stream at the usage limit (`tests/fixtures/usage-limit-stream.jsonl`, see
/// `agent::tests`) is a typed usage limit with its reset time, and still says what it spent.
#[test]
fn a_real_stream_at_the_limit_answers_as_a_usage_limit_with_its_reset_time() {
    let stream = include_str!("../../../../tests/fixtures/usage-limit-stream.jsonl");
    let folded: Value = serde_json::from_slice(&fold_stream(stream.as_bytes())).unwrap();
    let text = folded["result"].as_str().unwrap().to_string();
    let (env, models) = (env(), Models::default());
    let request = Request::new(
        &env,
        "base",
        &models,
        "build",
        "Build it.",
        Access::Build(&[]),
    );
    let answer = answer_of(&request, failed(&text, Some(folded))).unwrap();
    let Ended::UsageLimit(limit) = &answer.ended else {
        panic!("not a usage limit: {:?}", answer.ended);
    };
    // 2026-11-30 15:00:00 UTC, the rejected window's `resetsAt`.
    assert_eq!(limit.resets_at, Some(1_796_050_800_000));
    assert_eq!(limit.error.as_deref(), Some(text.as_str()));
    let spent = answer
        .spent
        .as_ref()
        .expect("the result says what it spent");
    assert_eq!(spent.step, "build");
    assert_eq!(spent.window_status.as_deref(), Some("rejected"));
    assert_eq!(answer.why(), text);
    // As an error, it is still the step's stop.
    let err = answer.finished().unwrap_err();
    assert!(crate::mestari::session::printed_result(&err).is_some());
}

#[test]
fn each_way_a_session_ends_is_one_answer() {
    let (env, models) = (env(), Models::default());
    let request = Request::new(&env, "base", &models, "review", "Read it.", Access::Read)
        .step("review", Some(2));
    let done = json!({"result": "Looks right.", "session_id": "s-1", "total_cost_usd": 0.5,
                      "structured_output": {"verdict": "land"}});
    let answer = answer_of(&request, Ok(done.clone())).unwrap();
    assert_eq!(answer.ended, Ended::Finished);
    assert_eq!(answer.text, "Looks right.");
    assert_eq!(answer.session_id.as_deref(), Some("s-1"));
    let spent = answer.spent.as_ref().unwrap();
    assert_eq!((spent.step.as_str(), spent.reviewer), ("review", Some(2)));
    assert_eq!(spent.cost_usd, Some(0.5));
    let verdict: Value = answer.output().unwrap().unwrap();
    assert_eq!(verdict["verdict"], "land");

    let capped = json!({"subtype": "error_max_turns", "num_turns": 30, "session_id": "s-2"});
    let ran = Err(anyhow::Error::new(TurnLimit(capped)));
    let answer = answer_of(&request, ran).unwrap();
    assert_eq!(answer.ended, Ended::TurnLimit);
    assert_eq!(answer.spent.unwrap().num_turns, Some(30));

    let refused = json!({"is_error": true, "api_error_status": 401, "result": "Invalid API key"});
    let answer = answer_of(&request, failed("refused", Some(refused))).unwrap();
    assert!(matches!(answer.ended, Ended::SignInRefused(ref fix) if fix.contains("sign in")));

    // A crash that printed no result failed, and says nothing of what it spent.
    let answer = answer_of(&request, failed("`claude -p` failed: boom", None)).unwrap();
    assert_eq!(answer.ended, Ended::Failed);
    assert!(answer.spent.is_none());
    assert_eq!(answer.why(), "`claude -p` failed: boom");

    // What Paja refused or couldn't start is no answer.
    let err = answer_of(&request, Err(anyhow!("the hook never ran"))).unwrap_err();
    assert_eq!(err.to_string(), "the hook never ran");
}

#[test]
fn each_kind_of_session_gets_the_tools_it_had() {
    let npm = ["npm".to_string()];
    let read = allowed_tools(Access::Read);
    assert_eq!(read.len(), 12);
    assert!(!read.iter().any(|t| t == "Edit" || t.contains("commit")));
    assert_eq!(allowed_tools(Access::Nothing), ["Bash(pwd)"]);
    let review = allowed_tools(Access::Review(&npm));
    assert_eq!(review[..4], ["Read", "Glob", "Grep", "Bash(npm *)"]);
    assert_eq!(review.last().map(String::as_str), Some("Bash(git show*)"));
    let build = allowed_tools(Access::Build(&npm));
    assert_eq!(
        build[3..7],
        ["Glob", "Grep", "Bash(npm *)", "Bash(git add *)"]
    );
    assert!(build.iter().any(|t| t == "Bash(git commit *)"));
    let skeleton = allowed_tools(Access::Skeleton(&npm));
    assert_eq!(skeleton[5], "Bash(npm *)");
    assert!(!skeleton.iter().any(|t| t.contains("commit")));
    assert_eq!(
        model_args(&Models::default(), "build"),
        ["--max-turns", "80"]
    );
}

#[test]
fn the_turn_limit_flag_is_the_cap_the_prompt_states() {
    let models = Models::parse("max-turns review-2 12\n").unwrap();
    for role in ["build", "review-2", "triage"] {
        let cap = models.max_turns(role);
        assert_eq!(
            model_args(&models, role)[..2],
            ["--max-turns".to_string(), cap.to_string()]
        );
    }
}

#[test]
fn an_agent_that_answers_from_its_prompt_has_no_tools_at_all() {
    assert!(allowed_tools(Access::Prompt).is_empty());
    assert_eq!(defined_tools(Access::Prompt), "");
    assert_eq!(defined_tools(Access::Nothing), "Read,Glob,Grep,Bash");
    assert_eq!(defined_tools(Access::Read), "Read,Glob,Grep,Bash");
    assert_eq!(
        defined_tools(Access::Build(&[])),
        "Read,Edit,Write,Glob,Grep,Bash"
    );
    // On the command line: `--tools ""`, and no `--allowedTools`, which takes at least one.
    let harness = ["--append-system-prompt".to_string(), String::new()];
    let args = crate::mestari::agent::claude_args(None, harness, "", &[], &[], None);
    let at = args.iter().position(|a| a == "--tools").unwrap();
    assert_eq!(args[at + 1], "", "{args:?}");
    assert!(!args.iter().any(|a| a == "--allowedTools"), "{args:?}");
}

#[test]
fn only_a_builders_session_gets_the_stop_hook() {
    assert!(checks_on_stop("build") && checks_on_stop("fix"));
    for role in [
        "review",
        "re-review",
        "plan",
        "arbiter",
        "spec",
        "survey",
        "triage",
    ] {
        assert!(!checks_on_stop(role), "{role}");
    }
}
