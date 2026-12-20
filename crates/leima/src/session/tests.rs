use std::path::Path;

use super::bounds;
use crate::hook::Open;

fn git(dir: &Path, args: &[&str]) -> String {
    let out = crate::git::command()
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// A repository whose `main` lists `npm` in its commands file, checked out on `work`.
fn repo(tmp: &Path) -> std::path::PathBuf {
    let repo = tmp.join("repo");
    std::fs::create_dir_all(repo.join(".paja")).unwrap();
    std::fs::create_dir_all(repo.join("src")).unwrap();
    std::fs::write(repo.join(".paja").join("commands"), "npm\n").unwrap();
    git(&repo, &["init", "-q", "-b", "main"]);
    git(&repo, &["add", "-A"]);
    git(&repo, &["commit", "-q", "-m", "standard"]);
    git(&repo, &["checkout", "-q", "-b", "work"]);
    repo
}

#[test]
fn the_bounds_come_from_the_worktree_and_the_default_branch() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = repo(tmp.path());
    let b = bounds(&repo.join("src")).unwrap();
    assert_eq!(b.root, repo.canonicalize().unwrap());
    assert_eq!(b.programs, ["npm"]);
    assert_eq!(b.home, None);
    assert_eq!(
        b.open,
        Some(Open {
            branch: Some("work".into()),
            default_branch: "main".into()
        })
    );
    git(&repo, &["checkout", "-q", "--detach"]);
    assert_eq!(bounds(&repo).unwrap().open.unwrap().branch, None);
}

#[test]
fn the_standard_is_kept_by_the_default_branchs_commit() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = repo(tmp.path());
    bounds(&repo).unwrap();
    let main = git(&repo, &["rev-parse", "main"]);
    let kept = repo.join(".git").join("leima").join("standard").join(&main);
    assert!(kept.is_file());
    // Read from the copy while main stays where it is.
    std::fs::write(&kept, r#"{"programs":["kept"],"protected":[]}"#).unwrap();
    assert_eq!(bounds(&repo).unwrap().programs, ["kept"]);
    // A new commit on main is read afresh.
    git(&repo, &["checkout", "-q", "main"]);
    std::fs::write(repo.join(".paja").join("commands"), "pytest\n").unwrap();
    git(&repo, &["commit", "-q", "-am", "pytest"]);
    git(&repo, &["checkout", "-q", "work"]);
    assert_eq!(bounds(&repo).unwrap().programs, ["pytest"]);
}

#[test]
fn outside_a_worktree_or_with_gh_listed_there_are_no_bounds() {
    let tmp = tempfile::tempdir().unwrap();
    let why = format!("{:#}", bounds(tmp.path()).unwrap_err());
    assert!(why.contains("--root"), "{why}");
    let repo = repo(tmp.path());
    git(&repo, &["checkout", "-q", "main"]);
    std::fs::write(repo.join(".paja").join("commands"), "gh\n").unwrap();
    git(&repo, &["commit", "-q", "-am", "gh"]);
    let why = format!("{:#}", bounds(&repo).unwrap_err());
    assert!(why.contains("own rules for `gh`"), "{why}");
}
