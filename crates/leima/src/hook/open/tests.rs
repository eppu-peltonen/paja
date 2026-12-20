use std::path::Path;

use serde_json::json;

use super::super::{check, Bounds, HookInput};
use super::Open;

const ROOT: &str = "/w/repo";

fn bounds_on(branch: Option<&str>) -> Bounds {
    let open = Open {
        branch: branch.map(str::to_string),
        default_branch: "main".into(),
    };
    Bounds::open(Path::new(ROOT), vec!["cargo".into()], vec![], open).unwrap()
}

fn bash_on(branch: Option<&str>, command: &str) -> Option<String> {
    let input = HookInput {
        tool_name: "Bash".into(),
        tool_input: json!({ "command": command }),
        cwd: ROOT.into(),
    };
    check(&input, &bounds_on(branch)).unwrap()
}

fn bash(command: &str) -> Option<String> {
    bash_on(Some("work"), command)
}

#[test]
fn open_mode_allows_pushing_the_branch_and_its_pull_request() {
    for ok in [
        "git push origin work",
        "git push -u origin work",
        "git push --set-upstream origin work -q",
        "git push origin HEAD",
        "git push origin HEAD:work",
        "git push origin work:work",
        "git push origin refs/heads/work:refs/heads/work",
        "git add -A && git commit -m 'x' && git push origin work",
        "cd /w/repo && git push origin work",
        "gh pr create --title 'Fix the parser' --body 'It read `a` as `b`; now it reads `a`.'",
        "gh pr create -t T -b B --base main --draft --label bug",
        "gh pr create --title=T --body=B",
        "gh pr view",
        "gh pr view 12 --json state,url",
        "gh pr view work --comments",
        "gh pr checks",
        "gh pr checks 12 --watch",
        "gh issue view 939",
        "gh issue view '#939' --comments",
        "gh issue list --state open --label factory -L 20",
        "gh issue list --json number,title 2>&1 | head -5",
        "leima check",
        "leima check --quick",
        "leima land",
        "leima status",
        "leima review",
        "git status",
        "cargo test",
    ] {
        assert_eq!(bash(ok), None, "{ok}");
    }
}

#[test]
fn open_mode_refuses_other_pushes() {
    for (bad, why) in [
        ("git push origin main", "default branch"),
        ("git push origin work:main", "default branch"),
        ("git push origin HEAD:main", "default branch"),
        ("git push origin HEAD:refs/heads/main", "default branch"),
        ("git push origin work:other", "only the branch checked out"),
        ("git push origin other", "only the branch checked out"),
        ("git push origin other:work", "only the branch checked out"),
        ("git push origin HEAD~1:work", "only the branch checked out"),
        ("git push --force origin work", "forced push"),
        ("git push -f origin work", "forced push"),
        ("git push --force-with-lease origin work", "forced push"),
        (
            "git push --force-with-lease=work origin work",
            "forced push",
        ),
        ("git push origin +work", "forced push"),
        ("git push origin :work", "deleting"),
        ("git push origin --delete work", "deleting"),
        ("git push -d origin work", "deleting"),
        ("git push --all origin", "not allowed"),
        ("git push --mirror origin", "not allowed"),
        ("git push --tags origin work", "not allowed"),
        ("git push --no-verify origin work", "not allowed"),
        ("git push", "name the remote"),
        ("git push origin", "name the remote"),
        ("git push origin work work", "name the remote"),
        ("git push upstream work", "only to origin"),
        ("git push origin work:", "name the branch"),
        ("git -c x=y push origin work", "not allowed"),
    ] {
        let reason = bash(bad).unwrap_or_else(|| panic!("{bad} was allowed"));
        assert!(reason.contains(why), "{bad}: {reason}");
    }
    // On the default branch, or with HEAD detached, nothing may be pushed.
    let why = bash_on(Some("main"), "git push origin main").unwrap();
    assert!(why.contains("is the default branch"), "{why}");
    let why = bash_on(None, "git push origin HEAD").unwrap();
    assert!(why.contains("detached"), "{why}");
}

#[test]
fn open_mode_refuses_the_rest_of_github() {
    for bad in [
        "gh pr merge 12",
        "gh pr merge --squash --auto",
        "sh -c 'gh pr merge 12'",
        "bash -c 'gh pr merge 12'",
        "gh api repos/a/b/pulls",
        "gh api -X PUT repos/a/b/pulls/1/merge",
        "gh auth token",
        "gh repo delete",
        "gh pr close 12",
        "gh pr review 12 --approve",
        "gh issue create --title x",
        "gh",
        "gh pr",
        "gh pr create --repo other/repo --title T --body B",
        "gh pr create -R other/repo",
        "gh pr create --head other --title T",
        "gh pr create --body-file /etc/passwd",
        "gh pr create -F body.md",
        "gh pr create --web",
        "gh pr create --title",
        "gh pr view https://github.com/other/repo/pull/1",
        "gh pr view 1 2",
        "gh issue list 5",
        "gh issue view 1 --web",
        "gh pr checks -dt",
    ] {
        assert!(bash(bad).is_some(), "{bad} was allowed");
    }
    let why = bash("gh pr merge 12").unwrap();
    assert!(why.contains("gh pr create"), "{why}");
    // Merging has one way, the gate.
    for merge in [
        "gh pr merge 1 --squash",
        "gh api -X PUT repos/a/b/pulls/1/merge",
    ] {
        let why = bash(merge).unwrap();
        assert!(why.contains("leima land"), "{merge}: {why}");
    }
    // gh evaluates jq and templates with access to the environment, which holds credentials.
    for bad in [
        "gh pr view 12 --json title --jq '$ENV'",
        "gh issue list --json title -q 'env'",
        "gh pr checks 12 --json state --jq=.x",
        "gh pr view 12 --json title -q.state",
        "gh issue view 1 --template '{{.title}}'",
    ] {
        let why = bash(bad).unwrap_or_else(|| panic!("{bad} was allowed"));
        assert!(why.contains("environment"), "{bad}: {why}");
    }
    // Behind `sh -c` the shape rules refuse it first (a `\` in double quotes), before gh's rule.
    let hidden = "sh -c \"gh pr view 12 --json title --jq '\\$ENV'\"";
    assert!(bash(hidden).is_some(), "{hidden} was allowed");
}

#[test]
fn open_mode_refuses_approving_and_starting_another_agent() {
    for (bad, why) in [
        ("leima approve", "person"),
        ("leima hook", "not allowed"),
        ("leima kaava", "not allowed"),
        ("leima", "not allowed"),
        ("leima check --repo /elsewhere", "inside their own worktree"),
        ("claude -p hello", "another agent"),
        ("codex exec x", "another agent"),
        ("paja run", "another agent"),
    ] {
        let reason = bash(bad).unwrap_or_else(|| panic!("{bad} was allowed"));
        assert!(reason.contains(why), "{bad}: {reason}");
    }
    // Whatever the commands file lists.
    let open = Open {
        branch: Some("work".into()),
        default_branch: "main".into(),
    };
    let listed = vec!["claude".to_string(), "paja".to_string()];
    let b = Bounds::open(Path::new(ROOT), listed, vec![], open).unwrap();
    let input = HookInput {
        tool_name: "Bash".into(),
        tool_input: json!({ "command": "claude -p x" }),
        cwd: ROOT.into(),
    };
    assert!(check(&input, &b).unwrap().is_some());
}

#[test]
fn open_mode_keeps_writes_inside_the_worktree_and_off_the_git_directory() {
    let b = bounds_on(Some("work"));
    let write = |path: &str| {
        let input = HookInput {
            tool_name: "Write".into(),
            tool_input: json!({ "file_path": path, "content": "" }),
            cwd: ROOT.into(),
        };
        check(&input, &b).unwrap()
    };
    assert_eq!(write("src/lib.rs"), None);
    for bad in [
        ".git/config",
        ".git/hooks/pre-commit",
        ".claude/settings.json",
        "/w/other/x",
        "/home/u/.ssh/id_rsa",
    ] {
        assert!(write(bad).is_some(), "{bad} was allowed");
    }
    // And the shell can't push from elsewhere.
    let input = HookInput {
        tool_name: "Bash".into(),
        tool_input: json!({ "command": "gh pr view" }),
        cwd: "/w/other".into(),
    };
    assert!(check(&input, &b).unwrap().is_some());
}

#[test]
fn sealed_mode_still_refuses_what_open_mode_allows() {
    let b = Bounds {
        programs: vec!["cargo".into()],
        ..Bounds::new(Some(ROOT.into()), Some("/w/home".into())).unwrap()
    };
    for bad in ["git push origin work", "gh pr view", "leima check"] {
        let input = HookInput {
            tool_name: "Bash".into(),
            tool_input: json!({ "command": bad }),
            cwd: ROOT.into(),
        };
        assert!(check(&input, &b).unwrap().is_some(), "{bad}");
    }
}
