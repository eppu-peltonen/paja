//! The person's answers to a round, as `paja project answer --answers` and the `project_answer`
//! tool take them: parsed once into [`Given`], then settled against the open round.

use std::collections::BTreeMap;

use anyhow::{bail, Result};
use serde_json::Value;

use super::tree::{By, Decision, Round, SpecAnswer};

/// The longest answer in the person's own words, in characters.
const MAX_TEXT: usize = 4_000;

/// The person's reply to one question.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// Mestari's recommended option.
    Accept,
    /// The option at this index, counted from 0.
    Pick(usize),
    /// An answer in the person's own words.
    Text(String),
}

/// What the person gave for a round.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Given {
    pub replies: BTreeMap<String, Reply>,
    /// `"rest": "recommend"`: the questions left open take Mestari's recommendations.
    pub rest: bool,
    /// `"changed"`: answers taken from the spec, put the person's way.
    pub changed: BTreeMap<String, String>,
}

impl Given {
    /// Whether the person gave nothing at all.
    pub fn is_empty(&self) -> bool {
        self.replies.is_empty() && !self.rest && self.changed.is_empty()
    }
}

/// The answers in `value`: an object of replies by question id (`{"accept": true}`,
/// `{"pick": <n>}` or `{"text": "..."}`), with optional `"rest": "recommend"` and `"changed"`
/// (an object of the person's answers by spec answer id).
pub fn parse(value: &Value) -> Result<Given> {
    let Some(fields) = value.as_object() else {
        bail!(
            "the answers are not a JSON object; give one such as {{\"q1\": {{\"accept\": true}}, \
             \"q2\": {{\"pick\": 1}}, \"q3\": {{\"text\": \"...\"}}}}"
        );
    };
    let mut given = Given::default();
    for (key, field) in fields {
        match key.as_str() {
            "rest" if field == "recommend" => given.rest = true,
            "rest" => bail!(
                "\"rest\" takes only \"recommend\" (Mestari's recommendations for the questions \
                 left open); leave it out to be asked them"
            ),
            "changed" => given.changed = changed(field)?,
            id => {
                given.replies.insert(id.to_string(), reply(id, field)?);
            }
        }
    }
    Ok(given)
}

fn reply(id: &str, field: &Value) -> Result<Reply> {
    let fix = format!(
        "answer {id} with {{\"accept\": true}} (the recommendation), {{\"pick\": <option, from \
         0>}} or {{\"text\": \"<your answer>\"}}"
    );
    let Some(object) = field.as_object().filter(|o| o.len() == 1) else {
        bail!("the answer to {id} is not one reply; {fix}");
    };
    match object.iter().next() {
        Some((k, Value::Bool(true))) if k == "accept" => Ok(Reply::Accept),
        Some((k, v)) if k == "pick" => match v.as_u64().and_then(|n| usize::try_from(n).ok()) {
            Some(n) => Ok(Reply::Pick(n)),
            None => bail!("the pick for {id} is not an option's number; {fix}"),
        },
        Some((k, Value::String(text))) if k == "text" => Ok(Reply::Text(words(id, text)?)),
        _ => bail!("the answer to {id} is not one Paja reads; {fix}"),
    }
}

fn changed(field: &Value) -> Result<BTreeMap<String, String>> {
    let Some(object) = field.as_object() else {
        bail!(
            "\"changed\" is not an object; give the spec answers you change by id, such as \
             {{\"s1\": \"your answer\"}}"
        );
    };
    object
        .iter()
        .map(|(id, v)| match v {
            Value::String(text) => Ok((id.clone(), words(id, text)?)),
            _ => bail!("the change to {id} is not text; give it as {{\"{id}\": \"your answer\"}}"),
        })
        .collect()
}

/// The person's own words for `id`, trimmed: not empty, and not over [`MAX_TEXT`] characters.
fn words(id: &str, text: &str) -> Result<String> {
    let text = text.trim();
    if text.is_empty() {
        bail!("the answer to {id} is empty; write it, or accept the recommendation");
    }
    if text.chars().count() > MAX_TEXT {
        bail!("the answer to {id} is longer than {MAX_TEXT} characters; say it in fewer words");
    }
    Ok(text.to_string())
}

/// The decisions `given` settles in `round`, the spec's answers it changes included. A reply to
/// a question that isn't in the round, a pick that isn't an option and a change to an answer the
/// spec didn't give are refused, naming what can be answered.
pub fn settle(given: &Given, round: &Round, spec: &[SpecAnswer]) -> Result<Vec<Decision>> {
    let mut settled = Vec::new();
    for (id, reply) in &given.replies {
        let Some(question) = round.questions.iter().find(|q| &q.id == id) else {
            let ids: Vec<&str> = round.questions.iter().map(|q| q.id.as_str()).collect();
            bail!(
                "{id} is not a question of round {}; answer only {}",
                round.number,
                ids.join(", ")
            );
        };
        let (answer, why) = match reply {
            Reply::Accept => (
                question.options.get(question.recommended).cloned(),
                "Accepted Mestari's recommendation.",
            ),
            Reply::Pick(n) => (
                question.options.get(*n).cloned(),
                "Picked from the options.",
            ),
            Reply::Text(text) => (Some(text.clone()), "In the person's own words."),
        };
        let Some(answer) = answer else {
            bail!(
                "{id} has options 0 to {}; pick one of them, or answer with text",
                question.options.len().saturating_sub(1)
            );
        };
        settled.push(decision(id, &question.title, answer, why));
    }
    for (id, text) in &given.changed {
        let Some(from) = spec.iter().find(|a| &a.id == id) else {
            let ids: Vec<&str> = spec.iter().map(|a| a.id.as_str()).collect();
            let known = if ids.is_empty() {
                "the spec answered none".to_string()
            } else {
                format!("its answers are {}", ids.join(", "))
            };
            bail!("{id} is not an answer taken from the spec ({known}); change only those");
        };
        let why = "Changed from the spec's answer.";
        settled.push(decision(id, &from.title, text.clone(), why));
    }
    Ok(settled)
}

fn decision(id: &str, title: &str, answer: String, why: &str) -> Decision {
    Decision {
        id: Some(id.to_string()),
        title: title.to_string(),
        answer,
        by: By::Person,
        why: why.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::tree::{Kind, Question};
    use super::*;

    fn round() -> Round {
        let question = |id: &str| Question {
            id: id.to_string(),
            title: format!("Title {id}"),
            body: String::new(),
            options: vec!["A".to_string(), "B".to_string()],
            recommended: 1,
            kind: Kind::Product,
            requires: Vec::new(),
        };
        Round {
            number: 2,
            questions: vec![question("q1"), question("q2"), question("q3")],
        }
    }

    #[test]
    fn each_reply_settles_its_question_by_the_person() {
        let given = parse(&json!({
            "q1": {"accept": true}, "q2": {"pick": 0}, "q3": {"text": " Only me "},
            "rest": "recommend", "changed": {"s1": "Weekly"}
        }))
        .unwrap();
        assert!(given.rest);
        let spec = [SpecAnswer {
            id: "s1".to_string(),
            title: "How often".to_string(),
            answer: "Daily".to_string(),
            quote: "every day".to_string(),
        }];
        let settled = settle(&given, &round(), &spec).unwrap();
        let shown: Vec<(&str, &str)> = settled
            .iter()
            .map(|d| (d.id.as_deref().unwrap(), d.answer.as_str()))
            .collect();
        assert_eq!(
            shown,
            [
                ("q1", "B"),
                ("q2", "A"),
                ("q3", "Only me"),
                ("s1", "Weekly")
            ]
        );
        assert!(settled.iter().all(|d| d.by == By::Person));
    }

    #[test]
    fn an_answer_paja_cant_place_is_refused_naming_the_fix() {
        for (answers, says) in [
            (json!([1]), "not a JSON object"),
            (json!({"rest": "all"}), "only \"recommend\""),
            (json!({"q1": {"accept": false}}), "{\"accept\": true}"),
            (json!({"q1": {"pick": -1}}), "not an option's number"),
            (json!({"q1": {"text": "  "}}), "is empty"),
            (json!({"q1": {"pick": 1, "text": "x"}}), "not one reply"),
            (json!({"changed": ["x"]}), "not an object"),
        ] {
            let err = parse(&answers).unwrap_err().to_string();
            assert!(err.contains(says), "{answers}: {err}");
        }
        for (answers, says) in [
            (json!({"q9": {"accept": true}}), "answer only q1, q2, q3"),
            (json!({"q1": {"pick": 2}}), "options 0 to 1"),
            (json!({"changed": {"s1": "x"}}), "the spec answered none"),
        ] {
            let given = parse(&answers).unwrap();
            let err = settle(&given, &round(), &[]).unwrap_err().to_string();
            assert!(err.contains(says), "{answers}: {err}");
        }
    }
}
