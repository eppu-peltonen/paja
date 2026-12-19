use std::path::Path;

use serde_json::{json, Value};

use super::{
    after_session, config_on, last_in_transcript, nothing_to_check, quick_commands, respond,
    stop_marked, stopped_in, verdict, Stopped, Verdict, CONFIG_NAME, QUICK_FILE,
};
use crate::mestari::git;

/// A repository with one commit holding `files`; returns its directory and that commit.
fn repo(files: &[(&str, &str)]) -> (tempfile::TempDir, String) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    git(dir, &["init", "-q"]).unwrap();
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    for (path, text) in files {
        std::fs::create_dir_all(dir.join(path).parent().unwrap()).unwrap();
        std::fs::write(dir.join(path), text).unwrap();
    }
    git(dir, &["add", "-A"]).unwrap();
    let who = [
        "-c",
        "user.name=Paja",
        "-c",
        "user.email=paja@example.invalid",
    ];
    git(dir, &[&who[..], &["commit", "-q", "-m", "base"]].concat()).unwrap();
    let base = git(dir, &["rev-parse", "HEAD"]).unwrap().trim().to_string();
    (tmp, base)
}

/// The hook's configuration for `commands` in `root`, written to a fresh private directory as
/// Mestari writes it; returns that directory and the file. Only the tests that run shell
/// commands use it, which run on Unix.
#[cfg(unix)]
fn configured(
    root: &Path,
    base: &str,
    commands: &[&str],
    limits: (u64, u64),
) -> (tempfile::TempDir, std::path::PathBuf) {
    let config = super::Config {
        root: root.to_path_buf(),
        base: base.to_string(),
        commands: commands.iter().map(|c| (*c).to_string()).collect(),
        structure: None,
        bwrap: None,
        programs: Vec::new(),
        limits,
    };
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(CONFIG_NAME);
    std::fs::write(&path, serde_json::to_string(&config).unwrap()).unwrap();
    (dir, path)
}

#[test]
fn the_quick_file_is_one_command_a_line_without_comments_or_blanks() {
    let text = "# quick checks\ncargo fmt --all --check\n\n  cargo clippy -- -D warnings  \n";
    assert_eq!(
        quick_commands(text),
        ["cargo fmt --all --check", "cargo clippy -- -D warnings"]
    );
}

#[test]
fn a_failure_sends_the_session_back_twice_and_the_third_lets_it_stop() {
    assert_eq!(verdict(0, None), Verdict::Pass);
    let Verdict::SendBack(text) = verdict(0, Some("`x` failed: boom".into())) else {
        panic!("the first failure must send the session back");
    };
    assert!(
        text.contains("try 1 of 3") && text.contains("boom"),
        "{text}"
    );
    assert!(matches!(
        verdict(1, Some("boom".into())),
        Verdict::SendBack(_)
    ));
    let Verdict::GiveUp(line) = verdict(2, Some("boom".into())) else {
        panic!("the third failure must let the session stop");
    };
    assert!(!line.contains('\n') && line.contains("3 times"), "{line}");
}

#[test]
fn no_change_a_question_or_a_problem_leaves_nothing_to_check() {
    assert!(nothing_to_check(false, None));
    assert!(!nothing_to_check(true, None));
    assert!(!nothing_to_check(
        true,
        Some("Done. Ran `cargo test stop`.")
    ));
    assert!(nothing_to_check(
        true,
        Some("Done.\nPAJA-QUESTION: which one?")
    ));
    assert!(nothing_to_check(
        true,
        Some("PAJA-PROBLEM: cargo is missing")
    ));
}

#[test]
fn the_last_message_is_the_last_assistant_text_in_the_transcript() {
    let lines = [
        json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "first"}]}}),
        json!({"type": "user", "message": {"content": "a tool result"}}),
        json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "PAJA-QUESTION: which?"}]}}),
        json!({"type": "assistant", "message": {"content": [{"type": "tool_use", "name": "Bash"}]}}),
    ];
    let transcript: Vec<String> = lines.iter().map(Value::to_string).collect();
    assert_eq!(
        last_in_transcript(&transcript.join("\n")).as_deref(),
        Some("PAJA-QUESTION: which?")
    );
    assert_eq!(last_in_transcript(""), None);
}

#[test]
fn what_the_hook_did_travels_in_the_result_only_when_it_did_something() {
    let quiet = stop_marked(json!({"result": "ok"}), Some(Stopped::default()));
    assert_eq!(quiet, json!({"result": "ok"}));
    let stopped = Stopped {
        sent_back: 2,
        problems: vec!["slow".into()],
    };
    let marked = stop_marked(json!({"result": "ok"}), Some(stopped));
    assert_eq!(stopped_in(&marked).sent_back, 2);
    assert_eq!(stopped_in(&json!({})), Stopped::default());
}

#[test]
fn the_hook_is_configured_only_when_the_base_has_a_quick_file() {
    let (none, base) = repo(&[]);
    assert!(config_on(none.path(), &base, &[]).unwrap().is_none());
    let (some, base) = repo(&[(QUICK_FILE, "# fast\ncargo fmt --all --check\n")]);
    // The branch's own edit of the file doesn't change what its builder is held to.
    std::fs::write(some.path().join(QUICK_FILE), "true\n").unwrap();
    let config = config_on(some.path(), &base, &[]).unwrap().unwrap();
    assert_eq!(config.commands, ["cargo fmt --all --check"]);
}

#[cfg(unix)]
#[test]
fn passing_checks_let_the_session_stop() {
    let (repo, base) = repo(&[]);
    std::fs::write(repo.path().join("b.txt"), "b\n").unwrap();
    let (dir, config) = configured(repo.path(), &base, &["true", "test -f b.txt"], (60, 60));
    assert_eq!(respond(&config, &Value::Null), (0, None));
    assert_eq!(after_session(dir.path()), Stopped::default());
}

#[cfg(unix)]
#[test]
fn a_failing_check_sends_the_session_back_with_its_output_until_the_third_time() {
    let (repo, base) = repo(&[]);
    std::fs::write(repo.path().join("b.txt"), "b\n").unwrap();
    let (dir, config) = configured(
        repo.path(),
        &base,
        &["echo badly formatted; exit 1"],
        (60, 60),
    );
    for try_ in 1..=2 {
        let (code, said) = respond(&config, &Value::Null);
        let said = said.unwrap();
        assert_eq!(code, 2, "{said}");
        assert!(said.contains("badly formatted") && said.contains(&format!("try {try_} of 3")));
    }
    let (code, said) = respond(&config, &Value::Null);
    assert_eq!(code, 0);
    assert!(said.unwrap().contains("3 times"));
    let stopped = after_session(dir.path());
    assert_eq!(stopped.sent_back, 2);
    assert!(stopped.problems.is_empty());
    assert!(!dir.path().join(CONFIG_NAME).exists());
}

#[cfg(unix)]
#[test]
fn a_check_out_of_time_counts_as_passed_and_is_reported() {
    let (repo, base) = repo(&[]);
    std::fs::write(repo.path().join("b.txt"), "b\n").unwrap();
    let (dir, config) = configured(repo.path(), &base, &["sleep 30"], (1, 5));
    assert_eq!(respond(&config, &Value::Null), (0, None));
    let stopped = after_session(dir.path());
    assert_eq!(stopped.sent_back, 0);
    assert!(
        stopped.problems[0].contains("`sleep 30` ran out of time"),
        "{stopped:?}"
    );
}

#[cfg(unix)]
#[test]
fn no_change_or_a_question_passes_without_running_the_checks() {
    let (repo, base) = repo(&[]);
    let (_dir, config) = configured(repo.path(), &base, &["exit 1"], (60, 60));
    assert_eq!(respond(&config, &Value::Null), (0, None));
    std::fs::write(repo.path().join("b.txt"), "b\n").unwrap();
    let asked = json!({"last_assistant_message": "Nothing built.\nPAJA-QUESTION: A or B?"});
    assert_eq!(respond(&config, &asked), (0, None));
    assert_eq!(respond(&config, &Value::Null).0, 2);
}

/// A repository whose base has `.paja/quick` with no command and the structure rule
/// `file-lines 3 big.txt`, with `big.txt` two lines long there; returns it, its base, and the
/// hook's configuration as Mestari writes it, with its directory.
fn with_structure_rules() -> (
    tempfile::TempDir,
    String,
    tempfile::TempDir,
    std::path::PathBuf,
) {
    let (repo, base) = repo(&[
        (QUICK_FILE, "# none yet\n"),
        (".paja/structure", "file-lines 3 big.txt\n"),
        ("big.txt", "1\n2\n"),
    ]);
    let config = config_on(repo.path(), &base, &[]).unwrap().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut hooks = json!({});
    super::add_stop_hook(&mut hooks, Path::new("paja"), dir.path(), &config).unwrap();
    let path = dir.path().join(CONFIG_NAME);
    (repo, base, dir, path)
}

#[test]
fn an_uncommitted_file_over_its_budget_sends_the_session_back_with_the_structure_feedback() {
    let (repo, _base, _dir, config) = with_structure_rules();
    std::fs::write(repo.path().join("big.txt"), "1\n2\n3\n4\n5\n").unwrap();
    let (code, said) = respond(&config, &Value::Null);
    let said = said.unwrap_or_default();
    assert_eq!(code, 2, "{said}");
    assert!(
        said.contains("big.txt") && said.contains("try 1 of 3"),
        "{said}"
    );
}

#[test]
fn an_uncommitted_file_within_its_budget_passes() {
    let (repo, _base, dir, config) = with_structure_rules();
    std::fs::write(repo.path().join("big.txt"), "1\n2\n3\n").unwrap();
    assert_eq!(respond(&config, &Value::Null), (0, None));
    assert_eq!(after_session(dir.path()), Stopped::default());
}

#[test]
fn the_branchs_own_structure_rules_do_not_change_the_hooks_verdict() {
    let (repo, _base, _dir, config) = with_structure_rules();
    std::fs::write(
        repo.path().join(".paja/structure"),
        "file-lines 100 big.txt\n",
    )
    .unwrap();
    std::fs::write(repo.path().join("big.txt"), "1\n2\n3\n4\n5\n").unwrap();
    let (code, said) = respond(&config, &Value::Null);
    assert_eq!(code, 2, "{said:?}");
}
