//! The ticket: how the hook tells `leima review` which session runs it. The hook answers a
//! harness with an exit code only, so it can hand the command nothing. Instead, when it allows a
//! call whose whole command is one `leima review`, it leaves a ticket in the git directory every
//! worktree shares (`leima/tickets/`) with the session, the harness, the worktree, the command's
//! arguments and the time. `leima review` takes the one unused ticket from its own worktree that
//! matches its own arguments and is under a minute old ([`choose`]), so its verdict names the
//! session that gave it. What is left: a `leima review` that earned no ticket (a subagent's, in
//! the same worktree within the minute) can still take that worktree's ticket.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};

/// How long a ticket waits for its `leima review`, in seconds.
pub const LIFETIME_SECS: u64 = 60;

/// The agent harness a session runs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Harness {
    ClaudeCode,
    Codex,
}

/// Who makes a harness's models: two reviews from two makers are two views of a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Maker {
    Anthropic,
    OpenAI,
}

impl Harness {
    pub fn maker(self) -> Maker {
        match self {
            Harness::ClaudeCode => Maker::Anthropic,
            Harness::Codex => Maker::OpenAI,
        }
    }

    /// Its name as people know it.
    pub fn name(self) -> &'static str {
        match self {
            Harness::ClaudeCode => "Claude Code",
            Harness::Codex => "Codex",
        }
    }
}

impl Maker {
    pub fn name(self) -> &'static str {
        match self {
            Maker::Anthropic => "Anthropic",
            Maker::OpenAI => "OpenAI",
        }
    }
}

/// What the hook leaves for one `leima review`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ticket {
    /// The session that ran the command.
    pub session: String,
    pub harness: Harness,
    /// The worktree the call ran in, as the hook resolved it: a `leima review` in another
    /// worktree of the repository never takes it.
    pub root: PathBuf,
    /// The command's words after `leima` (`review`, `--approve`).
    pub args: Vec<String>,
    /// When the hook allowed it, in seconds since the Unix epoch.
    pub at: u64,
}

/// Which ticket a `leima review` takes.
#[derive(Debug, PartialEq, Eq)]
pub enum Choice {
    /// The one that matches, by its place in the list.
    Take(usize),
    /// None matches.
    Missing,
    /// This many match, so which session runs the command can't be told.
    Several(usize),
}

/// Whether `ticket` is still waiting at `now`.
fn fresh(ticket: &Ticket, now: u64) -> bool {
    ticket.at <= now && now - ticket.at < LIFETIME_SECS
}

/// Which of `tickets` a `leima review` with `args`, run in the worktree `root` (resolved as the
/// hook resolves it), takes at `now`: the one under a minute old from that worktree whose
/// arguments are its own.
pub fn choose(tickets: &[Ticket], root: &Path, args: &[String], now: u64) -> Choice {
    let matching: Vec<usize> = (0..tickets.len())
        .filter(|&i| {
            let ticket = &tickets[i];
            fresh(ticket, now) && ticket.root == root && ticket.args == args
        })
        .collect();
    match matching[..] {
        [one] => Choice::Take(one),
        [] => Choice::Missing,
        _ => Choice::Several(matching.len()),
    }
}

/// Where the tickets are in the git directory `common`.
fn dir(common: &Path) -> PathBuf {
    common.join("leima").join("tickets")
}

/// Leave `ticket` in the git directory `common`, in a file of its own.
pub fn leave(common: &Path, ticket: &Ticket) -> Result<()> {
    use std::io::Write;
    let dir = dir(common);
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let text = serde_json::to_string(ticket)?;
    for n in 0..100 {
        let path = dir.join(format!("{}-{}-{n}.json", ticket.session, ticket.at));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(mut file) => {
                return file.write_all(text.as_bytes()).with_context(|| {
                    format!("writing {}; check that it is writable", path.display())
                })
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => {
                return Err(err).with_context(|| {
                    format!("creating {}; check that it is writable", path.display())
                })
            }
        }
    }
    bail!(
        "{} holds a hundred tickets of session {} from one second; remove them and run the \
         command again",
        dir.display(),
        ticket.session
    )
}

/// Take the ticket a `leima review` with `args`, run in the worktree `root`, is owed at `now`
/// from the git directory `common` ([`choose`]): it is removed, so it is used once. Tickets
/// past their minute are removed too.
pub fn take(common: &Path, root: &Path, args: &[String], now: u64) -> Result<Ticket> {
    let dir = dir(common);
    let mut tickets = Vec::new();
    let mut paths = Vec::new();
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries.flatten().collect(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(err) => return Err(err).with_context(|| format!("reading {}", dir.display())),
    };
    for entry in entries {
        let path = entry.path();
        let ticket = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<Ticket>(&text).ok());
        match ticket {
            Some(ticket) if fresh(&ticket, now) => {
                tickets.push(ticket);
                paths.push(path);
            }
            // Stale or unreadable: no command will take it.
            _ => {
                let _ = std::fs::remove_file(&path);
            }
        }
    }
    let shown = args.join(" ");
    match choose(&tickets, root, args, now) {
        Choice::Take(i) => match std::fs::remove_file(&paths[i]) {
            Ok(()) => Ok(tickets.swap_remove(i)),
            Err(_) => {
                bail!("another `leima {shown}` took this session's ticket first; run it again")
            }
        },
        Choice::Missing => bail!(
            "the hook left no ticket for `leima {shown}` in the last minute, so the session \
             that gives this verdict can't be told; run it again as a command of its own (no \
             `&&`, not from a subagent) in a session whose PreToolUse hook is `leima hook`, in \
             the worktree {} the session works in",
            root.display()
        ),
        Choice::Several(n) => bail!(
            "{n} sessions ran `leima {shown}` within the minute, so which one gives this \
             verdict can't be told; run it again"
        ),
    }
}

#[cfg(test)]
mod tests;
