#[test]
fn a_closing_comment_and_a_duplicate_note_are_made_public() {
    let item = super::Triaged {
        number: 12,
        title: "Tidy @octocat's helper".into(),
        verdict: super::Verdict::Duplicate,
        duplicate_of: Some(11),
        evidence: Some("/srv/paja-home/envs/x".into()),
        reason: format!("Same as /work/app/a.rs, cc @octocat {}", "y".repeat(30_000)),
        closed: false,
        error: None,
        note_failed: false,
    };
    let (repo, home) = (
        std::path::Path::new("/work/app"),
        std::path::Path::new("/srv/paja-home"),
    );
    for text in [
        super::closing_comment(&item, repo, home),
        super::duplicate_note(&item, repo, home),
    ] {
        assert!(
            !text.contains("/work/app") && !text.contains("/srv/paja-home"),
            "{text}"
        );
        assert!(!text.contains("@octocat"), "{text}");
        assert!(text.contains("(cut short)"), "not cut");
        // The way back survives the cut.
        assert!(text.contains("reopen"), "{text}");
    }
}

use super::{check_evidence, git, github_host_at, names_file, schema, triage_prompt, Open, HOW};

fn open(numbers: &[u64]) -> Vec<Open> {
    numbers
        .iter()
        .map(|n| Open {
            number: *n,
            title: format!("issue {n}"),
            body: String::new(),
            labels: Vec::new(),
            created_at: String::new(),
            repo: String::new(),
        })
        .collect()
}

#[test]
fn evidence_files_must_be_named_by_the_issue() {
    let issue = Open {
        number: 1,
        title: "Tidy `crates/paja/src/hook.rs`".into(),
        body: "The check in triage.rs, and docs\\design\\workflow.md.".into(),
        labels: Vec::new(),
        created_at: String::new(),
        repo: String::new(),
    };
    for named in [
        "crates/paja/src/hook.rs",
        "./crates/paja/src/hook.rs",
        "crates/paja/src/mestari/triage.rs",
        "docs/design/workflow.md",
        "docs\\design\\workflow.md",
    ] {
        assert!(names_file(&issue, named), "{named}");
    }
    for unnamed in [
        "README.md",
        "crates/paja/src/mod.rs",
        "docs",
        "a.rs",
        "./",
        ".\\",
        "././",
        "",
        "crates/paja/",
        "crates//paja/src/hook.rs",
    ] {
        assert!(!names_file(&issue, unnamed), "{unnamed}");
    }
    // A path the issue gives names that path, not every file with its last part's name.
    let issue = Open {
        number: 2,
        title: "Split mestari/mod.rs".into(),
        body: "See https://example.com/acme/app/blob/main/LICENSE and lib.rs.".into(),
        labels: Vec::new(),
        created_at: String::new(),
        repo: String::new(),
    };
    for named in [
        "crates/paja/src/mestari/mod.rs",
        "mestari/mod.rs",
        "crates/paja/src/lib.rs",
    ] {
        assert!(names_file(&issue, named), "{named}");
    }
    for unnamed in ["crates/paja/src/init/mod.rs", "mod.rs", "LICENSE"] {
        assert!(!names_file(&issue, unnamed), "{unnamed}");
    }
}

#[test]
fn only_a_github_host_without_a_scheme_starts_a_link() {
    for (host, is_link) in [
        ("github.com", true),
        ("gist.github.com", true),
        ("GitHub.com", true),
        ("x-github.com", false),
        ("evilgithub.com", false),
        ("github.com.evil.com", false),
        ("github.com.", true),
        ("evil_github.com", false),
        ("githubusercontent.com", true),
        ("raw.githubusercontent.com", true),
    ] {
        let run = format!("Ref:{host}/a/b");
        assert_eq!(github_host_at(&run).is_some(), is_link, "{run}");
    }
}

#[test]
fn a_path_with_a_line_a_drive_or_an_at_sign_names_its_file() {
    for body in [
        "panics at crates/paja/src/hook.rs:42",
        "--> crates/paja/src/hook.rs:12:5",
        "In C:\\Projects\\paja\\crates\\paja\\src\\hook.rs it fails.",
        "Read @crates/paja/src/hook.rs first.",
        "See hook.rs: the check.",
        "Read @./crates/paja/src/hook.rs first.",
        "Up 50% in crates/paja/src/hook.rs%",
        "Was %crates/paja/src/hook.rs",
        "crates/paja/src/hook.rs:github.com/x",
        "crates/paja/src/hook.rs:https://example.com",
    ] {
        let issue = Open {
            number: 1,
            title: "Fix the hook".into(),
            body: body.into(),
            labels: Vec::new(),
            created_at: String::new(),
            repo: "acme/app".into(),
        };
        assert!(names_file(&issue, "crates/paja/src/hook.rs"), "{body}");
        assert!(!names_file(&issue, "crates/paja/src/mcp.rs"), "{body}");
    }
    // An encoded name is another file.
    let issue = Open {
        number: 2,
        title: "Fix the hook".into(),
        body: "See crates/paja/src/hook.rs%20old".into(),
        labels: Vec::new(),
        created_at: String::new(),
        repo: "acme/app".into(),
    };
    assert!(!names_file(&issue, "crates/paja/src/hook.rs"));
}

#[test]
fn a_link_to_a_file_of_this_repository_names_it_and_other_links_name_nothing() {
    let issue = Open {
        number: 3,
        title: "Broken check".into(),
        body: "See https://github.com/Acme/App/blob/main/crates/paja/src/hook.rs#L10 and \
               https://github.com/other/proj/blob/main/src/lib.rs."
            .into(),
        labels: Vec::new(),
        created_at: String::new(),
        repo: "acme/app".into(),
    };
    assert!(names_file(&issue, "crates/paja/src/hook.rs"));
    assert!(!names_file(&issue, "src/lib.rs"));
    assert!(!names_file(&issue, "lib.rs"));
    // A link names exactly its file: not a longer or shorter path.
    assert!(!names_file(&issue, "src/hook.rs"));
    assert!(!names_file(&issue, "x/crates/paja/src/hook.rs"));
    let linked = |body: &str| Open {
        number: 3,
        title: "Broken check".into(),
        body: body.into(),
        labels: Vec::new(),
        created_at: String::new(),
        repo: "acme/app".into(),
    };
    // The other kinds of file link.
    for body in [
        "https://github.com/acme/app/tree/main/crates/paja/src/hook.rs",
        "https://github.com/acme/app/blame/v1.2/crates/paja/src/hook.rs?plain=1",
        "https://github.com/acme/app/raw/main/crates/paja/src/hook.rs",
        "https://raw.githubusercontent.com/Acme/App/main/crates/paja/src/hook.rs",
        "https://www.github.com/acme/app/blob/main/crates/paja/src/hook.rs",
        "https://raw.githubusercontent.com/acme/app/refs/heads/main/crates/paja/src/hook.rs",
        "https://github.com/acme/app/blob/refs/tags/v1/crates/paja/src/hook.rs",
        "https://github.com/acme/app/blob/main/crates/paja/src/hook.rs:12",
        "https://github.com/acme/app/blob/main/crates/paja/src/hook.rs:12:5",
        "Fix https://github.com/acme/app/blob/main/crates/paja/src/hook.rs: it fails.",
    ] {
        assert!(
            names_file(&linked(body), "crates/paja/src/hook.rs"),
            "{body}"
        );
    }
    // Another host, another kind of page, or a repository that only starts the same.
    for body in [
        "https://example.com/acme/app/blob/main/crates/paja/src/hook.rs",
        "https://github.com/acme/app/commits/main/crates/paja/src/hook.rs",
        "https://github.com/acme/app-old/blob/main/crates/paja/src/hook.rs",
        "https://github.com/acme/app/blob/crates/paja/src/hook.rs",
        "https://github.com/acme/app",
    ] {
        assert!(
            !names_file(&linked(body), "crates/paja/src/hook.rs"),
            "{body}"
        );
    }
    // A branch with a `/` is read as its first part: the rest of its name starts the path.
    let branch = linked("https://github.com/acme/app/blob/feature/x/crates/paja/src/hook.rs");
    assert!(!names_file(&branch, "crates/paja/src/hook.rs"));
    assert!(!names_file(&branch, "paja/src/hook.rs"));
    assert!(names_file(&branch, "x/crates/paja/src/hook.rs"));
    // An empty ref, an encoded name, and another repository behind a user, a port or no
    // scheme name nothing; this repository's link without a scheme or with a port does.
    for body in [
        "https://github.com/acme/app/blob//crates/paja/src/hook.rs",
        "https://github.com/acme/app//blob/main/crates/paja/src/hook.rs",
        "https://github.com/acme/app/blob/main/crates/paja/src/hook.rs:12/x",
        "https://github.com/acme/app/blob/main/crates/paja/src/hook.rs%20old",
        "https://u@github.com/other/repo/blob/main/crates/paja/src/hook.rs",
        "https://github.com:443/other/repo/blob/main/crates/paja/src/hook.rs",
        "see github.com/other/repo/blob/main/crates/paja/src/hook.rs",
        "user@github.com/other/repo/blob/main/crates/paja/src/hook.rs",
        "github.com:443/other/repo/blob/main/crates/paja/src/hook.rs",
        "Ref:github.com/other/repo/blob/main/crates/paja/src/hook.rs",
        "https:github.com/other/repo/blob/main/crates/paja/src/hook.rs",
        "evil.com:github.com/other/repo/blob/main/crates/paja/src/hook.rs",
        "Ref:github.com:443/other/repo/blob/main/crates/paja/src/hook.rs",
        "https://github.com/search?q=crates/paja/src/hook.rs",
        "https://github.com/other/repo/blob/main/README.md#crates/paja/src/hook.rs",
        "https://example.com/r?to=crates/paja/src/hook.rs",
        "https://github.com/other/repo/blob/main/x~crates/paja/src/hook.rs",
        "https://github.com/other/repo/blob/main/x+crates/paja/src/hook.rs",
        "https://github.com/other/repo/blob/main/x,crates/paja/src/hook.rs",
        "https:/github.com/other/repo/blob/main/crates/paja/src/hook.rs",
        "Ref:/github.com/other/repo/blob/main/crates/paja/src/hook.rs",
        "/github.com/other/repo/blob/main/crates/paja/src/hook.rs",
        "http:\\github.com\\other\\repo\\blob\\main\\crates\\paja\\src\\hook.rs",
        "x/y@github.com/other/repo/blob/main/crates/paja/src/hook.rs",
        "raw.githubusercontent.com/other/repo/main/crates/paja/src/hook.rs",
        "www.github.com/other/repo/blob/main/crates/paja/src/hook.rs",
        "gist.github.com/other/crates/paja/src/hook.rs",
        "api.github.com/repos/other/repo/contents/crates/paja/src/hook.rs",
        "github.com@evil.com/other/repo/blob/main/crates/paja/src/hook.rs",
        "evil.com//github.com/acme/app/blob/main/crates/paja/src/hook.rs",
        "github.com/other/repo/blob/main/crates/paja/src/hook.rs?next=https://example.com",
        "github.com/other/repo/blob/main/crates/paja/src/hook.rs:https://x",
        "raw.githubusercontent.com/other/repo/main/crates/paja/src/hook.rs#https://x",
        "Ref:github.com/other/repo/blob/main/crates/paja/src/hook.rs,see:https://x",
        "[see](https://github.com/other/repo/blob/main/crates/paja/src/hook.rs)",
        "HTTPS://GITHUB.COM/other/repo/blob/main/crates/paja/src/hook.rs",
        "raw.githubusercontent.com/acme/app/../crates/paja/src/hook.rs",
        "https://raw.githubusercontent.com/acme/app/%2E%2e/crates/paja/src/hook.rs",
        "https://github.com/acme/app/blob/../crates/paja/src/hook.rs",
        "https://github.com/acme/app/blob/./crates/paja/src/hook.rs",
        "github.com./other/repo/blob/main/crates/paja/src/hook.rs",
        "hook.rs://evil.com/x",
    ] {
        assert!(
            !names_file(&linked(body), "crates/paja/src/hook.rs"),
            "{body}"
        );
    }
    for body in [
        "see github.com/acme/app/blob/main/crates/paja/src/hook.rs",
        "https://github.com:443/acme/app/blob/main/crates/paja/src/hook.rs",
        "github.com:443/acme/app/blob/main/crates/paja/src/hook.rs",
        "raw.githubusercontent.com/acme/app/main/crates/paja/src/hook.rs",
        "https://u@github.com/acme/app/blob/main/crates/paja/src/hook.rs",
        "Ref:github.com/acme/app/blob/main/crates/paja/src/hook.rs",
        "See https://github.com/acme/app/blob/main/crates/paja/src/hook.rs, and more.",
        "(https://github.com/acme/app/blob/main/crates/paja/src/hook.rs#L3)",
        "[the hook](https://github.com/acme/app/blob/main/crates/paja/src/hook.rs)",
        "HTTPS://GITHUB.COM/acme/app/blob/main/crates/paja/src/hook.rs!",
        "See https://github.com/acme/app/blob/main/crates/paja/src/hook.rs;",
    ] {
        assert!(
            names_file(&linked(body), "crates/paja/src/hook.rs"),
            "{body}"
        );
    }
    // Without a repository, no link names anything.
    let unknown = Open {
        repo: String::new(),
        ..issue
    };
    assert!(!names_file(&unknown, "crates/paja/src/hook.rs"));
}

#[test]
fn a_shallow_clones_boundary_commit_is_not_taken_as_a_root() {
    let (tmp, _) = evidence_repo();
    // `file://` so `--depth` applies; `file:///C:/...` on Windows.
    let path = tmp.path().display().to_string().replace('\\', "/");
    let url = if path.starts_with('/') {
        format!("file://{path}")
    } else {
        format!("file:///{path}")
    };
    let shallow = tempfile::tempdir().unwrap();
    // No system or global config, as the other test repositories use none of theirs.
    let empty = shallow.path().join("empty.gitconfig");
    std::fs::write(&empty, "").unwrap();
    let out = std::process::Command::new("git")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", &empty)
        .current_dir(shallow.path())
        .args(["clone", "-q", "--depth", "1", &url])
        .arg(shallow.path().join("c"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let dir = shallow.path().join("c");
    let head = git(&dir, &["rev-parse", "HEAD"]).unwrap();
    // HEAD's own change is b.txt, but with no parent here it would seem to add a.txt too.
    let old = "2020-01-01T00:00:00Z";
    let shown = check_evidence(&dir, "HEAD", &issue_naming("Fix a.txt", old), &head, "");
    assert_eq!(shown, None);
    let shown = check_evidence(&dir, "HEAD", &issue_naming("Fix b.txt", old), &head, "");
    assert_eq!(
        shown, None,
        "a boundary commit's own change can't be told apart here"
    );
}

#[test]
fn a_grafts_file_is_ignored_so_a_commit_keeps_its_real_parent() {
    let (tmp, head) = evidence_repo();
    let dir = tmp.path();
    // A grafts file that says HEAD has no parent. Were it read, HEAD would be a root and,
    // against nothing, seem to add a.txt too; `git_command` turns grafts off, so HEAD keeps
    // its parent and changes only b.txt.
    std::fs::write(dir.join(".git/info/grafts"), format!("{head}\n")).unwrap();
    let old = "2020-01-01T00:00:00Z";
    let shown = check_evidence(dir, "HEAD", &issue_naming("Fix a.txt", old), &head, "");
    assert_eq!(shown, None);
    let shown = check_evidence(dir, "HEAD", &issue_naming("Fix b.txt", old), &head, "");
    assert!(shown.is_some());
}

#[test]
fn a_replace_object_is_ignored_so_a_commit_keeps_its_real_parent() {
    let (tmp, head) = evidence_repo();
    let dir = tmp.path();
    // A replacement for HEAD with no parent. Were it used, HEAD would be a root and seem
    // to add a.txt too; `git_command` turns replace objects off.
    let out = std::process::Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(["replace", "--graft", &head])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let old = "2020-01-01T00:00:00Z";
    let shown = check_evidence(dir, "HEAD", &issue_naming("Fix a.txt", old), &head, "");
    assert_eq!(shown, None);
    let shown = check_evidence(dir, "HEAD", &issue_naming("Fix b.txt", old), &head, "");
    assert!(shown.is_some());
}

#[test]
fn the_prompt_shows_when_each_issue_was_opened() {
    let mut issues = open(&[1, 2]);
    issues[0].created_at = "2026-11-01T10:00:00Z".into();
    let prompt = triage_prompt("abc123", &issues, &[]);
    assert!(prompt.contains("Opened: 2026-11-01T10:00:00Z"), "{prompt}");
    let report = crate::mestari::problems::report_problems(HOW);
    assert!(prompt.contains(&report), "{prompt}");
    assert!(schema()["properties"]["problems"].is_object());
    assert!(prompt.contains("Opened: unknown"), "{prompt}");
}

/// A repository with a base commit and one that changes `b.txt`, made after 2020.
fn evidence_repo() -> (tempfile::TempDir, String) {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let run = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    run(&["init", "-q"]);
    std::fs::create_dir_all(dir.join("docs/design")).unwrap();
    std::fs::write(dir.join("a.txt"), "a\n").unwrap();
    std::fs::write(dir.join("docs/design/workflow.md"), "w\n").unwrap();
    run(&["add", "-A"]);
    run(&["commit", "-q", "-m", "base"]);
    std::fs::write(dir.join("b.txt"), "b\n").unwrap();
    run(&["add", "-A"]);
    run(&["commit", "-q", "-m", "fix b"]);
    let head = run(&["rev-parse", "HEAD"]);
    (tmp, head)
}

#[test]
fn a_merge_counts_only_for_what_it_brings_to_its_first_parent() {
    let (tmp, _) = evidence_repo();
    let dir = tmp.path();
    let run = |args: &[&str]| {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    // A side branch adds s.txt; the main line meanwhile adds m.txt; then a merge.
    let main = run(&["symbolic-ref", "--short", "HEAD"]);
    run(&["checkout", "-q", "-b", "side", "HEAD~1"]);
    std::fs::write(dir.join("s.txt"), "s\n").unwrap();
    run(&["add", "-A"]);
    run(&["commit", "-q", "-m", "side"]);
    run(&["checkout", "-q", &main]);
    std::fs::write(dir.join("m.txt"), "m\n").unwrap();
    run(&["add", "-A"]);
    run(&["commit", "-q", "-m", "main line"]);
    run(&["merge", "-q", "--no-ff", "-m", "merge side", "side"]);
    let merge = run(&["rev-parse", "HEAD"]);
    let old = "2020-01-01T00:00:00Z";
    let brought = check_evidence(dir, "HEAD", &issue_naming("Fix s.txt", old), &merge, "");
    assert!(brought.is_some_and(|e| e.contains("merge side")));
    // m.txt was already on the merge's first parent, so the merge doesn't change it.
    let already = check_evidence(dir, "HEAD", &issue_naming("Fix m.txt", old), &merge, "");
    assert_eq!(already, None);
    // A root commit is compared against nothing.
    let root = run(&["rev-list", "--max-parents=0", "HEAD"]);
    let first = check_evidence(dir, "HEAD", &issue_naming("Fix a.txt", old), &root, "");
    assert!(first.is_some_and(|e| e.contains("base")));
}

fn issue_naming(title: &str, created_at: &str) -> Open {
    Open {
        number: 1,
        title: title.into(),
        body: String::new(),
        labels: Vec::new(),
        created_at: created_at.into(),
        repo: "acme/app".into(),
    }
}

#[test]
fn a_commit_counts_only_when_it_changes_a_file_the_issue_names() {
    let (tmp, head) = evidence_repo();
    let dir = tmp.path();
    let old = "2020-01-01T00:00:00Z";
    let fixed = check_evidence(dir, "HEAD", &issue_naming("Fix b.txt", old), &head, "");
    assert!(fixed.is_some_and(|e| e.contains("fix b")));
    // The same commit, for an issue about a file it doesn't change.
    let other = check_evidence(dir, "HEAD", &issue_naming("Fix a.txt", old), &head, "");
    assert_eq!(other, None);
    // An issue whose opening time can't be read takes no commit.
    let unread = check_evidence(dir, "HEAD", &issue_naming("Fix b.txt", "soon"), &head, "");
    assert_eq!(unread, None);
    let empty = check_evidence(dir, "HEAD", &issue_naming("Fix b.txt", ""), &head, "");
    assert_eq!(empty, None);
}

#[test]
fn a_backslash_path_is_checked_and_shown_with_slashes() {
    let (tmp, _) = evidence_repo();
    let issue = issue_naming("Say more in docs\\design\\workflow.md", "");
    let shown = check_evidence(tmp.path(), "HEAD", &issue, "", "docs\\design\\workflow.md");
    assert_eq!(shown.as_deref(), Some("file `docs/design/workflow.md`"));
}

mod pass;
