//! The "Working with Paja" section of a project's `CLAUDE.md`: the project's checks, the rules
//! for agents and the design rules.

use std::path::Path;

use super::Detected;
use crate::jono::Labels;

pub(super) const CLAUDE_FILE: &str = "CLAUDE.md";
const SECTION: &str = "## Working with Paja";
const DESIGN_HEADING: &str = "### Design rules";

/// How code is shaped, in words that fit any project.
const DESIGN_RULES: &str = "\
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

fn design_rules() -> String {
    format!("{DESIGN_HEADING}\n\n{DESIGN_RULES}")
}

/// The "Working with Paja" section: the project's commands and the rules for agents.
fn section(d: &Detected, labels: &Labels) -> String {
    let mut text = format!(
        "{SECTION}\n\n\
         Paja builds changes here from GitHub issues labelled `{}`: an agent writes the change, \
         Vasara runs the commands in `.paja/checks`, and independent reviewer agents decide whether it \
         lands.\n\n",
        labels.work
    );
    if d.checks.is_empty() {
        text.push_str("Run the project's checks (listed in `.paja/checks`) before saying a change is done.\n\n");
    } else {
        text.push_str("Run these before saying a change is done:\n\n```sh\n");
        for check in &d.checks {
            text.push_str(&check.command);
            text.push('\n');
        }
        text.push_str("```\n\n");
    }
    text.push_str(
        "Rules for agents:\n\n\
         - Keep changes small: one concern per pull request, and only what the issue asks for.\n\
         - A change that fixes a failing test must not edit that test. Do not change `.paja/` or `.github/` \
         to make a change pass.\n\
         - Never commit secrets, private links or personal details.\n\
         - Errors you add say what to do next.\n\
         - If the issue leaves a decision only a person can make, ask instead of guessing.\n\n",
    );
    text.push_str(&design_rules());
    text
}

/// A new `CLAUDE.md` for the project in `root`, with the section.
pub(super) fn new_claude_file(root: &Path, d: &Detected, labels: &Labels) -> String {
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Project".into());
    format!("# {name}\n\n{}", section(d, labels))
}

/// `CLAUDE.md` with what it lacks of the section: all of it, or the design rules of a section
/// an older `paja init` wrote. None when it has both, so it is left alone.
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
    if text[start..].contains(DESIGN_HEADING) {
        return None;
    }
    // At the end of the section: before the next heading of its level, or the end of the file.
    let after = start + SECTION.len();
    let end = text[after..]
        .find("\n## ")
        .map_or(text.len(), |i| after + i + 1);
    let (head, tail) = text.split_at(end);
    let mut out = format!("{}\n\n{}", head.trim_end(), design_rules());
    if !tail.is_empty() {
        out.push('\n');
        out.push_str(tail);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_section_has_the_ten_design_rules() {
        let text = section(&Detected::default(), &Labels::default());
        let rules = text.split_once(DESIGN_HEADING).unwrap().1;
        for n in 1..=10 {
            assert!(rules.contains(&format!("\n{n}. **")), "rule {n} missing");
        }
        assert!(!rules.contains("\n11. "));
        assert!(text
            .trim_end()
            .ends_with("Code already here that breaks a rule is not a reason to break it again."));
    }

    #[test]
    fn an_older_section_gets_the_design_rules_once_and_the_rest_stays() {
        let (d, labels) = (Detected::default(), Labels::default());
        let old = "# App\n\n## Working with Paja\n\nAlready here.\n\n## Other\n\nKept.\n";
        let new = claude_file(Path::new("app"), Some(old.into()), &d, &labels).unwrap();
        assert!(
            new.starts_with("# App\n\n## Working with Paja\n\nAlready here.\n\n### Design rules\n"),
            "{new}"
        );
        assert!(new.ends_with("again.\n\n## Other\n\nKept.\n"), "{new}");
        assert_eq!(claude_file(Path::new("app"), Some(new), &d, &labels), None);
        let last = claude_file(
            Path::new("app"),
            Some("## Working with Paja\n\nHere.".into()),
            &d,
            &labels,
        )
        .unwrap();
        assert!(last.starts_with("## Working with Paja\n\nHere.\n\n### Design rules\n"));
    }
}
