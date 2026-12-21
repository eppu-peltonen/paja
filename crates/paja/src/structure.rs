//! Vasara's structure check: the rules in `.paja/structure`, read from the default branch like
//! `.paja/checks`, judged as a ratchet. A change may not make a file worse than its size budget
//! allows, nor raise the number of lines a `forbid` rule counts; what was already so on the
//! default branch passes as long as it doesn't get worse.
//!
//! The rules and the judgement take and return data; only [`check_commit`], [`report`] and
//! [`standing`] run git, to read the files git tracks at one commit or two.

mod forbid;
mod glob;
mod standing;
mod tree;

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use serde::Serialize;

pub use forbid::{Forbid, ForbidFinding, Pattern, Place};
/// The path globs of [`STRUCTURE_FILE`], which `.paja/huolto` writes its paths in too.
pub(crate) use glob::{invalid as invalid_glob, matches as glob_matches};
pub(crate) use standing::standing;
pub use standing::{FileSize, Standing};

use crate::ahjo;
use crate::home::Home;

/// The structure rules: one per line, `#` comments, read from the base commit.
pub const STRUCTURE_FILE: &str = ".paja/structure";

/// How the lines of [`STRUCTURE_FILE`] are written, for the errors that say how to fix one.
const FORMAT: &str = "`file-lines <most lines> <path glob> [<path glob>...]`, \
                      `forbid <path glob> [!<path glob>...] <regex> -- <what to do instead>` or `skip-from <regex>`";

/// One rule of [`STRUCTURE_FILE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "rule", rename_all = "kebab-case")]
pub enum Rule {
    /// A file matching one of `globs` (from the top of the tree; `*` and `?` within one folder,
    /// `**` for any number of folders) has at most `budget` lines. The first rule with a
    /// matching glob decides a file's budget.
    FileLines { budget: usize, globs: Vec<String> },
    /// The lines a regex matches in the files a glob matches may not grow in number.
    Forbid(Forbid),
    /// In every file, the lines from the first one `pattern` matches on are left out of every
    /// `forbid` count (a file's own tests). At most one per file.
    SkipFrom { pattern: Pattern },
}

/// The rules of a [`STRUCTURE_FILE`] text read from `branch`. A line Paja can't read is an
/// error naming the file, the branch and the line, so a mistake stops the pass rather than
/// judging by fewer rules than the branch meant.
pub fn parse(text: &str, branch: &str) -> Result<Vec<Rule>> {
    let mut rules = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let rule = parse_line(line)
            .and_then(|rule| match rule {
                Rule::SkipFrom { .. } if skip_from(&rules).is_some() => {
                    Err("a second `skip-from`; the file has at most one".into())
                }
                rule => Ok(rule),
            })
            .map_err(|why| {
                anyhow::anyhow!(
                    "{STRUCTURE_FILE} on {branch}, line {}: {why}; write {FORMAT} there",
                    index + 1
                )
            })?;
        rules.push(rule);
    }
    Ok(rules)
}

fn parse_line(line: &str) -> std::result::Result<Rule, String> {
    let (keyword, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    match keyword {
        "file-lines" => parse_file_lines(rest),
        "forbid" => forbid::parse(rest).map(Rule::Forbid),
        "skip-from" => match rest.trim() {
            "" => Err("the rule has no regex".into()),
            pattern => Pattern::parse(pattern).map(|pattern| Rule::SkipFrom { pattern }),
        },
        other => Err(format!("`{other}` is not a rule Paja knows")),
    }
}

fn parse_file_lines(rest: &str) -> std::result::Result<Rule, String> {
    let mut words = rest.split_whitespace();
    let budget = words.next().ok_or("the rule has no budget")?;
    let budget: usize = budget
        .parse()
        .ok()
        .filter(|n| *n > 0)
        .ok_or_else(|| format!("`{budget}` is not a number of lines, 1 or more"))?;
    let globs: Vec<String> = words.map(str::to_string).collect();
    if globs.is_empty() {
        return Err("the rule names no path glob".into());
    }
    if let Some(why) = globs.iter().find_map(|g| glob::invalid(g)) {
        return Err(why);
    }
    Ok(Rule::FileLines { budget, globs })
}

/// The budget the first matching rule gives `path`, if any rule matches it.
fn budget_of(rules: &[Rule], path: &str) -> Option<usize> {
    rules.iter().find_map(|rule| match rule {
        Rule::FileLines { budget, globs } => globs
            .iter()
            .any(|g| glob::matches(g, path))
            .then_some(*budget),
        _ => None,
    })
}

/// The `skip-from` pattern, if the rules have one.
fn skip_from(rules: &[Rule]) -> Option<&Pattern> {
    rules.iter().find_map(|rule| match rule {
        Rule::SkipFrom { pattern } => Some(pattern),
        _ => None,
    })
}

/// Whether some rule reads `path`.
fn judged(rules: &[Rule], path: &str) -> bool {
    budget_of(rules, path).is_some()
        || rules.iter().any(|rule| match rule {
            Rule::Forbid(forbid) => forbid.covers(path),
            _ => false,
        })
}

/// A file over its budget.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OverBudget {
    pub path: String,
    pub budget: usize,
    /// Its lines on the base commit, None when it is new.
    pub base_lines: Option<usize>,
    /// Its lines now.
    pub lines: usize,
}

/// What a rule found: a file over its budget, or a `forbid` rule that counts lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Finding {
    File(OverBudget),
    Forbid(ForbidFinding),
}

/// What the rules found: what the change made worse, and what was already so on the base and
/// didn't get worse. Files over budget come first, in path order, then `forbid` rules in the
/// order the file has them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Judgement {
    pub failed: Vec<Finding>,
    pub inherited: Vec<Finding>,
}

/// How many findings a passing or failing judgement has, as `run.checked` records them.
pub use crate::run::Counts;

impl Judgement {
    pub fn counts(&self) -> Counts {
        Counts {
            over: self.failed.len(),
            inherited: self.inherited.len(),
        }
    }
}

/// Judge the files `now` has (path to text) against the files on the base. A file over its
/// budget fails when it is new, was within the budget on the base, or grew; one already over
/// on the base that didn't grow is inherited. A `forbid` rule fails when it counts more lines
/// than on the base; one that counts some, but not more, is inherited. Files no rule matches
/// are ignored.
pub fn judge(
    rules: &[Rule],
    base: &BTreeMap<String, String>,
    now: &BTreeMap<String, String>,
) -> Judgement {
    let mut judgement = Judgement::default();
    for (path, text) in now {
        let lines = count_lines(text.as_bytes());
        let Some(budget) = budget_of(rules, path).filter(|b| lines > *b) else {
            continue;
        };
        let base_lines = base.get(path).map(|t| count_lines(t.as_bytes()));
        let finding = Finding::File(OverBudget {
            path: path.clone(),
            budget,
            base_lines,
            lines,
        });
        match base_lines {
            Some(before) if before > budget && lines <= before => judgement.inherited.push(finding),
            _ => judgement.failed.push(finding),
        }
    }
    let skip = skip_from(rules);
    for rule in rules {
        let Rule::Forbid(rule) = rule else { continue };
        let Some(found) = forbid::judge(rule, skip, base, now) else {
            continue;
        };
        match found.rose() {
            true => judgement.failed.push(Finding::Forbid(found)),
            false => judgement.inherited.push(Finding::Forbid(found)),
        }
    }
    judgement
}

/// What the builder is told when the change fails the check: each file, its budget, its size
/// on `branch` and now, and how to get under the budget; each `forbid` rule, its counts, its
/// fix and the lines added.
pub fn feedback(judgement: &Judgement, branch: &str) -> String {
    let mut files = Vec::new();
    let mut forbids = Vec::new();
    for finding in &judgement.failed {
        match finding {
            Finding::File(f) => {
                let before = match f.base_lines {
                    Some(lines) => format!("{lines} on {branch}"),
                    None => format!("new, not on {branch}"),
                };
                files.push(format!(
                    "- {}: budget {} lines; {before}; {} now",
                    f.path, f.budget, f.lines
                ));
            }
            Finding::Forbid(f) => forbids.push(forbid::describe_failed(f, branch)),
        }
    }
    let mut parts = Vec::new();
    if !files.is_empty() {
        parts.push(format!(
            "Vasara's structure check: the change leaves these files over their line budget in \
             {STRUCTURE_FILE} on {branch}:\n\n{}\n\nSplit each one by responsibility (rule 6 of \
             the design rules): move a part with one job of its own into its own file. Don't trim \
             lines, squeeze code together or drop comments and tests to get under the budget.",
            files.join("\n")
        ));
    }
    if !forbids.is_empty() {
        parts.push(format!(
            "Vasara's structure check: the change adds lines that these `forbid` rules in \
             {STRUCTURE_FILE} on {branch} count, each more than on {branch}:\n\n{}\n\nDo what \
             each rule's fix says at the lines named. \
             Don't reword a line only so the rule no longer matches it. If the change can't do \
             without one, ask the person instead.",
            forbids.join("\n")
        ));
    }
    parts.push(format!(
        "Don't edit {STRUCTURE_FILE}, which is read from {branch}, never from this branch."
    ));
    parts.join("\n\n")
}

/// Line counts as git stores them: the number of newlines, and one more for a last line
/// without one.
fn count_lines(bytes: &[u8]) -> usize {
    let newlines = bytes.iter().filter(|&&b| b == b'\n').count();
    newlines + usize::from(bytes.last().is_some_and(|&b| b != b'\n'))
}

/// Judge `commit` against `base` in the repository at `repo`: the files git tracks at each
/// that a rule matches, read line by line. Both are commit ids or names git resolves.
pub(crate) fn check_commit(
    repo: &Path,
    rules: &[Rule],
    base: &str,
    commit: &str,
) -> Result<Judgement> {
    if rules.is_empty() {
        return Ok(Judgement::default());
    }
    let before = tree::files_at(repo, base, |path| judged(rules, path))?;
    let now = tree::files_at(repo, commit, |path| judged(rules, path))?;
    Ok(judge(rules, &before, &now))
}

/// Judge the worktree at `repo` as it stands, edits not yet committed included, against `base`
/// (a commit id or a name git resolves): for a builder's stop hook, before it commits.
pub(crate) fn check_worktree(repo: &Path, rules: &[Rule], base: &str) -> Result<Judgement> {
    if rules.is_empty() {
        return Ok(Judgement::default());
    }
    let before = tree::files_at(repo, base, |path| judged(rules, path))?;
    let now = tree::files_in_worktree(repo, |path| judged(rules, path))?;
    Ok(judge(rules, &before, &now))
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
        Some(rev) => (tree::resolve(&top, rev)?, rev.to_string()),
        None => ahjo::default_branch(&ok)?.with_context(|| {
            format!(
                "{} has no default branch to judge against (origin/HEAD, origin/main or main); \
                 run `git fetch origin` there, or pass --base <ref>",
                top.display()
            )
        })?,
    };
    let text = ahjo::show_at(&top, &commit, STRUCTURE_FILE)
        .with_context(|| format!("reading {STRUCTURE_FILE} from {name}"))?;
    let rules = parse(text.as_deref().unwrap_or_default(), &name)?;
    let head = tree::resolve(&top, "HEAD")?;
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
    use super::*;

    fn rule(budget: usize, globs: &[&str]) -> Rule {
        Rule::FileLines {
            budget,
            globs: globs.iter().map(|g| g.to_string()).collect(),
        }
    }

    /// Files of so many lines each.
    fn files(entries: &[(&str, usize)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(p, n)| (p.to_string(), "x\n".repeat(*n)))
            .collect()
    }

    fn finding(path: &str, budget: usize, base_lines: Option<usize>, lines: usize) -> Finding {
        Finding::File(OverBudget {
            path: path.into(),
            budget,
            base_lines,
            lines,
        })
    }

    #[test]
    fn a_file_over_budget_fails_when_new_grown_past_it_or_grown_further() {
        let rules = [rule(10, &["src/**"])];
        let base = files(&[("src/grew.rs", 8), ("src/over.rs", 12), ("src/ok.rs", 3)]);
        let now = files(&[
            ("src/new.rs", 11),
            ("src/grew.rs", 11),
            ("src/over.rs", 13),
            ("src/ok.rs", 10),
            ("other/big.rs", 500),
        ]);
        assert_eq!(
            judge(&rules, &base, &now),
            Judgement {
                failed: vec![
                    finding("src/grew.rs", 10, Some(8), 11),
                    finding("src/new.rs", 10, None, 11),
                    finding("src/over.rs", 10, Some(12), 13),
                ],
                inherited: vec![],
            }
        );
    }

    #[test]
    fn a_file_over_budget_on_the_base_that_did_not_grow_is_inherited() {
        let rules = [rule(10, &["*.rs"])];
        let base = files(&[("same.rs", 12), ("shrank.rs", 20), ("gone.rs", 30)]);
        let now = files(&[("same.rs", 12), ("shrank.rs", 15)]);
        let judgement = judge(&rules, &base, &now);
        assert_eq!(
            judgement.inherited,
            [
                finding("same.rs", 10, Some(12), 12),
                finding("shrank.rs", 10, Some(20), 15)
            ]
        );
        assert!(judgement.failed.is_empty());
        assert_eq!(
            judgement.counts(),
            Counts {
                over: 0,
                inherited: 2
            }
        );
    }

    #[test]
    fn the_first_matching_glob_decides_the_budget() {
        let rules = [rule(100, &["a/big.rs", "b/*.rs"]), rule(10, &["**"])];
        let now = files(&[("a/big.rs", 50), ("b/x.rs", 50), ("a/small.rs", 50)]);
        let judgement = judge(&rules, &BTreeMap::new(), &now);
        assert_eq!(judgement.failed, [finding("a/small.rs", 10, None, 50)]);
    }

    #[test]
    fn forbid_rules_are_judged_with_the_budgets_and_skip_from_cuts_their_counts() {
        let text = "file-lines 2 src/**\n\
                    forbid src/** #\\[allow\\( -- fix the lint\n\
                    forbid src/** use super::\\* -- import by name\n\
                    skip-from ^#\\[cfg\\(test\\)\\]\n";
        let rules = parse(text, "main").unwrap();
        let text = |s: &str| s.to_string();
        let base = BTreeMap::from([(text("src/a.rs"), text("use super::*;\n"))]);
        let now = BTreeMap::from([(
            text("src/a.rs"),
            text("use super::*;\n#[allow(dead_code)]\n#[cfg(test)]\n#[allow(x)]\n"),
        )]);
        let judgement = judge(&rules, &base, &now);
        let rules_of = |found: &[Finding]| -> Vec<String> {
            found
                .iter()
                .map(|f| match f {
                    Finding::File(f) => f.path.clone(),
                    Finding::Forbid(f) => format!("{} {}/{}", f.rule, f.base_count, f.count),
                })
                .collect()
        };
        assert_eq!(
            rules_of(&judgement.failed),
            ["src/a.rs", "forbid src/** #\\[allow\\( 0/1"]
        );
        assert_eq!(
            rules_of(&judgement.inherited),
            ["forbid src/** use super::\\* 1/1"]
        );
        let told = feedback(&judgement, "main");
        assert!(told.contains("Split each one by responsibility"), "{told}");
        assert!(
            told.contains("- `forbid src/** #\\[allow\\(`: 0 on main; 1 now. Fix: fix the lint\n  - src/a.rs:2"),
            "{told}"
        );
        assert!(!told.contains("use super"), "{told}");
    }

    #[test]
    fn the_file_is_read_line_by_line_and_a_bad_line_names_itself() {
        let text =
            "# budgets\n\nfile-lines 800 crates/paja/src/**\n  file-lines 400 a/*.js b/*.js\n\
                    forbid src/a.rs  crate::b  -- move it down\nskip-from ^#\\[cfg\\(test\\)\\]\n";
        let parsed = parse(text, "origin/main").unwrap();
        assert_eq!(
            parsed[..2],
            [
                rule(800, &["crates/paja/src/**"]),
                rule(400, &["a/*.js", "b/*.js"])
            ]
        );
        assert_eq!(
            serde_json::to_value(&parsed[2..]).unwrap(),
            serde_json::json!([
                {"rule": "forbid", "glob": "src/a.rs", "except": [], "pattern": "crate::b", "fix": "move it down"},
                {"rule": "skip-from", "pattern": "^#\\[cfg\\(test\\)\\]"}
            ])
        );
        for (line, says) in [
            ("file-lines lots src/**", "`lots` is not a number"),
            ("file-lines 0 src/**", "`0` is not a number"),
            ("file-lines 10", "no path glob"),
            ("file-lines", "no budget"),
            ("max-lines 10 src/**", "`max-lines` is not a rule"),
            ("file-lines 10 /src/**", "`/src/**` is not a path"),
            ("file-lines 10 src\\x.rs", "is not a path"),
            ("forbid src/** crate::x", "no ` -- `"),
            ("forbid src/** a(b -- fix it", "`a(b` is not a regex"),
            ("skip-from (", "`(` is not a regex"),
            ("skip-from", "no regex"),
        ] {
            let err = parse(&format!("# c\n{line}\n"), "main")
                .unwrap_err()
                .to_string();
            assert!(err.contains(".paja/structure on main, line 2: "), "{err}");
            assert!(err.contains(says), "{line}: {err}");
            assert!(err.contains(FORMAT), "{err}");
        }
        let twice = parse("skip-from a\nskip-from b\n", "main").unwrap_err();
        assert!(twice.to_string().contains("line 2: a second `skip-from`"));
        assert!(parse("", "main").unwrap().is_empty());
    }

    #[test]
    fn lines_are_counted_as_they_are() {
        assert_eq!(count_lines(b""), 0);
        assert_eq!(count_lines(b"a"), 1);
        assert_eq!(count_lines(b"a\n"), 1);
        assert_eq!(count_lines(b"a\r\nb"), 2);
        assert_eq!(count_lines(b"\n\n"), 2);
    }

    #[test]
    fn the_feedback_names_each_file_its_budget_and_sizes_and_says_to_split_it() {
        let judgement = Judgement {
            failed: vec![
                finding("src/a.rs", 10, Some(8), 11),
                finding("src/b.rs", 10, None, 12),
            ],
            inherited: vec![finding("src/c.rs", 10, Some(20), 20)],
        };
        let text = feedback(&judgement, "origin/main");
        assert!(
            text.contains("- src/a.rs: budget 10 lines; 8 on origin/main; 11 now"),
            "{text}"
        );
        assert!(
            text.contains("- src/b.rs: budget 10 lines; new, not on origin/main; 12 now"),
            "{text}"
        );
        assert!(!text.contains("src/c.rs"), "{text}");
        assert!(text.contains("by responsibility (rule 6"), "{text}");
        assert!(text.contains("Don't trim lines"), "{text}");
        assert!(!text.contains("forbid"), "{text}");
    }
}
