//! `leima kaava`, run as the real binary on throwaway repositories.

use leima::platform::command;
use std::path::Path;

fn git(dir: &Path, args: &[&str]) {
    let out = command("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

/// A clone of a repository whose `main` holds `files`, so its default branch is `origin/HEAD` (`origin/main`).
/// The clone's own branch then edits the checks, which the default branch doesn't see.
fn clone_with(files: &[(&str, &str)]) -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let origin = dir.path().join("origin");
    std::fs::create_dir_all(&origin).unwrap();
    git(&origin, &["init", "-q", "-b", "main"]);
    for (path, text) in files {
        let path = origin.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    git(&origin, &["add", "-A"]);
    git(&origin, &["commit", "-q", "-m", "standard"]);
    let work = dir.path().join("work");
    git(dir.path(), &["clone", "-q", "origin", "work"]);
    git(&work, &["switch", "-q", "-c", "change"]);
    let folder = files[0].0.split('/').next().unwrap();
    std::fs::write(work.join(folder).join("checks"), "true\n").unwrap();
    git(&work, &["commit", "-q", "-am", "loosen"]);
    (dir, work)
}

fn kaava_json(repo: &Path) -> serde_json::Value {
    let out = command(env!("CARGO_BIN_EXE_leima"))
        .args(["kaava", "--json", "--repo"])
        .arg(repo)
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn file<'a>(value: &'a serde_json::Value, name: &str) -> &'a serde_json::Value {
    value["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["file"] == name)
        .unwrap()
}

#[test]
fn kaava_json_shows_a_paja_standard_on_the_default_branch() {
    let (_dir, work) = clone_with(&[
        (".paja/checks", "cargo test\n"),
        (".paja/high-risk", "src/\n"),
        (".paja/models", "builder opus\n"),
    ]);
    let value = kaava_json(&work);
    assert_eq!(value["on"], "origin/HEAD");
    assert_eq!(value["folder"], ".paja");
    let checks = file(&value, "checks");
    assert_eq!(checks["path"], ".paja/checks");
    assert_eq!(checks["found"], true);
    assert_eq!(checks["holds"], serde_json::json!(["cargo test"]));
    let commands = file(&value, "commands");
    assert_eq!(commands["found"], false);
    assert_eq!(commands["holds"]["builder"], serde_json::json!(["cargo"]));
    assert_eq!(value["files"].as_array().unwrap().len(), 7);
}

#[test]
fn kaava_json_shows_a_leima_standard_and_says_what_to_do_without_a_default_branch() {
    let (_dir, work) = clone_with(&[
        (".leima/checks", "make test\n"),
        (".leima/boundary", "ci/\n"),
    ]);
    let value = kaava_json(&work);
    assert_eq!(value["folder"], ".leima");
    assert_eq!(
        file(&value, "checks")["holds"],
        serde_json::json!(["make test"])
    );
    assert_eq!(file(&value, "boundary")["path"], ".leima/boundary");
    // Without origin/HEAD, origin/main is the default branch, as it is for Paja.
    git(&work, &["remote", "set-head", "origin", "-d"]);
    assert_eq!(kaava_json(&work)["on"], "origin/main");
    // With no origin and no main, nothing names it: the error says how to name a commit.
    git(&work, &["remote", "remove", "origin"]);
    git(&work, &["branch", "-q", "-D", "main"]);
    let out = command(env!("CARGO_BIN_EXE_leima"))
        .args(["kaava", "--json", "--repo"])
        .arg(&work)
        .output()
        .unwrap();
    assert!(!out.status.success());
    let error: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(error["error"].as_str().unwrap().contains("--at"), "{error}");
}
