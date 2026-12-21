//! End-to-end: sessions review a commit through the real `leima hook` and `leima review`, and
//! `leima status` and `leima approve` answer for it.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use leima::platform::command;
use serde_json::{json, Value};

/// `git <args>` in `dir`, as a test user; fails the test if git does.
fn git(dir: &Path, args: &[&str]) {
    let status = command("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
        .args(args)
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?} failed");
}

/// `path` as a shell script can name it: with `/`, which Git Bash on Windows reads too.
fn slash(path: &Path) -> String {
    path.display().to_string().replace('\\', "/")
}

/// Run a hook's `cmd` with a tool call on stdin; returns its exit code and stderr.
fn answer(mut cmd: Command, input: &str) -> (Option<i32>, String) {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// The `leima` program under test.
fn leima_program() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_leima"))
}

/// A checkout on `work`, one commit past `main`, which origin has: what a session reviews.
/// Returns the checkout and its path as the session sends it.
fn review_checkout(tmp: &Path) -> (PathBuf, String) {
    let (repo, origin) = (tmp.join("repo"), tmp.join("origin.git"));
    std::fs::create_dir(&repo).unwrap();
    git(
        tmp,
        &["init", "-q", "--bare", "-b", "main", &slash(&origin)],
    );
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "start"]);
    git(&repo, &["remote", "add", "origin", &slash(&origin)]);
    git(&repo, &["push", "-q", "origin", "main"]);
    git(&repo, &["fetch", "-q", "origin"]);
    git(&repo, &["checkout", "-q", "-b", "work"]);
    std::fs::write(repo.join("a.txt"), "a\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "a"]);
    let root = slash(Path::new(&leima::platform::shown(
        &repo.canonicalize().unwrap(),
    )));
    (repo, root)
}

/// `leima <args>` in `repo`, with no harness in its environment; its exit code and stdout.
fn leima_in(repo: &Path, args: &[&str]) -> (Option<i32>, String) {
    let out = command(leima_program())
        .args(args)
        .current_dir(repo)
        .env_remove("CLAUDECODE")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

/// Two sessions review the same commit through `leima hook` and `leima review --approve`: the
/// one that edited a file first doesn't count, with the reason, and the clean one does.
#[test]
fn leima_status_shows_a_review_from_a_session_that_wrote_as_not_counting() {
    let tmp = tempfile::tempdir().unwrap();
    let (repo, root) = review_checkout(tmp.path());
    let leima = leima_program();
    let hook = |session: &str, tool: &str, input: Value| {
        let call =
            json!({"session_id": session, "tool_name": tool, "tool_input": input, "cwd": root});
        let mut cmd = command(&leima);
        cmd.arg("hook");
        let (code, why) = answer(cmd, &call.to_string());
        assert_eq!(code, Some(0), "{call}: {why}");
    };
    let review = json!({"command": "leima review --approve --json"});
    hook(
        "wrote",
        "Edit",
        json!({"file_path": format!("{root}/a.txt"), "old_string": "a", "new_string": "b"}),
    );
    hook("wrote", "Bash", review.clone());
    let (code, out) = leima_in(&repo, &["review", "--approve", "--json"]);
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(
        serde_json::from_str::<Value>(&out).unwrap()["session"],
        "wrote"
    );
    // Without a ticket of its own, the same command is refused.
    let (code, out) = leima_in(&repo, &["review", "--approve", "--json"]);
    assert_eq!(code, Some(1), "{out}");
    assert!(out.contains("no ticket"), "{out}");
    let (code, out) = leima_in(&repo, &["status", "--json"]);
    assert_eq!(code, Some(0), "{out}");
    let status: Value = serde_json::from_str(&out).unwrap();
    let verdict = &status["verdicts"][0];
    assert_eq!(verdict["counts"], false, "{status}");
    assert!(
        verdict["reason"].as_str().unwrap().contains("wrote a.txt"),
        "{status}"
    );
    assert!(
        !status["missing"].as_array().unwrap().is_empty(),
        "{status}"
    );
    hook("clean", "Bash", review);
    let (code, out) = leima_in(&repo, &["review", "--approve", "--json"]);
    assert_eq!(code, Some(0), "{out}");
    let (_, out) = leima_in(&repo, &["status"]);
    assert!(
        out.contains("session clean (Claude Code, Anthropic): counts"),
        "{out}"
    );
    assert!(out.contains("It has what it needs."), "{out}");
}

/// `leima approve` is the owner's alone: the hook refuses it in a session, and run directly it
/// refuses itself when a harness started it or its input is not a terminal.
#[test]
fn leima_approve_is_refused_in_a_session_and_away_from_a_terminal() {
    let tmp = tempfile::tempdir().unwrap();
    let (repo, root) = review_checkout(tmp.path());
    let call = json!({"session_id": "s1", "tool_name": "Bash",
        "tool_input": {"command": "leima approve --boundary"}, "cwd": root});
    let mut cmd = command(leima_program());
    cmd.arg("hook");
    let (code, why) = answer(cmd, &call.to_string());
    assert_eq!(code, Some(2), "{why}");
    assert!(why.contains("person's answer"), "{why}");
    let out = command(leima_program())
        .args(["approve", "--json"])
        .current_dir(&repo)
        .env("CLAUDECODE", "1")
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert_eq!(out.status.code(), Some(1), "{said}");
    assert!(said.contains("CLAUDECODE=1"), "{said}");
    let (code, said) = leima_in(&repo, &["approve", "--json"]);
    assert_eq!(code, Some(1), "{said}");
    assert!(said.contains("not a terminal"), "{said}");
    assert!(!repo.join(".git").join("leima").join("approvals").exists());
}
