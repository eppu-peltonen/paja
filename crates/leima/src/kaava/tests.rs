use std::path::Path;

use super::{boundary_touched, is_high_risk, read, File, Folder};

fn git(repo: &Path, args: &[&str]) {
    let out = crate::platform::command("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
}

/// A repository on `main` with one commit holding `files` (path, text).
fn repo(files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    git(dir.path(), &["init", "-q", "-b", "main"]);
    std::fs::write(dir.path().join("README"), "x\n").unwrap();
    commit(dir.path(), files);
    dir
}

fn commit(repo: &Path, files: &[(&str, &str)]) {
    for (path, text) in files {
        let path = repo.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    git(repo, &["add", "-A"]);
    git(repo, &["commit", "-q", "-m", "files"]);
}

const ALL: [(&str, &str); 7] = [
    ("checks", "# gate\ncargo test\ncargo fmt --check\n"),
    ("quick", "cargo fmt --check\n"),
    ("structure", "file-lines 10 src/**\n"),
    ("protected", "rustfmt.toml\n"),
    ("high-risk", "src/hook.rs\n.cargo/\n"),
    ("boundary", "src/hook.rs\n"),
    ("commands", "cargo\nreview make\nnpm\n"),
];

fn in_folder(folder: &str) -> Vec<(String, &'static str)> {
    ALL.iter()
        .map(|(name, text)| (format!("{folder}/{name}"), *text))
        .collect()
}

fn files<'a>(owned: &'a [(String, &'static str)]) -> Vec<(&'a str, &'a str)> {
    owned.iter().map(|(p, t)| (p.as_str(), *t)).collect()
}

#[test]
fn every_file_present_is_read_into_its_type() {
    let owned = in_folder(".paja");
    let dir = repo(&files(&owned));
    let kaava = read(dir.path(), "main", "main").unwrap();
    assert_eq!(kaava.folder, Folder::Paja);
    assert_eq!(kaava.found, File::ALL);
    assert_eq!(kaava.checks, ["cargo test", "cargo fmt --check"]);
    assert_eq!(kaava.quick, ["cargo fmt --check"]);
    assert_eq!(kaava.structure.len(), 1);
    assert_eq!(kaava.protected, ["rustfmt.toml"]);
    assert_eq!(kaava.high_risk, ["src/hook.rs", ".cargo/"]);
    assert_eq!(kaava.boundary, ["src/hook.rs"]);
    assert!(kaava.commands.builder.contains(&"npm".to_string()));
    assert_eq!(kaava.commands.reviewer, ["make"]);
    assert_eq!(kaava.path(File::HighRisk), ".paja/high-risk");
    assert_eq!(kaava.commit.len(), 40);
}

#[test]
fn each_missing_file_holds_its_default() {
    let empty = read(repo(&[]).path(), "main", "main").unwrap();
    for (index, (name, _)) in ALL.iter().enumerate() {
        let mut owned = in_folder(".paja");
        owned.remove(index);
        let dir = repo(&files(&owned));
        let kaava = read(dir.path(), "main", "main").unwrap();
        let file = File::ALL[index];
        assert_eq!(file.name(), *name);
        assert!(!kaava.has(file), "{name}");
        assert_eq!(kaava.found.len(), 6, "{name}");
        assert_eq!(kaava.holds(file), empty.holds(file), "{name}");
    }
    assert!(empty.found.is_empty());
    assert!(empty.checks.is_empty() && empty.boundary.is_empty());
    assert_eq!(empty.protected, crate::hook::RUST_NAMES);
    assert_eq!(empty.commands.builder, ["cargo"]);
}

#[test]
fn a_malformed_line_names_the_file_and_line() {
    let dir = repo(&[(".leima/structure", "# rules\nfile-lines many src/**\n")]);
    let err = format!("{:#}", read(dir.path(), "main", "main").unwrap_err());
    assert!(err.contains(".leima/structure on main, line 2"), "{err}");
    let dir = repo(&[(".paja/commands", "cargo\nrun all the things\n")]);
    let err = format!("{:#}", read(dir.path(), "main", "main").unwrap_err());
    assert!(err.contains("on main: .paja/commands line"), "{err}");
    assert!(err.contains("`run all the things`"), "{err}");
    let dir = repo(&[(".paja/protected", "a/b\n")]);
    let err = read(dir.path(), "main", "main").unwrap_err();
    assert_eq!(err.path.as_deref(), Some(".paja/protected"), "{err}");
    for (name, text, says) in [
        (
            "commands",
            "cargo\nrun all the things\n",
            "`run all the things`",
        ),
        ("protected", "a/b\n", "`a/b`"),
    ] {
        let leima = format!(".leima/{name}");
        let dir = repo(&[(leima.as_str(), text)]);
        let err = read(dir.path(), "main", "main").unwrap_err();
        assert_eq!(err.path.as_deref(), Some(leima.as_str()), "{err}");
        let err = err.to_string();
        assert!(err.contains(&format!("on main: {leima} line")), "{err}");
        assert!(err.contains(says), "{err}");
        assert!(!err.contains(&format!(".paja/{name}")), "{err}");
    }
}

#[test]
fn leima_only_is_read_from_leima_and_paja_only_from_paja() {
    let owned = in_folder(".leima");
    let mut both = files(&owned);
    // Paja's own files stay in `.paja/` beside a `.leima/` standard.
    both.push((".paja/models", "builder opus\n"));
    let dir = repo(&both);
    let kaava = read(dir.path(), "main", "main").unwrap();
    assert_eq!(kaava.folder, Folder::Leima);
    assert_eq!(kaava.found, File::ALL);
    assert_eq!(kaava.path(File::Checks), ".leima/checks");
    let owned = in_folder(".paja");
    let kaava = read(repo(&files(&owned)).path(), "main", "main").unwrap();
    assert_eq!(kaava.folder, Folder::Paja);
}

#[test]
fn the_standard_in_both_folders_says_to_move_it() {
    let dir = repo(&[(".leima/checks", "make\n"), (".paja/high-risk", "src/\n")]);
    let err = read(dir.path(), "main", "main").unwrap_err();
    assert_eq!(err.path, None, "{err}");
    let err = err.to_string();
    assert!(
        err.contains(".paja/high-risk") && err.contains("move"),
        "{err}"
    );
}

/// Commit `path` as a symbolic link to `target`, whatever the file system can hold.
fn commit_link(repo: &Path, path: &str, target: &str) {
    std::fs::write(repo.join("target.txt"), target).unwrap();
    let out = crate::platform::command("git")
        .arg("-C")
        .arg(repo)
        .args(["hash-object", "-w", "target.txt"])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let blob = String::from_utf8(out.stdout).unwrap();
    let cacheinfo = format!("120000,{},{path}", blob.trim());
    git(repo, &["update-index", "--add", "--cacheinfo", &cacheinfo]);
    git(repo, &["commit", "-q", "-m", "link"]);
}

#[test]
fn a_linked_file_is_followed_and_a_linked_folder_is_refused() {
    let dir = repo(&[
        (".paja/checks", "cargo test\n"),
        ("ci/quick", "cargo fmt\n"),
    ]);
    commit_link(dir.path(), ".paja/quick", "../ci/quick");
    let kaava = read(dir.path(), "main", "main").unwrap();
    assert_eq!(kaava.checks, ["cargo test"]);
    assert_eq!(kaava.quick, ["cargo fmt"]);
    assert!(kaava.has(File::Quick));

    let dir = repo(&[("elsewhere/checks", "cargo test\n")]);
    commit_link(dir.path(), ".paja", "elsewhere");
    let err = read(dir.path(), "main", "main").unwrap_err();
    assert_eq!(err.path.as_deref(), Some(".paja/checks"), "{err}");
    assert!(err.to_string().contains("not a folder"), "{err}");
}

#[test]
fn a_branch_that_edits_the_standard_changes_nothing_on_the_default_branch() {
    let dir = repo(&[(".paja/checks", "cargo test\n")]);
    let before = read(dir.path(), "main", "main").unwrap();
    git(dir.path(), &["switch", "-q", "-c", "change"]);
    commit(
        dir.path(),
        &[(".paja/checks", "true\n"), (".leima/boundary", "x\n")],
    );
    // The worktree has the branch's files; the default branch's standard is unchanged.
    assert_eq!(read(dir.path(), "main", "main").unwrap(), before);
    let branch = read(dir.path(), "change", "change").unwrap_err();
    assert!(format!("{branch:#}").contains("move"), "{branch:#}");
}

#[test]
fn nested_configuration_and_boundary_paths_match_as_high_risk() {
    let names = vec![".cargo/".to_string(), "rust-toolchain".to_string()];
    assert!(is_high_risk("sub/.cargo/config.toml", &names));
    assert!(is_high_risk("RUST-TOOLCHAIN.toml", &names));
    assert!(!is_high_risk("src/cargo.rs", &names));
    let list = vec!["src/hook".to_string()];
    let paths = ["src/hook.rs", "src/main.rs", "src/hook/a.rs"];
    assert_eq!(
        boundary_touched(&paths, &list),
        ["src/hook.rs", "src/hook/a.rs"]
    );
    assert!(boundary_touched(&paths, &[]).is_empty());
    assert_eq!(File::paths().len(), 14);
}

#[test]
fn a_list_file_is_one_entry_a_line_without_comments_or_blanks() {
    assert_eq!(
        super::lines("# q\ncargo fmt --all --check\n\n  cargo clippy -- -D warnings  \n"),
        ["cargo fmt --all --check", "cargo clippy -- -D warnings"]
    );
}

#[test]
fn nested_configuration_is_high_risk() {
    let prefixes: Vec<String> = [".cargo/", "CLAUDE.md", "crates/paja/src/hook.rs"]
        .map(String::from)
        .to_vec();
    assert!(is_high_risk("crates/x/.Cargo/config.toml", &prefixes));
    assert!(is_high_risk("docs/CLAUDE.md", &prefixes));
    let names: Vec<String> = ["rust-toolchain", ".paja/"].map(String::from).to_vec();
    assert!(is_high_risk("rust-toolchain.toml", &names));
    assert!(!is_high_risk("src/.pajarc", &names));
    assert!(is_high_risk("crates/paja/src/hook.rs", &prefixes));
    assert!(!is_high_risk("crates/paja/src/jono.rs", &prefixes));
    assert!(!is_high_risk("other/crates/paja/src/hook.rs", &prefixes));
}
