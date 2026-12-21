use std::path::Path;

use leima::doctor::judge;

use super::super::{Check, Name, Status};
use super::{files, GUARDED, PROTECTED, STANDARD};

/// A repository on `main` with `files` committed.
fn repo(files: &[(&str, &str)]) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let git = |args: &[&str]| {
        let ok = crate::platform::command("git")
            .arg("-C")
            .arg(tmp.path())
            .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
            .args(args)
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    git(&["init", "-q", "-b", "main"]);
    for (path, text) in files {
        let path = tmp.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    git(&["add", "-A"]);
    git(&["commit", "-q", "-m", "start"]);
    tmp
}

fn named(checks: &[Check], name: Name) -> &Check {
    checks
        .iter()
        .find(|c| c.part == name.0 && c.name == name.1)
        .unwrap_or_else(|| panic!("no {} check in {checks:?}", name.1))
}

/// What `leima doctor` finds for the standard and the guarded files of `repo`'s `main`.
fn doctors(repo: &Path) -> (judge::Finding, Option<judge::Finding>) {
    let read = leima::kaava::read(repo, "main", "main");
    let standard = judge::standard("main", &read);
    let guarded = read.ok().map(|kaava| {
        let paths = leima::doctor::guarded_paths(repo, "main").unwrap();
        judge::guarded(&kaava, &paths)
    });
    (standard, guarded)
}

#[test]
fn a_standard_that_doesnt_parse_is_reported_as_leima_doctor_reports_it() {
    let tmp = repo(&[(".paja/checks", "make\n"), (".paja/structure", "bogus 5\n")]);
    let checks = files(tmp.path(), "main", "main");
    let (standard, _) = doctors(tmp.path());
    assert_eq!(standard.status, judge::Status::Failed);
    let check = named(&checks, STANDARD);
    assert_eq!(check.status, Status::Failed);
    assert_eq!(check.detail, standard.detail);
    assert_eq!(check.fix, standard.fix);
    // Each of Vasara's files fails with it.
    assert_eq!(named(&checks, PROTECTED).detail, standard.detail);
}

#[test]
fn settings_out_of_the_high_risk_list_fail_as_leima_doctor_fails_them() {
    let files_with = |high_risk: &'static str| {
        repo(&[
            (".paja/checks", "make\n"),
            (".paja/high-risk", high_risk),
            (".claude/settings.json", "{}\n"),
            (".github/workflows/ci.yml", "on: pull_request\n"),
        ])
    };
    let bare = files_with(".github/\n");
    let checks = files(bare.path(), "main", "main");
    let (_, guarded) = doctors(bare.path());
    let guarded = guarded.unwrap();
    let check = named(&checks, GUARDED);
    assert_eq!(check.status, Status::Failed);
    assert_eq!(check.detail, guarded.detail);
    assert!(check.detail.contains(".claude/settings.json"), "{check:?}");

    let held = files_with(".github/\n.claude/\n");
    let checks = files(held.path(), "main", "main");
    assert_eq!(named(&checks, GUARDED).status, Status::Ok);
    assert_eq!(named(&checks, STANDARD).status, Status::Ok);
}
