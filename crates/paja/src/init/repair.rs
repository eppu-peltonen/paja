//! A generated skeleton's checks, and the init agent's fixes of its setup script when one fails
//! in the sandbox: the toolchain was the agent's guess, made before anything ran.

use std::path::Path;

use anyhow::{bail, Context, Result};

use super::toolchain::SkeletonTools;
use super::{git, Detected};
use crate::home::Home;

/// Run a generated skeleton's checks in `dir`, set up by `toolchain`'s script. When one fails,
/// the init agent may fix the script, at most [`super::toolchain::MAX_REPAIRS`] times
/// ([`super::toolchain::after_failure`]); a fixed script replaces the staged `.paja/setup` and the
/// checks run again. Whether a fixed script was staged, or an error naming the check that still
/// failed.
pub(super) fn check_generated(
    home: &Home,
    dir: &Path,
    chosen: &[String],
    d: &Detected,
    toolchain: &mut SkeletonTools,
) -> Result<bool> {
    use super::toolchain::{after_failure, AfterFailure};
    let commands: Vec<String> = d.checks.iter().map(|c| c.command.clone()).collect();
    let mut repairs = 0;
    loop {
        crate::mestari::progress("init: running the checks on the generated skeleton");
        let setup = toolchain.setup.as_deref();
        let Some(failed) = crate::mestari::skeleton_checks(home, dir, &commands, setup)? else {
            return Ok(repairs > 0);
        };
        let failure = failed.output;
        let fixed = match after_failure(failed.set_up, repairs) {
            AfterFailure::AskForFix => repaired_setup(home, chosen, toolchain, &failure)?,
            AfterFailure::GiveUp => None,
        };
        let Some(script) = fixed else {
            let tried = match repairs {
                0 => String::new(),
                1 => " (after the init agent fixed its setup script once)".to_string(),
                n => format!(" (after the init agent fixed its setup script {n} times)"),
            };
            bail!(
                "the generated {} skeleton fails its own check{tried}: {failure}\n\nNothing was \
                 committed. A program its checks can't find has to be installed where they run: \
                 in a sandbox by the init agent's setup script (`.paja/setup`), without one on \
                 this computer",
                chosen.join(", ")
            );
        };
        repairs += 1;
        stage_setup(dir, &script)?;
        toolchain.setup = Some(script);
    }
}

/// The init agent's fix of `toolchain`'s setup script for a check that failed with `failure`;
/// none when it gave none or the same one, as when the failure is not the toolchain's.
fn repaired_setup(
    home: &Home,
    chosen: &[String],
    toolchain: &SkeletonTools,
    failure: &str,
) -> Result<Option<String>> {
    crate::mestari::progress("init: a check failed; asking the init agent to fix its setup script");
    let prompt = super::toolchain::repair_prompt(
        &super::generate::named(chosen),
        &toolchain.programs,
        toolchain.setup.as_deref(),
        failure,
    );
    let answer = crate::mestari::scratch_agent(home, &prompt, &super::toolchain::repair_schema())?;
    Ok(super::toolchain::fixed(&answer, toolchain.setup.as_deref()))
}

/// Stage `script` as `dir`'s `.paja/setup` in the index only, never through the working tree,
/// which the checks could change while they ran with `dir` mounted (a link at `.paja` or
/// `.paja/setup` would carry a write out of the project). Only the script is staged: what the
/// checks wrote is never committed. [`sync_setup`] brings the working tree in line after the
/// commit.
fn stage_setup(dir: &Path, script: &str) -> Result<()> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let file = std::env::temp_dir().join(format!("paja-setup-{}-{stamp}", std::process::id()));
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&file)
        .and_then(|mut out| std::io::Write::write_all(&mut out, script.as_bytes()))
        .with_context(|| format!("writing {}", file.display()))?;
    let path = file.to_string_lossy().into_owned();
    let blob = git(dir, &["hash-object", "-w", "--no-filters", "--", &path]);
    let _ = std::fs::remove_file(&file);
    let entry = format!("100644,{},{}", blob?, crate::sandbox::SETUP_FILE);
    git(dir, &["update-index", "--add", "--cacheinfo", &entry])?;
    Ok(())
}

/// Bring `dir`'s `.paja/setup` in line with the commit, after a fixed script was staged by
/// [`stage_setup`]: git replaces a link at its path and won't write past a linked folder.
pub(super) fn sync_setup(dir: &Path) -> Result<()> {
    git(dir, &["checkout", "--", crate::sandbox::SETUP_FILE])?;
    Ok(())
}
