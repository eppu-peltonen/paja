//! The programs an agent may run besides local git: `.paja/commands` on the default branch, and
//! how Mestari passes the list to the hook (`--programs`).

use anyhow::{bail, Result};

/// Where the project names the programs its agents may run, read from the default branch.
pub const COMMANDS_FILE: &str = ".paja/commands";

/// The programs `.paja/commands` allows: the builder (build and fix roles) gets every line,
/// reviewers only the `review <program>` lines.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Commands {
    pub builder: Vec<String>,
    pub reviewer: Vec<String>,
}

impl Commands {
    /// Parse the file's text, `None` when it is missing: then the list is `cargo` for every
    /// role, as it was before the file existed.
    pub fn parse(text: Option<&str>) -> Result<Commands> {
        Self::parse_in(text, COMMANDS_FILE)
    }

    /// [`Commands::parse`] of the file at `path` (`.leima/commands`, say), which its errors name.
    pub fn parse_in(text: Option<&str>, path: &str) -> Result<Commands> {
        let Some(text) = text else {
            return Ok(Commands {
                builder: vec!["cargo".into()],
                reviewer: vec!["cargo".into()],
            });
        };
        let (mut builder, mut reviewer) = (Vec::new(), Vec::new());
        let mut seen = std::collections::HashSet::new();
        for line in text.lines().map(str::trim) {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let words: Vec<&str> = line.split_whitespace().collect();
            let (review, name) = match words.as_slice() {
                ["review", name] => (true, *name),
                // `review` alone is a role with no program, not a program named review.
                [name] if *name != "review" => (false, *name),
                _ => bail!(
                    "{path} line `{line}` is not `<program>` or `review <program>`; fix \
                     it on the default branch"
                ),
            };
            if !valid_program(name) {
                bail!(
                    "{path} names `{name}`, which is not a plain program name (letters, \
                     digits, `_`, `-`, `.` or `+`); fix it on the default branch"
                );
            }
            if ["git", "cd", "pwd", "gh", "leima"].contains(&name) {
                bail!(
                    "{path} line `{line}` has no effect: the hook has its own rules for \
                     `{name}`; remove the line from the default branch"
                );
            }
            if !seen.insert((review, name)) {
                bail!(
                    "{path} line `{line}` is listed twice; remove the repeat from the \
                     default branch"
                );
            }
            builder.push(name.to_string());
            if review {
                reviewer.push(name.to_string());
            }
        }
        Ok(Commands { builder, reviewer })
    }
}

/// A bare program name: no path, no option, nothing a shell reads specially.
pub(super) fn valid_program(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['-', '.'])
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-.+".contains(c))
}

/// How a list of programs travels on the hook's command line: comma-terminated, so an empty
/// list (`,`) is told apart from a missing one.
pub fn encode_programs(programs: &[String]) -> String {
    let mut text: String = programs.iter().map(|p| format!("{p},")).collect();
    if text.is_empty() {
        text.push(',');
    }
    text
}

pub(super) fn decode_programs(text: &str) -> Result<Vec<String>> {
    if !text.ends_with(',') {
        bail!("`--programs {text}` is not a list Mestari wrote (comma-terminated)");
    }
    let programs: Vec<String> = text
        .split(',')
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect();
    if let Some(bad) = programs.iter().find(|p| !valid_program(p)) {
        bail!("`--programs` holds `{bad}`, which is not a plain program name");
    }
    Ok(programs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn a_missing_file_lists_cargo_for_every_role() {
        let c = Commands::parse(None).unwrap();
        assert_eq!(c.builder, words(&["cargo"]));
        assert_eq!(c.reviewer, words(&["cargo"]));
    }

    #[test]
    fn review_lines_are_for_reviewers_too_and_comments_are_skipped() {
        let c = Commands::parse(Some("# tools\nnpm\n\n  review node \npytest\n")).unwrap();
        assert_eq!(c.builder, words(&["npm", "node", "pytest"]));
        assert_eq!(c.reviewer, words(&["node"]));
    }

    #[test]
    fn odd_lines_are_errors_that_name_the_file() {
        for bad in [
            "npm test",
            "review",
            "./npm",
            "-x",
            "a;b",
            "review a b",
            "$(x)",
            "git",
            "cd",
            "review pwd",
            "npm\nnpm",
            "review node\nreview node",
        ] {
            let why = Commands::parse(Some(bad)).unwrap_err().to_string();
            assert!(why.contains(".paja/commands"), "{bad}: {why}");
        }
        // The same program for the builder and again for reviewers is two different lines.
        assert!(Commands::parse(Some("node\nreview node")).is_ok());
    }

    #[test]
    fn programs_travel_comma_terminated_and_a_bare_list_is_refused() {
        let list = words(&["cargo", "npm"]);
        assert_eq!(decode_programs(&encode_programs(&list)).unwrap(), list);
        assert!(decode_programs(&encode_programs(&[])).unwrap().is_empty());
        assert!(decode_programs("cargo").is_err());
        assert!(decode_programs("a/b,").is_err());
    }

    #[test]
    fn an_empty_programs_list_is_not_one_mestari_wrote() {
        // That the hook then blocks every call is proved end to end by the smoke test
        // `a_hook_without_mestaris_list_blocks_everything`.
        assert!(decode_programs("").is_err());
    }
}
