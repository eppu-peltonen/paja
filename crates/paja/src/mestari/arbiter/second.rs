//! The second arbiter. An answer that may change a test, a check, CI or a guard file is a
//! technical call agents make, not the person's; like a high-risk change's two reviewers, a
//! second fresh arbiter reads such an answer and either keeps it, gives a better one or, only
//! when the question is really the person's, escalates. Its ruling stands.

use anyhow::Result;

use super::guards::{guard_touched, names_a_guard};
use super::touches::{answer_names_a_check, mentions_weakening, names_a_weaker_check};
use super::{arbiter_account, consult, overruled, Ruling, FOR_THE_PERSON, PERSONS_SHARE};
use crate::design::AGENT_RULES;
use crate::mestari::problems::{report_problems, Reports};
use crate::mestari::progress::progress;
use crate::mestari::vcs::read_from_base;
use crate::mestari::{lines, Scene, CHECKS_FILE};
use crate::run::StepUsage;

/// The escalation the arbiters read.
pub(super) struct Asked<'a> {
    /// What every arbiter reads first (`the_case`).
    pub case: &'a str,
    /// What the person would be asked.
    pub question: &'a str,
    /// The part of `question` that reviewers or a check wrote.
    pub quoted: &'a str,
    /// What led to it.
    pub context: &'a str,
    pub round: u32,
}

/// The first arbiter's ruling, when a second one was asked, and why.
pub(super) struct First {
    ruling: Ruling,
    said: String,
    why: String,
}

/// The ruling that stands on an escalation.
pub(super) struct Judged {
    /// The second arbiter's ruling when one was asked and gave one, else the first's.
    pub ruling: Ruling,
    /// What the session behind `ruling` said.
    said: String,
    /// Why Mestari won't let `ruling`'s answer stand, if it won't.
    pub refusal: Option<String>,
    /// The first arbiter's ruling, when the second one's stands.
    first: Option<First>,
    /// The second arbiter's step, when it ran.
    pub more: Vec<StepUsage>,
    /// What a second arbiter said when it gave no usable verdict.
    unusable: Option<String>,
    /// What stopped the second arbiter's session (Ctrl-C, tampering), which stops the run once
    /// the first arbiter's spend is recorded.
    pub stopped: Option<anyhow::Error>,
}

impl Judged {
    /// The arbiters' account for the run record: the first's, then the second's when there is
    /// one, with the question the person is `asked`, if any.
    pub fn account(&self, asked: Option<&str>) -> String {
        let last = arbiter_account(
            Some(&self.ruling),
            &self.said,
            asked,
            self.refusal.as_deref(),
        );
        if let Some(said) = &self.unusable {
            return format!(
                "{last}\n\n## Second arbiter\n\n{}",
                arbiter_account(None, said, None, None)
            );
        }
        match &self.first {
            None => last,
            Some(first) => format!(
                "{}\n\n## Second arbiter\n\nMestari asked a second arbiter, because {}.\n\n{last}",
                arbiter_account(Some(&first.ruling), &first.said, None, None),
                first.why
            ),
        }
    }
}

/// Judge the first arbiter's `ruling` on `asked`: an escalation stands as it is; an answer is
/// refused only by [`overruled`]; an answer that may change a test or a check
/// ([`touches_a_check`]) goes to a second arbiter, whose ruling stands.
pub(super) fn judge(scene: &Scene, asked: &Asked, ruling: Ruling, said: String) -> Result<Judged> {
    let alone = |ruling, said, refusal| Judged {
        ruling,
        said,
        refusal,
        first: None,
        more: Vec::new(),
        unusable: None,
        stopped: None,
    };
    if !ruling.verdict.answers() {
        return Ok(alone(ruling, said, None));
    }
    if let Some(why) = overruled(scene, asked.question, &ruling) {
        return Ok(alone(ruling, said, Some(why)));
    }
    let Some(why) = touches_a_check(scene, asked, &ruling) else {
        return Ok(alone(ruling, said, None));
    };
    progress(&format!("a second arbiter reads the answer, because {why}"));
    let prompt = second_prompt(asked.case, &ruling, &why);
    let consulted = match consult(scene, &prompt, asked.round, Some(2)) {
        Ok(consulted) => consulted,
        Err(err) => {
            return Ok(Judged {
                stopped: Some(err),
                ..alone(ruling, said, Some("the second arbiter was stopped".into()))
            })
        }
    };
    let Some((second, used, second_said)) = consulted else {
        let why = format!("a second arbiter had to read the answer, because {why}, and couldn't");
        return Ok(alone(ruling, said, Some(why)));
    };
    let Some(second) = second else {
        let why = format!(
            "a second arbiter had to read the answer, because {why}, and gave no usable verdict"
        );
        return Ok(Judged {
            more: vec![used],
            unusable: Some(second_said),
            ..alone(ruling, said, Some(why))
        });
    };
    let refusal = (second.verdict.answers() && second.answer.trim().is_empty())
        .then(|| "the second arbiter gave no answer".to_string());
    Ok(Judged {
        ruling: second,
        said: second_said,
        refusal,
        first: Some(First { ruling, said, why }),
        more: vec![used],
        unusable: None,
        stopped: None,
    })
}

/// Why the first arbiter's answer needs a second arbiter, if it does: the change touches a
/// guard file, the arbiter didn't say its answer leaves every test and check as it is, or the
/// escalation or the answer talks about weakening a check, names a guard, a test file, a test
/// marker or a check command it stops running. Each errs toward a second look, which costs one
/// session, never the person's time.
fn touches_a_check(scene: &Scene, asked: &Asked, ruling: &Ruling) -> Option<String> {
    match guard_touched(&scene.env.path, scene.base) {
        Ok(Some(path)) => return Some(format!("the change touches {path}")),
        Ok(None) => {}
        Err(err) => {
            return Some(format!(
                "Mestari couldn't tell which files the change touches ({err:#})"
            ))
        }
    }
    if ruling.weakens_a_check != Some(false) {
        return Some(
            "the arbiter didn't say its answer leaves every test and check as it is".into(),
        );
    }
    if names_a_weaker_check(asked.question)
        || names_a_weaker_check(asked.context)
        || mentions_weakening(&ruling.answer)
    {
        return Some("the escalation or the answer talks about weakening a check".into());
    }
    // Paja's own words of the question, without what it quotes.
    let own = if asked.quoted.is_empty() {
        asked.question.to_string()
    } else {
        asked.question.replacen(asked.quoted, "", 1)
    };
    if let Some(name) = names_a_guard(&own).or_else(|| names_a_guard(&ruling.answer)) {
        return Some(format!("the escalation or the answer names {name}"));
    }
    let checks = read_from_base(scene.repo, scene.base, CHECKS_FILE)
        .ok()
        .flatten()
        .map(|text| lines(&text))
        .unwrap_or_default();
    answer_names_a_check(&ruling.answer, &checks)
}

/// What the second arbiter is asked: the case, the first arbiter's answer and why it gets a
/// second look.
fn second_prompt(case: &str, first: &Ruling, why: &str) -> String {
    format!(
        "{case}Paja's arbiter answered it:\n\n{answer}\n\nIts reasons: {reason}\n\n\
         It gets a second look because {why}.\n\n\
         You are Paja's second arbiter. You wrote neither this change nor that answer. \
         {PERSONS_SHARE} You are read-only: you can't change files, merge or write to GitHub, \
         and Bash is limited to read-only local git. The CLAUDE.md in your system prompt is the \
         default branch's copy.\n\n\
         Read the answer against the issue, the diff and the rules, and make sure it keeps what \
         the checks protect: a test changes only where the behaviour it pins changes as the \
         issue asks, or where it is wrong; never to let a change pass that breaks what the \
         issue or the existing behaviour needs, and a check is never dropped or skipped only \
         to get a change through. Verdict `answer` with the answer that stands in `answer`: \
         the first answer word for word when it is right, else your own instruction to the \
         builder, which settles it the right way; your reasons go in `reason`. Set \
         `weakens_a_check` as for any answer: true when yours would change, drop, skip or relax \
         any test, assertion, check command, CI configuration or the hook's rules. Verdict \
         `escalate` only when the question is the person's, as above. Every answer keeps \
         Paja's rules for agents:\n{AGENT_RULES}\n\n{FOR_THE_PERSON}\n\n{report}\n",
        report = report_problems(Reports::Schema("problems")),
        answer = first.answer.trim(),
        reason = first.reason.trim(),
    )
}

#[cfg(test)]
mod tests {
    use super::second_prompt;
    use crate::run::RulingVerdict;

    #[test]
    fn the_second_arbiter_reads_the_first_answer_and_why() {
        let first = super::Ruling {
            verdict: RulingVerdict::Answer,
            answer: " Update the expected text in view.test.js. ".into(),
            reason: "The issue renames the button.".into(),
            question: String::new(),
            options: Vec::new(),
            recommendation: String::new(),
            recommended: None,
            about: String::new(),
            happened: String::new(),
            weakens_a_check: Some(true),
        };
        let prompt = second_prompt("CASE\n", &first, "the answer names a test file");
        assert!(prompt.starts_with("CASE\n"), "{prompt}");
        assert!(prompt.contains("Update the expected text in view.test.js.\n"));
        assert!(prompt.contains("The issue renames the button."));
        assert!(prompt.contains("because the answer names a test file"));
        assert!(prompt.contains("You are Paja's second arbiter"));
        // The fake `claude` of the smoke tests tells the arbiters apart by this.
        assert!(!prompt.contains("You are Paja's arbiter"));
        let report = crate::mestari::problems::report_problems(super::Reports::Schema("problems"));
        assert!(prompt.contains(&report), "{prompt}");
        assert!(prompt.contains(crate::design::AGENT_RULES), "{prompt}");
    }
}
