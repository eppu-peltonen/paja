//! The structure rules (`structure` in the standard's folder): one per line, `#` comments. What
//! each rule says is decided here; how a change is judged by them is the caller's.

use serde::{Serialize, Serializer};

use super::glob;

/// How the lines of the structure file are written, for the errors that say how to fix one.
pub const FORMAT: &str = "`file-lines <most lines> <path glob> [<path glob>...]`, \
                      `forbid <path glob> [!<path glob>...] <regex> -- <what to do instead>` or `skip-from <regex>`";

/// One structure rule.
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

/// The rules of the structure file at `path`, its text read from `on`. A line that can't be
/// read is an error naming the file, `on` and the line, so a mistake stops the pass rather than
/// judging by fewer rules than the file meant.
pub fn parse(text: &str, path: &str, on: &str) -> anyhow::Result<Vec<Rule>> {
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
                    "{path} on {on}, line {}: {why}; write {FORMAT} there",
                    index + 1
                )
            })?;
        rules.push(rule);
    }
    Ok(rules)
}

/// The `skip-from` pattern, if the rules have one.
pub fn skip_from(rules: &[Rule]) -> Option<&Pattern> {
    rules.iter().find_map(|rule| match rule {
        Rule::SkipFrom { pattern } => Some(pattern),
        _ => None,
    })
}

fn parse_line(line: &str) -> Result<Rule, String> {
    let (keyword, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    match keyword {
        "file-lines" => parse_file_lines(rest),
        "forbid" => parse_forbid(rest).map(Rule::Forbid),
        "skip-from" => match rest.trim() {
            "" => Err("the rule has no regex".into()),
            pattern => Pattern::parse(pattern).map(|pattern| Rule::SkipFrom { pattern }),
        },
        other => Err(format!("`{other}` is not a rule Leima knows")),
    }
}

fn parse_file_lines(rest: &str) -> Result<Rule, String> {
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

/// A regex matched against one line at a time, kept as it is written.
#[derive(Debug, Clone)]
pub struct Pattern(regex::Regex);

impl Pattern {
    /// The regex `text` compiles to, or why it doesn't.
    fn parse(text: &str) -> Result<Self, String> {
        regex::Regex::new(text)
            .map(Pattern)
            .map_err(|e| format!("`{text}` is not a regex: {e}"))
    }

    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    pub fn is_match(&self, line: &str) -> bool {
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
    /// The rule as findings name it.
    pub fn name(&self) -> String {
        let except: String = self.except.iter().map(|g| format!(" !{g}")).collect();
        format!("forbid {}{except} {}", self.glob, self.pattern.as_str())
    }

    /// Whether the rule counts the lines of `path`.
    pub fn covers(&self, path: &str) -> bool {
        glob::matches(&self.glob, path) && !self.except.iter().any(|g| glob::matches(g, path))
    }
}

/// The rule written after `forbid` on a line.
fn parse_forbid(rest: &str) -> Result<Forbid, String> {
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

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(budget: usize, globs: &[&str]) -> Rule {
        Rule::FileLines {
            budget,
            globs: globs.iter().map(|g| g.to_string()).collect(),
        }
    }

    #[test]
    fn the_file_is_read_line_by_line_and_a_bad_line_names_itself() {
        let text =
            "# budgets\n\nfile-lines 800 crates/paja/src/**\n  file-lines 400 a/*.js b/*.js\n\
                    forbid src/a.rs  crate::b  -- move it down\nskip-from ^#\\[cfg\\(test\\)\\]\n";
        let parsed = parse(text, ".paja/structure", "origin/main").unwrap();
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
            let err = parse(&format!("# c\n{line}\n"), ".leima/structure", "main")
                .unwrap_err()
                .to_string();
            assert!(err.contains(".leima/structure on main, line 2: "), "{err}");
            assert!(err.contains(says), "{line}: {err}");
            assert!(err.contains(FORMAT), "{err}");
        }
        let twice = parse("skip-from a\nskip-from b\n", "s", "main").unwrap_err();
        assert!(twice.to_string().contains("line 2: a second `skip-from`"));
        assert!(parse("", "s", "main").unwrap().is_empty());
    }

    #[test]
    fn a_forbid_rule_reads_its_glob_regex_and_fix() {
        let forbid = parse_forbid("  src/**   #\\[(allow|expect)\\(   --  fix the lint ").unwrap();
        assert_eq!(forbid.glob, "src/**");
        assert_eq!(forbid.pattern.as_str(), "#\\[(allow|expect)\\(");
        assert_eq!(forbid.fix, "fix the lint");
        let spaced = parse_forbid("a.rs use a--b -- move it -- down").unwrap();
        assert_eq!(spaced.pattern.as_str(), "use a--b");
        assert_eq!(spaced.fix, "move it -- down");
        assert!(spaced.except.is_empty());
    }

    #[test]
    fn a_forbid_rule_leaves_out_the_files_its_bang_globs_match() {
        let forbid =
            parse_forbid("src/** !src/env.rs !src/main.rs env::var -- ask env.rs").unwrap();
        assert_eq!(forbid.except, ["src/env.rs", "src/main.rs"]);
        assert_eq!(forbid.pattern.as_str(), "env::var");
        assert_eq!(
            forbid.name(),
            "forbid src/** !src/env.rs !src/main.rs env::var"
        );
        assert!(forbid.covers("src/a.rs") && !forbid.covers("src/env.rs"));
        let err = parse_forbid("src/** !/x.rs a -- b").unwrap_err();
        assert!(err.contains("`/x.rs` is not a path"), "{err}");
    }

    #[test]
    fn a_forbid_rule_without_a_fix_or_with_a_bad_regex_says_why() {
        for (rest, says) in [
            ("src/** crate::mestari", "no ` -- `"),
            ("src/** crate::mestari --", "nothing after ` -- `"),
            ("src/** -- fix it", "no regex"),
            ("src/** ( -- fix it", "`(` is not a regex"),
            ("/src/** x -- fix it", "is not a path"),
            ("", "no path glob"),
        ] {
            let err = parse_forbid(rest).unwrap_err();
            assert!(err.contains(says), "{rest}: {err}");
        }
    }
}
