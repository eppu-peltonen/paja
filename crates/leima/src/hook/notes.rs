//! The session notes: for each call the hook allows that writes a file or makes a commit, one
//! line in `leima/sessions/<session id>` in the git directory a repository's worktrees share
//! (beside `leima/passed/`), so what a session wrote can be told later. Reads are not noted.
//! The notes are evidence, not a boundary: a command the hook allows can still write a file in a
//! way it can't see.

use std::path::{Component, Path};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::tokens::{tokenize, Token};
use super::words::is_assignment;
use super::{resolve, Bounds, HookInput, Mode};

/// Who made a call, as Claude Code sends it beside the call.
#[derive(Debug, Default, Deserialize)]
pub(super) struct Session {
    /// The session the call belongs to, a subagent's calls included.
    pub(super) session_id: Option<String>,
    /// The subagent that made the call, when one did.
    pub(super) agent_id: Option<String>,
}

/// One line of a session's notes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "note", rename_all = "kebab-case")]
pub(super) enum Note {
    /// A file tool wrote `path`, from the top of the worktree with `/`.
    Write { path: String },
    /// A `git commit`.
    Commit,
}

/// Why `input` from `session` is refused before it is judged. Open mode needs a session id to
/// note under, and an id names a file, so it must be a plain name. In open mode a subagent (a
/// call with an `agent_id`) writes and commits nothing: that its calls carry the session's own
/// id is unconfirmed, and if they didn't, its writes would escape the session's notes.
pub(super) fn refusal(session: &Session, input: &HookInput, b: &Bounds) -> Option<String> {
    let open = matches!(b.mode, Mode::Open(_));
    match &session.session_id {
        None if open => {
            return Some(
                "the call carries no session id, so what the session writes can't be noted; \
                 run it under a harness that sends one (Claude Code does)"
                    .into(),
            )
        }
        Some(id) if !is_session_id(id) => {
            return Some(format!(
                "the session id {id:?} is not a plain name (letters, digits, `-` and `_`), so \
                 it can't name the session's notes"
            ))
        }
        _ => {}
    }
    (open && session.agent_id.is_some() && !notes_of(input, b).is_empty()).then(|| {
        "a subagent writes and commits nothing in a session the person started, so every \
         change is noted under the session; make the change in the main session"
            .into()
    })
}

fn is_session_id(id: &str) -> bool {
    (1..=128).contains(&id.len())
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

/// What `input`, a call the hook allowed, is noted as: each file it writes, each commit.
pub(super) fn notes_of(input: &HookInput, b: &Bounds) -> Vec<Note> {
    let t = &input.tool_input;
    match input.tool_name.as_str() {
        "Write" | "Edit" | "MultiEdit" | "NotebookEdit" => ["file_path", "notebook_path"]
            .iter()
            .find_map(|key| t[*key].as_str())
            .map(|path| Note::Write {
                path: shown(&resolve(&resolve(&input.cwd).join(path)), &b.root),
            })
            .into_iter()
            .collect(),
        "Bash" => t["command"]
            .as_str()
            .and_then(|command| tokenize(command).ok())
            .map(|tokens| commits(&tokens))
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// A commit for each `&&` step that runs `git commit`.
fn commits(tokens: &[Token]) -> Vec<Note> {
    tokens
        .split(|t| *t == Token::And)
        .filter(|step| {
            let words: Vec<&str> = step
                .iter()
                .take_while(|t| **t != Token::Pipe)
                .filter_map(|t| match t {
                    Token::Word { text, .. } => Some(text.as_str()),
                    _ => None,
                })
                .skip_while(|word| is_assignment(word))
                .collect();
            words.starts_with(&["git", "commit"])
        })
        .map(|_| Note::Commit)
        .collect()
}

/// `path` from the top of the worktree `root`, with `/`; in full when it is outside it.
fn shown(path: &Path, root: &Path) -> String {
    match path.strip_prefix(root) {
        Ok(inner) => inner
            .components()
            .filter_map(|c| match c {
                Component::Normal(part) => Some(part.to_string_lossy()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => path.display().to_string(),
    }
}

/// The lines noting `notes`, made by the subagent `agent` when one made the call.
fn lines(notes: &[Note], agent: Option<&str>) -> Result<String> {
    let mut text = String::new();
    for note in notes {
        let mut value = serde_json::to_value(note)?;
        if let Some(agent) = agent {
            value["agent"] = agent.into();
        }
        text.push_str(&value.to_string());
        text.push('\n');
    }
    Ok(text)
}

/// Append what `input`, a call the hook allowed, is noted as to its session's notes in the git
/// directory of `b.root`. A call with no session id (sealed mode only, see [`refusal`]) is not
/// noted. Nothing to note touches nothing.
pub(super) fn record(session: &Session, input: &HookInput, b: &Bounds) -> Result<()> {
    use std::io::Write;
    let notes = notes_of(input, b);
    let Some(id) = session.session_id.as_deref() else {
        return Ok(());
    };
    if notes.is_empty() {
        return Ok(());
    }
    let common = crate::git::stdout_of(
        &b.root,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    let dir = Path::new(&common).join("leima").join("sessions");
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let path = dir.join(id);
    let text = lines(&notes, session.agent_id.as_deref())?;
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut file| file.write_all(text.as_bytes()))
        .with_context(|| {
            format!(
                "noting the call in {}; check that the git directory is writable",
                path.display()
            )
        })
}

#[cfg(all(test, unix))]
mod tests;
