//! A scripted agent for tests: it gives the answers it was handed, in order, and records each
//! request, so a step's own logic is tested without starting any program.

use std::cell::RefCell;
use std::collections::VecDeque;

use anyhow::{anyhow, Result};

use super::{Agent, Answer, Harness, Request, Start};

/// A request as the scripted agent saw it.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::mestari) struct Asked {
    pub(in crate::mestari) role: String,
    pub(in crate::mestari) step: String,
    pub(in crate::mestari) reviewer: Option<u32>,
    /// What the agent was told ([`Request::told`]).
    pub(in crate::mestari) prompt: String,
    pub(in crate::mestari) read_only: bool,
    pub(in crate::mestari) schema: bool,
    /// `fresh`, `named <id>` or `resume <id>`.
    pub(in crate::mestari) start: String,
    pub(in crate::mestari) harness: Harness,
}

/// Gives its answers in order; once they run out, every session fails to start.
pub(in crate::mestari) struct Scripted {
    answers: RefCell<VecDeque<Answer>>,
    asked: RefCell<Vec<Asked>>,
}

impl Scripted {
    pub(in crate::mestari) fn new(answers: impl IntoIterator<Item = Answer>) -> Self {
        Scripted {
            answers: RefCell::new(answers.into_iter().collect()),
            asked: RefCell::new(Vec::new()),
        }
    }

    /// Every request so far, oldest first.
    pub(in crate::mestari) fn asked(&self) -> Vec<Asked> {
        self.asked.borrow().clone()
    }
}

impl Agent for Scripted {
    fn run(&self, request: &Request) -> Result<Answer> {
        let start = match request.start {
            Start::Fresh => "fresh".to_string(),
            Start::Named(id) => format!("named {id}"),
            Start::Resume(id) => format!("resume {id}"),
        };
        self.asked.borrow_mut().push(Asked {
            role: request.role.to_string(),
            step: request.step.to_string(),
            reviewer: request.reviewer,
            prompt: request.told(),
            read_only: request.access.read_only(),
            schema: request.schema.is_some(),
            start,
            harness: request.harness,
        });
        self.answers
            .borrow_mut()
            .pop_front()
            .ok_or_else(|| anyhow!("the scripted agent has no answer left"))
    }
}
