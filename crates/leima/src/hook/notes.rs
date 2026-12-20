//! The session notes: for each call the hook allows that writes a file or makes a commit, one
//! line in `leima/sessions/<session id>` in the git directory a repository's worktrees share
//! (beside `leima/passed/`), so what a session wrote can be told later. Reads are not noted.
//! The notes are evidence, not a boundary: a command the hook allows can still write a file in a
//! way it can't see. A commit is noted with the commit it was made on (`on`), and a call whose
//! whole command is one `leima review` leaves that command its ticket ([`crate::ticket`]) and a
//! `review` note, so a session that only reviewed still has notes. [`sessions`] reads them back.

use std::collections::BTreeMap;
use std::path::{Component, Path};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::tokens::{tokenize, Token};
use super::words::is_assignment;
use super::{resolve, Bounds, HookInput, Mode};
use crate::ticket::{Harness, Ticket};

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
    /// A `leima review`, which was left its ticket.
    Review,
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

/// The arguments after `leima` when `input`, from `session`, is a call whose whole command is
/// one `leima review`: the call that earns a ticket. A subagent's call earns none, nor does a
/// command chained or piped with another, whose `leima review` might never run.
pub(super) fn review_args(session: &Session, input: &HookInput) -> Option<Vec<String>> {
    if session.agent_id.is_some() || input.tool_name != "Bash" {
        return None;
    }
    let tokens = tokenize(input.tool_input["command"].as_str()?).ok()?;
    let words = tokens
        .iter()
        .map(|token| match token {
            Token::Word { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect::<Option<Vec<String>>>()?;
    match words.split_first() {
        Some((program, args))
            if program == "leima" && args.first().is_some_and(|a| a == "review") =>
        {
            Some(args.to_vec())
        }
        _ => None,
    }
}

/// The lines noting `notes`, made by the subagent `agent` when one made the call, a commit on
/// the commit `on`.
fn lines(notes: &[Note], agent: Option<&str>, on: Option<&str>) -> Result<String> {
    let mut text = String::new();
    for note in notes {
        let mut value = serde_json::to_value(note)?;
        if let Some(agent) = agent {
            value["agent"] = agent.into();
        }
        if let (Note::Commit, Some(on)) = (note, on) {
            value["on"] = on.into();
        }
        text.push_str(&value.to_string());
        text.push('\n');
    }
    Ok(text)
}

/// Append what `input`, a call the hook allowed, is noted as to its session's notes in the git
/// directory of `b.root`. A call with no session id (sealed mode only, see [`refusal`]) is not
/// noted. Nothing to note touches nothing. A `leima review` ([`review_args`]) is left its ticket,
/// stamped with the clock's time.
pub(super) fn record(session: &Session, input: &HookInput, b: &Bounds) -> Result<()> {
    use std::io::Write;
    let mut notes = notes_of(input, b);
    let Some(id) = session.session_id.as_deref() else {
        return Ok(());
    };
    let review = review_args(session, input);
    if review.is_some() {
        notes.push(Note::Review);
    }
    if notes.is_empty() {
        return Ok(());
    }
    let common = crate::git::common_dir(&b.root)?;
    if let Some(args) = review {
        let at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let ticket = Ticket {
            session: id.to_string(),
            // The hook reads Claude Code's call; another harness's hook input is its own.
            harness: Harness::ClaudeCode,
            root: b.root.clone(),
            args,
            at,
        };
        crate::ticket::leave(&common, &ticket)?;
    }
    // The commit a `git commit` is made on, so it can be told whose commits a branch holds. A
    // repository with no commit yet has none.
    let on = if notes.contains(&Note::Commit) {
        crate::git::stdout_of(&b.root, &["rev-parse", "--verify", "-q", "HEAD"]).ok()
    } else {
        None
    };
    let dir = common.join("leima").join("sessions");
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let path = dir.join(id);
    let text = lines(&notes, session.agent_id.as_deref(), on.as_deref())?;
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

/// What a session's notes in one repository say it did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Noted {
    /// Each file it wrote, as noted; a line that can't be read counts as one.
    pub writes: Vec<String>,
    /// Each commit it made, by the commit it was made on when that was noted.
    pub commits: Vec<Option<String>>,
    /// How many `leima review` commands it ran.
    pub reviews: usize,
}

/// One line of the notes as it is read back.
#[derive(Deserialize)]
#[serde(tag = "note", rename_all = "kebab-case")]
enum Line {
    Write { path: String },
    Commit { on: Option<String> },
    Review,
}

/// What `text`, a session's notes, says it did.
fn noted(text: &str) -> Noted {
    let mut noted = Noted::default();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        match serde_json::from_str(line) {
            Ok(Line::Write { path }) => noted.writes.push(path),
            Ok(Line::Commit { on }) => noted.commits.push(on),
            Ok(Line::Review) => noted.reviews += 1,
            Err(_) => noted
                .writes
                .push(format!("(a note Leima can't read: {line})")),
        }
    }
    noted
}

/// Every session's notes in the git directory `common`, by session id.
pub fn sessions(common: &Path) -> Result<BTreeMap<String, Noted>> {
    let dir = common.join("leima").join("sessions");
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(err) => return Err(err).with_context(|| format!("reading {}", dir.display())),
    };
    let mut found = BTreeMap::new();
    for entry in entries {
        let entry = entry.with_context(|| format!("reading {}", dir.display()))?;
        let Some(id) = entry.file_name().to_str().map(str::to_string) else {
            continue;
        };
        let path = entry.path();
        let text = std::fs::read_to_string(&path)
            .with_context(|| format!("reading the session notes {}", path.display()))?;
        found.insert(id, noted(&text));
    }
    Ok(found)
}

#[cfg(all(test, unix))]
mod tests;
