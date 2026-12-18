//! The usage check's session: the smallest Claude Code session that reports the account's
//! usage window.

use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use serde_json::Value;

use super::super::clip;
use super::{claude_program, fold_stream};
use crate::sandbox::{Run, Step};

/// What a usage check asks: the smallest session that makes Claude Code report the window.
const USAGE_CHECK_PROMPT: &str = "Reply with the single word OK.";

/// How long a usage check may take before it counts as failed.
const USAGE_CHECK_LIMIT: std::time::Duration = std::time::Duration::from_secs(120);

/// One tiny headless Claude Code session, only to read the account's usage window from its
/// stream (`rate_limit_event`): no tools at all (`--tools ""`), one turn, the cheapest model,
/// in auto mode with no settings files and no MCP servers, with a throwaway `PAJA_HOME`. It
/// can't run a command or touch a file, so it needs no hook. It runs where the agents run: in
/// the sandbox this thread uses ([`crate::sandbox::current`]), which has its own sign-in and may
/// be signed in to another account than the host, in `envs` (mounted there); else on the host,
/// in an empty scratch folder. Returns the folded result, a failed one (a usage limit)
/// included, since that still reports the window; an error when Claude Code printed no result.
pub(super) fn usage_check_result(envs: &Path) -> Result<Value> {
    let program = claude_program();
    let argv: Vec<String> = [
        program.as_str(),
        "-p",
        USAGE_CHECK_PROMPT,
        "--output-format",
        "stream-json",
        "--verbose",
        // Auto mode, as every agent; with no tools there is nothing for it to allow.
        "--permission-mode",
        "auto",
        "--setting-sources",
        "",
        "--strict-mcp-config",
        "--tools",
        "",
        "--max-turns",
        "1",
        "--model",
        "haiku",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    let sandbox = crate::sandbox::current();
    let scratch = crate::sandbox::scratch_home(&*sandbox, &std::env::temp_dir())?;
    // On the host the check starts in its empty scratch folder; a sandbox mounts `envs`.
    let dir = scratch.on_host().unwrap_or(envs).to_path_buf();
    let step = Step {
        dir: &dir,
        home: &scratch,
        identity: &[],
    };
    let mut cmd = sandbox.command_for(&step, Run::Program(&argv))?;
    let _ended = sandbox.step_end(&cmd);
    // Stopped with everything it started, if it runs past its time.
    crate::platform::own_process_group(&mut cmd);
    let out = crate::platform::output_within(&mut cmd, USAGE_CHECK_LIMIT)
        .with_context(|| format!("running `{program}` to check the usage window"))?;
    drop(scratch);
    let sign_in = sandbox.sign_in_hint().map(|hint| usage_sign_in_hint(&hint));
    if let Some(sign_in) = &sign_in {
        if crate::sandbox::signed_out(
            &String::from_utf8_lossy(&out.stdout),
            &String::from_utf8_lossy(&out.stderr),
        ) {
            bail!("{sign_in}");
        }
    }
    let folded = fold_stream(&out.stdout);
    serde_json::from_slice::<Value>(&folded).map_err(|_| {
        let said = String::from_utf8_lossy(&out.stderr);
        let fix = sign_in.unwrap_or_else(|| {
            format!(
                "check that `{program} -p hi --model haiku` works on this computer (signed in, \
                 and the haiku model served)"
            )
        });
        anyhow!(
            "`{program} -p` printed no result while checking the usage window ({}); {fix}: {}",
            out.status,
            clip(said.trim())
        )
    })
}

/// How to sign in Claude Code inside, for a usage check: it has no item to answer.
fn usage_sign_in_hint(hint: &str) -> String {
    let head = hint.split(", then answer").next().unwrap_or(hint);
    format!("{head}, then check again with `paja factory check-usage` (or Desk's Check usage now)")
}
