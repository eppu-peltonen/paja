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

/// The formatters and linters Paja recognises in a check command: cheap enough to run each time
/// a builder stops. Not `go vet`, which builds and type-checks every package.
const QUICK_TOOLS: [&str; 6] = [
    "cargo fmt",
    "cargo clippy",
    "run lint",
    "ruff check",
    "eslint",
    "prettier",
];

/// `.paja/quick`: the checks that run a formatter or linter Paja recognises, which the stop hook
/// runs each time a builder stops; `None` when there is none.
pub(super) fn quick_file(d: &Detected) -> Option<String> {
    let quick: Vec<&str> = d
        .checks
        .iter()
        .map(|check| check.command.as_str())
        .filter(|command| QUICK_TOOLS.iter().any(|tool| command.contains(tool)))
        .collect();
    if quick.is_empty() {
        return None;
    }
    let mut text = String::from(
        "# Paja's quick checks: the checks cheap enough to run each time a builder stops, one per\n\
         # line; each is in .paja/checks too. Mestari reads this file from main.\n",
    );
    for command in quick {
        text.push_str(command);
        text.push('\n');
    }
    Some(text)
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
    high_risk_listing(stacks, |_| true)
}

/// [`high_risk_file`] for a new project's skeleton, whose `files` (paths from its root) are
/// all there is: a stack's high-risk path no file in it matches is left out, so the list never
/// names what isn't there. Its protected names stay: they guard a file of that name made later.
pub(super) fn skeleton_high_risk_file(stacks: &[Stack], files: &[String]) -> String {
    // Matched as Paja matches a changed path against `.paja/high-risk`: one rule, Mestari's.
    high_risk_listing(stacks, |entry| {
        let entry = [entry.to_string()];
        files
            .iter()
            .any(|file| crate::mestari::is_high_risk(file, &entry))
    })
}

/// The `.paja/high-risk` text: Paja's own entries, then each stack entry `keep` takes, once.
fn high_risk_listing(stacks: &[Stack], keep: impl Fn(&str) -> bool) -> String {
    let mut text = String::from(
        "# Path prefixes that make a change high risk: two independent reviewers must agree.\n\
         # Read from main, never from the branch under review.\n\
         # An entry that is a single name (`.github/`, `CLAUDE.md`) also matches at any depth, in any\n\
         # letter case.\n\
         .paja/\nCLAUDE.md\n.github/\n.claude/\n",
    );
    let mut seen: Vec<&str> = Vec::new();
    // A protected name is a name at any depth, guarded whether or not a file has it yet.
    let paths = stacks
        .iter()
        .flat_map(|s| s.high_risk.iter().filter(|p| keep(p)));
    for entry in paths.chain(stacks.iter().flat_map(|s| &s.protected)) {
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
    use super::super::{detected, table::detect_stacks};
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

    #[test]
    fn a_skeletons_high_risk_list_names_only_paths_it_has() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), "{}").unwrap();
        let mut stacks = detect_stacks(dir.path());
        stacks[0].high_risk = vec![
            "Cargo.toml".into(),
            "Old.Solver/".into(),
            "src/Core/Core.csproj".into(),
            "Directory.Build.props".into(),
        ];
        let files = ["Cargo.toml".to_string(), "src/Core/Core.csproj".into()];
        let text = skeleton_high_risk_file(&stacks, &files);
        let lines: Vec<&str> = text.lines().collect();
        assert!(lines.contains(&"Cargo.toml") && lines.contains(&"src/Core/Core.csproj"));
        assert!(!text.contains("Old.Solver") && !text.contains("Directory.Build.props"));
        // Protected names stay, there or not.
        assert!(lines.contains(&crate::hook::RUST_NAMES[0]), "{text}");
        assert!(high_risk_file(&stacks).contains("Old.Solver/"));

        // Kept as Mestari matches a path: a single name that names `Core.csproj`, and a prefix
        // in another letter case.
        stacks[0].high_risk = vec!["Core".into(), "src/core/".into(), "Old.Solver/".into()];
        let files = ["Core.csproj".to_string(), "src/Core/Core.csproj".into()];
        let text = skeleton_high_risk_file(&stacks, &files);
        let lines: Vec<&str> = text.lines().collect();
        assert!(
            lines.contains(&"Core") && lines.contains(&"src/core/"),
            "{text}"
        );
        assert!(!text.contains("Old.Solver"), "{text}");
    }

    #[test]
    fn the_quick_checks_are_the_formatter_and_linter_paja_recognises() {
        let rust = tempfile::tempdir().unwrap();
        std::fs::write(rust.path().join("Cargo.toml"), "{}").unwrap();
        let text = quick_file(&detected(&detect_stacks(rust.path()))).unwrap();
        let commands = crate::mestari::quick_commands(&text);
        assert_eq!(
            commands,
            [
                "cargo fmt --all --check",
                "cargo clippy --all-targets -- -D warnings"
            ]
        );
        let none = tempfile::tempdir().unwrap();
        assert_eq!(quick_file(&detected(&detect_stacks(none.path()))), None);
    }
}
