//! End-to-end: `leima init` on temporary repositories, and `leima doctor` on what it set up.

use std::path::{Path, PathBuf};

use leima::platform::command;
use serde_json::Value;

/// A repository on `main` with `files` committed.
fn repo(files: &[(&str, &str)]) -> (tempfile::TempDir, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    for (path, text) in files {
        write(&repo, path, text);
    }
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "--allow-empty", "-m", "start"]);
    (tmp, repo)
}

fn write(repo: &Path, path: &str, text: &str) {
    let path = repo.join(path);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn git(repo: &Path, args: &[&str]) {
    let ok = command("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

/// `leima <args> --json` in `repo`, with the built `leima` first on PATH (the hook's command
/// names it bare): its exit code and JSON.
fn leima(repo: &Path, args: &[&str]) -> (Option<i32>, Value) {
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_leima"));
    let mut paths = vec![exe.parent().unwrap().to_path_buf()];
    paths.extend(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    ));
    leima_on(repo, args, paths)
}

/// [`leima`] with `paths` as PATH, the built binary called by its full path.
fn leima_on(repo: &Path, args: &[&str], paths: Vec<PathBuf>) -> (Option<i32>, Value) {
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_leima"));
    let out = command(&exe)
        .args(args)
        .arg("--json")
        .current_dir(repo)
        .env("PATH", std::env::join_paths(paths).unwrap())
        .env("GH_TOKEN", "")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("{e}: {stdout}\n{}", String::from_utf8_lossy(&out.stderr)));
    (out.status.code(), value)
}

fn read(repo: &Path, path: &str) -> String {
    std::fs::read_to_string(repo.join(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn written(report: &Value) -> Vec<String> {
    report["written"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["path"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_rust_repository_is_set_up_on_a_new_branch_and_a_second_run_changes_nothing() {
    let (_tmp, repo) = repo(&[("Cargo.toml", "[package]\nname = \"a\"\n")]);
    let (code, report) = leima(&repo, &["init"]);
    assert_eq!(code, Some(0), "{report}");
    assert_eq!(report["branch"], "leima/init");
    assert_eq!(report["folder"], ".leima");
    let checks = read(&repo, ".leima/checks");
    assert!(checks.lines().any(|l| l == "cargo test"), "{checks}");
    for path in [
        ".leima/quick",
        ".leima/structure",
        ".leima/protected",
        ".leima/high-risk",
        ".leima/boundary",
        ".leima/commands",
        ".github/workflows/leima.yml",
    ] {
        assert!(read(&repo, path).starts_with("# "), "{path}");
    }
    let settings = read(&repo, ".claude/settings.json");
    assert!(
        settings.contains("\"leima hook || exit 2\"") && settings.contains("leima hook --stop")
    );
    assert!(read(&repo, "CLAUDE.md").contains("`leima land`"));
    let (code, again) = leima(&repo, &["init"]);
    assert_eq!(code, Some(0), "{again}");
    assert!(written(&again).is_empty(), "{again}");
}

#[test]
fn a_dotnet_repository_gets_dotnets_checks() {
    let (_tmp, repo) = repo(&[("App.csproj", "<Project/>"), ("global.json", "{}")]);
    let (code, report) = leima(&repo, &["init"]);
    assert_eq!(code, Some(0), "{report}");
    assert_eq!(report["stacks"][0], "dotnet");
    assert!(read(&repo, ".leima/checks").contains("dotnet test\n"));
    assert!(read(&repo, ".leima/commands").contains("dotnet\n"));
    assert!(read(&repo, ".github/workflows/leima.yml").contains("global-json-file"));
}

#[test]
fn an_unrecognised_repository_leaves_the_commands_to_the_person_and_says_so() {
    let (_tmp, repo) = repo(&[("README.md", "hi\n")]);
    let (code, report) = leima(&repo, &["init"]);
    assert_eq!(code, Some(0), "{report}");
    assert!(report["stacks"].as_array().unwrap().is_empty());
    assert!(
        report["next"][0].as_str().unwrap().contains("fill in"),
        "{report}"
    );
    assert!(leima::kaava::lines(&read(&repo, ".leima/checks")).is_empty());
}

#[test]
fn a_standard_in_paja_is_left_as_it_is() {
    let (_tmp, repo) = repo(&[(".paja/checks", "make test\n")]);
    let (code, report) = leima(&repo, &["init"]);
    assert_eq!(code, Some(0), "{report}");
    assert_eq!(report["folder"], ".paja");
    assert!(!repo.join(".leima").exists());
    assert_eq!(read(&repo, ".paja/checks"), "make test\n");
    assert!(written(&report).contains(&".claude/settings.json".to_string()));
}

#[test]
fn settings_with_other_hooks_keep_them() {
    let theirs = r#"{"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [{"type": "command", "command": "./audit.sh"}]}]}, "model": "opus"}"#;
    let (_tmp, repo) = repo(&[(".claude/settings.json", theirs)]);
    let (code, report) = leima(&repo, &["init"]);
    assert_eq!(code, Some(0), "{report}");
    let settings: Value = serde_json::from_str(&read(&repo, ".claude/settings.json")).unwrap();
    assert_eq!(settings["model"], "opus");
    assert_eq!(
        settings["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
        "./audit.sh"
    );
    assert_eq!(
        settings["hooks"]["PreToolUse"][1]["hooks"][0]["command"],
        "leima hook || exit 2"
    );
}

/// A repository `leima init` set up, with its files committed on `main`.
fn set_up() -> (tempfile::TempDir, PathBuf) {
    let (tmp, repo) = repo(&[("Cargo.toml", "[package]\nname = \"a\"\n")]);
    let (code, report) = leima(&repo, &["init"]);
    assert_eq!(code, Some(0), "{report}");
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "Set up Leima"]);
    git(&repo, &["checkout", "-q", "main"]);
    git(&repo, &["merge", "-q", "--ff-only", "leima/init"]);
    (tmp, repo)
}

fn status_of(report: &Value, part: &str) -> String {
    let findings = report["findings"].as_array().unwrap();
    let finding = findings.iter().find(|f| f["part"] == part).unwrap();
    finding["status"].as_str().unwrap().to_string()
}

/// Commit `text` at `path` on `main`.
fn change(repo: &Path, path: &str, text: Option<&str>) {
    match text {
        Some(text) => write(repo, path, text),
        None => std::fs::remove_file(repo.join(path)).unwrap(),
    }
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "change"]);
}

#[test]
fn doctor_finds_a_good_set_up_holds() {
    let (_tmp, repo) = set_up();
    let (code, report) = leima(&repo, &["doctor"]);
    assert_eq!(code, Some(0), "{report}");
    assert_eq!(report["holds"], true);
    for part in ["standard", "hook", "guarded", "ci"] {
        assert_eq!(status_of(&report, part), "ok", "{part}: {report}");
    }
    // No GitHub here: the branch's protection can't be read, which is a note.
    assert_eq!(status_of(&report, "branch"), "note", "{report}");
}

#[test]
fn init_again_on_the_default_branch_once_set_up_writes_nothing_and_stays_there() {
    let (_tmp, repo) = set_up();
    let (code, report) = leima(&repo, &["init"]);
    assert_eq!(code, Some(0), "{report}");
    assert!(written(&report).is_empty(), "{report}");
    assert_eq!(report["branch"], "main");
    let head = command("git")
        .arg("-C")
        .arg(&repo)
        .args(["symbolic-ref", "--short", "HEAD"])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&head.stdout).trim(), "main");
}

#[test]
fn doctor_fails_the_hook_when_leima_cant_be_started() {
    let (_tmp, repo) = set_up();
    // PATH without any folder that holds a `leima`, so the registered `leima hook` can't start.
    let has_leima = |dir: &PathBuf| dir.join("leima").is_file() || dir.join("leima.exe").is_file();
    let paths: Vec<PathBuf> = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .filter(|dir| !has_leima(dir))
        .collect();
    let (code, report) = leima_on(&repo, &["doctor"], paths);
    assert_eq!(code, Some(2), "{report}");
    assert_eq!(status_of(&report, "hook"), "failed", "{report}");
}

#[test]
fn doctor_fails_with_no_hook() {
    let (_tmp, repo) = set_up();
    change(&repo, ".claude/settings.json", None);
    let (code, report) = leima(&repo, &["doctor"]);
    assert_eq!(code, Some(2), "{report}");
    assert_eq!(status_of(&report, "hook"), "failed");
}

#[test]
fn doctor_fails_a_gate_job_with_a_condition() {
    let (_tmp, repo) = set_up();
    let text = read(&repo, ".github/workflows/leima.yml").replace(
        "    runs-on:",
        "    if: github.actor != 'bot'\n    runs-on:",
    );
    change(&repo, ".github/workflows/leima.yml", Some(&text));
    let (code, report) = leima(&repo, &["doctor"]);
    assert_eq!(code, Some(2), "{report}");
    assert_eq!(status_of(&report, "ci"), "failed");
}

#[test]
fn doctor_fails_a_standard_that_doesnt_parse() {
    let (_tmp, repo) = set_up();
    change(&repo, ".leima/structure", Some("no-such-rule 5 src/**\n"));
    let (code, report) = leima(&repo, &["doctor"]);
    assert_eq!(code, Some(2), "{report}");
    assert_eq!(status_of(&report, "standard"), "failed");
}
