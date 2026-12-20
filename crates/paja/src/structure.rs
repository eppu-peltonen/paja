//! Vasara's structure check as Paja shows it: the judgement is Leima's ([`leima::structure`]),
//! by the standard's structure rules read from the default branch (`leima::kaava::read`); here
//! are `paja structure`'s report, the counts `run.checked` records and where the default branch
//! stands by its own rules ([`standing`]).

mod standing;

use std::path::Path;

use anyhow::{Context, Result};
use serde::Serialize;

/// The path globs of the structure rules, which `.paja/huolto` writes its paths in too.
pub(crate) use leima::kaava::glob::{invalid as invalid_glob, matches as glob_matches};
pub use leima::kaava::structure::{Forbid, Pattern, Rule};
pub use leima::structure::{
    check_commit, check_worktree, feedback, judge, Finding, ForbidFinding, Judgement, OverBudget,
    Place,
};
pub(crate) use standing::standing;
pub use standing::{FileSize, Standing};

use crate::ahjo;
use crate::home::Home;

/// How many findings a passing or failing judgement has, as `run.checked` records them.
pub use crate::run::Counts;

/// How many findings `judgement` has, as `run.checked` records them.
pub fn counts(judgement: &Judgement) -> Counts {
    Counts {
        over: judgement.failed.len(),
        inherited: judgement.inherited.len(),
    }
}

/// `paja structure` and its MCP tool: the checkout's HEAD judged against `base`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Report {
    /// The commit the rules were read from and the files compared with.
    pub base: String,
    pub rules: Vec<Rule>,
    pub failed: Vec<Finding>,
    pub inherited: Vec<Finding>,
}

/// Judge the commit checked out at `repo` by the rules on `base` (a ref or commit), or on the
/// default branch as last fetched when `base` is None, against that same commit.
pub fn report(home: &Home, repo: &Path, base: Option<&str>) -> Result<Report> {
    let ok = ahjo::untampered(home, repo)?;
    let top = ahjo::top_level(&ok)?;
    let (commit, name) = match base {
        Some(rev) => (leima::git::commit_of(&top, rev)?, rev.to_string()),
        None => ahjo::default_branch(&ok)?.with_context(|| {
            format!(
                "{} has no default branch to judge against (origin/HEAD, origin/main or main); \
                 run `git fetch origin` there, or pass --base <ref>",
                top.display()
            )
        })?,
    };
    let rules = leima::kaava::read(&top, &commit, &name)?.structure;
    let head = leima::git::commit_of(&top, "HEAD")?;
    let Judgement { failed, inherited } = check_commit(&top, &rules, &commit, &head)?;
    Ok(Report {
        base: commit,
        rules,
        failed,
        inherited,
    })
}

/// The report for the terminal: one line, then each finding.
pub fn describe(report: &Report) -> String {
    let base = &report.base[..report.base.len().min(7)];
    let mut out = vec![format!(
        "structure against {base}: {} rule{}, {} failed, {} inherited",
        report.rules.len(),
        if report.rules.len() == 1 { "" } else { "s" },
        report.failed.len(),
        report.inherited.len()
    )];
    for (label, findings) in [("failed", &report.failed), ("inherited", &report.inherited)] {
        for finding in findings {
            let what = match finding {
                Finding::File(f) => {
                    let before = f
                        .base_lines
                        .map_or("new".to_string(), |l| format!("{l} on base"));
                    format!(
                        "{}: {} lines, budget {} ({before})",
                        f.path, f.lines, f.budget
                    )
                }
                Finding::Forbid(f) => format!(
                    "{}: {} lines ({} on base); fix: {}",
                    f.rule, f.count, f.base_count, f.fix
                ),
            };
            out.push(format!("  {label:<10}{what}"));
        }
    }
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::{counts, Counts, Judgement};

    #[test]
    fn the_counts_are_the_failed_and_inherited_findings() {
        assert_eq!(
            counts(&Judgement::default()),
            Counts {
                over: 0,
                inherited: 0
            }
        );
    }
}
