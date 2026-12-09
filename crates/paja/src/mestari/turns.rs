//! Owns what an agent is told about its turn limit, and how a builder that reaches it hands its
//! work to the next session: the sentence every prompt gains, the builder's `Left:` lines, and
//! the feedback that starts the next build. Plain functions of the cap, the commits and the
//! lines; the cap itself is `.paja/models`' (`Models::max_turns`).
//!
//! Used by: `session`, `builder`, `decide`, `mod`.

/// The sentence an agent's prompt gains: how many turns its session has (`cap`, the value
/// passed as `--max-turns`). The cap is a backstop, so the sentence says it is no target.
pub(super) fn limit(cap: u32) -> String {
    format!(
        "This session has at most {cap} turns. The limit is a backstop against going in \
         circles, not a target: do the work properly within it, neither rushing nor stopping \
         early."
    )
}

/// How the builder's message names a piece of work it left: a line starting with this.
const LEFT: &str = "Left:";

/// What the builder is told about ending near its limit.
pub(super) fn near_the_limit() -> String {
    format!(
        "If you see you will not finish within your turn limit, don't cut the work down to fit: \
         commit what works (the checks need not pass yet), and from then on end each message \
         with a line `{LEFT} <what remains>` for each piece still to do. The next session \
         carries on from your commits and those lines."
    )
}

/// The `Left:` lines of the builder's last message `text`, each without its prefix.
pub(super) fn left_in(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.trim().strip_prefix(LEFT))
        .map(str::trim)
        .filter(|left| !left.is_empty())
        .map(str::to_string)
        .collect()
}

/// What a builder session that reached its turn limit leaves the next one.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct HandOver {
    /// The commits it made, oldest first, as `<id> <subject>`.
    pub(super) commits: Vec<String>,
    /// What it said is left ([`left_in`] its last message).
    pub(super) left: Vec<String>,
}

impl HandOver {
    /// The session made `commits` and said `text` last.
    pub(super) fn new(commits: Vec<String>, text: &str) -> Self {
        HandOver {
            commits,
            left: left_in(text),
        }
    }

    /// The feedback that starts the next build session, after the earlier one stopped because
    /// `note`: what it committed and what it said is left, and to carry on from there.
    pub(super) fn feedback(&self, note: &str) -> String {
        let mut text = format!("Your last session stopped because {note}, before it finished.");
        if self.commits.is_empty() {
            text.push_str(" It committed nothing.");
        } else {
            text.push_str(&format!(" It committed:\n\n{}", listed(&self.commits)));
        }
        match self.left() {
            Some(left) => text.push_str(&format!("\n\n{left}")),
            None => text.push_str(
                "\n\nIt didn't say what is left: compare the branch with what the issue asks for.",
            ),
        }
        text.push_str(
            "\n\nCarry on from there: do what is left, keep what it committed unless it is wrong, \
             and commit.",
        );
        text
    }

    /// What the session said is left, as a paragraph; None when it said nothing.
    pub(super) fn left(&self) -> Option<String> {
        (!self.left.is_empty()).then(|| format!("It said this is left:\n\n{}", listed(&self.left)))
    }
}

/// `items` as a Markdown list.
fn listed(items: &[String]) -> String {
    items
        .iter()
        .map(|item| format!("- {item}"))
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::{left_in, limit, near_the_limit, HandOver};

    const NOTE: &str = "the builder hit the turn limit of 80";

    #[test]
    fn the_limit_sentence_names_the_cap_and_says_it_is_a_backstop() {
        let said = limit(80);
        assert!(said.contains("at most 80 turns"), "{said}");
        assert!(said.contains("backstop"), "{said}");
        assert!(said.contains("not a target"), "{said}");
        assert!(limit(7).contains("at most 7 turns"));
        let ending = near_the_limit();
        assert!(ending.contains("`Left: <what remains>`"), "{ending}");
        assert!(
            ending.contains("don't cut the work down to fit"),
            "{ending}"
        );
    }

    #[test]
    fn left_lines_are_read_from_the_last_message() {
        let text =
            "Committed the parser.\n  Left: wire the CLI \nNot Left: this\nLeft:\nLeft: docs";
        assert_eq!(left_in(text), ["wire the CLI", "docs"]);
        assert!(left_in("All done.").is_empty());
    }

    #[test]
    fn the_hand_over_names_the_commits_and_the_left_work() {
        let commits = vec![
            "a1b2c3d Parse the config".to_string(),
            "e4f5 Test it".into(),
        ];
        let handed = HandOver::new(commits, "Stopping.\nLeft: wire the CLI\nLeft: docs");
        let feedback = handed.feedback(NOTE);
        assert!(
            feedback.starts_with(
                "Your last session stopped because the builder hit the turn limit of 80, before \
                 it finished. It committed:\n\n- a1b2c3d Parse the config\n- e4f5 Test it"
            ),
            "{feedback}"
        );
        assert!(
            feedback.contains("It said this is left:\n\n- wire the CLI\n- docs"),
            "{feedback}"
        );
        assert!(feedback.ends_with("and commit."), "{feedback}");
        for gone in ["Finish smaller", "long explorations", "outputs short"] {
            assert!(!feedback.contains(gone), "{gone}: {feedback}");
        }
    }

    #[test]
    fn the_hand_over_without_left_lines_names_the_commits_only() {
        let handed = HandOver::new(vec!["a1b2c3d Parse the config".into()], "Running tests.");
        assert_eq!(handed.left(), None);
        let feedback = handed.feedback(NOTE);
        assert!(
            feedback.contains("It committed:\n\n- a1b2c3d Parse the config"),
            "{feedback}"
        );
        assert!(
            feedback.contains("It didn't say what is left"),
            "{feedback}"
        );
        assert!(!feedback.contains("It said this is left"), "{feedback}");
    }

    #[test]
    fn the_hand_over_with_neither_says_nothing_was_committed() {
        let feedback = HandOver::default().feedback(NOTE);
        assert!(feedback.contains("It committed nothing."), "{feedback}");
        assert!(
            feedback.contains("It didn't say what is left"),
            "{feedback}"
        );
        assert!(feedback.contains("Carry on from there"), "{feedback}");
    }
}
