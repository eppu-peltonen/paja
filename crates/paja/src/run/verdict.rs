//! The verdicts Mestari's steps and rounds end with. Each is a closed set, written to the event
//! log as the same lowercase words it always was; each enum's doc comment is the one place that
//! says what its verdicts mean.

use std::borrow::Cow;
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;

/// What a reviewer decides about the change, as its schema (`review.rs`) shapes it, and as
/// `run.reviewed` records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewVerdict {
    /// `land`: the change lands as it is, once the findings in it are fixed. High-risk changes
    /// land only when every reviewer says so.
    Land,
    /// `changes`: the change goes back to the builder with what to change.
    Changes,
    /// `escalate`: the change needs an intent decision; the question goes to the arbiter, then
    /// to the person.
    Escalate,
    /// A word outside the schema, which Claude Code's `--json-schema` doesn't let through. It is
    /// kept as written and is neither an approval nor a question, and its comments aren't
    /// blockers: the round goes back to the builder.
    Unknown(String),
}

impl ReviewVerdict {
    /// The verdicts a reviewer's schema allows, in its order.
    pub const SCHEMA: [ReviewVerdict; 3] = [Self::Land, Self::Changes, Self::Escalate];

    /// The reviewer's verdict in a `run.reviewed`'s data, or None when it records none.
    pub fn read(data: &Value) -> Option<Self> {
        data.get("verdict")?.as_str().map(Self::of)
    }

    /// The word the log and the schema use.
    pub fn as_str(&self) -> &str {
        match self {
            Self::Land => "land",
            Self::Changes => "changes",
            Self::Escalate => "escalate",
            Self::Unknown(word) => word,
        }
    }

    /// The review approves the change for landing.
    pub fn lands(&self) -> bool {
        match self {
            Self::Land => true,
            Self::Changes | Self::Escalate | Self::Unknown(_) => false,
        }
    }

    /// The review asks for an intent decision.
    pub fn asks(&self) -> bool {
        match self {
            Self::Escalate => true,
            Self::Land | Self::Changes | Self::Unknown(_) => false,
        }
    }

    /// The review's comments are blockers the builder must fix.
    pub fn wants_changes(&self) -> bool {
        match self {
            Self::Changes => true,
            Self::Land | Self::Escalate | Self::Unknown(_) => false,
        }
    }

    /// The word is one the reviewer's schema allows.
    fn is_known(&self) -> bool {
        match self {
            Self::Land | Self::Changes | Self::Escalate => true,
            Self::Unknown(_) => false,
        }
    }

    fn of(word: &str) -> Self {
        Self::SCHEMA
            .into_iter()
            .find(|v| v.as_str() == word)
            .unwrap_or_else(|| Self::Unknown(word.to_string()))
    }
}

/// What the arbiter decides about an escalation, as its schema (`arbiter.rs`) shapes it, and as
/// `run.arbitrated` records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RulingVerdict {
    /// `answer`: the issue, the diff and the repository's rules decide it; the item is queued
    /// again with the answer, unless Mestari overrules it.
    Answer,
    /// `escalate`: the person decides; the arbiter sharpens the question. An arbiter that gave
    /// no usable verdict is recorded so too.
    Escalate,
}

impl RulingVerdict {
    /// The verdicts the arbiter's schema allows, in its order.
    pub const SCHEMA: [RulingVerdict; 2] = [Self::Answer, Self::Escalate];

    /// The arbiter answers the escalation itself.
    pub fn answers(self) -> bool {
        match self {
            Self::Answer => true,
            Self::Escalate => false,
        }
    }

    /// The word the log and the schema use.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Answer => "answer",
            Self::Escalate => "escalate",
        }
    }
}

/// How a round ended, as its `run.round` records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoundVerdict {
    /// The review ended the round: each reviewer's verdict in turn, written joined by commas
    /// (`land`, `land,changes`). Every one `land` approves the change for landing.
    Reviewed(Vec<ReviewVerdict>),
    /// `checks_failed`: Vasara's checks failed; the failure goes back to the builder.
    ChecksFailed,
    /// `structure`: Vasara's structure check failed; the failure goes back to the builder.
    Structure,
    /// `ci_failed`: CI failed on the pull request; the failure goes back to the builder.
    CiFailed,
    /// `conflict`: the branch conflicts with the default branch, or the builder left a merge
    /// unfinished; the merge goes back to the builder.
    Conflict,
    /// `no_change`: the builder committed nothing, or no fix after a review; it is asked again.
    NoChange,
    /// `index_flags`: the commit hides files from git with index flags; the builder clears them.
    IndexFlags,
    /// `turn_limit`: a step hit its turn limit. The builder hands its work to the next session once; a
    /// second time, or a reviewer, escalates.
    TurnLimit,
    /// `usage_limit`: a step stopped at Claude Code's usage window, or Mestari held the build
    /// back; the item stays active and resumes after the reset.
    UsageLimit,
    /// `question`: the builder asked for a decision; it goes to the arbiter, then the person.
    Question,
    /// `stopped`: the person stopped the run; the next run resumes the item.
    Stopped,
    /// `error`: the run failed with an error it can't fix by itself; the item escalates, and
    /// `paja usage` counts it failed.
    Error,
    /// A word this Paja doesn't know, from a newer Paja's log: kept as written and treated as
    /// none of the above.
    Other(String),
}

impl RoundVerdict {
    /// The round's verdict in a `run.round`'s data, or None when it records none.
    pub fn read(data: &Value) -> Option<Self> {
        data.get("verdict")?.as_str().map(Self::of)
    }

    /// Every reviewer said `land`: the review approved the change for landing.
    pub fn approved(&self) -> bool {
        match self {
            Self::Reviewed(v) => !v.is_empty() && v.iter().all(ReviewVerdict::lands),
            Self::ChecksFailed
            | Self::Structure
            | Self::CiFailed
            | Self::Conflict
            | Self::NoChange
            | Self::IndexFlags
            | Self::TurnLimit
            | Self::UsageLimit
            | Self::Question
            | Self::Stopped
            | Self::Error
            | Self::Other(_) => false,
        }
    }

    /// Vasara's structure check failed.
    pub fn is_structure(&self) -> bool {
        match self {
            Self::Structure => true,
            Self::Reviewed(_)
            | Self::ChecksFailed
            | Self::CiFailed
            | Self::Conflict
            | Self::NoChange
            | Self::IndexFlags
            | Self::TurnLimit
            | Self::UsageLimit
            | Self::Question
            | Self::Stopped
            | Self::Error
            | Self::Other(_) => false,
        }
    }

    /// The round stopped at the usage limit.
    pub fn is_usage_limit(&self) -> bool {
        match self {
            Self::UsageLimit => true,
            Self::Reviewed(_)
            | Self::ChecksFailed
            | Self::Structure
            | Self::CiFailed
            | Self::Conflict
            | Self::NoChange
            | Self::IndexFlags
            | Self::TurnLimit
            | Self::Question
            | Self::Stopped
            | Self::Error
            | Self::Other(_) => false,
        }
    }

    /// The run failed with an error: `paja usage` counts the item failed.
    pub fn is_error(&self) -> bool {
        match self {
            Self::Error => true,
            Self::Reviewed(_)
            | Self::ChecksFailed
            | Self::Structure
            | Self::CiFailed
            | Self::Conflict
            | Self::NoChange
            | Self::IndexFlags
            | Self::TurnLimit
            | Self::UsageLimit
            | Self::Question
            | Self::Stopped
            | Self::Other(_) => false,
        }
    }

    /// The round ended in an error or was stopped: the run record lists it as a failure.
    pub fn is_error_or_stopped(&self) -> bool {
        match self {
            Self::Error | Self::Stopped => true,
            Self::Reviewed(_)
            | Self::ChecksFailed
            | Self::Structure
            | Self::CiFailed
            | Self::Conflict
            | Self::NoChange
            | Self::IndexFlags
            | Self::TurnLimit
            | Self::UsageLimit
            | Self::Question
            | Self::Other(_) => false,
        }
    }

    /// The verdict a word in the log names. Reviewers' verdicts are split on a bare comma, as Paja
    /// writes them: a space around one (`land, land`) makes the word [`Self::Other`].
    pub fn of(word: &str) -> Self {
        match word {
            "checks_failed" => Self::ChecksFailed,
            "structure" => Self::Structure,
            "ci_failed" => Self::CiFailed,
            "conflict" => Self::Conflict,
            "no_change" => Self::NoChange,
            "index_flags" => Self::IndexFlags,
            "turn_limit" => Self::TurnLimit,
            "usage_limit" => Self::UsageLimit,
            "question" => Self::Question,
            "stopped" => Self::Stopped,
            "error" => Self::Error,
            // Anything else is the reviewers' verdicts, or a word a newer Paja wrote.
            _ => {
                let reviews: Vec<ReviewVerdict> = word.split(',').map(ReviewVerdict::of).collect();
                // An empty word is one `Unknown` review, so it is `Other`, never an approval.
                if !reviews.iter().all(ReviewVerdict::is_known) {
                    Self::Other(word.to_string())
                } else {
                    Self::Reviewed(reviews)
                }
            }
        }
    }

    /// The word the log uses.
    pub fn as_str(&self) -> Cow<'_, str> {
        let word = match self {
            Self::Reviewed(reviews) => {
                let words: Vec<&str> = reviews.iter().map(ReviewVerdict::as_str).collect();
                return words.join(",").into();
            }
            Self::ChecksFailed => "checks_failed",
            Self::Structure => "structure",
            Self::CiFailed => "ci_failed",
            Self::Conflict => "conflict",
            Self::NoChange => "no_change",
            Self::IndexFlags => "index_flags",
            Self::TurnLimit => "turn_limit",
            Self::UsageLimit => "usage_limit",
            Self::Question => "question",
            Self::Stopped => "stopped",
            Self::Error => "error",
            Self::Other(word) => word,
        };
        word.into()
    }
}

impl fmt::Display for ReviewVerdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl fmt::Display for RulingVerdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl fmt::Display for RoundVerdict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.as_str())
    }
}

impl Serialize for ReviewVerdict {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ReviewVerdict {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self::of(&String::deserialize(deserializer)?))
    }
}

impl Serialize for RoundVerdict {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.as_str())
    }
}

impl<'de> Deserialize<'de> for RoundVerdict {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self::of(&String::deserialize(deserializer)?))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{ReviewVerdict, RoundVerdict, RulingVerdict};

    #[test]
    fn every_verdict_writes_the_words_the_log_has_always_held() {
        use ReviewVerdict::{Changes, Escalate, Land};
        let reviews = [
            (Land, "land"),
            (Changes, "changes"),
            (Escalate, "escalate"),
            (ReviewVerdict::Unknown("maybe".into()), "maybe"),
        ];
        for (verdict, word) in reviews {
            assert_eq!(json!(verdict), json!(word));
            assert_eq!(
                serde_json::from_value::<ReviewVerdict>(json!(word)).unwrap(),
                verdict
            );
        }
        for (verdict, word) in [
            (RulingVerdict::Answer, "answer"),
            (RulingVerdict::Escalate, "escalate"),
        ] {
            assert_eq!(json!(verdict), json!(word));
            assert_eq!(
                serde_json::from_value::<RulingVerdict>(json!(word)).unwrap(),
                verdict
            );
        }
        assert!(serde_json::from_value::<RulingVerdict>(json!("maybe")).is_err());
        let rounds = [
            (RoundVerdict::Reviewed(vec![Land]), "land"),
            (RoundVerdict::Reviewed(vec![Land, Land]), "land,land"),
            (RoundVerdict::Reviewed(vec![Land, Changes]), "land,changes"),
            (RoundVerdict::Reviewed(vec![Escalate]), "escalate"),
            (RoundVerdict::ChecksFailed, "checks_failed"),
            (RoundVerdict::Structure, "structure"),
            (RoundVerdict::CiFailed, "ci_failed"),
            (RoundVerdict::Conflict, "conflict"),
            (RoundVerdict::NoChange, "no_change"),
            (RoundVerdict::IndexFlags, "index_flags"),
            (RoundVerdict::TurnLimit, "turn_limit"),
            (RoundVerdict::UsageLimit, "usage_limit"),
            (RoundVerdict::Question, "question"),
            (RoundVerdict::Stopped, "stopped"),
            (RoundVerdict::Error, "error"),
            (RoundVerdict::Other("approved".into()), "approved"),
            (RoundVerdict::Other("land,maybe".into()), "land,maybe"),
            (RoundVerdict::Other(String::new()), ""),
        ];
        for (verdict, word) in rounds {
            assert_eq!(json!(verdict), json!(word));
            assert_eq!(
                RoundVerdict::read(&json!({ "verdict": word })),
                Some(verdict)
            );
        }
        assert_eq!(RoundVerdict::read(&json!({ "round": 1 })), None);
    }
}
