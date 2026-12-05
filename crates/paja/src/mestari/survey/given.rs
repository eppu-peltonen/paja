//! What Paja measures on the default branch for the survey agent, so it starts from numbers
//! rather than guessing them: the project's own design rules from `CLAUDE.md`, the structure report by the
//! repository's own `.paja/structure` and the churn of its last landings.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::Result;
use serde::Serialize;

use crate::design::OLD_INIT_DESIGN_RULES;
use crate::mestari::vcs::{git, read_from_base};
use crate::structure::{self, Standing};

/// How many of the longest source files the agent is shown.
pub(super) const LONGEST: usize = 20;
/// How many commits of the default branch churn is counted over.
pub(super) const CHURN_COMMITS: usize = 50;
/// How many of the most-changed files the agent is shown.
const CHURN_SHOWN: usize = 20;
/// What separates two commits in the `git log` churn is read from.
const COMMIT_MARK: char = '\u{1e}';

/// A file, and how many of the last landings on the default branch changed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Churn {
    pub path: String,
    pub landings: usize,
}

/// What Paja measures on the default branch for the agent, so it starts from numbers rather
/// than guessing them.
pub(super) struct Given {
    /// The project's own design rules, which add to Paja's: the section of `CLAUDE.md` that
    /// names them, if it has one.
    pub(super) project_rules: Option<String>,
    pub(super) standing: Standing,
    pub(super) churn: Vec<Churn>,
    /// The titles of the newest open survey issues, which the agent leaves alone, and a line
    /// saying how many more there are, if any.
    pub(super) open: Vec<String>,
}

/// What the agent is given about commit `base` of `branch`: its own design rules from its
/// `CLAUDE.md`, the structure report by its own `.paja/structure`, and the churn of its last
/// [`CHURN_COMMITS`] commits.
pub(super) fn measure(repo: &Path, base: &str, branch: &str, open: Vec<String>) -> Result<Given> {
    let claude_md = read_from_base(repo, base, "CLAUDE.md")?;
    let standing = structure::standing(repo, base, branch, LONGEST)?;
    let commits = CHURN_COMMITS.to_string();
    let log = git(
        repo,
        &[
            "-c",
            "core.quotePath=false",
            "log",
            "-n",
            &commits,
            "--no-renames",
            "--format=%x1e",
            "--name-only",
            base,
        ],
    )?;
    Ok(Given {
        project_rules: project_rules(claude_md.as_deref()),
        standing,
        churn: churn(&log),
        open,
    })
}

/// The files changed by the most commits of `log` (`git log --format=%x1e --name-only`: each
/// commit a [`COMMIT_MARK`] line, then the paths it changed), most first, with their counts. A
/// path counts once per commit; ties go in path order; at most [`CHURN_SHOWN`].
fn churn(log: &str) -> Vec<Churn> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for commit in log.split(COMMIT_MARK) {
        let mut paths: Vec<&str> = commit.lines().filter(|l| !l.trim().is_empty()).collect();
        paths.sort_unstable();
        paths.dedup();
        for path in paths {
            *counts.entry(path).or_default() += 1;
        }
    }
    let mut churn: Vec<Churn> = counts
        .into_iter()
        .map(|(path, landings)| Churn {
            path: path.to_string(),
            landings,
        })
        .collect();
    churn.sort_by(|a, b| {
        b.landings
            .cmp(&a.landings)
            .then_with(|| a.path.cmp(&b.path))
    });
    churn.truncate(CHURN_SHOWN);
    churn
}

/// The design rules in `claude_md`: the section under the first heading that names them, up
/// to the next heading of its level or higher. None when there is no such section, or it is empty.
fn project_rules(claude_md: Option<&str>) -> Option<String> {
    let lines: Vec<&str> = claude_md.unwrap_or_default().lines().collect();
    let mut from = 0;
    while let Some((rules, end)) = rules_section(&lines[from..]) {
        // The copy of Paja's own rules an older `paja init` wrote is not the project's: look on.
        if !rules.is_empty() && rules != OLD_INIT_DESIGN_RULES.trim() {
            return Some(rules);
        }
        from += end;
    }
    None
}

/// The first section of `lines` whose heading names design rules, trimmed, and the index of the
/// line it ends before.
fn rules_section(lines: &[&str]) -> Option<(String, usize)> {
    let mut level = None;
    let mut fenced = false;
    let mut section = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        let heading = if fenced { None } else { heading_level(line) };
        match (level, heading) {
            (None, Some(depth)) if line.to_lowercase().contains("design rules") => {
                level = Some(depth)
            }
            (Some(at), Some(depth)) if depth <= at => {
                return Some((section.join("\n").trim().to_string(), i))
            }
            (Some(_), _) => section.push(*line),
            (None, _) => {}
        }
    }
    level.map(|_| (section.join("\n").trim().to_string(), lines.len()))
}

/// How many `#` open a Markdown heading line, if it is one.
fn heading_level(line: &str) -> Option<usize> {
    let hashes = line.bytes().take_while(|b| *b == b'#').count();
    (hashes > 0 && line[hashes..].starts_with(' ')).then_some(hashes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn churn_counts_each_file_once_per_landing_most_first() {
        let log = "\u{1e}\n\nsrc/run.rs\nsrc/a.rs\n\u{1e}\n\nsrc/run.rs\nsrc/run.rs\n\
                   \u{1e}\n\nsrc/b.rs\nsrc/run.rs\nsrc/a.rs\n\u{1e}\n";
        assert_eq!(
            churn(log),
            [
                Churn {
                    path: "src/run.rs".into(),
                    landings: 3
                },
                Churn {
                    path: "src/a.rs".into(),
                    landings: 2
                },
                Churn {
                    path: "src/b.rs".into(),
                    landings: 1
                },
            ]
        );
        assert!(churn("").is_empty());
        let many: String = (0..30).map(|i| format!("\u{1e}\n\nf{i:02}.rs\n")).collect();
        let shown = churn(&many);
        assert_eq!(shown.len(), CHURN_SHOWN);
        assert_eq!(shown[0].path, "f00.rs", "ties in path order");
    }

    #[test]
    fn the_project_rules_are_their_section_of_claude_md_if_it_has_one() {
        let claude_md = "# App\n\n## Rules\n\n- Small.\n\n## Design rules\n\n1. **One owner.**\n\
                         ```sh\n# not a heading\n```\n\n### Detail\n\nKept.\n\n## Layout\n\nNo.\n";
        let rules = project_rules(Some(claude_md)).unwrap();
        assert!(rules.starts_with("1. **One owner.**"), "{rules}");
        assert!(rules.contains("# not a heading"), "{rules}");
        assert!(rules.ends_with("Kept."), "{rules}");
        assert!(
            !rules.contains("No.") && !rules.contains("Small."),
            "{rules}"
        );
        assert_eq!(project_rules(Some("# App\n\nNo rules.\n")), None);
        assert_eq!(
            project_rules(Some("# App\n\n## Design rules\n\n## Next\n")),
            None
        );
        assert_eq!(project_rules(None), None);
        let old_copy = format!(
            "## Working with Paja

### Design rules

{OLD_INIT_DESIGN_RULES}"
        );
        assert_eq!(project_rules(Some(&old_copy)), None);
        let edited = old_copy.replace("known to one module.", "known to one package.");
        assert!(project_rules(Some(&edited))
            .unwrap()
            .contains("one package"));
        let both = format!("{old_copy}\n## Design rules\n\n- Keep the domain free of I/O.\n");
        assert_eq!(
            project_rules(Some(&both)).as_deref(),
            Some("- Keep the domain free of I/O.")
        );
    }
}
