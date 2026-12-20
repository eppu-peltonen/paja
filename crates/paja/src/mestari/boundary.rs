//! The safety boundary at the merge: an approved change that touches a path `.paja/boundary` on
//! the default branch names waits for the person with its pull request open, and the person's
//! approval lands it on the next run while the branch is still at the commit they approved.
//! Which paths need the person is Leima's rule ([`leima::kaava::boundary_touched`]); this
//! asks the person and reads their answer back from the log.

use anyhow::Result;
use serde::Serialize;

use super::land::{escalate_as, parked_line};
use super::{arbiter, progress, shown_paths, RunReport, RunState, Scene};
use crate::events::Event;
use crate::jono::{self, WorkEvent};
use crate::run::{Approval, Escalated, Held, RunEvent};

/// Why a run asked the person, when only the person may answer and the next run reads the answer
/// in its own way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EscalationReason {
    /// The approved change touches the safety boundary: only the person's approval lands it.
    Boundary,
    /// The approved change is high risk and its reviewers are one maker's: the owner's
    /// approval is the second view it needs.
    HighRisk,
    /// The run opened an environment change that touches the safety boundary: only the person's
    /// approval merges it (`environment.rs`).
    Environment,
}

/// The answer that approves a held change; any other answer rejects it.
pub(super) const APPROVE: &str = "approve";

/// Hold the approved change, pushed as `judged` with CI passed on `pr`, for the person, since
/// Leima's gate won't merge it without the owner's approval: the item is escalated with the
/// boundary paths it touches (none for a high-risk change), the commit and the pull request
/// (which the landing labels `needs-owner`), and the arbiter is never asked. The
/// branch keeps the change; the worktree is freed.
pub(super) fn hold(
    scene: &Scene,
    state: &RunState,
    judged: &str,
    pr: &str,
    round: u32,
) -> Result<RunReport> {
    let (home, repo, item) = (scene.home, scene.repo, scene.item);
    let held = Held {
        paths: state.boundary.clone(),
        pr: pr.to_string(),
        base: state.base.clone(),
        merge_rounds: state.merge_rounds,
        approval: Approval {
            reviewed: state.checked.clone(),
            commit: judged.to_string(),
            reviewers: state.reviewers(),
            findings: state.follow_ups.clone(),
        },
    };
    let reason = if held.paths.is_empty() {
        EscalationReason::HighRisk
    } else {
        EscalationReason::Boundary
    };
    let question = question(&held);
    let happened = format!(
        "Paja built the change, Vasara's checks passed, {} reviewer(s) approved it and CI passed \
         on {pr}, but {}.",
        held.approval.reviewers,
        why_held(&held)
    );
    let mut brief = arbiter::own_brief(item, &question, &happened, round);
    brief.options = vec![APPROVE.to_string(), "reject".to_string()];
    let _ = super::item_env::free(home, scene.env);
    let mut event = Escalated::new(&item.repo, item.number, round);
    event.boundary = Some(held);
    let failed = escalate_as(home, repo, item, &question, Some(&brief), event)?;
    let what = format!("#{} waits for the person's approval", item.number);
    progress(&parked_line(&what, item.number, failed));
    Ok(RunReport::Escalated {
        number: item.number,
        question,
        rounds: round,
        reason: Some(reason),
    })
}

/// Why a change is held, in words.
fn why_held(held: &Held) -> String {
    if held.paths.is_empty() {
        "it is high risk and its reviewers are all one maker's (Anthropic), so it needs the \
         owner's approval"
            .to_string()
    } else {
        format!(
            "it touches the safety boundary: {}",
            shown_paths(&held.paths)
        )
    }
}

/// What the person is asked about a held change.
fn question(held: &Held) -> String {
    let why = if held.paths.is_empty() {
        "This change is high risk, and its reviewers are all Claude Code sessions, one maker's, \
         so Leima's gate lands it only with the owner's approval as its second view."
            .to_string()
    } else {
        format!(
            "This change touches the safety boundary (the standard's boundary file on the \
             default branch): {}. A change to what an agent may do lands only once a person \
             approves it.",
            shown_paths(&held.paths)
        )
    };
    format!(
        "{why} Its reviewers approved it and the checks and CI passed on {}. Read the pull \
         request, then answer `{APPROVE}` to land commit {} as it is, or `reject` with what \
         should change, which the builder gets in a new round.",
        held.pr, held.approval.commit
    )
}

/// Whether the person's answer approves a held change: its first word is `approve` (or
/// `approved`), in any letter case and with any punctuation around it.
pub(super) fn approves(answer: &str) -> bool {
    let first = answer.split_whitespace().next().unwrap_or_default();
    let word: String = first
        .chars()
        .filter(|c| c.is_alphabetic())
        .collect::<String>()
        .to_lowercase();
    word == APPROVE || word == "approved"
}

/// The change the person approved at the safety boundary, from item `number`'s events, with the
/// round it was held in: the latest escalation held a change there, the person (not the arbiter)
/// answered it with an approval, and no round, escalation or landing of the item came since.
/// Checks on Paja's own merge of the default branch into it, at the turn to land, move the
/// approval to that merge, so a run stopped there still lands it; checks on any other commit take
/// it back. None otherwise: a rejection, like any answer, sends the item back to its builder.
pub(super) fn approved(events: &[Event], repo: &str, number: u64) -> Option<(u32, Held)> {
    let mut held: Option<(u32, Held)> = None;
    let mut approved: Option<(u32, Held)> = None;
    for event in jono::item_events(events, repo, number) {
        match RunEvent::read(event) {
            Some(RunEvent::Escalated(escalated)) => {
                let round = escalated.rounds;
                held = escalated.boundary.map(|held| (round, held));
                approved = None;
            }
            Some(RunEvent::Checked(checked)) => {
                if let Some((_, change)) = &mut approved {
                    if checked.landing {
                        change.approval.commit = checked.commit;
                        change.base = checked.base.unwrap_or_default();
                    } else if checked.commit != change.approval.commit {
                        approved = None;
                    }
                }
            }
            Some(RunEvent::Round(_) | RunEvent::Landed(_)) => {
                held = None;
                approved = None;
            }
            Some(_) => {}
            None => {
                if let Ok(Some(WorkEvent::Answered(answered))) = WorkEvent::read(event) {
                    let answer = answered.answer;
                    approved = held
                        .take()
                        .filter(|_| answer.by.is_none() && approves(&answer.answer));
                }
            }
        }
    }
    approved
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{approved, approves};
    use crate::events::Event;

    fn event(seq: u64, kind: &str, data: serde_json::Value) -> Event {
        let mut data = data;
        data["repo"] = json!("o/r");
        data["number"] = json!(5);
        Event {
            v: 1,
            seq,
            ts_ms: 0,
            kind: kind.into(),
            data,
        }
    }

    fn held() -> Event {
        event(
            2,
            crate::run::EV_ESCALATED,
            json!({"rounds": 1, "boundary": {"paths": ["src/hook.rs"], "pr": "u/1", "base": "b1",
                "approval": {"reviewed": "c1", "commit": "c1", "reviewers": 2, "findings": []}}}),
        )
    }

    fn answered(seq: u64, text: &str) -> Event {
        event(seq, crate::jono::EV_ANSWERED, json!({"answer": text}))
    }

    #[test]
    fn an_answer_approves_only_when_it_starts_with_approve() {
        for yes in [
            "approve",
            "Approve.",
            "`approve`",
            "approved, thanks",
            "APPROVE it",
        ] {
            assert!(approves(yes), "{yes}");
        }
        for no in [
            "reject",
            "reject: keep the hook strict",
            "I don't approve",
            "",
            "ok",
        ] {
            assert!(!approves(no), "{no}");
        }
    }

    #[test]
    fn the_person_s_approval_of_a_held_change_is_read_from_the_log() {
        let events = vec![held(), answered(3, "approve")];
        let (round, found) = approved(&events, "o/r", 5).expect("approved");
        assert_eq!(round, 1);
        assert_eq!(found.approval.commit, "c1");
        assert_eq!(found.paths, ["src/hook.rs"]);
        // Another item's log says nothing about this one.
        assert!(approved(&events, "o/r", 6).is_none());
    }

    #[test]
    fn the_approval_follows_paja_s_own_merge_at_the_turn_to_land_and_nothing_else() {
        let checked = |commit: &str, landing: bool| {
            event(
                4,
                crate::run::EV_CHECKED,
                json!({"round": 1, "commit": commit, "base": "b2", "landing": landing}),
            )
        };
        let after = |event: Event| approved(&[held(), answered(3, "approve"), event], "o/r", 5);
        let (_, merged) = after(checked("m1", true)).expect("still approved");
        assert_eq!(
            (merged.approval.commit.as_str(), merged.base.as_str()),
            ("m1", "b2")
        );
        assert!(after(checked("c1", false)).is_some());
        assert!(after(checked("other", false)).is_none());
    }

    #[test]
    fn a_rejection_the_arbiter_or_a_later_round_leaves_no_approval() {
        assert!(approved(&[held(), answered(3, "reject: no")], "o/r", 5).is_none());
        let by_arbiter = event(
            3,
            crate::jono::EV_ANSWERED,
            json!({"answer": "approve", "by": "arbiter"}),
        );
        assert!(approved(&[held(), by_arbiter], "o/r", 5).is_none());
        let round = event(
            4,
            crate::run::EV_ROUND,
            json!({"round": 1, "verdict": "conflict"}),
        );
        assert!(approved(&[held(), answered(3, "approve"), round], "o/r", 5).is_none());
        // An answer to an escalation that held nothing approves nothing.
        let plain = event(2, crate::run::EV_ESCALATED, json!({"rounds": 1}));
        assert!(approved(&[plain, answered(3, "approve")], "o/r", 5).is_none());
        // A second answer doesn't approve the same hold again.
        let twice = [held(), answered(3, "reject"), answered(4, "approve")];
        assert!(approved(&twice, "o/r", 5).is_none());
    }
}
