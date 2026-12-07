//! Where a problem came from: the blame on a real repository, and the mapping from commit to
//! run on events built by hand.

use std::path::Path;

use serde_json::{json, Value};

use super::{introduced, line_of, Landing, Landings};
use crate::events::Event;
use crate::mestari::huolto::record::Listed;

/// Run git in `dir` as a test's author; what it printed, trimmed.
fn git(dir: &Path, args: &[&str]) -> String {
    let output = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["-c", "init.defaultBranch=main"])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}");
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// Commit `text` as `f.txt` in `dir`; the commit.
fn commit(dir: &Path, text: &str) -> String {
    std::fs::write(dir.join("f.txt"), text).unwrap();
    git(dir, &["add", "f.txt"]);
    git(dir, &["commit", "-qm", "c"]);
    git(dir, &["rev-parse", "HEAD"])
}

fn listed(locus: &str) -> Listed {
    Listed {
        class: "long-function".into(),
        locus: locus.into(),
        summary: "too long".into(),
        rule: "6".into(),
    }
}

fn event(seq: u64, kind: &str, data: Value) -> Event {
    Event {
        v: 1,
        seq,
        ts_ms: seq,
        kind: kind.into(),
        data,
    }
}

#[test]
fn a_locus_names_a_line_only_after_its_file() {
    assert_eq!(line_of("src/run.rs:412"), Some(("src/run.rs", 412)));
    assert_eq!(line_of(" src/run.rs:412-420 "), Some(("src/run.rs", 412)));
    for none in [
        "run_loop",
        "src/run.rs",
        "src/run.rs:",
        ":12",
        "src/run.rs:0",
        "a.rs:x",
    ] {
        assert_eq!(line_of(none), None, "{none}");
    }
}

#[test]
fn each_line_is_blamed_on_the_main_line_commit_that_brought_it_in() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path();
    git(repo, &["init", "-q"]);
    let first = commit(repo, "a\n");
    let second = commit(repo, "a\nb\n");
    // A branch merged with a merge commit: its line is the merge's, as the run that landed it
    // records it.
    git(repo, &["checkout", "-qb", "topic"]);
    commit(repo, "a\nb\nc\n");
    git(repo, &["checkout", "-q", "main"]);
    git(repo, &["merge", "-q", "--no-ff", "-m", "m", "topic"]);
    let merge = git(repo, &["rev-parse", "HEAD"]);
    let loci = [
        "f.txt:1",
        "f.txt:2",
        "f.txt:3",
        "f.txt:9",
        "run_loop",
        "gone.txt:1",
    ];
    let found = introduced(repo, &merge, &loci.map(listed));
    assert_eq!(found.get("f.txt:1"), Some(&first));
    assert_eq!(found.get("f.txt:2"), Some(&second));
    assert_eq!(found.get("f.txt:3"), Some(&merge));
    assert_eq!(
        found.len(),
        3,
        "no line, no such line or file: none, {found:?}"
    );
    // At an earlier base, the line is as it was there.
    assert_eq!(
        introduced(repo, &second, &[listed("f.txt:2")]).get("f.txt:2"),
        Some(&second)
    );
    // A checkout git can't read gives none, rather than failing.
    assert!(introduced(&repo.join("missing"), &merge, &[listed("f.txt:1")]).is_empty());
}

#[test]
fn a_commit_maps_to_the_run_that_landed_it_by_its_merge_or_its_pushed_head() {
    let events = [
        event(
            1,
            "run.pushed",
            json!({"repo": "acme/app", "number": 7, "commit": "h7"}),
        ),
        event(
            2,
            "run.pushed",
            json!({"repo": "acme/app", "number": 8, "commit": "h8"}),
        ),
        event(
            3,
            "run.landed",
            json!({"repo": "acme/app", "number": 7, "pr": "u/7",
                                      "rounds": 2, "merge_commit": "m7"}),
        ),
        event(
            4,
            "run.landed",
            json!({"repo": "acme/other", "number": 9, "merge_commit": "m9"}),
        ),
        event(
            5,
            "run.landed",
            json!({"repo": "acme/app", "number": 10, "merge_commit": null}),
        ),
    ];
    let mut landings = Landings::default();
    for e in &events {
        landings.apply("acme/app", e);
    }
    let seven = Landing {
        number: 7,
        pr: Some("u/7".into()),
        rounds: 2,
    };
    assert_eq!(landings.introduced("m7".into()).run, Some(seven.clone()));
    assert_eq!(landings.introduced("h7".into()).run, Some(seven));
    let introduced = landings.introduced("m9".into());
    assert_eq!(introduced.commit, "m9");
    assert_eq!(introduced.run, None, "another repository's landing");
    for not_landed in ["h8", "c0"] {
        assert_eq!(landings.introduced(not_landed.into()).run, None);
    }
}
