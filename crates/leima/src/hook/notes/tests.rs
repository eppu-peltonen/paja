use std::path::Path;

use serde_json::json;

use super::super::{Bounds, HookInput, Open};
use super::{notes_of, record, refusal, Note, Session};

fn call(tool: &str, input: serde_json::Value, cwd: &Path) -> HookInput {
    HookInput {
        tool_name: tool.into(),
        tool_input: input,
        cwd: cwd.to_path_buf(),
    }
}

fn open_bounds(root: &Path) -> Bounds {
    let open = Open {
        branch: Some("work".into()),
        default_branch: "main".into(),
    };
    Bounds::open(root, vec!["cargo".into()], vec![], open).unwrap()
}

fn session(id: Option<&str>, agent: Option<&str>) -> Session {
    Session {
        session_id: id.map(str::to_string),
        agent_id: agent.map(str::to_string),
    }
}

#[test]
fn writes_and_commits_are_noted_and_reads_are_not() {
    let root = Path::new("/w/repo");
    let b = open_bounds(root);
    let write = call("Edit", json!({"file_path": "src/lib.rs"}), root);
    assert_eq!(
        notes_of(&write, &b),
        [Note::Write {
            path: "src/lib.rs".into()
        }]
    );
    let absolute = call("Write", json!({"file_path": "/w/repo/a/b.txt"}), root);
    assert_eq!(
        notes_of(&absolute, &b),
        [Note::Write {
            path: "a/b.txt".into()
        }]
    );
    let commit = call(
        "Bash",
        json!({"command": "git add -A && RUST_LOG=x git commit -q -m 'git commit' | tail -1"}),
        root,
    );
    assert_eq!(notes_of(&commit, &b), [Note::Commit]);
    for quiet in [
        call("Read", json!({"file_path": "src/lib.rs"}), root),
        call("Grep", json!({"pattern": "x"}), root),
        call("Bash", json!({"command": "git log -m 'git commit'"}), root),
        call("Bash", json!({"command": "git push origin work"}), root),
    ] {
        assert_eq!(notes_of(&quiet, &b), [], "{quiet:?}");
    }
}

#[test]
fn open_mode_needs_a_plain_session_id_and_sealed_mode_needs_none() {
    let root = Path::new("/w/repo");
    let b = open_bounds(root);
    let read = call("Read", json!({"file_path": "src/lib.rs"}), root);
    let why = refusal(&session(None, None), &read, &b).unwrap();
    assert!(why.contains("no session id"), "{why}");
    assert_eq!(refusal(&session(Some("4f1c-9a_2"), None), &read, &b), None);
    for bad in ["../x", "a/b", "", ".", "a b"] {
        let refused = refusal(&session(Some(bad), None), &read, &b);
        assert!(refused.is_some(), "{bad:?}");
    }
    let sealed = Bounds::new(Some("/w/repo".into()), Some("/w/home".into())).unwrap();
    assert_eq!(refusal(&session(None, None), &read, &sealed), None);
    assert!(refusal(&session(Some("../x"), None), &read, &sealed).is_some());
}

#[test]
fn in_open_mode_a_subagent_reads_but_writes_and_commits_nothing() {
    let root = Path::new("/w/repo");
    let b = open_bounds(root);
    let subagent = session(Some("s1"), Some("agent-7"));
    let write = call("Write", json!({"file_path": "src/lib.rs"}), root);
    let commit = call("Bash", json!({"command": "git commit -m x"}), root);
    for refused in [&write, &commit] {
        let why = refusal(&subagent, refused, &b).unwrap();
        assert!(why.contains("subagent"), "{why}");
    }
    let read = call("Read", json!({"file_path": "src/lib.rs"}), root);
    assert_eq!(refusal(&subagent, &read, &b), None);
    // The main session writes; in sealed mode a subagent does too, as before.
    assert_eq!(refusal(&session(Some("s1"), None), &write, &b), None);
    let sealed = Bounds::new(Some("/w/repo".into()), Some("/w/home".into())).unwrap();
    assert_eq!(refusal(&subagent, &write, &sealed), None);
}

fn git(dir: &Path, args: &[&str]) {
    let ok = crate::git::command()
        .arg("-C")
        .arg(dir)
        .args(args)
        .status()
        .unwrap()
        .success();
    assert!(ok, "git {args:?}");
}

#[test]
fn notes_go_to_the_shared_git_directory_under_the_session_id() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    git(&repo, &["init", "-q"]);
    let b = open_bounds(&repo);
    let write = call("Write", json!({"file_path": "notes.txt"}), &repo);
    let commit = call("Bash", json!({"command": "git commit -m x"}), &repo);
    let read = call("Read", json!({"file_path": "notes.txt"}), &repo);
    record(&session(Some("s1"), None), &write, &b).unwrap();
    record(&session(Some("s1"), Some("agent-7")), &commit, &b).unwrap();
    record(&session(Some("s1"), None), &read, &b).unwrap();
    // Without a session id (sealed mode), nothing is noted anywhere.
    record(&session(None, None), &write, &b).unwrap();
    let dir = repo.join(".git").join("leima").join("sessions");
    let text = std::fs::read_to_string(dir.join("s1")).unwrap();
    let lines: Vec<serde_json::Value> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        lines,
        [
            json!({"note": "write", "path": "notes.txt"}),
            json!({"note": "commit", "agent": "agent-7"})
        ]
    );
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
}
