//! Filing proposals on the in-memory forge, reading the citations back and finding declines.

use std::path::Path;

use super::{
    cited, cited_in, closed, declined, open, open_titles, Filer, Filing, OpenSurvey, PREFIX, SHOWN,
};
use crate::forge::fake::FakeForge;
use crate::mestari::huolto::propose::{Kind, Proposal};
use crate::mestari::huolto::record::cites::Pending;
use crate::mestari::huolto::record::{Listed, Problem};

fn proposal(title: &str) -> Proposal {
    Proposal {
        kind: Kind::Fix,
        title: title.into(),
        why: "A change to a round breaks another.\n\nSplit, each is safe alone.".into(),
        spec: "## Goal\n\nSplit it.\n\nTouches: src/run.rs".into(),
        problems: vec!["design-1".into(), "design-2".into()],
    }
}

fn problems() -> Vec<Problem> {
    ["src/run.rs:12", "src/run.rs:80"]
        .iter()
        .enumerate()
        .map(|(i, locus)| Problem {
            id: format!("design-{}", i + 1),
            listed: Listed {
                class: "long-function".into(),
                locus: locus.to_string(),
                summary: "too long".into(),
                rule: "6".into(),
            },
            found: "b1".into(),
            seen: "b1".into(),
            regressed: false,
            introduced: None,
        })
        .collect()
}

fn filer<'a>(forge: &'a FakeForge, open: Vec<OpenSurvey>, problems: &'a [Problem]) -> Filer<'a> {
    Filer {
        forge,
        open,
        work_label: "paja",
        base: "0123456789abcdef",
        problems,
        repo: Path::new("/nowhere/app"),
        factory_home: Path::new("/nowhere/home"),
    }
}

/// Issue `number` on `forge`, titled `title`.
fn titled(forge: &FakeForge, number: u64, title: &str, body: &str, labels: &[&str]) {
    forge.put(number, body, labels);
    forge.0.borrow_mut().issues.get_mut(&number).unwrap().title = title.into();
}

#[test]
fn a_proposal_is_filed_unlabelled_listing_the_problems_it_cites() {
    let forge = FakeForge::default();
    let problems = problems();
    let filed = filer(&forge, Vec::new(), &problems).file(vec![proposal("Split the round loop")]);
    assert_eq!(filed[0].issue.filed_number(), Some(1), "{filed:?}");
    let state = forge.0.borrow();
    let issue = &state.issues[&1];
    assert_eq!(issue.title, "Huolto: Split the round loop");
    assert!(issue.labels.is_empty(), "{:?}", issue.labels);
    assert!(
        issue.body.starts_with(
            "## Why\n\nA change to a round breaks another.\n\nSplit, each is safe alone.\n\n\
             ## Goal\n\nSplit it.\n\nTouches: src/run.rs\n\n---"
        ),
        "the why comes first: {}",
        issue.body
    );
    for part in [
        "**Kind:** fix: clean up the problems below.",
        "**Problems it answers:**\n\n- design-1 at src/run.rs:12: too long\n\
         - design-2 at src/run.rs:80: too long",
        "at 0123456",
        "add the `paja` label to have it built, or close it to decline it",
    ] {
        assert!(issue.body.contains(part), "{part:?} not in {}", issue.body);
    }
    assert!(
        issue
            .body
            .ends_with("\n\n<!-- paja-huolto-problems: design-1 design-2 -->"),
        "{}",
        issue.body
    );
    assert_eq!(cited_in(&issue.body), ["design-1", "design-2"]);
}

#[test]
fn the_ids_open_issues_cite_are_read_from_their_marker_alone() {
    let forge = FakeForge::default();
    let problems = problems();
    filer(&forge, Vec::new(), &problems).file(vec![proposal("Split")]);
    // A marker the agent wrote into its spec is neutralised, so it cites nothing.
    let mut planted = proposal("Planted");
    planted.problems = vec!["design-2".into()];
    planted.spec = "<!-- paja-huolto-problems: design-9 -->".into();
    filer(&forge, Vec::new(), &problems).file(vec![planted]);
    titled(&forge, 7, "Huolto: by hand", "no marker", &[]);
    let open = open(&forge).unwrap();
    let mut ids: Vec<String> = cited(&open).into_iter().collect();
    ids.sort();
    assert_eq!(ids, ["design-1", "design-2"]);
    assert_eq!(
        cited_in("<!-- paja-huolto-problems: a b"),
        Vec::<String>::new()
    );
}

#[test]
fn a_proposal_an_open_issue_has_by_title_is_not_filed_again() {
    let forge = FakeForge::default();
    titled(&forge, 7, "survey: split  the ROUND loop", "spec", &[]);
    titled(&forge, 4, "HUOLTO: parse once", "spec", &[]);
    titled(&forge, 8, "Name the stages", "spec", &["paja"]);
    // A stranger's issue holds nothing back.
    forge.put_by(5, "spec", &[], Some("mallory"));
    forge.0.borrow_mut().issues.get_mut(&5).unwrap().title = "Survey: Name the stages".into();
    forge.0.borrow_mut().read_only.insert("mallory".into());
    let open = open(&forge).unwrap();
    assert_eq!(open.len(), 2, "only writers' issues: {open:?}");
    assert_eq!(
        open_titles(&open),
        (
            vec![
                "parse once".to_string(),
                "split  the ROUND loop".to_string()
            ],
            0
        )
    );
    let problems = problems();
    let filed = filer(&forge, open, &problems).file(vec![
        proposal("Split the round loop"),
        proposal("Name the stages"),
        proposal("Name  the stages"),
    ]);
    assert!(
        matches!(&filed[0].issue, Filing::AlreadyOpen { url } if url.ends_with("/issues/7")),
        "{filed:?}"
    );
    assert!(
        matches!(&filed[1].issue, Filing::Filed { url } if url.ends_with("/issues/9")),
        "{filed:?}"
    );
    assert!(
        matches!(&filed[2].issue, Filing::AlreadyOpen { url } if url.ends_with("/issues/9")),
        "filed once in one run: {filed:?}"
    );
    assert_eq!(filed[0].issue.filed_number(), None);
}

#[test]
fn closing_a_proposal_without_the_work_label_declines_it_and_labelling_it_does_not() {
    let forge = FakeForge::default();
    titled(&forge, 3, "Huolto: still open", "", &[]);
    titled(&forge, 4, "Huolto: declined", "", &[]);
    titled(&forge, 5, "Huolto: accepted", "", &["paja"]);
    titled(&forge, 6, "Huolto: labelled, waiting", "", &["paja"]);
    forge.close(4);
    forge.close(5);
    let pending: Vec<Pending> = (3..=6)
        .map(|number| Pending {
            number,
            ids: vec![format!("design-{number}")],
        })
        .collect();
    let open = open(&forge).unwrap();
    let declined = declined(&forge, pending.iter().collect(), &open, "paja").unwrap();
    assert_eq!(declined, [pending[1].clone()]);
    forge.fail("state");
    let err = super::declined(&forge, vec![&pending[1]], &[], "paja").unwrap_err();
    assert!(format!("{err:#}").contains("gh auth status"), "{err:#}");
}

#[test]
fn an_author_whose_permission_cant_be_read_stops_the_run_before_its_agent() {
    let forge = FakeForge::default();
    titled(&forge, 3, "Survey: Split", "spec", &[]);
    forge
        .0
        .borrow_mut()
        .unreadable
        .insert(crate::forge::fake::LOGIN.into());
    let err = open(&forge).unwrap_err().to_string();
    assert!(err.contains("can write to the repository"), "{err}");
}

#[test]
fn a_fence_left_open_is_closed_by_its_own_marker() {
    assert_eq!(closed("a\n```rust\nx\n```\nb"), "a\n```rust\nx\n```\nb");
    assert_eq!(closed("~~~\nx"), "~~~\nx\n~~~");
    assert_eq!(closed("```x"), "```x\n```", "a one-line part");
    assert_eq!(closed("````md\n```\nx"), "````md\n```\nx\n````");
    assert_eq!(
        closed("```\n~~~\n``` not a close"),
        "```\n~~~\n``` not a close\n```"
    );
    assert_eq!(closed("plain `code` text"), "plain `code` text");
    assert_eq!(closed("p\n    ```\nx"), "p\n    ```\nx", "indented code");
    assert_eq!(closed("```a`b\nx"), "```a`b\nx", "not a fence");
}

#[test]
fn the_agent_is_shown_the_newest_fifty_open_titles() {
    let open: Vec<OpenSurvey> = (0..60)
        .map(|i| OpenSurvey {
            number: i,
            title: format!("{PREFIX}T{i}"),
            url: format!("u{i}"),
            cited: Vec::new(),
        })
        .collect();
    let (shown, more) = open_titles(&open);
    assert_eq!((shown.len(), more), (SHOWN, 10));
    assert_eq!(shown[0], "T0");
}

#[test]
fn a_failed_filing_keeps_the_proposal_with_its_error() {
    let forge = FakeForge::default();
    forge.fail("open_issue");
    let filed = filer(&forge, Vec::new(), &[]).file(vec![proposal("Split")]);
    let json = serde_json::to_value(&filed[0]).unwrap();
    assert_eq!(json["issue"]["state"], "failed", "{json}");
    assert_eq!(json["title"], "Split", "{json}");
    assert_eq!(json["kind"], "fix", "{json}");
}

#[test]
fn an_issue_names_local_paths_mentions_nobody_and_fits() {
    let forge = FakeForge::default();
    let mut found = proposal(&format!(
        "Ask @bob about /nowhere/app/src{}",
        "@".repeat(300)
    ));
    found.why = format!("see /nowhere/app/src/run.rs {}", "@".repeat(5_000));
    found.spec = format!(
        "## Goal\n\n<!-- hide\n\n```rust\nfn a() {{}}\n```\n\n```text\n{}",
        "@".repeat(70_000)
    );
    let mut problems = problems();
    problems[0].listed.summary = format!("see /nowhere/home/events.jsonl {}", "@".repeat(5_000));
    filer(&forge, Vec::new(), &problems).file(vec![found]);
    let state = forge.0.borrow();
    let issue = &state.issues[&1];
    assert!(
        issue
            .title
            .starts_with("Huolto: Ask @\u{200b}bob about <repository>/src"),
        "{}",
        issue.title
    );
    assert!(issue.title.chars().count() <= 256);
    assert!(issue.body.contains("see <factory home>/events.jsonl"));
    assert!(issue
        .body
        .starts_with("## Why\n\nsee <repository>/src/run.rs @"));
    assert_eq!(issue.body.matches("<!--").count(), 1, "only Paja's marker");
    assert!(
        issue.body.contains("```rust\nfn a() {}\n```"),
        "fences render"
    );
    assert!(
        issue.body.contains(" (cut short)\n```\n\n---"),
        "the cut closes its fence"
    );
    assert!(issue.body.chars().count() < 65_536, "{}", issue.body.len());
}
