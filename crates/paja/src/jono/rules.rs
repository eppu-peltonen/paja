//! `.paja/queue`: the repository's queue settings, read from the default branch.

use anyhow::{bail, Result};

use crate::ahjo::Untampered;

/// The repository's queue settings, read from the default branch.
pub const QUEUE_FILE: &str = ".paja/queue";

/// Queue settings (`.paja/queue` on the default branch). Without the file, or without a line,
/// every setting has its default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct QueueRules {
    /// Whether Jono takes follow-up issues when no work item is ready (`follow-ups = on|off`).
    pub follow_ups: bool,
    /// Whether an idle Paja surveys the codebase once a week (`survey = weekly|off`).
    pub survey: bool,
    /// Whose labelled issues are work (`authors = writers|anyone`).
    pub authors: Authors,
}

impl Default for QueueRules {
    fn default() -> Self {
        QueueRules {
            follow_ups: true,
            survey: true,
            authors: Authors::Writers,
        }
    }
}

/// Whose labelled issues Jono takes as work.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Authors {
    /// Only issues whose author can write to the repository (the default): an outside account
    /// can edit its own issue after a maintainer labelled it.
    #[default]
    Writers,
    /// Every labelled issue, for a private repository whose every reader is trusted.
    Anyone,
}

impl Authors {
    /// The `.paja/queue` line that sets it.
    pub fn line(self) -> &'static str {
        match self {
            Authors::Writers => "authors = writers",
            Authors::Anyone => "authors = anyone",
        }
    }
}

/// What each setting's line may say, for the errors.
const SETTINGS: &str =
    "`follow-ups = on|off`, `survey = weekly|off` and `authors = writers|anyone`";

impl QueueRules {
    /// Read the file's text: `follow-ups = on` or `off`, `survey = weekly` or `off`, `authors =
    /// writers` or `anyone`, one line each; `#` starts a comment line. Anything else is an error
    /// naming the line and the fix.
    pub fn parse(text: &str) -> Result<Self> {
        let mut rules = QueueRules::default();
        let mut seen: Vec<&str> = Vec::new();
        for (i, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let at = format!(
                "{QUEUE_FILE} on the default branch, line {}: {line:?}",
                i + 1
            );
            let (key, value) = line
                .split_once('=')
                .map(|(k, v)| (k.trim(), v.trim()))
                .unwrap_or((line, ""));
            if seen.contains(&key) {
                bail!("{at}: `{key}` is set twice; keep one line");
            }
            seen.push(key);
            let authors = match (key, value) {
                ("authors", "writers") => Some(Authors::Writers),
                ("authors", "anyone") => Some(Authors::Anyone),
                ("authors", _) => bail!("{at}: write `authors = writers` or `authors = anyone`"),
                _ => None,
            };
            if let Some(authors) = authors {
                rules.authors = authors;
                continue;
            }
            let (setting, on) = match (key, value) {
                ("follow-ups", "on") => (&mut rules.follow_ups, true),
                ("follow-ups", "off") => (&mut rules.follow_ups, false),
                ("follow-ups", _) => bail!("{at}: write `follow-ups = on` or `follow-ups = off`"),
                ("survey", "weekly") => (&mut rules.survey, true),
                ("survey", "off") => (&mut rules.survey, false),
                ("survey", _) => bail!("{at}: write `survey = weekly` or `survey = off`"),
                _ => bail!("{at}: unknown setting; the settings are {SETTINGS}"),
            };
            *setting = on;
        }
        Ok(rules)
    }

    /// The rules on the default branch of the checkout `ok`, the defaults without the file.
    pub fn of_default_branch(ok: &Untampered) -> Result<Self> {
        match crate::ahjo::show_on_default_branch(ok, QUEUE_FILE)? {
            Some(text) => Self::parse(&text),
            None => Ok(Self::default()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_setting_reads_once_and_defaults_to_on() {
        assert_eq!(QueueRules::parse("").unwrap(), QueueRules::default());
        let rules = QueueRules::parse("# queue\nfollow-ups = off\nsurvey = off\n").unwrap();
        assert!(!rules.follow_ups && !rules.survey, "{rules:?}");
        let rules = QueueRules::parse("survey = weekly\n").unwrap();
        assert!(rules.follow_ups && rules.survey, "{rules:?}");
        let fails = |text: &str| QueueRules::parse(text).unwrap_err().to_string();
        assert!(fails("survey = daily").contains("write `survey = weekly` or `survey = off`"));
        assert!(fails("survey = off\nsurvey = weekly").contains("line 2"));
        assert!(fails("survey = off\nsurvey = weekly").contains("set twice"));
        assert!(fails("pace = fast").contains("`survey = weekly|off`"));
    }

    #[test]
    fn issue_authors_are_writers_unless_the_file_says_anyone() {
        assert_eq!(QueueRules::default().authors, Authors::Writers);
        let rules = QueueRules::parse("authors = anyone\n").unwrap();
        assert_eq!(rules.authors, Authors::Anyone);
        assert!(rules.follow_ups && rules.survey, "{rules:?}");
        let rules = QueueRules::parse("authors = writers\n").unwrap();
        assert_eq!(rules.authors.line(), "authors = writers");
        let fails = |text: &str| QueueRules::parse(text).unwrap_err().to_string();
        assert!(fails("authors = everyone").contains("`authors = anyone`"));
        assert!(fails("authors = anyone\nauthors = writers").contains("set twice"));
        assert!(fails("pace = fast").contains("`authors = writers|anyone`"));
    }
}
