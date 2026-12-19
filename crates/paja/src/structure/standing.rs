//! Where one commit stands by its own rules, with no change to judge: what `paja survey` is
//! given about the default branch.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use serde::Serialize;

use super::{
    count_lines, glob_matches, judge, judged, parse, tree, Finding, Judgement, Rule, STRUCTURE_FILE,
};
use crate::ahjo;

/// A file and its lines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileSize {
    pub path: String,
    pub lines: usize,
}

/// One commit judged against itself: every finding is one it already had.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Standing {
    /// What the rules find on the commit: files over their budget and `forbid` rules that
    /// count lines, each of which a change may keep but not make worse.
    pub inherited: Vec<Finding>,
    /// The longest source files, longest first: the files a `file-lines` or `forbid` rule
    /// reads, or every file when no rule reads any.
    pub longest: Vec<FileSize>,
}

/// Judge `commit` (read from `branch`) of the repository at `repo` by the rules in its own
/// [`STRUCTURE_FILE`], and list its `longest` longest source files; only the files one of the
/// globs `within` matches count.
pub(crate) fn standing(
    repo: &Path,
    commit: &str,
    branch: &str,
    longest: usize,
    within: &[String],
) -> Result<Standing> {
    let text = ahjo::show_at(repo, commit, STRUCTURE_FILE)
        .with_context(|| format!("reading {STRUCTURE_FILE} from {branch}"))?;
    let rules = parse(text.as_deref().unwrap_or_default(), branch)?;
    let reads_files = rules.iter().any(|r| !matches!(r, Rule::SkipFrom { .. }));
    let files = tree::files_at(repo, commit, |path| {
        (!reads_files || judged(&rules, path)) && within.iter().any(|g| glob_matches(g, path))
    })?;
    let Judgement { inherited, .. } = judge(&rules, &files, &files);
    Ok(Standing {
        inherited,
        longest: longest_files(&files, longest),
    })
}

/// The `n` longest of `files`, longest first; files of the same length in path order.
fn longest_files(files: &BTreeMap<String, String>, n: usize) -> Vec<FileSize> {
    let mut sizes: Vec<FileSize> = files
        .iter()
        .map(|(path, text)| FileSize {
            path: path.clone(),
            lines: count_lines(text.as_bytes()),
        })
        .collect();
    sizes.sort_by(|a, b| b.lines.cmp(&a.lines).then_with(|| a.path.cmp(&b.path)));
    sizes.truncate(n);
    sizes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git_in(dir: &Path, args: &[&str]) {
        let out = crate::ahjo::git_command()
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success(), "git {args:?}: {out:?}");
    }

    #[test]
    fn an_over_budget_file_and_a_matching_forbid_rule_on_the_commit_are_inherited() {
        let dir = tempfile::tempdir().unwrap();
        let write = |path: &str, text: &str| {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write(
            ".paja/structure",
            "file-lines 3 src/**\nforbid src/** TODO -- do it now\n",
        );
        write("src/big.rs", "// TODO\na\nb\nc\nd\n");
        write("src/small.rs", "a\n");
        git_in(dir.path(), &["init", "-q"]);
        git_in(dir.path(), &["add", "-A"]);
        git_in(dir.path(), &["commit", "-q", "-m", "seed"]);
        let found = standing(dir.path(), "HEAD", "main", 5, &["**".into()]).unwrap();
        assert_eq!(found.inherited.len(), 2, "{:?}", found.inherited);
        assert!(
            found.inherited.iter().any(|f| matches!(
                f,
                Finding::File(o) if o.path == "src/big.rs" && o.lines == 5 && o.budget == 3
            )),
            "{:?}",
            found.inherited
        );
        assert!(
            found.inherited.iter().any(|f| matches!(
                f,
                Finding::Forbid(r) if r.rule.contains("TODO") && r.count == 1 && r.fix == "do it now"
            )),
            "{:?}",
            found.inherited
        );
        let paths: Vec<&str> = found.longest.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["src/big.rs", "src/small.rs"]);
        // Within the small file's path alone, the big one is neither judged nor listed.
        let within = standing(dir.path(), "HEAD", "main", 5, &["src/small.rs".into()]).unwrap();
        assert!(within.inherited.is_empty(), "{:?}", within.inherited);
        assert_eq!(within.longest.len(), 1, "{:?}", within.longest);
    }

    #[test]
    fn the_longest_files_come_first_and_ties_in_path_order() {
        let files: BTreeMap<String, String> = [("b.rs", 3), ("a.rs", 3), ("c.rs", 9), ("d.rs", 1)]
            .iter()
            .map(|(p, n)| (p.to_string(), "x\n".repeat(*n)))
            .collect();
        let shown: Vec<(String, usize)> = longest_files(&files, 3)
            .into_iter()
            .map(|f| (f.path, f.lines))
            .collect();
        assert_eq!(
            shown,
            [("c.rs".into(), 9), ("a.rs".into(), 3), ("b.rs".into(), 3)]
        );
    }
}
