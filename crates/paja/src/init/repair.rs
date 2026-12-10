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
/// checks run again. An error names the check that still failed.
pub(super) fn check_generated(
    home: &Home,
    dir: &Path,
    chosen: &[String],
    d: &Detected,
    toolchain: &mut SkeletonTools,
) -> Result<()> {
    use super::toolchain::{after_failure, AfterFailure};
    let commands: Vec<String> = d.checks.iter().map(|c| c.command.clone()).collect();
    let mut repairs = 0;
    loop {
        crate::mestari::progress("init: running the checks on the generated skeleton");
        let setup = toolchain.setup.as_deref();
        let Some(failed) = crate::mestari::skeleton_checks(home, dir, &commands, setup)? else {
            return Ok(());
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
        write_setup(dir, &script)?;
        // Only the script: what the checks wrote is never committed.
        git(dir, &["add", "--", crate::sandbox::SETUP_FILE])?;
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

/// Write `script` as `dir`'s `.paja/setup`, replacing what is there. The checks ran with `dir`
/// mounted in the sandbox, so `.paja` must still be a real folder, and the file is made anew,
/// never written through a link left in its place.
fn write_setup(dir: &Path, script: &str) -> Result<()> {
    let path = dir.join(crate::sandbox::SETUP_FILE);
    let folder = path.parent().context("`.paja/setup` has a folder")?;
    if !std::fs::symlink_metadata(folder).is_ok_and(|m| m.is_dir()) {
        bail!(
            "{} is no longer a folder after the skeleton's checks; nothing was committed",
            folder.display()
        );
    }
    match std::fs::remove_file(&path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(e).with_context(|| format!("removing {}", path.display()));
        }
        _ => {}
    }
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .with_context(|| format!("writing {}", path.display()))?;
    std::io::Write::write_all(&mut file, script.as_bytes())
        .with_context(|| format!("writing {}", path.display()))
}
