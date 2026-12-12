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

/// The setup script's path, as the sandbox reads it from the default branch.
const SETUP: &str = crate::sandbox::SETUP_FILE;

/// Where the CI workflows are.
const WORKFLOWS: &str = ".github/workflows/";

/// One CI toolchain version an environment change sets: in workflow `file`, the version `from`
/// on a line that names a version becomes `to`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub(super) struct CiVersion {
    pub(super) file: String,
    pub(super) from: String,
    pub(super) to: String,
}

/// An environment change as proposed: a whole new setup script, and the CI versions it sets.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub(super) struct Proposal {
    pub(super) setup: String,
    #[serde(default)]
    pub(super) ci: Vec<CiVersion>,
}

/// Whether `text` is a plain toolchain version (`11.0.x`, `8.0.404`, `1.86`), nothing more.
fn is_version(text: &str) -> bool {
    !text.is_empty()
        && text.len() <= 32
        && text.starts_with(|c: char| c.is_ascii_digit())
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || ".-+*".contains(c))
}

/// The files `proposal` changes, each with its new text, given the default branch's
/// `workflows` (path and text): the setup script, and each workflow whose version lines it sets.
/// Refused, with what is wrong, when it would change anything else: a CI edit outside
/// [`WORKFLOWS`], a value that isn't a plain version, or a `from` that isn't on exactly one line
/// naming a version.
pub(super) fn edits(
    proposal: &Proposal,
    workflows: &[(String, String)],
) -> Result<Vec<(String, String)>, String> {
    let script = proposal.setup.trim().replace("\r\n", "\n");
    if script.is_empty() || script.contains('\0') {
        return Err("the setup script is empty or holds a NUL".into());
    }
    let mut out = vec![(SETUP.to_string(), format!("{script}\n"))];
    for edit in &proposal.ci {
        if !edit.file.starts_with(WORKFLOWS) || edit.file.contains("..") {
            return Err(format!("{} is not a CI workflow", edit.file));
        }
        if !is_version(&edit.from) || !is_version(&edit.to) {
            return Err(format!("{:?} or {:?} is not a version", edit.from, edit.to));
        }
        let at = out.iter().position(|(path, _)| *path == edit.file);
        let text = match at {
            Some(at) => out[at].1.clone(),
            None => workflows
                .iter()
                .find(|(path, _)| *path == edit.file)
                .map(|(_, text)| text.clone())
                .ok_or_else(|| format!("{} is not on the default branch", edit.file))?,
        };
        let names = |line: &str| line.to_ascii_lowercase().contains("version");
        let hits: Vec<usize> = text
            .lines()
            .enumerate()
            .filter(|(_, line)| names(line) && line.matches(edit.from.as_str()).count() == 1)
            .map(|(i, _)| i)
            .collect();
        let [line] = hits[..] else {
            return Err(format!(
                "{:?} is on {} version lines of {}, not one",
                edit.from,
                hits.len(),
                edit.file
            ));
        };
        let changed: Vec<String> = text
            .split('\n')
            .enumerate()
            .map(|(i, l)| match i == line {
                true => l.replacen(edit.from.as_str(), &edit.to, 1),
                false => l.to_string(),
            })
            .collect();
        let changed = changed.join("\n");
        match at {
            Some(at) => out[at].1 = changed,
            None => out.push((edit.file.clone(), changed)),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ci(file: &str, from: &str, to: &str) -> CiVersion {
        CiVersion {
            file: file.into(),
            from: from.into(),
            to: to.into(),
        }
    }

    #[test]
    fn an_environment_change_sets_the_setup_and_ci_versions_and_nothing_else() {
        let flow = ".github/workflows/paja.yml";
        let text = "steps:\n  - uses: actions/setup-dotnet@v4\n    with:\n      dotnet-version: \
                    8.0.x\n  - run: dotnet test --tl 8.0.x\n";
        let workflows = vec![(flow.to_string(), text.to_string())];
        let proposal = Proposal {
            setup: "set -e\r\necho 11\r\n".into(),
            ci: vec![ci(flow, "8.0.x", "11.0.x")],
        };
        let out = edits(&proposal, &workflows).unwrap();
        assert_eq!(out[0], (SETUP.to_string(), "set -e\necho 11\n".to_string()));
        assert_eq!(out[1].0, flow);
        assert!(out[1].1.contains("dotnet-version: 11.0.x"), "{}", out[1].1);
        // The run line names no version, so it is left alone.
        assert!(out[1].1.contains("--tl 8.0.x"), "{}", out[1].1);

        for (edit, why) in [
            (
                ci(".github/actions/x.yml", "8.0.x", "11.0.x"),
                "not a CI workflow",
            ),
            (ci(flow, "8.0.x", "11; curl x"), "not a version"),
            (ci(flow, "9.0.x", "11.0.x"), "on 0 version lines"),
            (
                ci(".github/workflows/other.yml", "8.0.x", "11"),
                "not on the default",
            ),
        ] {
            let proposal = Proposal {
                setup: "set -e".into(),
                ci: vec![edit],
            };
            let error = edits(&proposal, &workflows).unwrap_err();
            assert!(error.contains(why), "{error}");
        }
        let empty = Proposal {
            setup: " \n".into(),
            ci: Vec::new(),
        };
        assert!(edits(&empty, &workflows).is_err());
    }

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
