//! `.paja/huolto`: the axes Huolto checks the codebase along, read from the default branch only,
//! never from a branch under review. Nothing else reads the file. One block per axis:
//!
//! ```text
//! axis desk
//!   paths desk/ui/**
//!   rules docs/design/desk.md
//!   measure findings
//! ```
//!
//! `axis <slug>` opens a block (lowercase letters, digits and `-`, unique in the file); `paths`
//! names what the axis covers in the globs of `.paja/structure`; `rules <path>[#<heading>]` is
//! where its standard lives, only that section with a heading; `measure findings` counts the
//! problems found, and `measure command <program> <args>...` runs a command whose stdout's last
//! line is a number. `#` comments and blank lines are allowed. Without the file one axis applies,
//! [`Axis::design`].

use std::path::Path;

use anyhow::{anyhow, Context, Result};

use crate::ahjo::Untampered;
use crate::mestari::vcs::read_from_base;
use crate::structure::{glob_matches, invalid_glob};

/// The file, on the default branch.
pub const HUOLTO_FILE: &str = ".paja/huolto";
/// The built-in axis: the project's design rules over the whole tree.
pub const DESIGN: &str = "design";

/// How the lines of [`HUOLTO_FILE`] are written, for the errors that say how to fix one.
const FORMAT: &str = "`axis <slug>`, then `paths <glob>...`, `rules <path>[#<heading>]` and \
                      `measure findings` or `measure command <program> <args>...`";

/// One thing the codebase is checked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Axis {
    pub slug: String,
    /// The globs of the files it covers.
    pub paths: Vec<String>,
    pub rules: Rules,
    pub measure: Measure,
}

/// Where an axis's standard lives: a file on the default branch, or one section of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rules {
    pub path: String,
    /// The section's heading, matched without letter case; the whole file when None.
    pub heading: Option<String>,
}

/// What a run of an axis counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Measure {
    /// The problems the agent found.
    Findings,
    /// The number on the last line of what this program and its arguments print.
    Command(Vec<String>),
}

impl Axis {
    /// The axis that applies when [`HUOLTO_FILE`] is missing: the design rules section of
    /// `CLAUDE.md` over the whole tree, counting findings.
    pub fn design() -> Axis {
        Axis {
            slug: DESIGN.to_string(),
            paths: vec!["**".to_string()],
            rules: Rules {
                path: "CLAUDE.md".to_string(),
                heading: Some("Design rules".to_string()),
            },
            measure: Measure::Findings,
        }
    }

    /// Whether the axis covers the file at `path`.
    pub fn covers(&self, path: &str) -> bool {
        self.paths.iter().any(|glob| glob_matches(glob, path))
    }
}

impl std::fmt::Display for Rules {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match &self.heading {
            Some(heading) => write!(f, "{}#{heading}", self.path),
            None => write!(f, "{}", self.path),
        }
    }
}

/// The axes of commit `base` of `branch` in the repository at `repo`.
pub(in crate::mestari) fn at(repo: &Path, base: &str, branch: &str) -> Result<Vec<Axis>> {
    let text = read_from_base(repo, base, HUOLTO_FILE)
        .with_context(|| format!("reading {HUOLTO_FILE} from {branch}"))?;
    parse(text.as_deref(), branch)
}

/// The axes of the default branch of the checkout `ok` proved untampered, as last fetched.
pub(in crate::mestari) fn on_default_branch(ok: &Untampered) -> Result<Vec<Axis>> {
    let text = crate::ahjo::show_on_default_branch(ok, HUOLTO_FILE)?;
    parse(text.as_deref(), "the default branch")
}

/// The axes of a [`HUOLTO_FILE`] text read from `branch`, or [`Axis::design`] alone when there
/// is none. A line Paja can't read is an error naming the file, the branch and the line.
pub(in crate::mestari) fn parse(text: Option<&str>, branch: &str) -> Result<Vec<Axis>> {
    let Some(text) = text else {
        return Ok(vec![Axis::design()]);
    };
    let mut axes: Vec<Draft> = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let at = index + 1;
        read_line(&mut axes, line, at).map_err(|why| {
            anyhow!("{HUOLTO_FILE} on {branch}, line {at}: {why}; write {FORMAT} there")
        })?;
    }
    if axes.is_empty() {
        return Err(anyhow!(
            "{HUOLTO_FILE} on {branch} declares no axis; write {FORMAT} there, or remove the \
             file to check the design rules alone"
        ));
    }
    axes.into_iter()
        .map(|draft| {
            let at = draft.line;
            draft.finish().map_err(|why| {
                anyhow!("{HUOLTO_FILE} on {branch}, line {at}: {why}; write {FORMAT} there")
            })
        })
        .collect()
}

/// An axis being read: its slug, the line it opens on and what its block has set so far.
struct Draft {
    slug: String,
    line: usize,
    paths: Option<Vec<String>>,
    rules: Option<Rules>,
    measure: Option<Measure>,
}

impl Draft {
    fn finish(self) -> std::result::Result<Axis, String> {
        let missing = |what: &str| format!("axis `{}` has no `{what}` line", self.slug);
        Ok(Axis {
            paths: self.paths.ok_or_else(|| missing("paths"))?,
            rules: self.rules.ok_or_else(|| missing("rules"))?,
            measure: self.measure.ok_or_else(|| missing("measure"))?,
            slug: self.slug,
        })
    }
}

/// Read one line into `axes`: a new axis, or a setting of the last one.
fn read_line(axes: &mut Vec<Draft>, line: &str, at: usize) -> std::result::Result<(), String> {
    let (keyword, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
    let rest = rest.trim();
    if keyword == "axis" {
        let slug = slug(rest)?;
        if axes.iter().any(|a| a.slug == slug) {
            return Err(format!("axis `{slug}` is declared twice"));
        }
        axes.push(Draft {
            slug,
            line: at,
            paths: None,
            rules: None,
            measure: None,
        });
        return Ok(());
    }
    let Some(axis) = axes.last_mut() else {
        return Err(format!("`{keyword}` comes before any `axis` line"));
    };
    let slug = axis.slug.as_str();
    match keyword {
        "paths" => set(&mut axis.paths, paths(rest)?, slug, keyword),
        "rules" => set(&mut axis.rules, rules(rest)?, slug, keyword),
        "measure" => set(&mut axis.measure, measure(rest)?, slug, keyword),
        other => Err(format!("`{other}` is not a keyword of the file")),
    }
}

/// Fill an axis's `slot` with `value`, set by its `keyword` line; an error when it was set.
fn set<T>(
    slot: &mut Option<T>,
    value: T,
    axis: &str,
    keyword: &str,
) -> std::result::Result<(), String> {
    if slot.is_some() {
        return Err(format!("axis `{axis}` sets `{keyword}` twice"));
    }
    *slot = Some(value);
    Ok(())
}

fn slug(text: &str) -> std::result::Result<String, String> {
    let good = !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
    if good {
        Ok(text.to_string())
    } else {
        Err(format!(
            "`{text}` is not an axis slug: use lowercase letters, digits and `-`"
        ))
    }
}

fn paths(text: &str) -> std::result::Result<Vec<String>, String> {
    let globs: Vec<String> = text.split_whitespace().map(str::to_string).collect();
    if globs.is_empty() {
        return Err("`paths` names no glob".to_string());
    }
    match globs.iter().find_map(|glob| invalid_glob(glob)) {
        Some(why) => Err(why),
        None => Ok(globs),
    }
}

fn rules(text: &str) -> std::result::Result<Rules, String> {
    let (path, heading) = match text.split_once('#') {
        Some((path, heading)) => (path.trim(), Some(heading.trim())),
        None => (text, None),
    };
    if path.is_empty() || path.contains(char::is_whitespace) {
        return Err("`rules` names no file; write the file's path from the top of the tree".into());
    }
    if let Some(why) = invalid_glob(path) {
        return Err(why);
    }
    if heading == Some("") {
        return Err("`rules` has an empty heading after `#`".to_string());
    }
    Ok(Rules {
        path: path.to_string(),
        heading: heading.map(str::to_string),
    })
}

fn measure(text: &str) -> std::result::Result<Measure, String> {
    let mut words = text.split_whitespace();
    match (words.next(), words.next()) {
        (Some("findings"), None) => Ok(Measure::Findings),
        (Some("command"), Some(program)) => Ok(Measure::Command(
            std::iter::once(program)
                .chain(words)
                .map(str::to_string)
                .collect(),
        )),
        (Some("command"), None) => Err("`measure command` names no program".to_string()),
        _ => Err(format!(
            "`measure {text}` is neither `findings` nor `command`"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO: &str = "# Huolto's axes\n\
                       axis design\n  paths crates/** desk/src/**\n  rules CLAUDE.md#Design rules\n  measure findings\n\
                       \n\
                       axis desk\n  paths desk/ui/**\n  rules docs/design/desk.md\n\
                       \x20 measure command cargo run -q -- count\n";

    fn fails(text: &str) -> String {
        parse(Some(text), "main").unwrap_err().to_string()
    }

    #[test]
    fn each_block_is_a_typed_axis() {
        let axes = parse(Some(TWO), "main").unwrap();
        assert_eq!(axes.len(), 2);
        assert_eq!(
            axes[0],
            Axis {
                slug: "design".into(),
                paths: vec!["crates/**".into(), "desk/src/**".into()],
                rules: Rules {
                    path: "CLAUDE.md".into(),
                    heading: Some("Design rules".into()),
                },
                measure: Measure::Findings,
            }
        );
        assert_eq!(axes[1].slug, "desk");
        assert_eq!(axes[1].rules.heading, None);
        assert_eq!(axes[1].rules.to_string(), "docs/design/desk.md");
        assert_eq!(
            axes[1].measure,
            Measure::Command(
                ["cargo", "run", "-q", "--", "count"]
                    .map(String::from)
                    .into()
            )
        );
        assert!(axes[1].covers("desk/ui/desk.css"));
        assert!(!axes[1].covers("desk/src/main.rs"));
    }

    #[test]
    fn without_the_file_the_design_axis_covers_everything() {
        let axes = parse(None, "main").unwrap();
        assert_eq!(axes, [Axis::design()]);
        assert_eq!(axes[0].rules.to_string(), "CLAUDE.md#Design rules");
        assert!(axes[0].covers("src/main.rs") && axes[0].covers("README.md"));
    }

    #[test]
    fn a_malformed_line_names_the_file_the_line_and_the_fix() {
        let err = fails("axis Desk\n");
        assert!(err.starts_with(".paja/huolto on main, line 1: `Desk` is not an axis slug"));
        assert!(err.contains("write `axis <slug>`"), "{err}");
        assert!(fails("paths a/**\n").contains("line 1: `paths` comes before any `axis` line"));
        let twice = "axis a\npaths x/**\nrules R.md\nmeasure findings\naxis a\n";
        assert!(fails(twice).contains("line 5: axis `a` is declared twice"));
        assert!(fails("axis a\npaths x\npaths y\n").contains("line 3: axis `a` sets `paths` twice"));
        assert!(fails("axis a\nscope x\n").contains("line 2: `scope` is not a keyword"));
        assert!(fails("axis a\npaths\n").contains("`paths` names no glob"));
        assert!(fails("axis a\npaths /abs/**\n").contains("is not a path from the top"));
        assert!(fails("axis a\nrules R.md#\n").contains("empty heading"));
        assert!(fails("axis a\nrules #x\n").contains("`rules` names no file"));
        assert!(fails("axis a\nmeasure lines\n").contains("neither `findings` nor `command`"));
        assert!(fails("axis a\nmeasure command\n").contains("names no program"));
        let missing = fails("# x\naxis a\npaths x/**\nmeasure findings\n");
        assert!(
            missing.contains("line 2: axis `a` has no `rules` line"),
            "{missing}"
        );
        assert!(fails("# nothing\n").contains("declares no axis"));
    }
}
