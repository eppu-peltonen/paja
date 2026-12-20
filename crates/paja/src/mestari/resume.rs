//! Resuming: where a run that stopped left an item, rebuilt from the item's events, and the
//! state the next run of it starts from.

use anyhow::Result;

use super::{
    boundary, progress, untouched_at, Approval, Carried, CheckedAt, Finding, ItemRun, Prior,
    RoundVerdict, RunState, EV_CHECKED, EV_ESCALATED, EV_LANDED, EV_ROUND,
};
use crate::jono;

/// The state a run starts from: round 1 with nothing carried, or, for a run that stopped
/// (`point`), the round it was cut off in, with what that round had when its environment was
/// kept.
pub(super) fn resume(
    point: Option<ResumePoint>,
    ctx: &ItemRun,
    base: &str,
    carried: Option<Carried>,
) -> Result<RunState> {
    let mut state = RunState::new(base, &ctx.config.target.branch);
    state.carried = carried;
    if approved_by_person(&mut state, ctx)? {
        return Ok(state);
    }
    let Some(point) = point else {
        return Ok(state);
    };
    let number = ctx.item.number;
    state.start = point.round;
    state.merge_rounds = point.merge_rounds;
    let (start, limit) = (state.start, state.round_limit());
    if !ctx.kept {
        // The branch is made again, so nothing an earlier round had carries over, but the
        // rounds it spent still count: the cap holds across runs that lose their environment.
        // Past the cap, no round runs: the escalation quotes the last round's feedback.
        if start > limit {
            state.feedback = point.feedback;
        }
        if start > 1 {
            progress(&format!(
                "resuming #{number} in round {start} on a new branch: the earlier rounds' work \
                 wasn't kept, but they count toward the cap of {limit} rounds"
            ));
        }
        return Ok(state);
    }
    state.feedback = point.feedback;
    // With a prior, the earlier outside findings are its `follow_ups`; without, `noted`. They
    // go in `follow_ups` either way: a round that drops the prior and ends before a review
    // (a turn limit, say) records its `next.noted` from there.
    state.follow_ups = match &point.prior {
        Some(p) => p.follow_ups.clone(),
        None => point.noted,
    };
    state.prior = point.prior;
    state.reuse = point.checked;
    // The approval holds only for the very commit it approved, untouched since.
    if let (Some(approval), Some(at)) = (point.approved, &state.reuse) {
        if approval.commit == at.commit && untouched_at(ctx.vcs, &at.commit)? {
            state.follow_ups = approval.findings.clone();
            // The approval settled the blockers of the rounds before it: a fix after the
            // default branch is merged in reads the whole change, as at the turn to land.
            state.prior = None;
            state.approved = Some(approval);
        }
    }
    let was = match (&state.reuse, &state.prior, &state.approved) {
        (_, _, Some(approval)) => format!(
            "the review approved {}, which was waiting to land",
            short(&approval.reviewed)
        ),
        (Some(at), _, _) => format!("the review of {} was interrupted", short(&at.commit)),
        (None, Some(p), _) => format!(
            "the fix for the review of {} was interrupted",
            short(&p.reviewed)
        ),
        (None, None, _) if start > 1 => format!("{} before it", point.stopped_in),
        (None, None, _) => "the build was interrupted".to_string(),
    };
    progress(&format!("resuming #{number} in round {start}: {was}"));
    Ok(state)
}

/// A change the person approved when it was held goes on to land without being built or
/// reviewed again, on the condition an earlier approval holds by: the branch is still at the very
/// commit approved, untouched since. True when it does; when the branch moved, the approval is
/// void and the run starts over.
fn approved_by_person(state: &mut RunState, ctx: &ItemRun) -> Result<bool> {
    let events = ctx.home.events().read_all()?;
    let (repo, number) = (&ctx.item.repo, ctx.item.number);
    let Some((round, held)) = boundary::approved(&events, repo, number) else {
        return Ok(false);
    };
    let commit = held.approval.commit.clone();
    let at = if held.paths.is_empty() {
        ""
    } else {
        " at the safety boundary"
    };
    if !(ctx.kept && untouched_at(ctx.vcs, &commit)?) {
        progress(&format!(
            "#{number}: the person approved {}{at}, but the branch moved \
             since, so the approval no longer holds; starting a new round",
            short(&commit)
        ));
        return Ok(false);
    }
    progress(&format!(
        "#{number}: the person approved {}{at}; landing it without building \
         or reviewing it again",
        short(&commit)
    ));
    ctx.vcs.approve_as_owner(&commit, !held.paths.is_empty())?;
    // It lands in the round it was held in, so the run's record and the round cap go on.
    state.start = round.max(1);
    state.merge_rounds = held.merge_rounds;
    state.follow_ups = held.approval.findings.clone();
    // Landing it skips the review, so no reviewer needs to hear of a repeated check.
    state.reuse = Some(CheckedAt {
        commit,
        base: held.base,
        repeated: None,
    });
    state.approved = Some(held.approval);
    state.person_approved = true;
    Ok(true)
}

/// Where a run that stopped left an item, rebuilt from the item's events.
pub(super) struct ResumePoint {
    /// The round to go on in: the one that was cut off.
    pub(super) round: u32,
    /// What the builder is asked to address in it.
    pub(super) feedback: String,
    pub(super) prior: Option<Prior>,
    /// With no `prior`, the findings outside the change an earlier review noted.
    pub(super) noted: Vec<Finding>,
    /// Where the checks passed in that round.
    pub(super) checked: Option<CheckedAt>,
    /// The round's review approved the change, as [`Approval::commit`] stands.
    pub(super) approved: Option<Approval>,
    /// Where the run left off, in words.
    pub(super) stopped_in: String,
    /// How many of its rounds went back to the builder for a conflict with the default branch
    /// ([`RunState::merge_rounds`](super::RunState)).
    pub(super) merge_rounds: u32,
}

/// The resume point of an item whose run stopped: every run event of the item since it was
/// last queued, claimed or answered counts, not only the last run's, so an item that is
/// interrupted again before it records a round keeps its round count and its blockers.
pub(super) fn resume_point(
    events: &[crate::events::Event],
    repo: &str,
    number: u64,
) -> ResumePoint {
    let mut point = ResumePoint {
        round: 1,
        feedback: String::new(),
        prior: None,
        noted: Vec::new(),
        checked: None,
        approved: None,
        stopped_in: String::new(),
        merge_rounds: 0,
    };
    for event in jono::item_events(events, repo, number) {
        let data = &event.data;
        match event.kind.as_str() {
            jono::EV_STATUS | jono::EV_ANSWERED | jono::EV_REOPENED | EV_LANDED | EV_ESCALATED => {
                point = ResumePoint {
                    round: 1,
                    feedback: String::new(),
                    prior: None,
                    noted: Vec::new(),
                    checked: None,
                    approved: None,
                    stopped_in: String::new(),
                    merge_rounds: 0,
                };
            }
            EV_ROUND => {
                let round = data["round"].as_u64().unwrap_or(0) as u32;
                match data.get("next").filter(|n| n.is_object()) {
                    Some(next) => {
                        point.round = round + 1;
                        point.merge_rounds += u32::from(back_for_a_conflict(event));
                        point.feedback = next["feedback"].as_str().unwrap_or_default().to_string();
                        point.prior = serde_json::from_value(next["prior"].clone()).ok();
                        point.noted =
                            serde_json::from_value(next["noted"].clone()).unwrap_or_default();
                        point.checked = None;
                        point.approved = None;
                        point.stopped_in = format!(
                            "round {round} ended with {}",
                            data["verdict"].as_str().unwrap_or("no verdict")
                        );
                    }
                    None => {
                        point.round = point.round.max(round);
                        // A review that ended the round (it records `noted`) says whether
                        // every reviewer approved: a later one that didn't (a split, an
                        // escalation) takes back an earlier approval. A stop or an error records
                        // no `noted` and leaves it; a new round, a fresh start or checks on
                        // another commit take it back too.
                        if data["noted"].is_array() {
                            point.approved = serde_json::from_value(data["approved"].clone()).ok();
                        }
                        // A round that ended approved names the latest outside findings, newer
                        // than what the round before it handed on, even when there are none. A
                        // round recorded without the field (a stop, an error, an older log)
                        // leaves the earlier ones.
                        if let Ok(noted) =
                            serde_json::from_value::<Vec<Finding>>(data["noted"].clone())
                        {
                            if let Some(prior) = &mut point.prior {
                                prior.follow_ups = noted.clone();
                            }
                            point.noted = noted;
                        }
                    }
                }
            }
            EV_CHECKED if data["round"].as_u64() == Some(point.round as u64) => {
                if let (Some(commit), Some(base)) = (data["commit"].as_str(), data["base"].as_str())
                {
                    // No `repeated` (an older log, or checks that passed the first time): none
                    // was repeated.
                    point.checked = Some(CheckedAt {
                        commit: commit.to_string(),
                        base: base.to_string(),
                        repeated: serde_json::from_value(data["repeated"].clone()).ok(),
                    });
                    // Checks on Paja's own merge of the approved change (`landing`) move the
                    // approval to it; checks on any other commit mean the approved one was
                    // built on, so it no longer holds.
                    if let Some(approval) = &mut point.approved {
                        if data["landing"] == true {
                            approval.commit = commit.to_string();
                        } else if approval.commit != commit {
                            point.approved = None;
                        }
                    }
                }
            }
            _ => {}
        }
    }
    point
}

/// How many rounds of item `number` went back to the builder for a conflict since it was last
/// queued, answered or reopened, kept after its runs landed or escalated, unlike
/// [`ResumePoint::merge_rounds`]. With `from`, the `seq` of a run's `run.started`: the most that
/// run reached, counting the runs it resumed, though an answer since has started the count over.
pub(super) fn merge_rounds_reached(
    events: &[crate::events::Event],
    repo: &str,
    number: u64,
    from: Option<u64>,
) -> u32 {
    let (mut count, mut peak) = (0, 0);
    for event in jono::item_events(events, repo, number) {
        match event.kind.as_str() {
            jono::EV_ANSWERED | jono::EV_REOPENED => count = 0,
            jono::EV_STATUS if event.data["status"] == "queued" => count = 0,
            _ if back_for_a_conflict(event) => count += 1,
            _ => {}
        }
        if from.is_some_and(|seq| event.seq >= seq) {
            peak = peak.max(count);
        }
    }
    if from.is_some() {
        peak
    } else {
        count
    }
}

/// Whether `event` is a `run.round` that went back to the builder for a conflict with the
/// default branch, which raises the run's round limit.
fn back_for_a_conflict(event: &crate::events::Event) -> bool {
    let data = &event.data;
    event.kind == EV_ROUND
        && data.get("next").is_some_and(|next| next.is_object())
        && RoundVerdict::read(data) == Some(RoundVerdict::Conflict)
}

/// The first characters of a commit id, to name it in a progress line.
fn short(commit: &str) -> &str {
    commit.get(..7).unwrap_or(commit)
}
