//! End-to-end: drive the real `leima hook` with tool calls on stdin.

use std::io::Write;
use std::path::Path;
use std::process::Stdio;

use leima::platform::command;
use serde_json::{json, Value};

mod fake;

use fake::{program, slash};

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

/// A fake `gh` in `dir` that logs its arguments to `gh.log` beside it.
fn fake_gh(dir: &Path) -> std::path::PathBuf {
    let log = slash(&dir.join("gh.log"));
    program(dir, "gh", &format!("#!/bin/sh\necho \"$@\" >> {log}\n"))
}

/// A session the person started, with `leima hook` registered as `docs/setup.md` gives it: the
/// hook is in open mode, and the session edits, commits, pushes its branch and opens its pull
/// request through `gh`, while a push to the default branch is refused. Its notes name the file.
#[test]
fn a_session_in_open_mode_pushes_its_branch_and_opens_its_pull_request() {
    let leima = Path::new(env!("CARGO_BIN_EXE_leima"));
    let tmp = tempfile::tempdir().unwrap();
    let (repo, origin) = (tmp.path().join("repo"), tmp.path().join("origin.git"));
    std::fs::create_dir(&repo).unwrap();
    git(
        tmp.path(),
        &["init", "-q", "--bare", "-b", "main", &slash(&origin)],
    );
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "start"]);
    git(&repo, &["remote", "add", "origin", &slash(&origin)]);
    git(&repo, &["push", "-q", "origin", "main"]);
    git(&repo, &["checkout", "-q", "-b", "work"]);
    fake_gh(tmp.path());
    // As the person would type it: on Windows without the `\\?\` that `canonicalize` adds,
    // which the hook refuses in a path.
    let root = slash(Path::new(&leima::platform::shown(
        &repo.canonicalize().unwrap(),
    )));
    // Each call goes through the hook first, as Claude Code sends it, and runs only if allowed.
    let call = |tool: &str, input: Value| {
        let json = json!({"session_id": "s1", "tool_name": tool, "tool_input": input, "cwd": root});
        let quoted = json.to_string().replace('\'', "'\\''");
        format!("printf '%s' '{quoted}' | '{}' hook || exit 3", slash(leima))
    };
    let bash = |command: &str| call("Bash", json!({ "command": command }));
    let body = [
        "#!/bin/sh".to_string(),
        call(
            "Write",
            json!({"file_path": format!("{root}/notes.txt"), "content": "x"}),
        ),
        "echo x > notes.txt".into(),
        bash("git add -A && git commit -q -m notes"),
        "git add -A && git -c user.name=t -c user.email=t@example.com commit -q -m notes".into(),
        bash("git push origin work"),
        "git push -q origin work".into(),
        bash("gh pr create --title Notes --body 'Adds notes.'"),
        format!(
            "sh '{}' pr create --title Notes --body 'Adds notes.'",
            slash(&tmp.path().join("gh"))
        ),
        format!(
            "{} 2>/dev/null && exit 4",
            bash("git push origin main").replace(" || exit 3", "")
        ),
        "exit 0".into(),
    ];
    let claude = program(tmp.path(), "claude", &body.join("\n"));
    let status = command(&claude).current_dir(&repo).status().unwrap();
    assert_eq!(status.code(), Some(0), "the session's script stopped early");
    let pushed = command("git")
        .args(["-C", &slash(&origin), "rev-parse", "work"])
        .output()
        .unwrap();
    let head = command("git")
        .args(["-C", &root, "rev-parse", "HEAD"])
        .output()
        .unwrap();
    assert_eq!(pushed.stdout, head.stdout);
    let log = std::fs::read_to_string(tmp.path().join("gh.log")).unwrap();
    assert!(
        log.contains("pr create --title Notes --body Adds notes."),
        "{log}"
    );
    let notes = repo.join(".git").join("leima").join("sessions").join("s1");
    let notes = std::fs::read_to_string(notes).unwrap();
    assert!(notes.contains("\"path\":\"notes.txt\""), "{notes}");
    assert!(notes.contains("\"commit\""), "{notes}");
}
