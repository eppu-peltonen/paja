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
        question: question(&need),
        quoted: String::new(),
        context: String::new(),
        end: RoundEnd::Ended {
            verdict: RoundVerdict::Question,
            detail: need,
        },
    })
}

/// The escalation an environment change is settled by: a technical question for the arbiter,
/// which answers it, never one the person is asked to edit files for.
pub(in crate::mestari) fn question(need: &str) -> String {
    format!(
        "The checks can't run because the project's environment installs the wrong toolchain. \
         The builder says the checks need: {need}\n\n\
         This is an environment change, never the person's to make by hand: the setup script \
         (`.paja/setup`) and the CI workflow's toolchain version on the default branch, and \
         nothing else. Say how the run goes on: the version to install, and what the builder \
         does until that change is on the default branch."
    )
}

#[cfg(test)]
mod tests {
    use super::question;
    use crate::mestari::builder::BUILDER_TELLS;

    #[test]
    fn the_question_never_asks_the_person_to_edit_files() {
        let text = question("the .NET 11 SDK");
        assert!(text.contains("the .NET 11 SDK") && text.contains("never the person's"));
        assert!(BUILDER_TELLS.contains("`PAJA-ENVIRONMENT:`"));
    }
}
