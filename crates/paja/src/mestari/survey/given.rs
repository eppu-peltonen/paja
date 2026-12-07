//! What Paja measures on the default branch for the survey agent, so it starts from numbers
//! rather than guessing them: the axis's standard from its rules file, and the structure report
//! by the repository's own `.paja/structure` and the churn of its last landings, both within the
//! axis's paths.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};

use crate::design::OLD_INIT_DESIGN_RULES;
use crate::mestari::huolto::axes::Axis;
use crate::mestari::huolto::{Churn, Given, CHURN_COMMITS, LONGEST};
use crate::mestari::vcs::{git, read_from_base};
use crate::structure;

/// How many of the most-changed files the agent is shown.
const CHURN_SHOWN: usize = 20;
/// What separates two commits in the `git log` churn is read from.
const COMMIT_MARK: char = '\u{1e}';

/// What the agent is given about commit `base` of `branch` for `axis`: its standard, the
/// structure report by the commit's own `.paja/structure`, and the churn of its last
/// [`CHURN_COMMITS`] commits, both within the axis's paths.
pub(super) fn gather(
    repo: &Path,
    base: &str,
    branch: &str,
    axis: &Axis,
    open: Vec<String>,
) -> Result<Given> {
    let rules = read_from_base(repo, base, &axis.rules.path)
        .with_context(|| format!("reading {} from {branch}", axis.rules.path))?;
    let standing = structure::standing(repo, base, branch, LONGEST, &axis.paths)?;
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
        standard: standard(rules.as_deref(), axis.rules.heading.as_deref()),
        standing,
        churn: churn(&log, |path| axis.covers(path)),
        open,
    })
}

/// The files changed by the most commits of `log` (`git log --format=%x1e --name-only`: each
/// commit a [`COMMIT_MARK`] line, then the paths it changed), most first, with their counts,
/// those `covered` leaves out not counted. A path counts once per commit; ties go in path
/// order; at most [`CHURN_SHOWN`].
fn churn(log: &str, covered: impl Fn(&str) -> bool) -> Vec<Churn> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for commit in log.split(COMMIT_MARK) {
        let mut paths: Vec<&str> = commit
            .lines()
            .filter(|l| !l.trim().is_empty() && covered(l))
            .collect();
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

/// The standard in the rules file `text`: with a `heading`, the section under the first heading
/// that names it (without letter case), up to the next heading of its level or higher; else the
/// whole file. None when there is no file or no such section, or it is empty.
fn standard(text: Option<&str>, heading: Option<&str>) -> Option<String> {
    let text = text?;
    let Some(heading) = heading else {
        return Some(text.trim().to_string()).filter(|t| !t.is_empty());
    };
    let heading = heading.to_lowercase();
    let lines: Vec<&str> = text.lines().collect();
    let mut from = 0;
    while let Some((rules, end)) = section(&lines[from..], &heading) {
        // The copy of Paja's own rules an older `paja init` wrote is not the project's: look on.
        if !rules.is_empty() && rules != OLD_INIT_DESIGN_RULES.trim() {
            return Some(rules);
        }
        from += end;
    }
    None
}

/// The first section of `lines` whose heading names `heading` (lowercase), trimmed, and the
/// index of the line it ends before.
fn section(lines: &[&str], heading: &str) -> Option<(String, usize)> {
    let mut level = None;
    let mut fenced = false;
    let mut section = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
        }
        let depth = if fenced { None } else { heading_level(line) };
        match (level, depth) {
            (None, Some(depth)) if line.to_lowercase().contains(heading) => level = Some(depth),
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
        let all = |_: &str| true;
        assert_eq!(
            churn(log, all),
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
        assert!(churn("", all).is_empty());
        let many: String = (0..30).map(|i| format!("\u{1e}\n\nf{i:02}.rs\n")).collect();
        let shown = churn(&many, all);
        assert_eq!(shown.len(), CHURN_SHOWN);
        assert_eq!(shown[0].path, "f00.rs", "ties in path order");
        // Within an axis's paths, the files outside them don't count.
        let within = churn(log, |path| path != "src/run.rs");
        let paths: Vec<&str> = within.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(paths, ["src/a.rs", "src/b.rs"]);
    }

    /// The design rules section, as the built-in `design` axis reads it.
    fn project_rules(claude_md: Option<&str>) -> Option<String> {
        standard(claude_md, Some("Design rules"))
    }

    #[test]
    fn a_standard_is_its_whole_file_or_the_section_its_heading_names() {
        let desk = "# Desk\n\n- Tokens only.\n";
        assert_eq!(standard(Some(desk), None).as_deref(), Some(desk.trim()));
        assert_eq!(standard(Some(" \n"), None), None);
        assert_eq!(standard(None, None), None);
        let doc = "# Doc\n\n## Colour\n\nState or action.\n\n## Type\n\nTokens.\n";
        assert_eq!(
            standard(Some(doc), Some("COLOUR")).as_deref(),
            Some("State or action.")
        );
        assert_eq!(standard(Some(doc), Some("Spacing")), None);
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
