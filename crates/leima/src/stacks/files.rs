//! The text of each file of the standard, from the stacks found: what `leima init` writes and
//! `paja init` proposes. Each file's first line says what reads it; a file the table found
//! nothing for says what to fill in.

use crate::kaava::{File, Folder};

/// What the standard's files are written from: every stack's entries, in order, each once.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Found {
    pub checks: Vec<String>,
    pub commands: Vec<String>,
    /// High-risk paths; the protected names are added after them.
    pub high_risk: Vec<String>,
    pub protected: Vec<String>,
}

impl Found {
    /// Every stack's entries, each once.
    pub fn of(stacks: &[super::Stack]) -> Found {
        let mut found = Found::default();
        for stack in stacks {
            extend(&mut found.checks, &stack.checks);
            extend(&mut found.commands, &stack.commands);
            extend(&mut found.high_risk, &stack.high_risk);
            extend(&mut found.protected, &stack.protected);
        }
        found
    }
}

fn extend(list: &mut Vec<String>, items: &[String]) {
    for item in items {
        if !list.contains(item) {
            list.push(item.clone());
        }
    }
}

/// The checks file: one shell command per line.
pub fn checks_file(checks: &[String]) -> String {
    let mut text = String::from(
        "# Vasara's checks, which `leima check` reads from the default branch, never from the\n\
         # branch under review: one shell command per line, each run from the top of the tree.\n",
    );
    if checks.is_empty() {
        text.push_str(
            "# No checks the built-in table knows were found for this repository. Fill in the\n\
             # commands that must pass before a change lands, one per line, for example:\n\
             # make test\n",
        );
    }
    for check in checks {
        text.push_str(check);
        text.push('\n');
    }
    text
}

/// The formatters and linters recognised in a check command: cheap enough to run each time a
/// session stops. Not `go vet`, which builds and type-checks every package.
const QUICK_TOOLS: [&str; 7] = [
    "cargo fmt",
    "cargo clippy",
    "run lint",
    "ruff check",
    "eslint",
    "prettier",
    "dotnet format",
];

/// Of `checks`, those that run a formatter or linter the table recognises.
pub fn quick(checks: &[String]) -> Vec<&str> {
    checks
        .iter()
        .map(String::as_str)
        .filter(|command| QUICK_TOOLS.iter().any(|tool| command.contains(tool)))
        .collect()
}

/// The quick checks file: the [`quick`] checks, which the stop hook runs each time a session
/// stops; with none, a comment saying what to fill in.
pub fn quick_file(checks: &[String], folder: Folder) -> String {
    let quick = quick(checks);
    let mut text = format!(
        "# The quick checks, which `leima check --quick` and the stop hook read from the default\n\
         # branch: the checks cheap enough to run each time a session stops, one per line; each\n\
         # is in {} too.\n",
        File::Checks.path_in(folder)
    );
    if quick.is_empty() {
        text.push_str(
            "# None the built-in table knows were found. Copy a fast check (a formatter or \
             linter) here, for example:\n# make lint\n",
        );
    }
    for command in quick {
        text.push_str(command);
        text.push('\n');
    }
    text
}

/// The commands file: each program for builders and reviewers alike.
pub fn commands_file(commands: &[String]) -> String {
    let mut text = String::from(
        "# The programs a session may run besides local git, which `leima hook` reads from the\n\
         # default branch, one per line. `review <program>` lets reviewers run it too.\n",
    );
    if commands.is_empty() {
        text.push_str(
            "# None the built-in table knows were found. List the build and test programs here, \
             for example:\n# make\n",
        );
    }
    for command in commands {
        text.push_str(&format!("{command}\nreview {command}\n"));
    }
    text
}

/// The paths every standard in `folder` guards: the standard itself, the repository's
/// instructions, the CI workflows and the harness's settings.
fn guarded(folder: Folder) -> [String; 4] {
    [
        format!("{}/", folder.name()),
        "CLAUDE.md".into(),
        ".github/".into(),
        ".claude/".into(),
    ]
}

/// The high-risk file: the standard's own paths, then each of `entries` once (a stack's paths,
/// then its protected names, so each protected name is high risk too).
pub fn high_risk_file<'a>(folder: Folder, entries: impl IntoIterator<Item = &'a str>) -> String {
    let mut text = String::from(
        "# Path prefixes that make a change high risk, which `leima status` and `leima land` read\n\
         # from the default branch: two independent reviewers must agree. An entry that is a\n\
         # single name (`.github/`, `CLAUDE.md`) also matches at any depth, in any letter case.\n",
    );
    let mut seen: Vec<String> = Vec::new();
    let mut add = |entry: &str| {
        let key = entry.trim_end_matches('/').to_string();
        if !seen.contains(&key) {
            seen.push(key);
            text.push_str(entry);
            text.push('\n');
        }
    };
    guarded(folder).iter().for_each(|entry| add(entry));
    entries.into_iter().for_each(add);
    text
}

/// The boundary file: the standard, the CI workflows and the harness's settings, which decide
/// what a session may do.
pub fn boundary_file(folder: Folder) -> String {
    let mut text = format!(
        "# The safety boundary, which `leima land` reads from the default branch: path prefixes,\n\
         # as in {}, of the files that decide what a session may do. A change touching one lands\n\
         # only with the owner's `leima approve --boundary`. Each is high risk too.\n",
        File::HighRisk.path_in(folder)
    );
    for entry in [
        format!("{}/", folder.name()),
        ".github/".into(),
        ".claude/".into(),
    ] {
        text.push_str(&entry);
        text.push('\n');
    }
    text
}

/// The protected file: each name once, whatever its letter case.
pub fn protected_file(names: &[String], folder: Folder) -> String {
    let mut text = format!(
        "# Names of files that only configure the checks (a linter, formatter, type checker or\n\
         # test runner), which `leima hook` reads from the default branch, one per line. A session\n\
         # never writes a file or directory of these names, at any depth, in any letter case;\n\
         # .git, .github, .claude and .gitattributes always count. List each in {} too.\n",
        File::HighRisk.path_in(folder)
    );
    let mut seen: Vec<&str> = Vec::new();
    for name in names {
        if !seen.iter().any(|s| s.eq_ignore_ascii_case(name)) {
            seen.push(name);
            text.push_str(name);
            text.push('\n');
        }
    }
    if seen.is_empty() {
        text.push_str(
            "# None the built-in table knows were found. Name the linter's own config file here, \
             for example:\n# .eslintrc.json\n",
        );
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stacks::detect;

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
            ("App.csproj", Some(".globalconfig"), &[".editorconfig"][..]),
        ] {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join(manifest), "{}").unwrap();
            if let Some(extra) = extra {
                std::fs::write(dir.path().join(extra), "").unwrap();
            }
            let found = Found::of(&detect(dir.path()));
            let text = protected_file(&found.protected, Folder::Leima);
            let names = crate::hook::parse_protected(Some(&text)).unwrap();
            assert_eq!(names.len(), standard.len() + usize::from(extra.is_some()));
            let entries = found.high_risk.iter().chain(&found.protected);
            let high_risk = high_risk_file(Folder::Leima, entries.map(String::as_str));
            for name in &names {
                assert!(
                    high_risk.lines().any(|l| l.trim_end_matches('/') == name),
                    "{manifest}: {name} is not high risk:\n{high_risk}"
                );
            }
        }
    }

    #[test]
    fn the_standard_guards_itself_the_workflows_and_the_settings() {
        let text = high_risk_file(Folder::Leima, [".github/", "Cargo.toml"]);
        let lines = crate::kaava::lines(&text);
        assert_eq!(
            lines,
            [".leima/", "CLAUDE.md", ".github/", ".claude/", "Cargo.toml"]
        );
        let boundary = crate::kaava::lines(&boundary_file(Folder::Paja));
        assert_eq!(boundary, [".paja/", ".github/", ".claude/"]);
        assert!(boundary.iter().all(|b| lines.contains(b) || b == ".paja/"));
    }

    #[test]
    fn nothing_found_leaves_the_commands_to_the_person_and_parses() {
        let found = Found::default();
        assert!(checks_file(&found.checks).contains("Fill in"));
        assert!(commands_file(&found.commands).contains("# make"));
        assert!(crate::kaava::lines(&checks_file(&[])).is_empty());
        let protected = protected_file(&[], Folder::Leima);
        assert!(crate::hook::parse_protected(Some(&protected))
            .unwrap()
            .is_empty());
        assert!(crate::kaava::lines(&quick_file(&[], Folder::Leima)).is_empty());
        assert!(quick(&[]).is_empty());
    }

    #[test]
    fn the_quick_checks_are_the_formatters_and_linters_the_table_recognises() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Cargo.toml"), "{}").unwrap();
        let found = Found::of(&detect(dir.path()));
        let text = quick_file(&found.checks, Folder::Leima);
        assert_eq!(
            crate::kaava::lines(&text),
            [
                "cargo fmt --all --check",
                "cargo clippy --all-targets -- -D warnings"
            ]
        );
    }
}
