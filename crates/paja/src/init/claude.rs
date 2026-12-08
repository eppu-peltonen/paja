//! The "Working with Paja" section of a project's `CLAUDE.md`: how Paja works there and the
//! project's checks. Paja's own rules for its agents (the design rules among them) are not
//! written here: Mestari gives them to its agents in their prompts.

use std::path::Path;

use super::Detected;
use crate::design::OLD_INIT_DESIGN_RULES;
use crate::jono::Labels;

pub(super) const CLAUDE_FILE: &str = "CLAUDE.md";
const SECTION: &str = "## Working with Paja";

/// The list of rules for agents an older `paja init` wrote into the section, word for word;
/// Paja's builder and reviewers are given them in their prompts now.
const OLD_RULES: &str = "Rules for agents:\n\n\
- Keep changes small: one concern per pull request, and only what the issue asks for.
- A change that fixes a failing test must not edit that test. Do not change `.paja/` or `.github/` to make a change pass.
- Never commit secrets, private links or personal details.
- Errors you add say what to do next.
- If the issue leaves a decision only a person can make, ask instead of guessing.
";

/// The heading an older `paja init` wrote the design rules under, last in the section.
const OLD_DESIGN_HEADING: &str = "### Design rules\n\n";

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

/// A new `CLAUDE.md` for a planned project: a "What this is" paragraph with the plan's `summary`
/// first, pointing to the plan in `plan_file`, then the section.
pub(super) fn planned_claude_file(
    root: &Path,
    d: &Detected,
    labels: &Labels,
    summary: &str,
    plan_file: &str,
) -> String {
    format!(
        "# {}\n\n## What this is\n\n{} Who uses it, what the first version does, what is out of \
         scope and each decision, with who made it and why, are in [`{plan_file}`]({plan_file}).\
         \n\n{}",
        project_name(root),
        summary.split_whitespace().collect::<Vec<_>>().join(" "),
        section(d, labels)
    )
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
    let cleaned = without_old_rules(&text[start..end])?;
    let tail = &text[end..];
    let newline = if cleaned.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    let mut out = format!("{}{}{newline}", &text[..start], cleaned.trim_end());
    if !tail.is_empty() {
        out.push_str(newline);
        out.push_str(tail);
    }
    Some(out)
}

/// `section` without the "Rules for agents" list and the design rules an older `paja init` wrote
/// into it, each taken out only where it is still word for word what that `paja init` wrote, with
/// the blank line after it; the rest, the person's own lines and line endings, stays as it is.
/// None when there is neither.
fn without_old_rules(section: &str) -> Option<String> {
    let crlf = section.contains("\r\n");
    let mut text = section.replace("\r\n", "\n");
    let before = text.clone();
    let old_design = format!("{OLD_DESIGN_HEADING}{OLD_INIT_DESIGN_RULES}");
    for old in [OLD_RULES, old_design.as_str()] {
        // Only as whole lines: at the start of one, and ended by a blank line or the section's end.
        let Some(at) = text.match_indices(old).map(|(i, _)| i).find(|&i| {
            (i == 0 || text[..i].ends_with('\n'))
                && (text[i + old.len()..].is_empty() || text[i + old.len()..].starts_with('\n'))
        }) else {
            continue;
        };
        let end = (at + old.len() + 1).min(text.len());
        text.replace_range(at..end, "");
    }
    if text == before {
        return None;
    }
    Some(if crlf {
        text.replace('\n', "\r\n")
    } else {
        text
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The section as an older `paja init` wrote it.
    fn old_section() -> String {
        format!(
            "## Working with Paja\n\nPaja builds changes here.\n\n\
             Run these before saying a change is done:\n\n```sh\nmake test\n```\n\n\
             {OLD_RULES}\n{OLD_DESIGN_HEADING}{OLD_INIT_DESIGN_RULES}"
        )
    }

    const CLEAN: &str = "## Working with Paja\n\nPaja builds changes here.\n\n\
        Run these before saying a change is done:\n\n```sh\nmake test\n```\n";

    fn fix(text: &str) -> Option<String> {
        claude_file(
            Path::new("app"),
            Some(text.into()),
            &Detected::default(),
            &Labels::default(),
        )
    }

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
    fn a_planned_project_says_what_it_is_first_and_points_to_its_plan() {
        let text = planned_claude_file(
            Path::new("/home/me/books"),
            &Detected::default(),
            &Labels::default(),
            "A reading list\nfor readers.",
            "docs/plan.md",
        );
        assert!(
            text.starts_with(
                "# books\n\n## What this is\n\nA reading list for readers. Who uses it"
            ),
            "{text}"
        );
        assert!(text.contains("[`docs/plan.md`](docs/plan.md)."), "{text}");
        assert!(text.contains("\n\n## Working with Paja\n\n"), "{text}");
    }

    #[test]
    fn an_older_section_loses_paja_s_rules_and_keeps_the_rest() {
        let old = format!("# App\n\nMine.\n\n{}\n## Other\n\nKept.\n", old_section());
        let new = fix(&old).unwrap();
        assert_eq!(
            new,
            format!("# App\n\nMine.\n\n{CLEAN}\n## Other\n\nKept.\n")
        );
        assert_eq!(fix(&new), None);
        assert_eq!(fix(&old_section()).unwrap(), CLEAN);
    }

    #[test]
    fn the_person_s_own_lines_in_the_section_stay() {
        // A note after the old rules, with no heading of its own.
        let note = format!("{}\nMy own note: deploy with make ship.\n", old_section());
        assert_eq!(
            fix(&note).unwrap(),
            format!("{CLEAN}\nMy own note: deploy with make ship.\n")
        );
        // Rules the person edited, or an item they added to the list, are theirs now.
        let edited = old_section().replace("known to one module.", "known to one package.");
        let kept = fix(&edited).unwrap();
        assert!(kept.contains("known to one package."), "{kept}");
        assert!(!kept.contains("Rules for agents"), "{kept}");
        let added = old_section().replace(
            "instead of guessing.\n",
            "instead of guessing.\n- Deploy only from main.\n",
        );
        let kept = fix(&added).unwrap();
        assert!(
            kept.contains("Rules for agents:\n\n- Keep changes small"),
            "{kept}"
        );
        assert!(!kept.contains("### Design rules"), "{kept}");
    }

    #[test]
    fn a_crlf_file_keeps_its_line_endings() {
        let plain = "# App\r\n\r\n## Working with Paja\r\n\r\nPaja builds.\r\n";
        assert_eq!(fix(plain), None);
        let old = old_section().replace('\n', "\r\n");
        assert_eq!(fix(&old).unwrap(), CLEAN.replace('\n', "\r\n"));
    }

    #[test]
    fn a_file_without_the_section_gets_it_and_one_with_it_is_left_alone() {
        let new = fix("# App\n\nMine.").unwrap();
        assert!(
            new.starts_with("# App\n\nMine.\n\n## Working with Paja\n\n"),
            "{new}"
        );
        assert_eq!(fix(&new), None);
    }
}
