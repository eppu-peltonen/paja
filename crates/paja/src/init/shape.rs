//! The debt a project starts with by the structure rules `paja init` writes (Leima's, from
//! `leima::stacks`), and what the pull request says about them.

use std::path::Path;

use anyhow::{bail, Result};
use serde::Serialize;

use super::STRUCTURE_FILE;
use crate::structure::{self, Finding, Judgement};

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
/// `limits` Paja would add (each a file and its lines), which it leaves to the person on a
/// project that has code.
pub(super) fn summary(debt: Option<Debt>, limits: &[&(&str, &str)]) -> String {
    let mut text = String::new();
    if let Some(debt) = debt {
        text.push_str(&format!(
            "\n\n`{}` starts from what is here: {} file(s) over the line budget and {} \
             suppression comment(s), the debt the project starts with. Each rule passes while \
             that doesn't grow; lower the budgets as files get split.",
            STRUCTURE_FILE, debt.over_budget, debt.suppressions
        ));
    }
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

    #[test]
    fn the_summary_names_the_debt_and_the_limits() {
        let debt = Debt {
            over_budget: 2,
            suppressions: 3,
        };
        let text = summary(Some(debt), &[&("lint.toml", "max = 5\n")]);
        assert!(text.contains("2 file(s) over the line budget and 3 suppression"));
        assert!(text.contains("`lint.toml`:\n\n```\nmax = 5\n```"));
        assert_eq!(summary(None, &[]), "");
    }
}
