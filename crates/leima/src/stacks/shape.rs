//! What a stack adds to the structure rules ([`Shape`]), and the text of the structure file
//! for the stacks found.

/// The line budget a new standard gives source files. Loose on purpose: a tight number that is
/// wrong on day one would fail every change, and the ratchet holds the line from wherever the
/// project starts.
const BUDGET: usize = 1000;

/// A comment that turns a linter or type check off, and what to do instead.
#[derive(Debug, PartialEq, Eq)]
pub struct Suppression {
    /// A regex matched against one line.
    pub pattern: &'static str,
    pub fix: &'static str,
}

/// What one stack adds to the structure rules.
#[derive(Debug, PartialEq, Eq)]
pub struct Shape {
    /// The endings of the stack's source file names, without the dot.
    pub extensions: &'static [&'static str],
    pub suppressions: &'static [Suppression],
    /// Where a source file keeps its own tests, when the stack keeps them there.
    pub skip_from: Option<&'static str>,
}

const HEADER: &str = "\
# Vasara's structure rules, which `leima check` reads from the default branch, never from the
# branch under review. Each rule is a ratchet: what is already so on the default branch passes
# while it doesn't get worse, and a change that makes it worse fails.
#
# file-lines <most lines> <path glob> [<path glob>...]   (the first matching glob decides)
# A file over its budget fails a change that adds it, takes it past the budget or makes it
# longer. The budget is loose on purpose; lower it as files get split by responsibility.
";

const FORBID: &str = "
# forbid <path glob> [!<path glob>...] <regex> -- <what to do instead>
# Counts the lines the regex matches in the files the glob matches; a change fails when the
# count over the whole tree rises. These start at the default branch's count.
";

const NO_STACK: &str = "\
# No stack the built-in table knows was found here.
# Change `src/**` to where the source files are, and add a `forbid` rule for each comment that
# turns the linter off, for example:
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

/// The text of the structure file for `stacks` (each its folder and its shape): a `file-lines`
/// budget for each stack's source files, a `forbid` rule for each of its suppression comments
/// and a `skip-from` line when a stack keeps tests in the source file. With no shape, the
/// `file-lines` rule alone, and a comment saying what to fill in.
pub fn structure_file(stacks: &[(&str, &Shape)]) -> String {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kaava::structure::{parse, Rule};
    use crate::stacks::shape_of;

    const SHAPE: Shape = Shape {
        extensions: &["js", "ts"],
        suppressions: &[Suppression {
            pattern: "eslint-disable",
            fix: "fix it",
        }],
        skip_from: None,
    };

    #[test]
    fn no_stack_gets_the_file_lines_rule_only_and_says_what_to_fill_in() {
        let text = structure_file(&[]);
        let rules = parse(&text, "structure", "main").unwrap();
        assert_eq!(rules.len(), 1, "{text}");
        assert!(matches!(rules[0], Rule::FileLines { .. }));
        assert!(text.contains("Change `src/**` to where the source files are"));
    }

    #[test]
    fn a_stack_in_a_folder_is_judged_there_and_lines_are_not_repeated() {
        let text = structure_file(&[("apps/web", &SHAPE), (".", &SHAPE), (".", &SHAPE)]);
        assert!(text.contains("file-lines 1000 apps/web/**/*.js apps/web/**/*.ts\n"));
        assert!(text.contains("forbid apps/web/**/*.ts eslint-disable -- fix it\n"));
        assert_eq!(text.matches("forbid **/*.js eslint-disable").count(), 1);
        assert!(!text.contains("skip-from"));
        assert_eq!(parse(&text, "structure", "main").unwrap().len(), 6);
    }

    #[test]
    fn each_built_in_stack_yields_structure_rules_that_parse() {
        for (manifest, skip) in [
            ("Cargo.toml", true),
            ("package.json", false),
            ("requirements.txt", false),
            ("go.mod", false),
            ("App.sln", false),
        ] {
            let shape = shape_of(manifest).unwrap();
            let text = structure_file(&[(".", shape)]);
            let rules =
                parse(&text, "structure", "main").unwrap_or_else(|e| panic!("{e:#}\n{text}"));
            let count = |f: fn(&Rule) -> bool| rules.iter().filter(|r| f(r)).count();
            assert_eq!(count(|r| matches!(r, Rule::FileLines { .. })), 1, "{text}");
            assert_eq!(
                count(|r| matches!(r, Rule::Forbid(_))),
                shape.suppressions.len() * shape.extensions.len(),
                "{text}"
            );
            assert_eq!(
                count(|r| matches!(r, Rule::SkipFrom { .. })),
                usize::from(skip)
            );
        }
    }

    #[test]
    fn the_suppression_rules_count_the_stacks_suppression_comments() {
        let rules = |manifest| structure_file(&[(".", shape_of(manifest).unwrap())]);
        assert!(rules("Cargo.toml").contains(r"forbid **/*.rs #!?\[(allow|expect)\( -- fix what"));
        let node = rules("package.json");
        assert!(node.contains("forbid **/*.tsx @ts-ignore -- fix the type error"));
        assert!(node.contains("forbid **/*.js eslint-disable -- "));
        let python = rules("pyproject.toml");
        assert!(python.contains(r"forbid **/*.py #\s*noqa -- "));
        assert!(python.contains(r"forbid **/*.py #\s*type:\s*ignore -- "));
    }
}
