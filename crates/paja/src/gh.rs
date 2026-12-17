//! Running the GitHub CLI. Below Ahjo and Jono, which both ask `gh`; each passes a checkout
//! the tamper lock allowed (Jono's `gh` takes the proof itself), so nothing here checks it.

use std::path::Path;
use std::process::Output;
use std::time::Duration;

use anyhow::{bail, Context, Result};

/// `gh`, or the program named by `PAJA_GH` (tests point it at a fake).
pub(crate) fn program() -> String {
    std::env::var("PAJA_GH").unwrap_or_else(|_| "gh".to_string())
}

/// `gh args` in `dir`. With a `limit`, gh is stopped once it has run that long, and that is an
/// error.
pub(crate) fn output_within(dir: &Path, args: &[&str], limit: Option<Duration>) -> Result<Output> {
    let gh = program();
    let mut cmd = crate::platform::command(&gh);
    crate::platform::own_process_group(cmd.env("GH_PROMPT_DISABLED", "1"))
        .current_dir(dir)
        .args(args);
    match limit {
        None => cmd.output().with_context(|| {
            format!("running `{gh}` (install the GitHub CLI and run `gh auth login`)")
        }),
        Some(limit) => crate::platform::output_within(&mut cmd, limit).with_context(|| {
            format!(
                "running `{gh} {}` (if it didn't start, install the GitHub CLI and run `gh \
                     auth login`)",
                args.join(" ")
            )
        }),
    }
}

/// `gh args` in `dir`, its trimmed stdout, or an error that names the whole command and ends
/// with the last of what it printed. The checkout's tamper check is the caller's.
pub(crate) fn run(dir: &Path, args: &[&str]) -> Result<String> {
    run_reporting_within(dir, args, None)
}

/// [`run`], stopped once it has run for `limit`.
pub(crate) fn run_reporting_within(
    dir: &Path,
    args: &[&str],
    limit: Option<Duration>,
) -> Result<String> {
    let gh = program();
    let output = output_within(dir, args, limit)?;
    if !output.status.success() {
        bail!("`{gh} {}` failed: {}", args.join(" "), tail(&output));
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// What `output` printed, stdout then stderr, trimmed and cut to its last 4000 bytes.
pub(crate) fn tail(output: &Output) -> String {
    let mut text = String::from_utf8_lossy(&output.stdout).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stderr));
    clip(text.trim())
}

/// `text`, or its last 4000 bytes after an ellipsis when it is longer.
pub(crate) fn clip(text: &str) -> String {
    const MAX: usize = 4000;
    if text.len() <= MAX {
        return text.to_string();
    }
    format!("…{}", last(text, MAX))
}

/// `text`, or an ellipsis and as much of its end as fits when it is longer than `max` bytes:
/// never more than `max` bytes, and never a split character.
pub(crate) fn clip_to(text: &str, max: usize) -> String {
    const ELLIPSIS: &str = "…";
    if text.len() <= max {
        return text.to_string();
    }
    format!(
        "{ELLIPSIS}{}",
        last(text, max.saturating_sub(ELLIPSIS.len()))
    )
}

/// The end of `text`, at most `keep` bytes of it, starting on a character boundary.
fn last(text: &str, keep: usize) -> &str {
    let mut cut = text.len().saturating_sub(keep);
    while !text.is_char_boundary(cut) {
        cut += 1;
    }
    &text[cut..]
}

/// `gh args` in the checkout at `dir`, its trimmed stdout, or an error that names the command
/// and what to check.
pub(crate) fn run_within(dir: &Path, args: &[&str], limit: Option<Duration>) -> Result<String> {
    if !dir.is_dir() {
        bail!(
            "{} is not a directory; pass --repo with a path inside the checkout",
            dir.display()
        );
    }
    let gh = program();
    let output = output_within(dir, args, limit)?;
    if !output.status.success() {
        bail!(
            "`{gh} {} {}` failed in {}: {}; check `gh auth status` and that this checkout has a \
             GitHub remote (a local project gets one with `paja init --connect <owner>/<name>` \
             once you have created an empty repository for it on GitHub)",
            args[0],
            args[1],
            dir.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}
