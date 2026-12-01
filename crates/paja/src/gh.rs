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
             GitHub remote",
            args[0],
            args[1],
            dir.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}
