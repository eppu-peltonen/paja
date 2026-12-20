//! End-to-end: drive the real `leima hook` with tool calls on stdin.

use std::io::Write;
use std::path::Path;
use std::process::Stdio;

use leima::platform::command;

/// `path` (`/w/...`) as an absolute path on this platform: on a drive on Windows.
fn w(path: &str) -> String {
    if cfg!(windows) {
        format!("C:{}", path.replace('/', "\\"))
    } else {
        path.to_string()
    }
}

/// Run `leima hook <args>` with `input` on stdin; returns its exit code and stderr.
fn hook(args: &[&str], input: &str) -> (Option<i32>, String) {
    let mut child = command(env!("CARGO_BIN_EXE_leima"))
        .arg("hook")
        .args(args)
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

#[test]
fn leima_hook_blocks_a_push_and_allows_local_git() {
    let (root, home) = (w("/w/env"), w("/w/home"));
    let args = ["--root", &root, "--home", &home, "--programs", "cargo,"];
    let (blocked, build) = leima::hook::self_test_inputs(Path::new(&root), false, &[]);
    for input in &blocked {
        let (code, why) = hook(&args, input);
        assert_eq!(code, Some(2), "{input}: {why}");
        assert!(why.contains("git push"), "{why}");
    }
    let (code, why) = hook(&args, &build);
    assert_eq!(code, Some(0), "{why}");
    // Without its bounds it fails closed.
    let (code, why) = hook(&[], &build);
    assert_eq!(code, Some(2), "{why}");
    assert!(why.contains("--root"), "{why}");
}

/// `leima hook` with no arguments, in a worktree on `work`: open mode's self-test passes, and an
/// allowed write is noted under the session.
#[test]
fn leima_hook_in_open_mode_pushes_only_the_branch() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let git = |args: &[&str]| {
        let ok = command("git")
            .arg("-C")
            .arg(&repo)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    git(&["commit", "-q", "--allow-empty", "-m", "start"]);
    git(&["checkout", "-q", "-b", "work"]);
    let (blocked, push) = leima::hook::self_test_open(&repo, "work", "main", "s1");
    for input in &blocked {
        let (code, why) = hook(&[], input);
        assert_eq!(code, Some(2), "{input}: {why}");
    }
    let (code, why) = hook(&[], &push);
    assert_eq!(code, Some(0), "{why}");
    let write = serde_json::json!({"session_id": "s1", "tool_name": "Write",
        "tool_input": {"file_path": repo.join("a.txt")}, "cwd": repo});
    let (code, why) = hook(&[], &write.to_string());
    assert_eq!(code, Some(0), "{why}");
    let notes = repo.join(".git").join("leima").join("sessions").join("s1");
    let text = std::fs::read_to_string(notes).unwrap();
    assert!(text.contains("a.txt"), "{text}");
}

#[test]
fn leima_hook_leaves_the_stop_hook_to_paja() {
    let (code, why) = hook(&["--stop", &w("/w/stop.json")], "{}");
    assert_eq!(code, Some(1), "{why}");
    assert!(why.contains("paja hook --stop"), "{why}");
}
