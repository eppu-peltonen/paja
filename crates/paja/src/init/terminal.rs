//! `paja init --new <name>` without `--stack`, on a terminal: Mestari's planning interview on
//! stdin. It asks what the project is and for an optional spec file, shows each round with its
//! recommended answers (Enter accepts them all; or, question by question, a number or the
//! person's own words), shows the plan, and makes the project on `y`; any other text is a note
//! that sends the plan back to Mestari. The steps themselves are `project.rs`'s and `make.rs`'s.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use anyhow::{bail, Result};
use serde_json::{json, Map, Value};

use super::make::{make_project, Made};
use super::project::{start_project, ProjectOptions};
use crate::home::Home;
use crate::mestari::interview::{self, Interview, Question, Round};

/// The interview's steps, as the terminal drives them: one agent session each.
trait Steps {
    fn start(&mut self, about: Option<String>, spec: Option<PathBuf>) -> Result<Interview>;
    fn answer(&mut self, answers: &Value) -> Result<Interview>;
    fn make(&mut self, note: Option<&str>) -> Result<Made>;
}

/// The steps on Paja's home, for project `name` in `dir` (relative to `cwd`).
struct OnHome<'a> {
    home: &'a Home,
    cwd: &'a Path,
    name: &'a str,
    dir: Option<&'a Path>,
}

impl Steps for OnHome<'_> {
    fn start(&mut self, about: Option<String>, spec: Option<PathBuf>) -> Result<Interview> {
        let options = ProjectOptions {
            name: self.name.to_string(),
            dir: self.dir.map(Path::to_path_buf),
            about,
            spec,
            prefer: Vec::new(),
        };
        start_project(self.home, self.cwd, options)
    }

    fn answer(&mut self, answers: &Value) -> Result<Interview> {
        interview::answer(self.home, self.name, answers)
    }

    fn make(&mut self, note: Option<&str>) -> Result<Made> {
        make_project(self.home, self.name, note)
    }
}

/// Plan project `name` with Mestari on `input`, showing each step on `out`, and make it when the
/// person says `y`. The project is `<name>` in `cwd`, or `dir` (relative to `cwd`).
pub fn plan_on_terminal(
    home: &Home,
    cwd: &Path,
    name: &str,
    dir: Option<&Path>,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
) -> Result<Made> {
    let mut steps = OnHome {
        home,
        cwd,
        name,
        dir,
    };
    converse(&mut steps, name, input, out)
}

fn converse(
    steps: &mut dyn Steps,
    name: &str,
    input: &mut dyn BufRead,
    out: &mut dyn Write,
) -> Result<Made> {
    let about = ask(input, out, "What are you building? ")?;
    let spec = ask(
        input,
        out,
        "A spec file to read (Markdown; Enter for none): ",
    )?;
    if about.is_empty() && spec.is_empty() {
        bail!(
            "say what you are building, or give a spec file; run again, or pass --stack to make \
             the project without planning it"
        );
    }
    let given = |text: String| (!text.is_empty()).then_some(text);
    let mut interview = steps.start(given(about), given(spec).map(PathBuf::from))?;
    for answer in &interview.spec_answers {
        writeln!(out, "Your spec answers {}: {}", answer.title, answer.answer)?;
    }
    while let Some(round) = &interview.round {
        show_round(out, round)?;
        let answers = answers(input, out, round)?;
        interview = steps.answer(&answers)?;
    }
    loop {
        let Some(plan) = &interview.plan else {
            bail!(
                "interview {name} stopped before its plan; go on with `paja project answer \
                 {name}` and the answers `{{}}`"
            );
        };
        writeln!(out, "\n{}", interview::plan_markdown(name, plan))?;
        let reply = ask(
            input,
            out,
            "Make the project? `y` makes it; any other text is a note on the plan for Mestari; \
             Enter stops here: ",
        )?;
        match reply.as_str() {
            "y" | "Y" | "yes" => return steps.make(None),
            "" => {
                writeln!(
                    out,
                    "The plan is kept: make it with `paja project make {name}`."
                )?;
                return Ok(Made {
                    interview,
                    project: None,
                });
            }
            note => interview = steps.make(Some(note))?.interview,
        }
    }
}

fn ask(input: &mut dyn BufRead, out: &mut dyn Write, question: &str) -> Result<String> {
    write!(out, "{question}")?;
    out.flush()?;
    let mut line = String::new();
    if input.read_line(&mut line)? == 0 {
        bail!(
            "the input ended before the interview did; what is answered is kept: see it with \
             `paja project show <name>`, or pass --stack to make the project without planning it"
        );
    }
    Ok(line.trim().to_string())
}

fn show_round(out: &mut dyn Write, round: &Round) -> Result<()> {
    writeln!(out, "\nRound {}:", round.number)?;
    for q in &round.questions {
        writeln!(out, "  {}. {}\n     {}", q.id, q.title, q.body)?;
        for (i, option) in q.options.iter().enumerate() {
            let mark = if i == q.recommended {
                " (recommended)"
            } else {
                ""
            };
            writeln!(out, "     {}. {option}{mark}", i + 1)?;
        }
    }
    Ok(())
}

/// The answers to `round`, as `paja project answer` takes them: Enter accepts every
/// recommendation; anything else asks question by question.
fn answers(input: &mut dyn BufRead, out: &mut dyn Write, round: &Round) -> Result<Value> {
    let all = ask(
        input,
        out,
        "Enter accepts every recommendation; anything else answers question by question: ",
    )?;
    let mut answers = Map::new();
    for q in &round.questions {
        let reply = if all.is_empty() {
            String::new()
        } else {
            let prompt = format!(
                "{} (Enter for the recommendation, an option's number, or your own words): ",
                q.id
            );
            ask(input, out, &prompt)?
        };
        answers.insert(q.id.clone(), reply_to(q, &reply));
    }
    Ok(Value::Object(answers))
}

/// A reply to `q`: the recommendation when empty, an option by its number from 1, else the
/// person's own words.
fn reply_to(q: &Question, reply: &str) -> Value {
    if reply.is_empty() {
        return json!({"accept": true});
    }
    match reply.parse::<usize>() {
        Ok(n) if (1..=q.options.len()).contains(&n) => json!({"pick": n - 1}),
        _ => json!({"text": reply}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mestari::interview::{Kind, State};

    fn question(id: &str) -> Question {
        Question {
            id: id.to_string(),
            title: format!("Title {id}"),
            body: "Why.".to_string(),
            options: vec!["A".to_string(), "B".to_string()],
            recommended: 1,
            kind: Kind::Product,
            requires: Vec::new(),
        }
    }

    fn interview(round: Option<Round>, planned: bool) -> Interview {
        let plan = planned.then(|| interview::Plan {
            summary: "A reading list.".to_string(),
            users: "Readers".to_string(),
            stories: vec!["Add a book".to_string()],
            out_of_scope: Vec::new(),
            decisions: Vec::new(),
            stacks: vec!["rust".to_string()],
            technologies: Vec::new(),
            rules: Vec::new(),
            milestones: Vec::new(),
            coverage: Vec::new(),
            not_covered: Vec::new(),
        });
        Interview {
            name: "books".to_string(),
            dir: "/work/books".to_string(),
            state: if planned {
                State::Planned
            } else {
                State::Asking
            },
            spec_answers: Vec::new(),
            decisions: Vec::new(),
            round,
            plan,
            cost_usd: None,
        }
    }

    /// Two rounds, then the plan; records what the terminal passed on.
    #[derive(Default)]
    struct Fake {
        started: Option<(Option<String>, Option<PathBuf>)>,
        answers: Vec<Value>,
        made: Vec<Option<String>>,
    }

    impl Steps for Fake {
        fn start(&mut self, about: Option<String>, spec: Option<PathBuf>) -> Result<Interview> {
            self.started = Some((about, spec));
            let round = Round {
                number: 1,
                questions: vec![question("q1"), question("q2"), question("q3")],
            };
            Ok(interview(Some(round), false))
        }

        fn answer(&mut self, answers: &Value) -> Result<Interview> {
            self.answers.push(answers.clone());
            if self.answers.len() == 1 {
                let round = Round {
                    number: 2,
                    questions: vec![question("q4")],
                };
                return Ok(interview(Some(round), false));
            }
            Ok(interview(None, true))
        }

        fn make(&mut self, note: Option<&str>) -> Result<Made> {
            self.made.push(note.map(str::to_string));
            Ok(Made {
                interview: interview(None, true),
                project: None,
            })
        }
    }

    fn run(script: &str) -> (Result<Made>, Fake, String) {
        let mut fake = Fake::default();
        let mut out = Vec::new();
        let made = converse(&mut fake, "books", &mut script.as_bytes(), &mut out);
        (made, fake, String::from_utf8(out).unwrap())
    }

    #[test]
    fn enter_accepts_a_round_and_answers_go_question_by_question() {
        let script = "a reading list\nspec.md\n\nx\n2\ny\n";
        let (made, fake, shown) = run(script);
        made.unwrap();
        assert_eq!(
            fake.started,
            Some((Some("a reading list".to_string()), Some("spec.md".into())))
        );
        assert_eq!(
            fake.answers[0],
            json!({"q1": {"accept": true}, "q2": {"accept": true}, "q3": {"accept": true}})
        );
        assert_eq!(
            fake.answers[1],
            json!({"q4": {"pick": 1}}),
            "anything typed first asks each question; `2` is the second option"
        );
        assert_eq!(fake.made, [None]);
        assert!(shown.contains("2. B (recommended)"), "{shown}");
        assert!(shown.contains("# books: the plan"), "{shown}");
    }

    #[test]
    fn own_words_and_a_number_out_of_range_are_text() {
        let q = question("q1");
        assert_eq!(reply_to(&q, "Only me"), json!({"text": "Only me"}));
        assert_eq!(reply_to(&q, "3"), json!({"text": "3"}));
        assert_eq!(reply_to(&q, "1"), json!({"pick": 0}));
        assert_eq!(reply_to(&q, ""), json!({"accept": true}));
    }

    #[test]
    fn a_note_revises_the_plan_and_enter_keeps_it_unmade() {
        let (made, fake, shown) = run("a reading list\n\n\n\nLeave out sharing\n\n");
        let made = made.unwrap();
        assert!(made.project.is_none());
        assert_eq!(fake.made, [Some("Leave out sharing".to_string())]);
        assert!(shown.contains("paja project make books"), "{shown}");
        let (made, _, _) = run("\n\n");
        assert!(format!("{:#}", made.unwrap_err()).contains("say what you are building"));
    }
}
