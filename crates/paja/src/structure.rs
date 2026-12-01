//! Vasara's structure check: the size budgets in `.paja/structure`, read from the default branch
//! like `.paja/checks`, judged as a ratchet. A change may not make a file worse than the budget
//! allows, but a file already over it on the default branch passes as long as it doesn't grow.
//!
//! The rules and the judgement take and return data; only [`check_commit`] and [`report`] run
//! git, to count the lines of the files git tracks at two commits.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use anyhow::{bail, Context, Result};
use serde::Serialize;

use crate::ahjo;
use crate::home::Home;

/// The structure rules: one per line, `#` comments, read from the base commit.
pub const STRUCTURE_FILE: &str = ".paja/structure";

/// How a line of [`STRUCTURE_FILE`] is written, for the errors that say how to fix one.
const FORMAT: &str = "file-lines <most lines> <path glob> [<path glob>...]";

/// One rule of [`STRUCTURE_FILE`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "rule", rename_all = "kebab-case")]
pub enum Rule {
    /// A file matching one of `globs` (from the top of the tree; `*` and `?` within one folder,
    /// `**` for any number of folders) has at most `budget` lines. The first rule with a
    /// matching glob decides a file's budget.
    FileLines { budget: usize, globs: Vec<String> },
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
        let rule = parse_line(line).map_err(|why| {
            anyhow::anyhow!(
                "{STRUCTURE_FILE} on {branch}, line {}: {why}; write `{FORMAT}` there",
                index + 1
            )
        })?;
        rules.push(rule);
    }
    Ok(rules)
}

fn parse_line(line: &str) -> std::result::Result<Rule, String> {
    let mut words = line.split_whitespace();
    match words.next() {
        Some("file-lines") => {}
        Some(other) => return Err(format!("`{other}` is not a rule Paja knows")),
        None => unreachable!("blank lines are skipped"),
    }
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
    if let Some(glob) = globs.iter().find(|g| {
        g.starts_with('/') || g.contains('\\') || g.split('/').any(|p| matches!(p, "" | "." | ".."))
    }) {
        return Err(format!(
            "`{glob}` is not a path from the top of the tree written with `/`"
        ));
    }
    Ok(Rule::FileLines { budget, globs })
}

/// The budget the first matching rule gives `path`, if any rule matches it.
fn budget_of(rules: &[Rule], path: &str) -> Option<usize> {
    rules.iter().find_map(|rule| match rule {
        Rule::FileLines { budget, globs } => {
            globs.iter().any(|g| matches(g, path)).then_some(*budget)
        }
    })
}

/// Whether `path` matches `glob`: `**` is any number of folders, `*` any characters within
/// one name and `?` one character.
fn matches(glob: &str, path: &str) -> bool {
    let glob: Vec<&str> = glob.split('/').collect();
    let path: Vec<&str> = path.split('/').collect();
    parts_match(&glob, &path)
}

fn parts_match(glob: &[&str], path: &[&str]) -> bool {
    match glob.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|skip| parts_match(rest, &path[skip..])),
        Some((part, rest)) => path.split_first().is_some_and(|(name, names)| {
            let (part, name): (Vec<char>, Vec<char>) =
                (part.chars().collect(), name.chars().collect());
            name_matches(&part, &name) && parts_match(rest, names)
        }),
    }
}

fn name_matches(glob: &[char], name: &[char]) -> bool {
    match glob.split_first() {
        None => name.is_empty(),
        Some(('*', rest)) => (0..=name.len()).any(|skip| name_matches(rest, &name[skip..])),
        Some(('?', rest)) => !name.is_empty() && name_matches(rest, &name[1..]),
        Some((c, rest)) => name.first() == Some(c) && name_matches(rest, &name[1..]),
    }
}

/// A file over its budget.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub path: String,
    pub budget: usize,
    /// Its lines on the base commit, None when it is new.
    pub base_lines: Option<usize>,
    /// Its lines now.
    pub lines: usize,
}

/// The files over budget: those the change made worse, and those already over on the base
/// that didn't grow, each in path order.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Judgement {
    pub failed: Vec<Finding>,
    pub inherited: Vec<Finding>,
}

/// How many files a passing or failing judgement found, as `run.checked` records them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Counts {
    /// Files over budget that fail the check.
    pub over: usize,
    /// Files over budget on the base that didn't grow, which pass.
    pub inherited: usize,
}

impl Judgement {
    pub fn counts(&self) -> Counts {
        Counts {
            over: self.failed.len(),
            inherited: self.inherited.len(),
        }
    }
}

/// Judge the files `now` has (path to line count) against the same files on the base. A file
/// over its budget fails when it is new, was within the budget on the base, or grew; one
/// already over on the base that didn't grow is inherited. Files no rule matches are ignored.
pub fn judge(
    rules: &[Rule],
    base: &BTreeMap<String, usize>,
    now: &BTreeMap<String, usize>,
) -> Judgement {
    let mut judgement = Judgement::default();
    for (path, &lines) in now {
        let Some(budget) = budget_of(rules, path).filter(|b| lines > *b) else {
            continue;
        };
        let base_lines = base.get(path).copied();
        let finding = Finding {
            path: path.clone(),
            budget,
            base_lines,
            lines,
        };
        match base_lines {
            Some(before) if before > budget && lines <= before => judgement.inherited.push(finding),
            _ => judgement.failed.push(finding),
        }
    }
    judgement
}

/// What the builder is told when the change fails the check: each file, its budget, its size
/// on `branch` and now, and how to get under the budget.
pub fn feedback(judgement: &Judgement, branch: &str) -> String {
    let files: Vec<String> = judgement
        .failed
        .iter()
        .map(|f| {
            let before = match f.base_lines {
                Some(lines) => format!("{lines} on {branch}"),
                None => format!("new, not on {branch}"),
            };
            format!(
                "- {}: budget {} lines; {before}; {} now",
                f.path, f.budget, f.lines
            )
        })
        .collect();
    format!(
        "Vasara's structure check: the change leaves these files over their line budget in \
         {STRUCTURE_FILE} on {branch}:\n\n{}\n\nSplit each one by responsibility (rule 6 of the \
         design rules): move a part with one job of its own into its own file. Don't trim lines, \
         squeeze code together or drop comments and tests to get under the budget, and don't \
         edit {STRUCTURE_FILE}, which is read from {branch}, never from this branch.",
        files.join("\n")
    )
}

/// Line counts as git stores them: the number of newlines, and one more for a last line
/// without one.
fn count_lines(bytes: &[u8]) -> usize {
    let newlines = bytes.iter().filter(|&&b| b == b'\n').count();
    newlines + usize::from(bytes.last().is_some_and(|&b| b != b'\n'))
}

/// Judge `commit` against `base` in the repository at `repo`: the files git tracks at each
/// that a rule matches, counted line by line. Both are commit ids or names git resolves.
pub(crate) fn check_commit(
    repo: &Path,
    rules: &[Rule],
    base: &str,
    commit: &str,
) -> Result<Judgement> {
    if rules.is_empty() {
        return Ok(Judgement::default());
    }
    let before = line_counts(repo, rules, base)?;
    let now = line_counts(repo, rules, commit)?;
    Ok(judge(rules, &before, &now))
}

/// The lines of each regular file at `commit` some rule matches. Symbolic links and
/// submodules aren't files of the tree's own, so they aren't counted.
fn line_counts(repo: &Path, rules: &[Rule], commit: &str) -> Result<BTreeMap<String, usize>> {
    if commit.starts_with('-') {
        bail!("{commit:?} is not a commit; pass a branch name or a commit id");
    }
    let tree = git(repo, &["ls-tree", "-r", "-z", "--full-tree", commit], None)?;
    let mut files = Vec::new();
    for entry in tree.split(|&b| b == 0).filter(|e| !e.is_empty()) {
        let entry = String::from_utf8_lossy(entry);
        let Some((head, path)) = entry.split_once('\t') else {
            bail!(
                "git ls-tree {commit} in {} printed {entry:?}",
                repo.display()
            );
        };
        let fields: Vec<&str> = head.split(' ').collect();
        if let ["100644" | "100755", "blob", object] = fields.as_slice() {
            if budget_of(rules, path).is_some() {
                files.push((path.to_string(), object.to_string()));
            }
        }
    }
    let mut objects: Vec<&str> = files.iter().map(|(_, o)| o.as_str()).collect();
    objects.sort_unstable();
    objects.dedup();
    let lines = blob_lines(repo, &objects)?;
    Ok(files
        .iter()
        .map(|(path, object)| (path.clone(), lines[object.as_str()]))
        .collect())
}

/// The line count of each blob, read in one `git cat-file --batch`.
fn blob_lines<'a>(repo: &Path, objects: &[&'a str]) -> Result<BTreeMap<&'a str, usize>> {
    let mut counts = BTreeMap::new();
    if objects.is_empty() {
        return Ok(counts);
    }
    let input: String = objects.iter().map(|o| format!("{o}\n")).collect();
    let out = git(repo, &["cat-file", "--batch"], Some(input.as_bytes()))?;
    let mut rest = out.as_slice();
    for object in objects {
        let end = rest.iter().position(|&b| b == b'\n');
        let header = String::from_utf8_lossy(&rest[..end.unwrap_or(rest.len())]).into_owned();
        let size = match header.split(' ').collect::<Vec<_>>().as_slice() {
            [_, "blob", size] => size.parse::<usize>().ok(),
            _ => None,
        };
        let (Some(end), Some(size)) = (end, size) else {
            bail!(
                "git cat-file in {} printed {header:?} for {object}; check that the repository \
                 isn't damaged (`git fsck`)",
                repo.display()
            );
        };
        let body = rest
            .get(end + 1..end + 1 + size)
            .context("git cat-file's output ended early")?;
        counts.insert(*object, count_lines(body));
        rest = rest.get(end + 2 + size..).unwrap_or_default();
    }
    Ok(counts)
}

/// Run git in `repo`, with `input` on its stdin, and return its stdout.
fn git(repo: &Path, args: &[&str], input: Option<&[u8]>) -> Result<Vec<u8>> {
    let mut cmd = ahjo::git_command();
    cmd.arg("-C").arg(repo).args(args);
    cmd.stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if input.is_some() {
        cmd.stdin(std::process::Stdio::piped());
    }
    let mut child = cmd.spawn().context("running git (is it installed?)")?;
    let stdin = child.stdin.take();
    let output = std::thread::scope(|scope| {
        if let (Some(mut stdin), Some(input)) = (stdin, input) {
            // Written from its own thread, so git's output can't fill up while it waits.
            scope.spawn(move || stdin.write_all(input));
        }
        child.wait_with_output()
    })
    .context("running git (is it installed?)")?;
    if !output.status.success() {
        bail!(
            "git {} failed in {}: {}; check that the revision exists there (`git fetch`)",
            args.join(" "),
            repo.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(output.stdout)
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
        Some(rev) => (resolve(&top, rev)?, rev.to_string()),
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
    let head = resolve(&top, "HEAD")?;
    let Judgement { failed, inherited } = check_commit(&top, &rules, &commit, &head)?;
    Ok(Report {
        base: commit,
        rules,
        failed,
        inherited,
    })
}

/// The commit `rev` names in `repo`.
fn resolve(repo: &Path, rev: &str) -> Result<String> {
    if rev.starts_with('-') {
        bail!("{rev:?} is not a revision; pass a branch name or a commit id");
    }
    let out = git(
        repo,
        &["rev-parse", "--verify", "-q", &format!("{rev}^{{commit}}")],
        None,
    )
    .with_context(|| format!("{rev} names no commit in {}", repo.display()))?;
    Ok(String::from_utf8_lossy(&out).trim().to_string())
}

/// The report for the terminal: one line, then each file over budget.
pub fn describe(report: &Report) -> String {
    let base = &report.base[..report.base.len().min(7)];
    let mut out = vec![format!(
        "structure against {base}: {} rule{}, {} over budget, {} inherited",
        report.rules.len(),
        if report.rules.len() == 1 { "" } else { "s" },
        report.failed.len(),
        report.inherited.len()
    )];
    for (label, findings) in [("over", &report.failed), ("inherited", &report.inherited)] {
        for f in findings {
            let before = f
                .base_lines
                .map_or("new".to_string(), |l| format!("{l} on base"));
            out.push(format!(
                "  {label:<10}{}: {} lines, budget {} ({before})",
                f.path, f.lines, f.budget
            ));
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

    fn files(entries: &[(&str, usize)]) -> BTreeMap<String, usize> {
        entries.iter().map(|(p, n)| (p.to_string(), *n)).collect()
    }

    fn finding(path: &str, budget: usize, base_lines: Option<usize>, lines: usize) -> Finding {
        Finding {
            path: path.into(),
            budget,
            base_lines,
            lines,
        }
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
    fn globs_match_within_a_folder_and_across_folders() {
        assert!(matches("crates/paja/src/**", "crates/paja/src/main.rs"));
        assert!(matches(
            "crates/paja/src/**",
            "crates/paja/src/mestari/mod.rs"
        ));
        assert!(!matches("crates/paja/src/**", "crates/paja/tests/smoke.rs"));
        assert!(matches("desk/ui/*.js", "desk/ui/view.js"));
        assert!(!matches("desk/ui/*.js", "desk/ui/lib/view.js"));
        assert!(!matches("desk/ui/*.js", "desk/ui/view.json"));
        assert!(matches("**/*.rs", "a.rs") && matches("**/*.rs", "a/b/c.rs"));
        assert!(matches("src/?.rs", "src/ä.rs") && !matches("src/?.rs", "src/ab.rs"));
    }

    #[test]
    fn the_file_is_read_line_by_line_and_a_bad_line_names_itself() {
        let text =
            "# budgets\n\nfile-lines 800 crates/paja/src/**\n  file-lines 400 a/*.js b/*.js\n";
        assert_eq!(
            parse(text, "origin/main").unwrap(),
            [
                rule(800, &["crates/paja/src/**"]),
                rule(400, &["a/*.js", "b/*.js"])
            ]
        );
        for (line, says) in [
            ("file-lines lots src/**", "`lots` is not a number"),
            ("file-lines 0 src/**", "`0` is not a number"),
            ("file-lines 10", "no path glob"),
            ("file-lines", "no budget"),
            ("max-lines 10 src/**", "`max-lines` is not a rule"),
            ("file-lines 10 /src/**", "`/src/**` is not a path"),
            ("file-lines 10 src\\x.rs", "is not a path"),
        ] {
            let err = parse(&format!("# c\n{line}\n"), "main")
                .unwrap_err()
                .to_string();
            assert!(err.contains(".paja/structure on main, line 2: "), "{err}");
            assert!(err.contains(says), "{line}: {err}");
            assert!(err.contains(FORMAT), "{err}");
        }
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
    }
}
