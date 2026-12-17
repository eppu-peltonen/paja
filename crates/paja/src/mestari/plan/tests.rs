use super::{
    ahjo, ask, blocked_by, clean, git, jono, overlap, plan_lock, prompt, schema, touches_line,
    CreateOptions, Home, Models, Plan, HOW, WHOLE,
};

use crate::mestari::problems::report_problems;

#[test]
fn the_planner_is_told_how_to_report_a_problem() {
    let item = crate::jono::WorkItem {
        repo: "acme/app".into(),
        number: 9,
        title: "T".into(),
        body: "B".into(),
        url: String::new(),
        open: true,
        status: crate::jono::Status::Active,
        note: None,
        usage: None,
        answers: Vec::new(),
        waiting_on: Vec::new(),
        waiting_on_person: Vec::new(),
        priority: Default::default(),
        claim: None,
        brief: None,
        talk: Vec::new(),
    };
    assert!(prompt(&item).contains(&report_problems(HOW)));
    assert!(schema()["properties"]["problems"].is_object());
}

#[test]
fn a_plan_lock_held_for_a_moment_is_waited_for_and_one_held_on_is_not() {
    let tmp = tempfile::tempdir().unwrap();
    let home = Home::at(tmp.path().join("home")).unwrap();
    let probe = home.try_plan_lock("o/a", 7).unwrap().unwrap();
    let release = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(200));
        drop(probe);
    });
    assert!(plan_lock(&home, "o/a", 7).unwrap().is_some());
    release.join().unwrap();
    let _other = home.try_plan_lock("o/a", 8).unwrap().unwrap();
    assert!(plan_lock(&home, "o/a", 8).unwrap().is_none());
}

#[test]
fn a_planner_checkout_another_repository_holds_is_refused_and_an_old_one_of_ours_goes() {
    let tmp = tempfile::tempdir().unwrap();
    let home = Home::at(tmp.path().join("home")).unwrap();
    let (a, b) = (
        super::super::tests::repo_with_commit(tmp.path(), "a"),
        super::super::tests::repo_with_commit(tmp.path(), "b"),
    );
    let item = super::super::tests::work_item("o/a", 7);
    let name = jono::env_name_for("o/a", "plan-7");
    let theirs = ahjo::create(
        &home,
        CreateOptions {
            name: &name,
            repo: &b,
            base: None,
        },
    )
    .unwrap();
    // An older release's `plan-7` of this repository, left by a killed plan, goes.
    let old = ahjo::create(
        &home,
        CreateOptions {
            name: "plan-7",
            repo: &a,
            base: None,
        },
    )
    .unwrap();
    let models = Models::parse_on("", "main").unwrap();
    let err = format!("{:#}", ask(&home, &a, "HEAD", &item, &models).unwrap_err());
    assert!(err.contains(&format!("paja env remove {name}")), "{err}");
    assert!(theirs.path.exists());
    assert_eq!(ahjo::get(&home, &name).unwrap().repo, theirs.repo);
    assert!(ahjo::get(&home, "plan-7").is_err());
    assert!(!old.path.exists());
    assert!(git(
        &a,
        &["rev-parse", "--verify", "--quiet", "refs/heads/paja/plan-7"]
    )
    .is_err());
}

#[test]
fn a_touches_line_names_the_paths() {
    let body = "Do it.\n\nTouches: `src/a.rs`, docs/ ./src/b.rs\nMore.";
    assert_eq!(
        touches_line(body),
        Some(vec!["src/a.rs".into(), "docs/".into(), "src/b.rs".into()])
    );
    assert_eq!(
        touches_line("- **Touches:** src/x.rs"),
        Some(vec!["src/x.rs".into()])
    );
    assert_eq!(touches_line("Nothing here.\nTouches:"), None);
    assert_eq!(touches_line("It touches: nothing"), None);
    // Words and punctuation of a sentence aren't paths.
    assert_eq!(
        touches_line("Touches: src/a.rs and docs/ (maybe src/b.rs)."),
        Some(vec![
            "src/a.rs".into(),
            "docs/".into(),
            "maybe".into(),
            "src/b.rs".into()
        ])
    );
    assert_eq!(touches_line("Touches: none"), None);
    // A bracket that belongs to the path stays; one from the sentence goes.
    assert_eq!(
        touches_line(
            "Touches: src/app/(auth) (auth)/x.tsx (src/a.rs), (src/app/(b)/c.ts). (a)/(b)"
        ),
        Some(vec![
            "src/app/(auth)".into(),
            "(auth)/x.tsx".into(),
            "src/a.rs".into(),
            "src/app/(b)/c.ts".into(),
            "(a)/(b)".into()
        ])
    );
    // A quoted path wrapped in brackets, and a parenthetical that ends a sentence.
    assert_eq!(
        touches_line("Touches: (\"src/a.rs\") (see src/b.rs)."),
        Some(vec!["src/a.rs".into(), "see".into(), "src/b.rs".into()])
    );
    assert_eq!(touches_line("Touches: `.`"), Some(vec![WHOLE.into()]));
}

#[test]
fn a_path_is_cleaned_and_one_leaving_its_folder_is_everything() {
    assert_eq!(clean("./src//a/./b.rs"), "src/a/b.rs");
    assert_eq!(clean("\\docs\\"), "docs/");
    assert_eq!(clean("src/../../etc"), WHOLE);
    assert_eq!(clean("."), WHOLE);
    assert!(overlap(WHOLE, "src/a.rs"));
    assert!(overlap("docs/x.md", WHOLE));
}

#[test]
fn paths_overlap_when_the_same_or_one_holds_the_other() {
    assert!(overlap("src/a.rs", "src/a.rs"));
    assert!(overlap("src/", "src/a.rs"));
    assert!(overlap("src/a.rs", "src"));
    assert!(!overlap("src/a", "src/ab.rs"));
    assert!(!overlap("src/a.rs", "docs/a.rs"));
}

#[test]
fn a_plan_waits_for_an_overlapping_or_failed_one_and_not_for_other_high_risk_files() {
    let plan = |number, paths: &[&str], source: &str, high_risk| Plan {
        repo: "acme/app".into(),
        number,
        paths: paths.iter().map(|p| p.to_string()).collect(),
        source: source.into(),
        high_risk,
        basis: None,
        error: None,
    };
    let a = plan(5, &["src/a.rs"], "spec", false);
    let b = plan(6, &["src/"], "plan", false);
    let c = plan(7, &["docs/c.md"], "plan", false);
    assert_eq!(
        blocked_by(&b, &[&c, &a]),
        Some((5, "src/ and src/a.rs".into()))
    );
    assert_eq!(blocked_by(&c, &[&a]), None);
    let failed = plan(8, &[], "failed", false);
    assert_eq!(
        blocked_by(&failed, &[&a]),
        Some((5, "its files are unknown".into()))
    );
    assert_eq!(
        blocked_by(&c, &[&failed]),
        Some((8, "#8's files are unknown".into()))
    );
    assert_eq!(blocked_by(&failed, &[]), None);
    let (h1, h2) = (
        plan(9, &["x"], "spec", true),
        plan(10, &["y"], "spec", true),
    );
    assert_eq!(blocked_by(&h2, &[&h1]), None);
    let h3 = plan(11, &["x"], "plan", true);
    assert_eq!(blocked_by(&h3, &[&h1]), Some((9, "x".into())));
}
