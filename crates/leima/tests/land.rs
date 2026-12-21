//! End-to-end: the real `leima land` merges a change, or refuses it with what it needs, against
//! a fake `gh`.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use leima::platform::command;
use serde_json::{json, Value};

mod fake;

use fake::{program, slash};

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

/// `git <args>` in `dir`: its stdout, trimmed.
fn git_out(dir: &Path, args: &[&str]) -> String {
    let output = command("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?} failed");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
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

/// A checkout whose `main` holds `standard` (path, text) on origin, on a branch `work` that
/// changes `changed`, pushed: what `leima land` judges.
fn land_checkout(tmp: &Path, standard: &[(&str, &str)], changed: &str) -> (PathBuf, String) {
    let (repo, origin) = (tmp.join("repo"), tmp.join("origin.git"));
    std::fs::create_dir(&repo).unwrap();
    git(
        tmp,
        &["init", "-q", "--bare", "-b", "main", &slash(&origin)],
    );
    git(&repo, &["init", "-q", "-b", "main"]);
    for (path, text) in standard {
        let path = repo.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "start"]);
    git(&repo, &["remote", "add", "origin", &slash(&origin)]);
    git(&repo, &["push", "-q", "origin", "main"]);
    git(&repo, &["fetch", "-q", "origin"]);
    git(&repo, &["checkout", "-q", "-b", "work"]);
    let path = repo.join(changed);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, "changed\n").unwrap();
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "change"]);
    git(&repo, &["push", "-q", "origin", "work"]);
    let root = slash(Path::new(&leima::platform::shown(
        &repo.canonicalize().unwrap(),
    )));
    (repo, root)
}

/// A fake `gh` for `leima land` in `dir`: pull request 7 of `work` at `head`, no CI, squash
/// allowed; it logs its arguments to `gh.log`, and a comment it is given becomes the one the
/// account wrote on the pull request.
fn land_gh(dir: &Path, head: &str) -> PathBuf {
    let comments = slash(&dir.join("comments.json"));
    let posted = r#"{"labels":[],"comments":[{"body":"<!-- leima:record -->","url":"https://github.com/acme/app/pull/7#issuecomment-99","viewerDidAuthor":true}]}"#;
    program(
        dir,
        "gh",
        &format!(
            "#!/bin/sh\necho \"$@\" >> {log}\ncase \"$1 $2\" in\n\
             \"pr view\") echo '{{\"number\":7,\"url\":\"https://github.com/acme/app/pull/7\",\"headRefOid\":\"{head}\",\"headRefName\":\"work\"}}' ;;\n\
             \"repo view\") echo '{{\"nameWithOwner\":\"acme/app\",\"defaultBranchRef\":{{\"name\":\"main\"}},\"squashMergeAllowed\":true}}' ;;\n\
             \"workflow list\") ;;\n\
             \"issue view\") if [ -f {comments} ]; then cat {comments}; else echo '{{\"labels\":[],\"comments\":[]}}'; fi ;;\n\
             \"issue comment\") echo '{posted}' > {comments}; echo https://github.com/acme/app/pull/7#issuecomment-99 ;;\n\
             *) ;;\nesac\n",
            log = slash(&dir.join("gh.log")),
        ),
    )
}

/// `leima land --json` in `repo` with `gh` as the fake: its exit code and JSON.
fn leima_land(repo: &Path, gh: &Path) -> (Option<i32>, Value) {
    let out = command(leima_program())
        .args(["land", "--json"])
        .current_dir(repo)
        .env_remove("CLAUDECODE")
        .env("PAJA_GH", gh)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    let value = serde_json::from_str(&said).unwrap_or_else(|e| panic!("{e}: {said}"));
    (out.status.code(), value)
}

/// A counting approval of the head of `repo` (whose top is `root`), from a session `session`
/// that wrote nothing, through the hook and `leima review`.
fn counting_approval(repo: &Path, root: &str, session: &str) {
    let call = json!({"session_id": session, "tool_name": "Bash",
        "tool_input": {"command": "leima review --approve --json"}, "cwd": root});
    let mut cmd = command(leima_program());
    cmd.arg("hook");
    let (code, why) = answer(cmd, &call.to_string());
    assert_eq!(code, Some(0), "{why}");
    let (code, out) = leima_in(repo, &["review", "--approve", "--json"]);
    assert_eq!(code, Some(0), "{out}");
}

/// The lines of the fake `gh`'s log that start with `start`.
fn gh_calls(dir: &Path, start: &str) -> Vec<String> {
    std::fs::read_to_string(dir.join("gh.log"))
        .unwrap_or_default()
        .lines()
        .filter(|line| line.starts_with(start))
        .map(str::to_string)
        .collect()
}

/// A standard-risk change with one counting verdict lands by squash, pinned to its head, and
/// the record is written on its pull request.
#[test]
fn leima_land_merges_a_standard_risk_change_with_one_counting_verdict() {
    let tmp = tempfile::tempdir().unwrap();
    let (repo, root) = land_checkout(tmp.path(), &[], "a.txt");
    let head = git_out(&repo, &["rev-parse", "HEAD"]);
    let gh = land_gh(tmp.path(), &head);
    let (code, out) = leima_land(&repo, &gh);
    assert_eq!(code, Some(2), "{out}");
    assert_eq!(out["decision"], "refuse", "{out}");
    assert!(out["missing"][0]["by"].as_str().is_some(), "{out}");
    assert!(gh_calls(tmp.path(), "pr merge").is_empty());
    counting_approval(&repo, &root, "clean");
    let (code, out) = leima_land(&repo, &gh);
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(out["merged"], "squash", "{out}");
    let merges = gh_calls(tmp.path(), "pr merge");
    assert_eq!(merges.len(), 1, "{merges:?}");
    assert!(merges[0].contains("--squash"), "{merges:?}");
    assert!(
        merges[0].contains(&format!("--match-head-commit {head}")),
        "{merges:?}"
    );
    assert_eq!(gh_calls(tmp.path(), "issue comment 7").len(), 1);
    // The stamp `leima land` ran the check for is kept.
    assert!(repo.join(".git/leima/passed").join(&head).is_file());
}

/// A high-risk change with one verdict is refused with what it needs and waits for the owner;
/// after `leima approve` it lands, and the record is edited, not written twice.
#[test]
fn leima_land_holds_a_high_risk_change_until_the_owner_approves() {
    let tmp = tempfile::tempdir().unwrap();
    let (repo, root) = land_checkout(tmp.path(), &[(".paja/high-risk", "src/\n")], "src/a.rs");
    let head = git_out(&repo, &["rev-parse", "HEAD"]);
    let gh = land_gh(tmp.path(), &head);
    counting_approval(&repo, &root, "clean");
    let (code, out) = leima_land(&repo, &gh);
    assert_eq!(code, Some(2), "{out}");
    assert_eq!(out["owner"], true, "{out}");
    let missing = out["missing"].to_string();
    assert!(missing.contains("leima approve"), "{out}");
    assert!(gh_calls(tmp.path(), "pr merge").is_empty());
    assert_eq!(
        gh_calls(tmp.path(), "issue edit 7 --add-label needs-owner").len(),
        1
    );
    assert_eq!(gh_calls(tmp.path(), "issue comment 7").len(), 1);
    // The owner, at a terminal.
    leima::review::approve(&repo, "HEAD", false, 1).unwrap();
    let (code, out) = leima_land(&repo, &gh);
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(gh_calls(tmp.path(), "pr merge").len(), 1);
    assert_eq!(gh_calls(tmp.path(), "issue comment 7").len(), 1);
    let edits = gh_calls(tmp.path(), "api -X PATCH");
    assert_eq!(edits.len(), 1, "{edits:?}");
    assert!(edits[0].contains("issues/comments/99"), "{edits:?}");
}

/// A boundary change waits for the owner's `--boundary` approval, even with the owner's
/// approval of the change.
#[test]
fn leima_land_waits_for_the_boundary_approval() {
    let tmp = tempfile::tempdir().unwrap();
    let standard = [
        (".paja/high-risk", "src/\n"),
        (".paja/boundary", "src/hook.rs\n"),
    ];
    let (repo, root) = land_checkout(tmp.path(), &standard, "src/hook.rs");
    let head = git_out(&repo, &["rev-parse", "HEAD"]);
    let gh = land_gh(tmp.path(), &head);
    counting_approval(&repo, &root, "clean");
    leima::review::approve(&repo, "HEAD", false, 1).unwrap();
    let (code, out) = leima_land(&repo, &gh);
    assert_eq!(code, Some(2), "{out}");
    assert!(out["missing"].to_string().contains("--boundary"), "{out}");
    assert!(gh_calls(tmp.path(), "pr merge").is_empty());
    leima::review::approve(&repo, "HEAD", true, 1).unwrap();
    let (code, out) = leima_land(&repo, &gh);
    assert_eq!(code, Some(0), "{out}");
    assert_eq!(gh_calls(tmp.path(), "pr merge").len(), 1);
}
