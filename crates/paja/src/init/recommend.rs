//! `paja init --recommend`: stacks for a project that doesn't exist yet.
//!
//! One agent on the `init` role, with no repository to read, is told what the person is building
//! and which languages or frameworks they prefer, and answers with one to three options, best
//! first. Paja decides which options have a built-in skeleton (`rust`, `node`, `python`); the rest
//! are `generated` (an agent writes the skeleton). Paja Desk offers them for a new project;
//! `paja init --new` without `--stack` plans the project with Mestari instead (see `terminal`).

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::STACKS;
use crate::home::Home;

/// The most options shown.
const MAX_OPTIONS: usize = 3;

/// One option: a stack, why it fits, and what it costs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Recommendation {
    pub stack: String,
    pub why: String,
    pub tradeoffs: String,
    /// `built-in` for rust, node and python, `generated` otherwise.
    pub skeleton: String,
}

/// What `paja init --recommend` answers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Recommendations {
    /// One to three options, best first.
    pub recommendations: Vec<Recommendation>,
    /// What the agent would still like to know, for the person to answer and ask again.
    pub questions: Vec<String>,
}

impl Recommendations {
    /// What `paja init --recommend` prints without `--json`.
    pub fn text(&self) -> String {
        let mut text = String::from("Recommended stacks, best first:\n");
        for (i, o) in self.recommendations.iter().enumerate() {
            text.push_str(&format!(
                "\n{}. {} ({} skeleton)\n   Why: {}\n   Trade-offs: {}\n",
                i + 1,
                o.stack,
                o.skeleton,
                o.why,
                o.tradeoffs
            ));
        }
        if !self.questions.is_empty() {
            text.push_str("\nQuestions that could change this:\n");
            for q in &self.questions {
                text.push_str(&format!("  {q}\n"));
            }
        }
        text.push_str("\nThen: paja init --new NAME --stack <rust|node|python>");
        text
    }
}

#[derive(Debug, Deserialize)]
struct Raw {
    recommendations: Vec<RawOption>,
    #[serde(default)]
    questions: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct RawOption {
    stack: String,
    #[serde(default)]
    why: String,
    #[serde(default)]
    tradeoffs: String,
}

/// The skeleton a stack gets: Paja's own table decides, never the agent.
pub fn skeleton_of(stack: &str) -> &'static str {
    if STACKS.contains(&stack.trim().to_ascii_lowercase().as_str()) {
        "built-in"
    } else {
        "generated"
    }
}

/// The JSON Schema the agent's answer must follow.
pub fn schema() -> Value {
    let text = |what: &str| json!({"type": "string", "description": what});
    json!({
        "type": "object",
        "properties": {
            "recommendations": {
                "type": "array",
                "minItems": 1,
                "maxItems": MAX_OPTIONS,
                "items": {
                    "type": "object",
                    "properties": {
                        "stack": text("The language or framework; exactly `rust`, `node` or `python` for those"),
                        "why": text("Why it fits what is being built, in a sentence or two"),
                        "tradeoffs": text("What it costs, in a sentence or two")
                    },
                    "required": ["stack", "why", "tradeoffs"]
                }
            },
            "questions": {
                "type": "array",
                "items": {"type": "string"},
                "description": "What you would still like to know before choosing"
            }
        },
        "required": ["recommendations", "questions"]
    })
}

/// The prompt: what is being built and what the person prefers. Both are the person's own words.
pub fn prompt(building: &str, prefer: &[String]) -> String {
    let mut text = format!(
        "You recommend the technology stack for a new software project. You have no repository \
         to read and need none: answer from what is below.\n\n\
         What is being built:\n{}\n\n",
        building.trim()
    );
    if prefer.is_empty() {
        text.push_str("The person stated no preferred language or framework.\n\n");
    } else {
        text.push_str(&format!("The person prefers: {}.\n\n", prefer.join(", ")));
    }
    text.push_str(
        "Answer with one to three options, best first. Stated preferences win: put them first and \
         recommend them unless one is a poor fit for what is being built, and then say so in that \
         option's `why`. Name `rust`, `node` and `python` exactly so; Paja has a ready-made \
         skeleton for those, and generates one for any other stack. Pick stacks with a formatter, \
         a linter and a test runner, since the project's checks are built from them. Keep `why` \
         and `tradeoffs` to a sentence or two each. Put in `questions` only what would change your \
         answer; leave it empty when nothing would.\n",
    );
    text
}

/// Read the agent's `structured_output`; anything else than the documented shape is an error.
pub fn parse(value: Value) -> Result<Recommendations> {
    let raw: Raw = serde_json::from_value(value).context(
        "the init agent's answer is not the documented JSON (an object with a `recommendations` list)",
    )?;
    let recommendations: Vec<Recommendation> = raw
        .recommendations
        .into_iter()
        .filter(|o| !o.stack.trim().is_empty())
        .take(MAX_OPTIONS)
        .map(|o| {
            let stack = o.stack.trim().to_string();
            Recommendation {
                skeleton: skeleton_of(&stack).to_string(),
                stack,
                why: o.why.trim().to_string(),
                tradeoffs: o.tradeoffs.trim().to_string(),
            }
        })
        .collect();
    if recommendations.is_empty() {
        bail!("the init agent recommended no stack; run `paja init --recommend` again");
    }
    Ok(Recommendations {
        recommendations,
        questions: raw
            .questions
            .into_iter()
            .map(|q| q.trim().to_string())
            .filter(|q| !q.is_empty())
            .collect(),
    })
}

/// Ask the init agent which stacks fit `building`, honouring the stated `prefer`ences.
pub fn recommend(home: &Home, building: &str, prefer: &[String]) -> Result<Recommendations> {
    if building.trim().is_empty() {
        bail!(
            "say what you are building, for example `paja init --recommend \"a web app that \
             tracks my reading list\"`"
        );
    }
    crate::mestari::progress("init: asking the init agent which stacks fit");
    let answer = crate::mestari::recommend_agent(home, &prompt(building, prefer), &schema())?;
    parse(answer)
}

/// The preferences in a line of text, as the prompt flow and Paja Desk take them: split on
/// commas, blanks dropped.
pub fn split_preferences(line: &str) -> Vec<String> {
    line.split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn option(stack: &str) -> Value {
        json!({"stack": stack, "why": "fits", "tradeoffs": "costs"})
    }

    #[test]
    fn skeletons_are_decided_by_paja_and_options_are_capped_at_three() {
        let found = parse(json!({
            "recommendations": [option("rust"), option("Go"), option("python"), option("node")],
            "questions": ["Who uses it?", " "]
        }))
        .unwrap();
        let shape: Vec<(&str, &str)> = found
            .recommendations
            .iter()
            .map(|o| (o.stack.as_str(), o.skeleton.as_str()))
            .collect();
        assert_eq!(
            shape,
            [
                ("rust", "built-in"),
                ("Go", "generated"),
                ("python", "built-in")
            ]
        );
        assert_eq!(found.questions, ["Who uses it?"]);
        assert!(parse(json!({"recommendations": []})).is_err());
        assert!(parse(json!({"stacks": []})).is_err());
    }
}
