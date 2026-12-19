//! How the project's `CLAUDE.md` reaches a session's system prompt: on the `claude` command line
//! when it fits Paja's budget for it, else in a file removed when the session ends.

use std::path::PathBuf;
use std::process::Command;

use anyhow::{bail, Result};

/// The most characters a `claude` command line may hold: well under Windows' 32,767, since
/// the harness (`CLAUDE.md`), the hook settings and the schema all travel on it.
pub(super) const COMMAND_LINE_BUDGET: usize = 30_000;

/// The length of `cmd`'s command line as Windows quotes it for an `.exe`, with the sandbox's
/// wrapping when there is one: at most each argument in quotes and a space, and a `\` before
/// every `"` or `\`. A `.cmd` or `.bat` goes through `cmd.exe`, which escapes differently.
pub(super) fn command_line_length(cmd: &Command) -> usize {
    std::iter::once(cmd.get_program())
        .chain(cmd.get_args())
        .map(|arg| {
            let arg = arg.to_string_lossy();
            arg.len() + 3 + arg.matches(['"', '\\']).count()
        })
        .sum()
}

/// The `claude` command for `harness`, the system-prompt text from the default branch's
/// `CLAUDE.md`: with `--append-system-prompt` when the whole command line fits Paja's budget,
/// else with `--append-system-prompt-file` and a file `write` makes of it (returning its path as
/// the command sees it), so a project's long `CLAUDE.md` still reaches the system prompt. A
/// command line over the budget even then is refused before anything starts.
pub(super) fn fit_harness(
    harness: &str,
    write: impl FnOnce(&str) -> Result<String>,
    build: impl Fn([String; 2]) -> Result<Command>,
) -> Result<Command> {
    let mut cmd = build(["--append-system-prompt".to_string(), harness.to_string()])?;
    if command_line_length(&cmd) > COMMAND_LINE_BUDGET && !harness.is_empty() {
        cmd = build(["--append-system-prompt-file".to_string(), write(harness)?])?;
    }
    let line = command_line_length(&cmd);
    if line > COMMAND_LINE_BUDGET {
        let longest = cmd
            .get_args()
            .max_by_key(|arg| arg.len())
            .map(|arg| arg.to_string_lossy().into_owned())
            .unwrap_or_default();
        bail!(
            "the `claude` command line would be {line} characters, over Paja's budget of \
             {COMMAND_LINE_BUDGET} (Windows allows 32,767); its longest argument starts `{}`",
            longest.chars().take(60).collect::<String>()
        );
    }
    Ok(cmd)
}

/// A file removed when dropped: the harness file of one agent's session.
pub(super) struct RemoveOnDrop(pub(super) Option<PathBuf>);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = std::fs::remove_file(path);
        }
    }
}
