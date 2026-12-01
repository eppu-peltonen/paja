use super::*;

/// How the builder asks the person for a decision: a line of its final message starting with
/// this, followed by the question.
pub(super) const ASK: &str = "PAJA-QUESTION:";

/// The question the builder asked in its final message, if it asked one.
pub(super) fn builder_question(out: &Value) -> Option<String> {
    let text = out["result"].as_str()?;
    let start = text
        .match_indices(ASK)
        .find(|(at, _)| *at == 0 || text[..*at].ends_with('\n'))?
        .0;
    let question = text[start + ASK.len()..].trim();
    (!question.is_empty()).then(|| question.to_string())
}

/// The builder's own account of its session: its closing result text, and the question it asked
/// when it asked one, each under a heading. None when the session gave no result text.
pub(super) fn builder_account(out: &Value) -> Option<String> {
    let text = out["result"].as_str()?;
    let question = builder_question(out);
    // The result before the question's line, so the question isn't shown twice.
    let result = match &question {
        Some(_) => text
            .match_indices(ASK)
            .find(|(at, _)| *at == 0 || text[..*at].ends_with('\n'))
            .map_or(text, |(at, _)| &text[..at]),
        None => text,
    }
    .trim();
    let mut account = String::new();
    if !result.is_empty() {
        account.push_str(&format!("## Result\n\n{result}"));
    }
    if let Some(question) = question {
        if !account.is_empty() {
            account.push_str("\n\n");
        }
        account.push_str(&format!("## Question\n\n{question}"));
    }
    (!account.is_empty()).then_some(account)
}

/// What a person answered to Paja's earlier questions on the item, for the agents' prompts.
/// Agents can't read the issue's comments, so this is how an answer reaches the next run.
pub(super) fn answers(item: &WorkItem) -> String {
    if item.answers.is_empty() {
        return String::new();
    }
    let mut text = String::from(
        "\nA person (or, where marked, Paja's arbiter agent) answered Paja's earlier questions \
         about this issue. The answers settle what the issue leaves open; follow them, and a \
         later answer over an earlier one:\n",
    );
    for answer in &item.answers {
        text.push('\n');
        text.push_str(&show_answer(answer));
    }
    text
}

/// One answer with the question it settles, as the prompts show it.
pub(super) fn show_answer(answer: &jono::Answer) -> String {
    let mut text = String::new();
    if let Some(question) = &answer.question {
        text.push_str(&format!("Question: {question}\n"));
    }
    let by = if answer.by_arbiter() {
        " (by the arbiter)"
    } else {
        ""
    };
    text.push_str(&format!("Answer{by}: {}\n", answer.answer));
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_builder_asks_only_on_a_line_of_its_own() {
        let ask = |text: &str| builder_question(&json!({ "result": text }));
        assert_eq!(
            ask("Stuck.\nPAJA-QUESTION: A or B? I'd pick A.\nThanks").as_deref(),
            Some("A or B? I'd pick A.\nThanks")
        );
        assert_eq!(ask("PAJA-QUESTION: Which?").as_deref(), Some("Which?"));
        assert_eq!(ask("Done. No PAJA-QUESTION: here."), None);
        assert_eq!(ask("PAJA-QUESTION:   \n"), None);
        assert_eq!(builder_question(&json!({})), None);
    }

    #[test]
    fn the_builders_account_holds_its_result_and_its_question() {
        let account = |text: &str| builder_account(&json!({ "result": text }));
        assert_eq!(
            account("Built it.\n").as_deref(),
            Some("## Result\n\nBuilt it.")
        );
        assert_eq!(
            account("Stuck on scope.\nPAJA-QUESTION: A or B? I'd pick A.").as_deref(),
            Some("## Result\n\nStuck on scope.\n\n## Question\n\nA or B? I'd pick A.")
        );
        assert_eq!(
            account("PAJA-QUESTION: Which?").as_deref(),
            Some("## Question\n\nWhich?")
        );
        assert_eq!(account("  "), None);
        assert_eq!(builder_account(&json!({})), None);
    }
}
