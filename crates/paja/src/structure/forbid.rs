//! `forbid` rules: lines a regex matches, in the files a glob matches, counted as a ratchet.
//! A rule fails a change that raises its count over the whole tree, so a line that only moves
//! between files changes nothing. `skip-from` leaves each file's tail out of every count.

use std::collections::BTreeMap;

use serde::{Serialize, Serializer};

use super::glob;

/// A regex matched against one line at a time, kept as it is written.
#[derive(Debug, Clone)]
pub struct Pattern(regex::Regex);

impl Pattern {
    /// The regex `text` compiles to, or why it doesn't.
    pub(super) fn parse(text: &str) -> Result<Self, String> {
        regex::Regex::new(text)
            .map(Pattern)
            .map_err(|e| format!("`{text}` is not a regex: {e}"))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    fn is_match(&self, line: &str) -> bool {
        self.0.is_match(line)
    }
}

impl PartialEq for Pattern {
    fn eq(&self, other: &Self) -> bool {
        self.as_str() == other.as_str()
    }
}

impl Eq for Pattern {}

impl Serialize for Pattern {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

/// `forbid <path glob> [!<path glob>...] <regex> -- <fix>`: the lines `pattern` matches in the
/// files `glob` matches and no glob of `except` does may not grow in number, and `fix` tells the
/// builder what to do instead.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Forbid {
    pub glob: String,
    pub except: Vec<String>,
    pub pattern: Pattern,
    pub fix: String,
}

impl Forbid {
    /// The rule as the findings name it.
    fn name(&self) -> String {
        let except: String = self.except.iter().map(|g| format!(" !{g}")).collect();
        format!("forbid {}{except} {}", self.glob, self.pattern.as_str())
    }

    pub(super) fn covers(&self, path: &str) -> bool {
        glob::matches(&self.glob, path) && !self.except.iter().any(|g| glob::matches(g, path))
    }
}

/// The rule written after `forbid` on a line.
pub(super) fn parse(rest: &str) -> Result<Forbid, String> {
    let (glob, mut rest) = first_word(rest);
    if glob.is_empty() {
        return Err("the rule names no path glob".into());
    }
    let mut except = Vec::new();
    while let Some(word) = first_word(rest).0.strip_prefix('!') {
        except.push(word.to_string());
        rest = first_word(rest).1;
    }
    if let Some(why) = std::iter::once(glob)
        .chain(except.iter().map(String::as_str))
        .find_map(glob::invalid)
    {
        return Err(why);
    }
    let (pattern, fix) = split_fix(rest).ok_or(
        "the rule has no ` -- ` after its regex; follow it with what to do instead".to_string(),
    )?;
    if pattern.is_empty() {
        return Err("the rule has no regex before ` -- `".into());
    }
    if fix.is_empty() {
        return Err("the rule says nothing after ` -- `; say what to do instead".into());
    }
    Ok(Forbid {
        glob: glob.to_string(),
        except,
        pattern: Pattern::parse(pattern)?,
        fix: fix.to_string(),
    })
}

/// The first word of `text` and what follows it.
fn first_word(text: &str) -> (&str, &str) {
    let text = text.trim_start();
    text.split_once(char::is_whitespace).unwrap_or((text, ""))
}

/// The regex and the fix either side of the first `--` that stands on its own.
fn split_fix(rest: &str) -> Option<(&str, &str)> {
    let alone = |c: Option<char>| c.is_none_or(char::is_whitespace);
    rest.match_indices("--")
        .find(|(i, _)| alone(rest[..*i].chars().last()) && alone(rest[i + 2..].chars().next()))
        .map(|(i, _)| (rest[..i].trim(), rest[i + 2..].trim()))
}

/// A line a rule counted: its file and its number, from 1.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Place {
    pub path: String,
    pub line: usize,
}

/// A `forbid` rule with lines to count on the branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ForbidFinding {
    /// The rule as written: `forbid <glob> <regex>`.
    pub rule: String,
    pub fix: String,
    /// The lines it counts on the base commit.
    pub base_count: usize,
    /// The lines it counts now.
    pub count: usize,
    /// The lines it counts now whose text the base has fewer of, in path and line order.
    pub added: Vec<Place>,
}

impl ForbidFinding {
    /// Whether the change raised the count, which fails it.
    pub(super) fn rose(&self) -> bool {
        self.count > self.base_count
    }
}

/// The lines `rule` counts in `files` (path to text): those its regex matches, in files its
/// glob matches, before the first line `skip` matches in each. Each with its text, trimmed.
fn counted<'a>(
    rule: &Forbid,
    skip: Option<&Pattern>,
    files: &'a BTreeMap<String, String>,
) -> Vec<(Place, &'a str)> {
    let mut found = Vec::new();
    for (path, text) in files.iter().filter(|(path, _)| rule.covers(path)) {
        for (index, line) in text.lines().enumerate() {
            if skip.is_some_and(|skip| skip.is_match(line)) {
                break;
            }
            if rule.pattern.is_match(line) {
                let place = Place {
                    path: path.clone(),
                    line: index + 1,
                };
                found.push((place, line.trim()));
            }
        }
    }
    found
}

/// Judge `rule` on the files now against the base. None when it counts no line now.
pub(super) fn judge(
    rule: &Forbid,
    skip: Option<&Pattern>,
    base: &BTreeMap<String, String>,
    now: &BTreeMap<String, String>,
) -> Option<ForbidFinding> {
    let before = counted(rule, skip, base);
    let after = counted(rule, skip, now);
    if after.is_empty() {
        return None;
    }
    let added = added(&before, &after);
    Some(ForbidFinding {
        rule: rule.name(),
        fix: rule.fix.clone(),
        base_count: before.len(),
        count: after.len(),
        added,
    })
}

/// The lines of `after` the base has no line of the same text for: first matched with lines
/// in the same file, then with lines that left another file, so a line kept in place or moved
/// is never one added.
fn added(before: &[(Place, &str)], after: &[(Place, &str)]) -> Vec<Place> {
    let mut in_file: BTreeMap<(&str, &str), usize> = BTreeMap::new();
    let mut anywhere: BTreeMap<&str, usize> = BTreeMap::new();
    for (place, text) in before {
        *in_file.entry((&place.path, text)).or_default() += 1;
        *anywhere.entry(text).or_default() += 1;
    }
    let take = |counts: Option<&mut usize>| match counts {
        Some(n) if *n > 0 => {
            *n -= 1;
            true
        }
        _ => false,
    };
    let unmatched: Vec<&(Place, &str)> = after
        .iter()
        .filter(|(place, text)| {
            let kept = take(in_file.get_mut(&(place.path.as_str(), *text)));
            if kept {
                take(anywhere.get_mut(text));
            }
            !kept
        })
        .collect();
    unmatched
        .into_iter()
        .filter(|(_, text)| !take(anywhere.get_mut(text)))
        .map(|(place, _)| place.clone())
        .collect()
}

/// The most added lines the builder's feedback names for one rule.
const MAX_ADDED_SHOWN: usize = 20;

/// How the builder's feedback names a failed rule: the rule, its counts on `branch` and now,
/// its fix and the lines added.
pub(super) fn describe_failed(f: &ForbidFinding, branch: &str) -> String {
    let mut out = format!(
        "- `{}`: {} on {branch}; {} now. Fix: {}",
        f.rule, f.base_count, f.count, f.fix
    );
    for place in f.added.iter().take(MAX_ADDED_SHOWN) {
        out.push_str(&format!("\n  - {}:{}", place.path, place.line));
    }
    if f.added.len() > MAX_ADDED_SHOWN {
        out.push_str(&format!(
            "\n  - and {} more",
            f.added.len() - MAX_ADDED_SHOWN
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(glob: &str, pattern: &str) -> Forbid {
        parse(&format!("{glob} {pattern} -- do it another way")).unwrap()
    }

    fn files(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(p, t)| (p.to_string(), t.to_string()))
            .collect()
    }

    fn at(path: &str, line: usize) -> Place {
        Place {
            path: path.into(),
            line,
        }
    }

    #[test]
    fn a_rule_reads_its_glob_regex_and_fix() {
        let forbid = parse("  src/**   #\\[(allow|expect)\\(   --  fix the lint ").unwrap();
        assert_eq!(forbid.glob, "src/**");
        assert_eq!(forbid.pattern.as_str(), "#\\[(allow|expect)\\(");
        assert_eq!(forbid.fix, "fix the lint");
        let spaced = parse("a.rs use a--b -- move it -- down").unwrap();
        assert_eq!(spaced.pattern.as_str(), "use a--b");
        assert_eq!(spaced.fix, "move it -- down");
        assert!(spaced.except.is_empty());
    }

    #[test]
    fn a_rule_leaves_out_the_files_its_bang_globs_match() {
        let forbid = parse("src/** !src/env.rs !src/main.rs env::var -- ask env.rs").unwrap();
        assert_eq!(forbid.except, ["src/env.rs", "src/main.rs"]);
        assert_eq!(forbid.pattern.as_str(), "env::var");
        assert_eq!(
            forbid.name(),
            "forbid src/** !src/env.rs !src/main.rs env::var"
        );
        let now = files(&[
            ("src/env.rs", "env::var\n"),
            ("src/main.rs", "env::var\n"),
            ("src/a.rs", "env::var\n"),
        ]);
        let found = judge(&forbid, None, &files(&[]), &now).unwrap();
        assert_eq!(found.added, [at("src/a.rs", 1)]);
        let err = parse("src/** !/x.rs a -- b").unwrap_err();
        assert!(err.contains("`/x.rs` is not a path"), "{err}");
    }

    #[test]
    fn a_rule_without_a_fix_or_with_a_bad_regex_says_why() {
        for (rest, says) in [
            ("src/** crate::mestari", "no ` -- `"),
            ("src/** crate::mestari --", "nothing after ` -- `"),
            ("src/** -- fix it", "no regex"),
            ("src/** ( -- fix it", "`(` is not a regex"),
            ("/src/** x -- fix it", "is not a path"),
            ("", "no path glob"),
        ] {
            let err = parse(rest).unwrap_err();
            assert!(err.contains(says), "{rest}: {err}");
        }
    }

    #[test]
    fn a_count_that_rose_fails_and_names_the_added_lines() {
        let forbid = rule("src/**", "crate::mestari");
        let base = files(&[("src/a.rs", "use crate::mestari::x;\nfn a() {}\n")]);
        let now = files(&[
            (
                "src/a.rs",
                "use crate::mestari::x;\nuse crate::mestari::y;\n",
            ),
            ("src/b.rs", "\n\nuse crate::mestari::z;\n"),
            ("other/c.rs", "use crate::mestari::w;\n"),
        ]);
        let found = judge(&forbid, None, &base, &now).unwrap();
        assert!(found.rose());
        assert_eq!((found.base_count, found.count), (1, 3));
        assert_eq!(found.added, [at("src/a.rs", 2), at("src/b.rs", 3)]);
        assert_eq!(found.rule, "forbid src/** crate::mestari");
        assert_eq!(found.fix, "do it another way");
    }

    #[test]
    fn a_count_that_fell_or_stayed_above_zero_passes_and_none_is_no_finding() {
        let forbid = rule("src/**", "^use super::\\*;");
        let base = files(&[
            ("src/a.rs", "use super::*;\n"),
            ("src/b.rs", "use super::*;\n"),
        ]);
        let fell = judge(
            &forbid,
            None,
            &base,
            &files(&[("src/a.rs", "use super::*;\n")]),
        );
        let fell = fell.unwrap();
        assert!(!fell.rose());
        assert_eq!((fell.base_count, fell.count), (2, 1));
        let same = judge(&forbid, None, &base, &base).unwrap();
        assert!(!same.rose() && same.added.is_empty());
        assert_eq!((same.base_count, same.count), (2, 2));
        assert_eq!(judge(&forbid, None, &base, &files(&[])), None);
    }

    #[test]
    fn a_line_moved_between_files_changes_nothing() {
        let forbid = rule("src/**", "std::env::var");
        let base = files(&[("src/a.rs", "  std::env::var(\"A\")\n"), ("src/b.rs", "")]);
        let now = files(&[
            ("src/a.rs", ""),
            ("src/b.rs", "fn b() {}\nstd::env::var(\"A\")\n"),
        ]);
        let found = judge(&forbid, None, &base, &now).unwrap();
        assert!(!found.rose());
        assert!(found.added.is_empty(), "{found:?}");
    }

    #[test]
    fn a_line_kept_in_its_file_is_not_the_one_added_elsewhere() {
        let forbid = rule("**", "^4$");
        let base = files(&[("old.txt", "4\n")]);
        let now = files(&[("new.txt", "4\n"), ("old.txt", "4\n")]);
        let found = judge(&forbid, None, &base, &now).unwrap();
        assert_eq!(found.added, [at("new.txt", 1)]);
    }

    #[test]
    fn skip_from_leaves_each_files_tests_out_of_the_count() {
        let forbid = rule("**", "use super::\\*");
        let skip = Pattern::parse("^#\\[cfg\\(test\\)\\]").unwrap();
        let text = "use super::*;\n#[cfg(test)]\nmod tests {\n    use super::*;\n}\n";
        let now = files(&[("a.rs", text), ("b.rs", "#[cfg(test)]\nuse super::*;\n")]);
        let found = judge(&forbid, Some(&skip), &files(&[]), &now).unwrap();
        assert_eq!(found.count, 1);
        assert_eq!(found.added, [at("a.rs", 1)]);
        assert_eq!(judge(&forbid, None, &files(&[]), &now).unwrap().count, 3);
    }

    #[test]
    fn the_feedback_names_the_fix_the_counts_and_at_most_twenty_lines() {
        let finding = ForbidFinding {
            rule: "forbid src/** #\\[allow\\(".into(),
            fix: "fix what the lint found".into(),
            base_count: 0,
            count: 25,
            added: (1..=25).map(|n| at("src/a.rs", n)).collect(),
        };
        let text = describe_failed(&finding, "main");
        assert!(
            text.starts_with(
                "- `forbid src/** #\\[allow\\(`: 0 on main; 25 now. Fix: fix what the lint found"
            ),
            "{text}"
        );
        assert!(text.contains("\n  - src/a.rs:20\n"), "{text}");
        assert!(!text.contains("src/a.rs:21"), "{text}");
        assert!(text.ends_with("\n  - and 5 more"), "{text}");
    }
}
