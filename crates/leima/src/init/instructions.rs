//! The section `leima init` adds to the repository's instructions file, which the harness gives
//! every session: how a change lands, and what `leima status` shows.

/// The instructions files a harness reads, the first one the repository has taken; with none,
/// the first is made.
pub const NAMES: [&str; 2] = ["CLAUDE.md", "AGENTS.md"];

const HEADING: &str = "## Landing changes with Leima";

const SECTION: &str = "\
## Landing changes with Leima

Leima holds this repository's standard (the files in its standard folder, read from the default
branch). Each change is one commit on its own branch, with a pull request. `leima check` judges
the commit (the structure rules, then each check); `leima status` shows what the head of the
branch has (`leima check`'s pass, each review and whether it counts, the owner's approvals) and
what it still needs. A change lands only with `leima land`, which merges the pull request once
it has all of that and CI passed; nothing is pushed to the default branch by hand.
";

/// `text` (None when the file is missing) with the section added at its end; None when it has
/// the section already.
pub fn with_section(text: Option<&str>) -> Option<String> {
    let text = text.unwrap_or_default();
    if text.lines().any(|line| line.trim() == HEADING) {
        return None;
    }
    let mut out = text.trim_end().to_string();
    if !out.is_empty() {
        out.push_str("\n\n");
    }
    out.push_str(SECTION);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_section_is_added_once_after_what_is_there() {
        let once = with_section(Some("# Project\n\nBuild with make.\n")).unwrap();
        assert!(once.starts_with("# Project\n\nBuild with make.\n\n## Landing"));
        assert!(once.contains("`leima land`") && once.contains("`leima status`"));
        assert_eq!(with_section(Some(&once)), None);
        assert!(with_section(None).unwrap().starts_with(HEADING));
    }
}
