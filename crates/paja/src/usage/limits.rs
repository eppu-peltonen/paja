//! How close each role's steps came to their turn limit, for `paja usage`: the steps that ended
//! within a tenth below it, and those that reached it.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::run::StepUsage;

/// How close one role's steps came to their turn limit: how many ended within a tenth below
/// it (`near`) and how many reached it (`hit`). Steps recorded without their limit don't count.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct TurnLimitUse {
    pub role: String,
    pub near: u64,
    pub hit: u64,
}

/// Where a step ended against its turn limit.
#[derive(Debug, PartialEq, Eq)]
enum AgainstCap {
    /// It reached the limit.
    Hit,
    /// It ended less than a tenth of the limit below it.
    Near,
    /// Further from it, or either figure is unknown.
    Clear,
}

fn against_cap(step: &StepUsage) -> AgainstCap {
    match (step.num_turns, step.max_turns) {
        (Some(turns), Some(cap)) if turns >= cap => AgainstCap::Hit,
        (Some(turns), Some(cap)) if 10 * (cap - turns) < cap => AgainstCap::Near,
        _ => AgainstCap::Clear,
    }
}

/// Each role's [`TurnLimitUse`], counted step by step.
#[derive(Default)]
pub(super) struct CapTally(BTreeMap<String, TurnLimitUse>);

impl CapTally {
    pub(super) fn add(&mut self, step: &StepUsage) {
        if step.max_turns.is_none() {
            return;
        }
        let role = step.role.clone().unwrap_or(step.step.clone());
        let slot = self.0.entry(role.clone()).or_insert_with(|| TurnLimitUse {
            role,
            ..TurnLimitUse::default()
        });
        match against_cap(step) {
            AgainstCap::Hit => slot.hit += 1,
            AgainstCap::Near => slot.near += 1,
            AgainstCap::Clear => {}
        }
    }

    /// Each role's counts, in role order.
    pub(super) fn into_list(self) -> Vec<TurnLimitUse> {
        self.0.into_values().collect()
    }
}

/// One line naming each role whose steps ended near or at their turn limit; None when none did.
pub(super) fn turn_limits_line(uses: &[TurnLimitUse]) -> Option<String> {
    let roles: Vec<String> = uses
        .iter()
        .filter(|u| u.near > 0 || u.hit > 0)
        .map(|u| format!("{} {} near, {} hit", u.role, u.near, u.hit))
        .collect();
    (!roles.is_empty()).then(|| format!("turn limits: {}", roles.join("; ")))
}
