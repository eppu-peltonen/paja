//! The text of the harness files `paja init` proposes from the stacks it found: `.paja/checks`,
//! `.paja/commands`, `.paja/high-risk` and `.paja/protected`.

use super::table::Stack;
use super::Detected;

pub(super) fn checks_file(d: &Detected) -> String {
    let mut text = String::from(
        "# Vasara's checks for Paja: one shell command per line. Mestari reads this file from main,\n\
         # never from the branch under review.\n",
    );
    if d.checks.is_empty() {
        text.push_str(
            "# Paja found no checks it knows for this repository. Fill in the commands that must\n\
             # pass before a change lands, one per line, for example:\n\
             # make test\n",
        );
    }
    for check in &d.checks {
        text.push_str(&check.command);
        text.push('\n');
    }
    text
}

pub(super) fn commands_file(d: &Detected) -> String {
    let mut text = String::from(
        "# Programs agents may run besides local git, one per line. `review <program>` lets reviewers run it too.\n",
    );
    if d.commands.is_empty() {
        text.push_str("# Paja found none it knows. List the build and test programs here, for example:\n# make\n");
    }
    for command in &d.commands {
        text.push_str(&format!("{command}\nreview {command}\n"));
    }
    text
}

/// Every stack's high-risk paths, then its protected names, so each protected name is high
/// risk too: in a sandbox, where the hook doesn't run, the reviewers guard those files.
pub(super) fn high_risk_file(stacks: &[Stack]) -> String {
    let mut text = String::from(
        "# Path prefixes that make a change high risk: two independent reviewers must agree.\n\
         # Read from main, never from the branch under review.\n\
         # An entry that is a single name (`.github/`, `CLAUDE.md`) also matches at any depth, in any\n\
         # letter case.\n\
         .paja/\nCLAUDE.md\n.github/\n.claude/\n",
    );
    let mut seen: Vec<&str> = Vec::new();
    let entries = stacks
        .iter()
        .flat_map(|s| s.high_risk.iter().chain(&s.protected));
    for entry in entries {
        if !seen.contains(&entry.trim_end_matches('/')) {
            seen.push(entry.trim_end_matches('/'));
            text.push_str(entry);
            text.push('\n');
        }
    }
    text
}

/// Every stack's protected names, each once whatever its letter case.
pub(super) fn protected_file(stacks: &[Stack]) -> String {
    let mut text = String::from(
        "# Names of files that only configure the checks (a linter, formatter, type checker or test\n\
         # runner), one per line. Agents never write a file or directory of these names, at any\n\
         # depth, in any letter case; .git, .github, .claude and .gitattributes always count.\n\
         # Read from main, never from the branch under review. List each in .paja/high-risk too.\n",
    );
    let mut seen: Vec<&str> = Vec::new();
    for name in stacks.iter().flat_map(|s| &s.protected) {
        if !seen.iter().any(|s| s.eq_ignore_ascii_case(name)) {
            seen.push(name);
            text.push_str(name);
            text.push('\n');
        }
    }
    if seen.is_empty() {
        text.push_str("# Paja found none it knows. Name the linter's own config file here, for example:\n# .eslintrc.json\n");
    }
    text
}

#[cfg(test)]
mod tests {
    use super::super::table::detect_stacks;
    use super::*;

    #[test]
    fn each_stack_protects_its_standard_names_and_those_it_has_and_all_are_high_risk() {
        let rust = &crate::hook::RUST_NAMES[..];
        for (manifest, extra, standard) in [
            ("Cargo.toml", None, rust),
            (
                "package.json",
                Some(".prettierrc"),
                &["eslint.config.js"][..],
            ),
            ("pyproject.toml", Some("mypy.ini"), &["ruff.toml"][..]),
            ("go.mod", Some(".golangci.yaml"), &[".golangci.yml"][..]),
        ] {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join(manifest), "{}").unwrap();
            if let Some(extra) = extra {
                std::fs::write(dir.path().join(extra), "").unwrap();
            }
            let stacks = detect_stacks(dir.path());
            let names = crate::hook::parse_protected(Some(&protected_file(&stacks))).unwrap();
            // The standard names, and of the others only the one the fixture has.
            assert_eq!(names.len(), standard.len() + usize::from(extra.is_some()));
            for name in &names {
                assert!(
                    standard.contains(&name.as_str()) || dir.path().join(name).is_file(),
                    "{manifest}: {name}"
                );
            }
            let high_risk = high_risk_file(&stacks);
            for name in &names {
                assert!(
                    high_risk
                        .lines()
                        .any(|line| line.trim_end_matches('/') == name),
                    "{manifest}: {name} is not high risk:\n{high_risk}"
                );
            }
        }
    }

    #[test]
    fn no_known_stack_protects_nothing_but_the_built_in_names() {
        let text = protected_file(&[]);
        assert!(crate::hook::parse_protected(Some(&text))
            .unwrap()
            .is_empty());
    }
}
