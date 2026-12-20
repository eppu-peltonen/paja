//! `leima check` and `leima hook --stop`, run as the real binary on throwaway repositories.

use leima::platform::command;
use std::path::{Path, PathBuf};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = command("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn write(dir: &Path, path: &str, text: &str) {
    let path = dir.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

/// A clone, on a branch of its own, of a repository whose `main` holds a standard: the checks
/// fail when a file `broken` is there, the quick check too, and no file in `src/` may pass three
/// lines. The branch loosens its own `.paja/checks`, which the default branch doesn't see.
fn clone_with(checks: &str) -> (tempfile::TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let origin = dir.path().join("origin");
    std::fs::create_dir_all(&origin).unwrap();
    git(&origin, &["init", "-q", "-b", "main"]);
    write(&origin, ".paja/checks", checks);
    write(&origin, ".paja/quick", "test ! -f broken\n");
    write(&origin, ".paja/structure", "file-lines 3 src/**\n");
    write(&origin, "src/a.rs", "fn a() {}\n");
    git(&origin, &["add", "-A"]);
    git(&origin, &["commit", "-q", "-m", "standard"]);
    let work = dir.path().join("work");
    git(dir.path(), &["clone", "-q", "origin", "work"]);
    git(&work, &["switch", "-q", "-c", "change"]);
    write(&work, ".paja/checks", "exit 0\n");
    git(&work, &["commit", "-q", "-am", "loosen"]);
    (dir, work)
}

/// `leima <args> --json` in `dir`: its exit code, its one JSON value and its stderr.
fn leima(dir: &Path, args: &[&str]) -> (Option<i32>, serde_json::Value, String) {
    let out = command(env!("CARGO_BIN_EXE_leima"))
        .args(args)
        .arg("--json")
        .current_dir(dir)
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    let value = serde_json::from_slice(&out.stdout).unwrap_or_else(|err| panic!("{err}: {out:?}"));
    (out.status.code(), value, stderr)
}

fn commit_all(work: &Path, message: &str) {
    git(work, &["add", "-A"]);
    git(work, &["commit", "-q", "-m", message]);
}

#[test]
fn a_commit_that_passes_exits_0_and_is_stamped_with_the_default_branchs_standard() {
    let (_dir, work) = clone_with("test ! -f broken\necho checked\n");
    let (code, report, stderr) = leima(&work, &["check"]);
    assert_eq!(code, Some(0), "{report} {stderr}");
    assert_eq!(report["passed"], true, "{report}");
    let head = git(&work, &["rev-parse", "HEAD"]);
    let main = git(&work, &["rev-parse", "origin/main"]);
    assert_eq!(report["commit"], head.as_str());
    assert_eq!(report["standard"], main.as_str());
    assert_eq!(report["checks"][1]["command"], "echo checked");
    assert_eq!(report["checks"][1]["outcome"], "passed");
    let common = git(
        &work,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    );
    let stamp = Path::new(&common).join("leima").join("passed").join(&head);
    let stamp: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(stamp).unwrap()).unwrap();
    assert_eq!(stamp["commit"], head.as_str());
    assert_eq!(stamp["standard"], main.as_str());
    assert!(stamp["at"].as_u64().unwrap() > 0, "{stamp}");
}

#[test]
fn a_failing_check_on_the_default_branch_exits_2_though_the_branch_loosened_its_own() {
    let (_dir, work) = clone_with("test ! -f broken\necho after\n");
    write(&work, "broken", "");
    commit_all(&work, "break");
    let (code, report, stderr) = leima(&work, &["check"]);
    assert_eq!(code, Some(2), "{report} {stderr}");
    assert_eq!(report["passed"], false);
    assert_eq!(report["checks"][0]["outcome"], "failed", "{report}");
    assert_eq!(report["checks"][1]["outcome"], "not-run", "{report}");
    assert!(stderr.contains("`test ! -f broken` failed"), "{stderr}");
    let head = git(&work, &["rev-parse", "HEAD"]);
    let common = git(&work, &["rev-parse", "--git-common-dir"]);
    assert!(!work.join(common).join("leima/passed").join(head).exists());
}

#[test]
fn a_structure_failure_exits_2_before_any_command_runs() {
    // The check would write a file if it ran.
    let (_dir, work) = clone_with("touch ran.txt\n");
    write(&work, "src/big.rs", "1\n2\n3\n4\n");
    commit_all(&work, "grow");
    let (code, report, stderr) = leima(&work, &["check"]);
    assert_eq!(code, Some(2), "{report} {stderr}");
    assert_eq!(report["structure"]["failed"], 1, "{report}");
    assert_eq!(report["checks"][0]["outcome"], "not-run", "{report}");
    assert!(stderr.contains("Don't edit .paja/structure"), "{stderr}");
    assert!(!work.join("ran.txt").exists());
}

#[test]
fn a_check_that_changes_the_tree_fails() {
    let (_dir, work) = clone_with("touch made.txt\n");
    let (code, report, stderr) = leima(&work, &["check"]);
    assert_eq!(code, Some(2), "{report} {stderr}");
    assert!(stderr.contains("?? made.txt"), "{stderr}");
}

#[test]
fn uncommitted_changes_are_refused_and_quick_judges_them() {
    let (_dir, work) = clone_with("true\n");
    write(&work, "src/big.rs", "1\n2\n3\n4\n");
    let (code, value, _) = leima(&work, &["check"]);
    assert_eq!(code, Some(1), "{value}");
    let error = value["error"].as_str().unwrap();
    assert!(
        error.contains("uncommitted changes (?? src/big.rs)"),
        "{error}"
    );
    assert!(error.contains("leima check --quick"), "{error}");
    let (code, report, _) = leima(&work, &["check", "--quick"]);
    assert_eq!(code, Some(2), "{report}");
    assert_eq!(report["quick"], true);
    assert_eq!(report["structure"]["failed"], 1, "{report}");
    std::fs::remove_file(work.join("src/big.rs")).unwrap();
    write(&work, "broken", "");
    let (code, report, stderr) = leima(&work, &["check", "--quick"]);
    assert_eq!(code, Some(2), "{report}");
    assert!(stderr.contains("`test ! -f broken` failed"), "{stderr}");
    std::fs::remove_file(work.join("broken")).unwrap();
    write(&work, "notes.txt", "uncommitted\n");
    let (code, report, _) = leima(&work, &["check", "--quick"]);
    assert_eq!(code, Some(0), "{report}");
    // A quick check is never stamped.
    let common = git(&work, &["rev-parse", "--git-common-dir"]);
    assert!(!work.join(common).join("leima").exists());
}

#[test]
fn leima_hook_stop_sends_a_session_back_while_the_quick_check_fails() {
    let (_dir, work) = clone_with("true\n");
    // Claude Code's input on stdin.
    let stop = |work: &Path, input: &str| {
        let mut child = command(env!("CARGO_BIN_EXE_leima"))
            .args(["hook", "--stop"])
            .current_dir(work)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        std::io::Write::write_all(&mut stdin, input.as_bytes()).unwrap();
        drop(stdin);
        let out = child.wait_with_output().unwrap();
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stderr).into_owned(),
        )
    };
    write(&work, "broken", "");
    let (code, said) = stop(&work, r#"{"stop_hook_active": false}"#);
    assert_eq!(code, Some(2), "{said}");
    assert!(said.contains("`test ! -f broken` failed"), "{said}");
    // Sent back once already: it may stop, told the failure is still there.
    let (code, said) = stop(&work, r#"{"stop_hook_active": true}"#);
    assert_eq!(code, Some(0), "{said}");
    assert!(said.contains("stops anyway"), "{said}");
    assert!(said.contains("`test ! -f broken` failed"), "{said}");
    std::fs::remove_file(work.join("broken")).unwrap();
    assert_eq!(stop(&work, "{}").0, Some(0));
}

#[test]
fn with_no_default_branch_leima_check_says_which_fetch_to_run() {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q", "-b", "work"]);
    write(dir.path(), "a.txt", "a\n");
    commit_all(dir.path(), "first");
    let (code, value, _) = leima(dir.path(), &["check"]);
    assert_eq!(code, Some(1), "{value}");
    assert!(
        value["error"]
            .as_str()
            .unwrap()
            .contains("git fetch origin"),
        "{value}"
    );
}
