//! A review finding as the `run.*` events record it. What Mestari does with findings (the fix
//! plan, the text a pull request shows) is in `mestari/follow_ups.rs`.

use serde::{Deserialize, Serialize};

/// What kind of finding a reviewer reports beside its verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingKind {
    /// What keeps the change from landing: a bug in what the issue asks for, a security hole the
    /// change opens, a broken rule, missing tests, or a design rule the change breaks.
    Blocker,
    /// A wrong result in the change that is not a blocker.
    Bug,
    /// A security or data-loss risk, or a missing test for behaviour that could break.
    Risk,
    /// A real design improvement in the change that breaks no design rule.
    Design,
    /// Style, naming, comment wording or a small refactor.
    Nit,
    /// A real problem in code the change doesn't touch: not fixed here, since one concern goes
    /// in each pull request. Recorded in the log and the pull request's description.
    Outside,
}

/// One review finding, and the step of the fix plan it hands the builder: where, what is wrong,
/// how to see it is settled and a suggested change. A plain string, as reviewers wrote them before
/// findings were marked, reads as a `risk`, so it is still fixed rather than lost; a finding
/// written before findings were plan steps reads with no place, fix or check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub kind: FindingKind,
    #[serde(rename = "finding")]
    pub text: String,
    /// The repository-relative path, with a line or the function name when there is one.
    #[serde(rename = "where", skip_serializing_if = "String::is_empty")]
    pub place: String,
    /// The reviewer's suggested change, which the builder makes unless it sees a better one
    /// that meets the same check.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub fix: String,
    /// How the builder and the re-review see it is settled: what binds the builder.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub check: String,
}

impl<'de> Deserialize<'de> for Finding {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Shape {
            Plain(String),
            Marked {
                kind: FindingKind,
                finding: String,
                #[serde(default, rename = "where")]
                place: String,
                #[serde(default)]
                fix: String,
                #[serde(default)]
                check: String,
            },
        }
        Ok(match Shape::deserialize(deserializer)? {
            Shape::Plain(text) => Finding::new(FindingKind::Risk, text),
            Shape::Marked {
                kind,
                finding,
                place,
                fix,
                check,
            } => Finding {
                kind,
                text: finding,
                place,
                fix,
                check,
            },
        })
    }
}

impl Finding {
    /// A finding with no place, fix or check: what a reviewer wrote before findings were plan
    /// steps, or a blocker Mestari makes from a review's text.
    pub fn new(kind: FindingKind, text: impl Into<String>) -> Self {
        Finding {
            kind,
            text: text.into(),
            place: String::new(),
            fix: String::new(),
            check: String::new(),
        }
    }
}
