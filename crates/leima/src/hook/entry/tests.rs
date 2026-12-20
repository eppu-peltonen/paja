use serde_json::json;

use super::super::{Bounds, Open};
use super::{decide, Call};

#[test]
fn a_refused_call_is_not_noted_and_one_without_a_session_is_refused() {
    let tmp = tempfile::tempdir().unwrap();
    let repo = tmp.path().join("repo");
    std::fs::create_dir(&repo).unwrap();
    let ok = crate::git::command()
        .arg("-C")
        .arg(&repo)
        .args(["init", "-q"])
        .status()
        .unwrap()
        .success();
    assert!(ok, "git init");
    let open = Open {
        branch: Some("work".into()),
        default_branch: "main".into(),
    };
    let b = Bounds::open(&repo, vec!["cargo".into()], vec![], open).unwrap();
    let call = |input: serde_json::Value| -> Call { serde_json::from_value(input).unwrap() };
    let sessions = repo.join(".git").join("leima").join("sessions");
    // Refused: a write outside the worktree, and a commit chained to a push of main.
    for refused in [
        json!({"session_id": "s1", "tool_name": "Write", "tool_input": {"file_path": "/etc/x"}, "cwd": repo}),
        json!({"session_id": "s1", "tool_name": "Bash", "tool_input": {"command": "git commit -m x && git push origin main"}, "cwd": repo}),
    ] {
        assert!(decide(&call(refused), &b).unwrap().is_some());
    }
    assert!(!sessions.exists());
    // No session id: refused, and nothing noted.
    let anonymous =
        json!({"tool_name": "Write", "tool_input": {"file_path": "a.txt"}, "cwd": repo});
    let why = decide(&call(anonymous), &b).unwrap().unwrap();
    assert!(why.contains("no session id"), "{why}");
    assert!(!sessions.exists());
    // Allowed: noted.
    let write = json!({"session_id": "s1", "tool_name": "Write", "tool_input": {"file_path": "a.txt"}, "cwd": repo});
    assert_eq!(decide(&call(write), &b).unwrap(), None);
    assert!(sessions.join("s1").is_file());
}
