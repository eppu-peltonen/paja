//! An item's environment change: the checks can't run because the project's environment files
//! (`.paja/setup` and the CI workflow's toolchain version, both read from the default branch)
//! install the wrong toolchain. The builder says so with a line of its own, and the run makes
//! that change itself instead of asking the person to edit files. This module owns the line's
//! format, what the builder is told about it, and the question the run settles it by.

/// How the builder says the checks can't run because the environment installs the wrong
/// toolchain: a line of its final message starting with this, followed by what the checks need.
const NEED: &str = "PAJA-ENVIRONMENT:";

/// What the builder is told about an environment that installs the wrong toolchain.
pub(super) const BUILDER_TELLS: &str = "When the checks can't run because the project's \
     environment installs the wrong toolchain (`.paja/setup` or the CI workflow installs another \
     version than the project needs, such as an older SDK than `global.json` pins), don't work \
     around it, don't edit those files and don't ask the person: commit what works, and end \
     your final message with a line that starts with `PAJA-ENVIRONMENT:` followed by the \
     toolchain and version the checks need and where the project pins it. Paja then changes \
     the setup script and the CI toolchain version itself, on the default branch, and the run \
     goes on once that change is there.";

/// What the builder's final message `text` says the checks need from the environment, when it
/// has a [`NEED`] line.
pub(super) fn need_in(text: &str) -> Option<String> {
    let start = text
        .match_indices(NEED)
        .find(|(at, _)| *at == 0 || text[..*at].ends_with('\n'))?
        .0;
    let rest = &text[start + NEED.len()..];
    let need = rest.lines().next().unwrap_or_default().trim();
    (!need.is_empty()).then(|| need.to_string())
}

/// The escalation an environment change is settled by: a technical question for the arbiter,
/// which answers it, never one the person is asked to edit files for.
pub(super) fn question(need: &str) -> String {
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
    use super::*;

    #[test]
    fn the_need_is_the_rest_of_its_own_line() {
        let text = "Committed the solver.\nPAJA-ENVIRONMENT: the .NET 11 SDK, pinned in \
                    global.json\nLeft: nothing";
        assert_eq!(
            need_in(text).as_deref(),
            Some("the .NET 11 SDK, pinned in global.json")
        );
        assert_eq!(need_in("No PAJA-ENVIRONMENT: here"), None);
        assert_eq!(need_in("PAJA-ENVIRONMENT:   \nmore"), None);
    }

    #[test]
    fn the_question_never_asks_the_person_to_edit_files() {
        let text = question("the .NET 11 SDK");
        assert!(text.contains("the .NET 11 SDK") && text.contains("never the person's"));
        assert!(BUILDER_TELLS.contains("`PAJA-ENVIRONMENT:`"));
    }
}
