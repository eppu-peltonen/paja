//! The "Working with Paja" section of a project's `CLAUDE.md`: how Paja works there and the
//! project's checks. Paja's own rules for its agents (the design rules among them) are not
//! written here: Mestari gives them to its agents in their prompts.

use std::path::Path;

use super::Detected;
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

/// The design rules an older `paja init` wrote last in the section, word for word; Paja's agents
/// are given them in their prompts now.
const OLD_DESIGN_RULES: &str = "### Design rules\n\n\
1. **One owner per decision.** A file format, a wire shape, a tool's output or a policy number is known to one module.
2. **An interface is narrower than what it hides.** Keep things private unless a caller needs them.
3. **Decisions don't depend on mechanisms.** Code that decides takes and returns data; processes, files, network, clock and environment stay at the edge. No module cycles.
4. **Outside data is parsed once, at the edge.** It becomes typed values where it enters; a closed set is an enum, not a string.
5. **State is named.** Stages are named states and transitions, not flags and mutable locals in one long function.
6. **Units stay small enough to hold in the head.** Functions, parameter lists and files keep their budgets (`.paja/structure` and the linter's limits); split by responsibility, and values that travel together become one type.
7. **An abstraction pays for itself.** An interface needs a second implementation, a volatile dependency or a decision to hide; no pass-through layers.
8. **Make room first.** Reshape with behaviour unchanged, then change; never add to a unit already over its budget.
9. **What a machine can check, a machine checks.** Mechanical rules live in `.paja/structure` or the linter; never suppress a check to pass it.
10. **Tests go through the interface.** Test the public surface, decisions without the world, and the wiring end to end.

Code already here that breaks a rule is not a reason to break it again.
";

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
    for old in [OLD_RULES, OLD_DESIGN_RULES] {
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
             {OLD_RULES}\n{OLD_DESIGN_RULES}"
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
