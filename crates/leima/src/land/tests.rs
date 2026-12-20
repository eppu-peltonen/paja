//! The gate's decision on data, one missing piece at a time, and its merge on the in-memory
//! forge.

use super::{decide, merge, Base, Ci, Decision, Facts, NotLanded, NEEDS_OWNER};
use crate::forge::fake::FakeForge;
use crate::forge::MergeMethod;
use crate::review::{Given, Need};
use crate::ticket::Maker;

const HEAD: &str = "1111111111111111111111111111111111111111";
const TIP: &str = "2222222222222222222222222222222222222222";

/// A standard-risk change with everything it needs.
fn ready() -> Facts {
    Facts {
        head: HEAD.into(),
        local: HEAD.into(),
        remote: HEAD.into(),
        base: Base::Contains,
        stamp: Some(TIP.into()),
        standard: TIP.into(),
        need: Need::Standard,
        given: Given {
            approvals: vec![Maker::Anthropic],
            ..Given::default()
        },
        ci: Ci::Passed,
    }
}

/// What `facts` lacks, one line each, and whether the owner is among it.
fn refused(facts: &Facts) -> (Vec<String>, bool) {
    match decide(facts) {
        Decision::Merge => panic!("merged {facts:?}"),
        Decision::Refuse { missing, owner } => {
            for each in &missing {
                assert!(!each.by.is_empty(), "{} says nobody supplies it", each.what);
            }
            (missing.into_iter().map(|m| m.what).collect(), owner)
        }
    }
}

#[test]
fn a_change_with_all_it_needs_merges() {
    assert_eq!(decide(&ready()), Decision::Merge);
    let no_ci = Facts {
        ci: Ci::None,
        ..ready()
    };
    assert_eq!(decide(&no_ci), Decision::Merge);
    let merged_clean = Facts {
        base: Base::Clean { passed: true },
        ..ready()
    };
    assert_eq!(decide(&merged_clean), Decision::Merge);
}

#[test]
fn a_local_branch_the_remote_lacks_is_refused() {
    let facts = Facts {
        local: "3333333333333333".into(),
        ..ready()
    };
    let (missing, owner) = refused(&facts);
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert!(missing[0].contains("local branch"), "{missing:?}");
    assert!(!owner);
}

#[test]
fn a_pull_request_head_behind_the_branch_is_refused() {
    let facts = Facts {
        local: "3333333333333333".into(),
        remote: "3333333333333333".into(),
        ..ready()
    };
    let (missing, _) = refused(&facts);
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert!(missing[0].contains("pull request's head"), "{missing:?}");
}

#[test]
fn a_branch_behind_the_default_branch_is_refused_until_its_merge_passed() {
    for base in [Base::Clean { passed: false }, Base::Conflicts] {
        let (missing, _) = refused(&Facts { base, ..ready() });
        assert_eq!(missing.len(), 1, "{base:?}: {missing:?}");
        assert!(missing[0].contains("default branch"), "{missing:?}");
    }
}

#[test]
fn a_commit_without_a_stamp_by_the_standard_now_is_refused() {
    for stamp in [None, Some("4444444444444444".to_string())] {
        let (missing, _) = refused(&Facts { stamp, ..ready() });
        assert_eq!(missing.len(), 1, "{missing:?}");
        assert!(missing[0].contains("Vasara's pass"), "{missing:?}");
        assert!(missing[0].contains("222222222222"), "{missing:?}");
    }
}

#[test]
fn a_change_without_a_counting_approval_is_refused() {
    let (missing, owner) = refused(&Facts {
        given: Given::default(),
        ..ready()
    });
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert!(
        missing[0].contains("an approval that counts"),
        "{missing:?}"
    );
    assert!(!owner, "a standard-risk change never waits for the owner");
}

#[test]
fn a_high_risk_change_with_one_verdict_waits_for_a_second_or_the_owner() {
    let high = Facts {
        need: Need::HighRisk,
        ..ready()
    };
    let (missing, owner) = refused(&high);
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert!(missing[0].contains("leima approve"), "{missing:?}");
    assert!(owner);
    let approved = Facts {
        given: Given {
            owner: true,
            ..high.given.clone()
        },
        ..high
    };
    assert_eq!(decide(&approved), Decision::Merge);
}

#[test]
fn a_boundary_change_waits_for_the_owners_boundary_approval() {
    let boundary = Facts {
        need: Need::Boundary,
        given: Given {
            approvals: vec![Maker::Anthropic],
            owner: true,
            ..Given::default()
        },
        ..ready()
    };
    let (missing, owner) = refused(&boundary);
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert!(missing[0].contains("--boundary"), "{missing:?}");
    assert!(owner);
    let approved = Facts {
        given: Given {
            boundary: true,
            ..boundary.given.clone()
        },
        ..boundary
    };
    assert_eq!(decide(&approved), Decision::Merge);
}

#[test]
fn ci_that_has_not_passed_is_refused() {
    for ci in [Ci::Running, Ci::Failed("test: failed".into())] {
        let (missing, _) = refused(&Facts {
            ci: ci.clone(),
            ..ready()
        });
        assert_eq!(missing.len(), 1, "{ci:?}: {missing:?}");
        assert!(missing[0].contains("CI"), "{missing:?}");
    }
}

#[test]
fn every_missing_piece_is_listed_at_once() {
    let facts = Facts {
        local: "3".into(),
        base: Base::Conflicts,
        stamp: None,
        given: Given::default(),
        ci: Ci::Running,
        ..ready()
    };
    let (missing, _) = refused(&facts);
    assert_eq!(missing.len(), 5, "{missing:?}");
}

#[test]
fn a_change_that_may_land_merges_by_squash() {
    let forge = FakeForge::default();
    let url = forge.put_pull("feature", "B");
    let landed = merge(&forge, "acme/app", (&url, 1), HEAD, decide(&ready())).unwrap();
    assert_eq!(landed.method, MergeMethod::Squash);
    let pull = &forge.pulls()[&url];
    assert!(!pull.open);
    assert_eq!(pull.merged, Some(MergeMethod::Squash));
    assert_eq!(forge.0.borrow().merged_at.as_deref(), Some(HEAD));
}

#[test]
fn a_refusal_changes_nothing_but_the_owners_label() {
    let forge = FakeForge::default();
    forge.put_pull_request(1);
    let url = forge.put_pull("feature", "B");
    let before = (forge.pulls(), forge.labels(1), forge.comments(1));
    let standard = Facts {
        given: Given::default(),
        ..ready()
    };
    let refused = merge(&forge, "acme/app", (&url, 1), HEAD, decide(&standard));
    assert!(matches!(refused, Err(NotLanded::Refused(_))));
    let after = (forge.pulls(), forge.labels(1), forge.comments(1));
    assert_eq!(after, before, "a refusal changed the forge");
    assert_eq!(forge.0.borrow().merged_at, None);

    let high = Facts {
        need: Need::HighRisk,
        ..ready()
    };
    let refused = merge(&forge, "acme/app", (&url, 1), HEAD, decide(&high));
    assert!(matches!(refused, Err(NotLanded::Refused(_))));
    assert!(forge.pulls()[&url].open);
    assert!(forge.labels(1).contains(NEEDS_OWNER));
}

#[test]
fn a_head_that_moved_after_it_was_judged_is_refused() {
    let forge = FakeForge::default();
    let url = forge.put_pull("feature", "B");
    forge
        .0
        .borrow_mut()
        .heads
        .insert(url.clone(), "5555555555555555".into());
    let moved = merge(&forge, "acme/app", (&url, 1), HEAD, decide(&ready()));
    assert!(matches!(moved, Err(NotLanded::Forge(_))));
    assert!(forge.pulls()[&url].open, "a moved head was merged");
}

#[test]
fn two_approvals_from_one_maker_wait_for_the_owner() {
    let high = Facts {
        need: Need::HighRisk,
        given: Given {
            approvals: vec![Maker::Anthropic, Maker::Anthropic],
            ..Given::default()
        },
        ..ready()
    };
    let (missing, owner) = refused(&high);
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert!(owner, "the owner's approval is what it lacks");
}

/// A verdict of session `session` on the head, counting.
fn approval(session: &str) -> crate::review::Judged {
    crate::review::Judged {
        verdict: crate::review::Verdict {
            commit: HEAD.into(),
            session: session.into(),
            harness: crate::ticket::Harness::ClaudeCode,
            maker: Maker::Anthropic,
            said: crate::review::Said::Approve,
            at: 1,
            by: crate::review::Recorder::Session,
        },
        counts: true,
        reason: None,
    }
}

#[test]
fn the_record_names_the_commit_the_standard_each_verdict_and_how_it_merged() {
    let facts = ready();
    let token = format!("ghp_{}", "a".repeat(36));
    let mut changes = approval("s2");
    changes.verdict.said = crate::review::Said::Changes {
        what: format!("leaked {token}"),
    };
    let checks = ["cargo test".to_string()];
    let record = super::record::Record {
        facts: &facts,
        checks: &checks,
        verdicts: &[approval("s1"), changes],
        decision: &Decision::Merge,
        landed: Some(super::Landed {
            method: MergeMethod::Squash,
        }),
    };
    let body = super::record::body(&record, std::path::Path::new("/nowhere/repo"));
    assert!(body.starts_with(super::record::MARKER), "{body}");
    for part in [
        "111111111111",
        "222222222222",
        "`cargo test`",
        "session s1 (Anthropic)",
        "by squash",
    ] {
        assert!(body.contains(part), "{part} missing from {body}");
    }
    assert!(!body.contains(&token), "{body}");
}

#[test]
fn the_record_is_one_comment_edited_on_a_second_run() {
    let forge = FakeForge::default();
    forge.put_pull_request(1);
    let first = format!("{}\nfirst", super::record::MARKER);
    let second = format!("{}\nsecond", super::record::MARKER);
    super::record::keep(&forge, 1, &first).unwrap();
    super::record::keep(&forge, 1, &second).unwrap();
    assert_eq!(forge.comments(1), vec![second]);
}
