//! The "Working with Paja" section of a project's `CLAUDE.md`: how Paja works there and the
//! project's checks. Paja's own rules for its agents (the design rules among them) are not
//! written here: Mestari gives them to its agents in their prompts.

use std::path::Path;

use super::Detected;
use crate::jono::Labels;

pub(super) const CLAUDE_FILE: &str = "CLAUDE.md";
const SECTION: &str = "## Working with Paja";

/// The line that opens the list of rules an older `paja init` wrote into the section, which
/// Paja's prompts now carry; its list items follow it.
const OLD_RULES: &str = "Rules for agents:";
/// The heading of the design rules an older `paja init` wrote last in the section; they run to
/// the next heading.
const OLD_DESIGN_HEADING: &str = "### Design rules";

/// The "Working with Paja" section: how Paja works here and the project's checks.
fn section(d: &Detected, labels: &Labels) -> String {
    let mut text = format!(
        "{SECTION}\n\n\
         Paja builds changes here from GitHub issues labelled `{}`: an agent writes the change, \
         Vasara runs the commands in `.paja/checks`, and independent reviewer agents decide whether it \
         lands. Paja's settings for this repository are in `.paja/`, read from the default branch.\n\n",
        labels.work
    );
    if d.checks.is_empty() {
        text.push_str(
            "Run the project's checks (listed in `.paja/checks`) before saying a change is done.\n",
        );
    } else {
        text.push_str("Run these before saying a change is done:\n\n```sh\n");
        for check in &d.checks {
            text.push_str(&check.command);
            text.push('\n');
        }
        text.push_str("```\n");
    }
    text
}

/// The project's name for a new `CLAUDE.md`'s title: the name of its checkout at `root`.
fn project_name(root: &Path) -> String {
    root.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Project".into())
}

/// A new `CLAUDE.md` for the project checked out at `root`, with the section.
pub(super) fn new_claude_file(root: &Path, d: &Detected, labels: &Labels) -> String {
    format!("# {}\n\n{}", project_name(root), section(d, labels))
}

/// `CLAUDE.md` for the project checked out at `root`: with the section added when it lacks one,
/// or with the rules an older `paja init` wrote into its section taken out. None when there is
/// nothing to change, so it is left alone.
pub(super) fn claude_file(
    root: &Path,
    existing: Option<String>,
    d: &Detected,
    labels: &Labels,
) -> Option<String> {
    let Some(mut text) = existing else {
        return Some(new_claude_file(root, d, labels));
    };
    let Some(start) = text.find(SECTION) else {
        if !text.ends_with('\n') {
            text.push('\n');
        }
        text.push('\n');
        text.push_str(&section(d, labels));
        return Some(text);
    };
    // The section runs to the next heading of its level, or the end of the file.
    let after = start + SECTION.len();
    let end = text[after..]
        .find("\n## ")
        .map_or(text.len(), |i| after + i + 1);
    let cleaned = without_old_rules(&text[start..end]);
    if cleaned == text[start..end] {
        return None;
    }
    let tail = &text[end..];
    let mut out = format!("{}{}", &text[..start], cleaned.trim_end());
    out.push('\n');
    if !tail.is_empty() {
        out.push('\n');
        out.push_str(tail);
    }
    Some(out)
}

/// `section` without the "Rules for agents" list and the design rules an older `paja init`
/// wrote into it; the rest of it, the person's own lines included, stays as it is.
fn without_old_rules(section: &str) -> String {
    let mut kept = Vec::new();
    let mut lines = section.lines().peekable();
    while let Some(line) = lines.next() {
        if line.trim() == OLD_DESIGN_HEADING {
            // Up to the next heading, which is the person's.
            while lines.next_if(|l| !l.starts_with('#')).is_some() {}
            continue;
        }
        if line.trim() == OLD_RULES {
            // The blank lines after it and its list items go too; so does the blank line before
            // it, as the one after the list stays.
            while lines.next_if(|l| l.trim().is_empty()).is_some() {}
            while lines
                .next_if(|l| l.starts_with("- ") || l.starts_with("  "))
                .is_some()
            {}
            if kept.last().is_some_and(|l: &&str| l.trim().is_empty()) {
                kept.pop();
            }
            continue;
        }
        kept.push(line);
    }
    let mut out = kept.join("\n");
    if section.ends_with('\n') {
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The section as `paja init` wrote it before Paja's prompts carried its rules.
    const OLD_SECTION: &str = "## Working with Paja\n\n\
        Paja builds changes here.\n\n\
        Run these before saying a change is done:\n\n```sh\nmake test\n```\n\n\
        Rules for agents:\n\n\
        - Keep changes small.\n\
        - Never commit secrets.\n\n\
        ### Design rules\n\n\
        1. **One owner per decision.** Known to one module.\n\
        2. **An interface is narrower than what it hides.**\n\n\
        Code already here that breaks a rule is not a reason to break it again.\n";

    #[test]
    fn the_section_says_how_paja_works_and_carries_no_rules_of_paja() {
        let text = new_claude_file(
            Path::new("/home/me/weather"),
            &Detected::default(),
            &Labels::default(),
        );
        assert!(
            text.starts_with("# weather\n\n## Working with Paja\n\n"),
            "{text}"
        );
        assert!(text.contains("issues labelled `factory`"), "{text}");
        for gone in ["Rules for agents", "Design rules", "One owner per decision"] {
            assert!(!text.contains(gone), "{gone} in {text}");
        }
    }

    #[test]
    fn an_older_section_loses_paja_s_rules_and_keeps_the_rest() {
        let (d, labels) = (Detected::default(), Labels::default());
        let old = format!("# App\n\nMine.\n\n{OLD_SECTION}\n## Other\n\nKept.\n");
        let new = claude_file(Path::new("app"), Some(old), &d, &labels).unwrap();
        assert_eq!(
            new,
            "# App\n\nMine.\n\n## Working with Paja\n\nPaja builds changes here.\n\n\
             Run these before saying a change is done:\n\n```sh\nmake test\n```\n\n\
             ## Other\n\nKept.\n"
        );
        assert_eq!(claude_file(Path::new("app"), Some(new), &d, &labels), None);
        let last = claude_file(Path::new("app"), Some(OLD_SECTION.into()), &d, &labels).unwrap();
        assert!(last.ends_with("make test\n```\n"), "{last}");
        let notes = format!("{OLD_SECTION}\n### My notes\n\nMine too.\n");
        let kept = claude_file(Path::new("app"), Some(notes), &d, &labels).unwrap();
        assert!(
            kept.ends_with("make test\n```\n\n### My notes\n\nMine too.\n"),
            "{kept}"
        );
    }

    #[test]
    fn a_file_without_the_section_gets_it_and_one_with_it_is_left_alone() {
        let (d, labels) = (Detected::default(), Labels::default());
        let new =
            claude_file(Path::new("app"), Some("# App\n\nMine.".into()), &d, &labels).unwrap();
        assert!(
            new.starts_with("# App\n\nMine.\n\n## Working with Paja\n\n"),
            "{new}"
        );
        assert_eq!(claude_file(Path::new("app"), Some(new), &d, &labels), None);
    }
}
