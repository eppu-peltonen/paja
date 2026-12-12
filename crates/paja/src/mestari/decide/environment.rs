//! The rule for a build that found the environment installs the wrong toolchain: the run makes
//! the environment change itself, a few times at most, and past that the arbiter settles it. The
//! person is never asked to edit the environment files.

use super::{Escalation, RoundEnd, RoundVerdict, Then};

/// The most environment changes runs make for one item: a change that didn't make the checks
/// run is the arbiter's to settle, so an item never loops through environment changes.
pub(in crate::mestari) const ENVIRONMENT_CHANGES: u32 = 2;

/// What follows a build that says the checks `need` another toolchain, when runs made `made`
/// environment changes for the item before.
pub(super) fn change(need: String, made: u32) -> Then {
    if made < ENVIRONMENT_CHANGES {
        return Then::Environment(need);
    }
    Then::Escalate(Escalation {
        question: crate::mestari::land::environment::question(&need),
        quoted: String::new(),
        context: String::new(),
        end: RoundEnd::Ended {
            verdict: RoundVerdict::Question,
            detail: need,
        },
    })
}
