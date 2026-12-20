use std::collections::{BTreeMap, BTreeSet};

use super::{
    counts, judge, missing, need, owner_refusal, Approval, Evidence, Given, Need, Recorder, Said,
    Verdict,
};
use crate::hook::notes::Noted;
use crate::ticket::{Harness, Maker};

fn verdict(session: &str, commit: &str, harness: Harness, said: Said) -> Verdict {
    Verdict {
        commit: commit.into(),
        session: session.into(),
        harness,
        maker: harness.maker(),
        said,
        at: 100,
        by: Recorder::Session,
    }
}

fn approve(session: &str) -> Verdict {
    verdict(session, "head", Harness::ClaudeCode, Said::Approve)
}

/// Notes: `clean` only reviewed, `wrote` edited a file, `built` committed on the branch,
/// `elsewhere` committed off it.
fn notes() -> BTreeMap<String, Noted> {
    let reviewed = Noted {
        reviews: 1,
        ..Noted::default()
    };
    BTreeMap::from([
        ("clean".to_string(), reviewed.clone()),
        (
            "wrote".to_string(),
            Noted {
                writes: vec!["src/lib.rs".into()],
                ..reviewed.clone()
            },
        ),
        (
            "built".to_string(),
            Noted {
                commits: vec![Some("fork".into())],
                ..Noted::default()
            },
        ),
        (
            "elsewhere".to_string(),
            Noted {
                commits: vec![Some("other".into())],
                ..Noted::default()
            },
        ),
    ])
}

fn with_evidence<T>(then: impl FnOnce(&Evidence) -> T) -> T {
    let notes = notes();
    let branch: BTreeSet<String> = ["fork", "c1", "head"].map(String::from).into();
    then(&Evidence {
        head: "head",
        notes: &notes,
        branch: &branch,
    })
}

#[track_caller]
fn refused(verdict: &Verdict, says: &str) {
    let why = with_evidence(|e| counts(verdict, e)).unwrap_err();
    assert!(why.contains(says), "{why}");
}

#[test]
fn a_clean_session_counts() {
    assert_eq!(with_evidence(|e| counts(&approve("clean"), e)), Ok(()));
}

#[test]
fn a_session_that_wrote_does_not_count() {
    refused(&approve("wrote"), "wrote src/lib.rs");
}

#[test]
fn a_session_that_committed_on_the_branch_does_not_count() {
    refused(&approve("built"), "made a commit on this branch");
    refused(&approve("elsewhere"), "made a commit");
}

#[test]
fn a_verdict_for_an_older_commit_does_not_count() {
    let older = verdict("clean", "c1", Harness::ClaudeCode, Said::Approve);
    refused(&older, "a new commit ends a verdict");
}

#[test]
fn a_session_with_no_notes_does_not_count_unless_mestari_started_it() {
    refused(&approve("unknown"), "no notes of session unknown");
    let by_mestari = Verdict {
        by: Recorder::Mestari,
        ..approve("unknown")
    };
    assert_eq!(with_evidence(|e| counts(&by_mestari, e)), Ok(()));
}

#[test]
fn each_sessions_latest_counting_verdict_is_what_the_head_has() {
    let changes = Said::Changes {
        what: "Keep the last line".into(),
    };
    let first = verdict("clean", "head", Harness::ClaudeCode, changes);
    let then = Verdict {
        at: 200,
        ..approve("clean")
    };
    let approvals = [Approval {
        commit: "head".into(),
        boundary: true,
        at: 1,
    }];
    let (judged, given) = with_evidence(|e| judge(&[first, then, approve("wrote")], e, &approvals));
    assert_eq!(judged.iter().filter(|j| j.counts).count(), 2);
    assert_eq!(
        given,
        Given {
            approvals: vec![Maker::Anthropic],
            changes: vec![],
            owner: false,
            boundary: true,
        }
    );
}

fn given(approvals: &[Maker], owner: bool, boundary: bool) -> Given {
    Given {
        approvals: approvals.to_vec(),
        changes: Vec::new(),
        owner,
        boundary,
    }
}

#[test]
fn what_a_change_needs_follows_from_its_paths() {
    let lists = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    let (high, boundary) = (lists(&["src/core/"]), lists(&["policy/"]));
    let at = |paths: &[&str]| need(&lists(paths), &high, &boundary);
    assert_eq!(at(&["README.md"]), Need::Standard);
    assert_eq!(at(&["src/core/a.rs", "README.md"]), Need::HighRisk);
    assert_eq!(at(&["policy/rules", "src/core/a.rs"]), Need::Boundary);
}

#[test]
fn a_standard_change_needs_one_approval_that_counts() {
    assert!(!missing(Need::Standard, &given(&[], false, false)).is_empty());
    assert_eq!(
        missing(Need::Standard, &given(&[Maker::Anthropic], false, false)),
        Vec::<String>::new()
    );
    let mut asked = given(&[Maker::Anthropic], false, false);
    asked.changes.push("Fix it".into());
    assert!(missing(Need::Standard, &asked)[0].contains("Fix it"));
}

#[test]
fn a_high_risk_change_needs_two_makers_or_the_owner() {
    let two = given(&[Maker::Anthropic, Maker::OpenAI], false, false);
    assert!(missing(Need::HighRisk, &two).is_empty());
    let twice = given(&[Maker::Anthropic, Maker::Anthropic], false, false);
    let lacks = missing(Need::HighRisk, &twice);
    assert!(lacks[0].contains("another maker"), "{lacks:?}");
    let with_owner = given(&[Maker::Anthropic], true, false);
    assert!(missing(Need::HighRisk, &with_owner).is_empty());
    // The owner alone is not a review.
    assert!(!missing(Need::HighRisk, &given(&[], true, false)).is_empty());
}

#[test]
fn a_boundary_change_needs_the_owners_boundary_approval_too() {
    let reviewed = given(&[Maker::Anthropic, Maker::OpenAI], false, false);
    let lacks = missing(Need::Boundary, &reviewed);
    assert!(lacks[0].contains("--boundary"), "{lacks:?}");
    let approved = given(&[Maker::Anthropic, Maker::OpenAI], false, true);
    assert!(missing(Need::Boundary, &approved).is_empty());
}

#[test]
fn the_owners_approval_is_given_at_a_terminal_and_never_from_a_harness() {
    assert_eq!(owner_refusal(true, false), None);
    assert!(owner_refusal(true, true).unwrap().contains("CLAUDECODE"));
    assert!(owner_refusal(false, false)
        .unwrap()
        .contains("not a terminal"));
}
