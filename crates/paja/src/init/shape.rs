//! The `.paja/structure` `paja init` writes, from the stacks it found, and the debt the project
//! starts with by those rules. What each stack adds is a [`Shape`], kept with the stack's other
//! detection data in `table`.

use std::path::Path;

use anyhow::{bail, Result};
use serde::Serialize;

use super::STRUCTURE_FILE;
use crate::structure::{self, Finding, Judgement};

/// The line budget `paja init` gives source files. Loose on purpose: a tight number that is
/// wrong on day one would fail every item, and the ratchet holds the line from wherever the
/// project starts.
const BUDGET: usize = 1000;

/// A comment that turns a linter or type check off, and what to do instead.
pub(super) struct Suppression {
    /// A regex matched against one line.
    pub(super) pattern: &'static str,
    pub(super) fix: &'static str,
}

/// What one stack adds to `.paja/structure`, and the linter's limits its skeleton has.
pub(super) struct Shape {
    /// The endings of the stack's source file names, without the dot.
    pub(super) extensions: &'static [&'static str],
    pub(super) suppressions: &'static [Suppression],
    /// Where a source file keeps its own tests, when the stack keeps them there.
    pub(super) skip_from: Option<&'static str>,
    /// The linter's limits on function length, parameter count and complexity: each a file
    /// and the lines that set them there, as the stack's `--new` skeleton has them.
    pub(super) limits: &'static [(&'static str, &'static str)],
}

const HEADER: &str = "\
# Vasara's structure rules for Paja. Mestari reads this file from main, never from the branch
# under review. Each rule is a ratchet: what is already so on main passes while it doesn't get
# worse, and a change that makes it worse fails.
#
# file-lines <most lines> <path glob> [<path glob>...]   (the first matching glob decides)
# A file over its budget fails a change that adds it, takes it past the budget or makes it
# longer. The budget is loose on purpose; lower it as files get split by responsibility.
";

const FORBID: &str = "
# forbid <path glob> [!<path glob>...] <regex> -- <what to do instead>
# Counts the lines the regex matches in the files the glob matches; a change fails when the
# count over the whole tree rises. These start at main's count.
";

const NO_STACK: &str = "\
# Paja found no stack it knows here. Change `src/**` to where the source files are, and add a
# `forbid` rule for each comment that turns the linter off, for example:
# forbid src/** lint-disable -- fix what the linter reports instead of turning it off
";

/// `dir/**/*.ext`, or `**/*.ext` for the root. A folder a glob can't name is read as the root.
fn glob(dir: &str, extension: &str) -> String {
    let dir = dir.trim_matches('/');
    if matches!(dir, "" | ".") || dir.contains(char::is_whitespace) {
        format!("**/*.{extension}")
    } else {
        format!("{dir}/**/*.{extension}")
    }
}

/// `lines` joined, each once, in the order they first come.
fn distinct(lines: Vec<String>) -> String {
    let mut out: Vec<String> = Vec::new();
    for line in lines {
        if !out.contains(&line) {
            out.push(line);
        }
    }
    out.concat()
}

/// The text of `.paja/structure` for `stacks` (each its folder and its shape): a `file-lines`
/// budget for each stack's source files, a `forbid` rule for each of its suppression comments
/// and a `skip-from` line when a stack keeps tests in the source file. With no shape, the
/// `file-lines` rule alone, and a comment saying what to fill in.
pub(super) fn structure_file(stacks: &[(&str, &Shape)]) -> String {
    let mut text = String::from(HEADER);
    if stacks.is_empty() {
        text.push_str(NO_STACK);
        text.push_str(&format!("file-lines {BUDGET} src/**\n"));
        return text;
    }
    let mut budgets: Vec<String> = Vec::new();
    let mut forbids: Vec<String> = Vec::new();
    for (dir, shape) in stacks {
        let globs: Vec<String> = shape.extensions.iter().map(|e| glob(dir, e)).collect();
        budgets.push(format!("file-lines {BUDGET} {}\n", globs.join(" ")));
        for s in shape.suppressions {
            for extension in shape.extensions {
                let glob = glob(dir, extension);
                forbids.push(format!("forbid {glob} {} -- {}\n", s.pattern, s.fix));
            }
        }
    }
    text.push_str(&distinct(budgets));
    if !forbids.is_empty() {
        text.push_str(FORBID);
        text.push_str(&distinct(forbids));
    }
    if let Some(skip) = stacks.iter().find_map(|(_, s)| s.skip_from) {
        text.push_str(
            "\n# Lines from the first match to the end of a file are not judged by `forbid` (a \
             file's own tests).\n",
        );
        text.push_str(&format!("skip-from {skip}\n"));
    }
    text
}

/// The debt a project starts with by its new rules: what is already over them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Debt {
    /// Files over their line budget.
    pub over_budget: usize,
    /// Lines a `forbid` rule counts: the suppression comments.
    pub suppressions: usize,
}

fn debt(judgement: &Judgement) -> Debt {
    let mut debt = Debt::default();
    for finding in judgement.failed.iter().chain(&judgement.inherited) {
        match finding {
            Finding::File(_) => debt.over_budget += 1,
            Finding::Forbid(f) => debt.suppressions += f.count,
        }
    }
    debt
}

/// Judge `commit` in `repo` against `base` by the rules in `text`, as Mestari will once they are
/// on the default branch: every rule must pass by the ratchet. The debt is what they inherit.
pub(super) fn check(repo: &Path, text: &str, base: &str, commit: &str) -> Result<Debt> {
    let rules = leima::kaava::structure::parse(text, STRUCTURE_FILE, "the branch paja/init")?;
    let judgement = structure::check_commit(repo, &rules, base, commit)?;
    if !judgement.failed.is_empty() {
        bail!(
            "the {} `paja init` wrote fails on its own commit:\n{}\nfix the file on the branch \
             by hand, or report this as a bug in Paja",
            STRUCTURE_FILE,
            structure::feedback(&judgement, STRUCTURE_FILE, base)
        );
    }
    Ok(debt(&judgement))
}

/// What the pull request says about the rules: the debt they start with and the linter's
/// limits Paja would add, which it leaves to the person on a project that has code.
pub(super) fn summary(debt: Option<Debt>, shapes: &[&Shape]) -> String {
    let mut text = String::new();
    if let Some(debt) = debt {
        text.push_str(&format!(
            "\n\n`{}` starts from what is here: {} file(s) over the line budget and {} \
             suppression comment(s), the debt the project starts with. Each rule passes while \
             that doesn't grow; lower the budgets as files get split.",
            STRUCTURE_FILE, debt.over_budget, debt.suppressions
        ));
    }
    let limits: Vec<&(&str, &str)> = shapes.iter().flat_map(|s| s.limits.iter()).collect();
    if !limits.is_empty() {
        text.push_str(
            "\n\nThe linter's limits on function length, parameter count and complexity that a \
             new project gets, which this pull request leaves out of the linter's configuration \
             (add them when the code is ready for them):\n",
        );
        for (file, lines) in limits {
            // Embedded templates may have CRLF endings (a Windows checkout).
            let lines = lines.replace("\r\n", "\n");
            text.push_str(&format!("\n`{file}`:\n\n```\n{lines}```\n"));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHAPE: Shape = Shape {
        extensions: &["js", "ts"],
        suppressions: &[Suppression {
            pattern: "eslint-disable",
            fix: "fix it",
        }],
        skip_from: None,
        limits: &[],
    };

    #[test]
    fn no_stack_gets_the_file_lines_rule_only_and_says_what_to_fill_in() {
        let text = structure_file(&[]);
        let rules = leima::kaava::structure::parse(&text, STRUCTURE_FILE, "main").unwrap();
        assert_eq!(rules.len(), 1, "{text}");
        assert!(matches!(rules[0], structure::Rule::FileLines { .. }));
        assert!(text.contains("Change `src/**` to where the source files are"));
    }

    #[test]
    fn a_stack_in_a_folder_is_judged_there_and_lines_are_not_repeated() {
        let text = structure_file(&[("apps/web", &SHAPE), (".", &SHAPE), (".", &SHAPE)]);
        assert!(text.contains("file-lines 1000 apps/web/**/*.js apps/web/**/*.ts\n"));
        assert!(text.contains("forbid apps/web/**/*.ts eslint-disable -- fix it\n"));
        assert_eq!(text.matches("forbid **/*.js eslint-disable").count(), 1);
        assert!(!text.contains("skip-from"));
        assert_eq!(
            leima::kaava::structure::parse(&text, STRUCTURE_FILE, "main")
                .unwrap()
                .len(),
            6
        );
    }

    #[test]
    fn the_summary_names_the_debt_and_the_limits() {
        let limited = Shape {
            limits: &[("lint.toml", "max = 5\n")],
            ..SHAPE
        };
        let debt = Debt {
            over_budget: 2,
            suppressions: 3,
        };
        let text = summary(Some(debt), &[&limited]);
        assert!(text.contains("2 file(s) over the line budget and 3 suppression"));
        assert!(text.contains("`lint.toml`:\n\n```\nmax = 5\n```"));
        assert_eq!(summary(None, &[&SHAPE]), "");
    }
}
