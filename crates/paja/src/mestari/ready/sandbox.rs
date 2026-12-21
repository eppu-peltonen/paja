//! Ahjo's sandbox: where a run's agents and checks would run, and whether that works.

use std::path::Path;

use super::{failed, lines, ok, run, show, text, warning, Check, SANDBOX};
use crate::sandbox::{UnattendedHost, Why};

/// Where `paja run` would put agents and checks now, and whether the program for it works.
pub(super) fn sandbox(checks: &mut Vec<Check>, unattended: UnattendedHost) {
    let var = crate::sandbox::PROGRAM_VAR;
    let choice = crate::sandbox::chosen();
    let said = choice.describe();
    match (&choice.program, choice.why) {
        (Some(program), Why::Detected) => {
            match crate::sandbox::probe_within(program, crate::sandbox::PROBE_LIMIT) {
                Ok(()) => checks.push(ok(SANDBOX, said)),
                Err(cause) => checks.push(failed(
                    SANDBOX,
                    format!("{said}, but {cause}"),
                    crate::sandbox::probe_fix(program),
                )),
            }
        }
        (Some(program), Why::Bwrap) => checks.push(bwrap(program, &said, unattended)),
        (Some(program), _) => match run(crate::platform::command(program).arg("version")) {
            Ok(out) if out.status.success() => checks.push(ok(SANDBOX, said)),
            // It started but failed: a broken or wrong sandbox program must not look set up.
            Ok(out) => checks.push(failed(
                SANDBOX,
                format!(
                    "{var} is {program}, and `{program} version` failed: {}",
                    text(&out)
                ),
                crate::sandbox::named_program_fix(true),
            )),
            Err(err) => checks.push(failed(
                SANDBOX,
                format!("{var} is {program}, which did not run: {err}"),
                crate::sandbox::named_program_fix(false),
            )),
        },
        (None, Why::NotFound) if crate::sandbox::detected_earlier() => checks.push(failed(
            SANDBOX,
            format!("{said}, though this Paja ran agents in it earlier"),
            crate::sandbox::lost_sbx(),
        )),
        (None, why) => checks.push(on_host(why, &said, unattended)),
    }
    match crate::mestari::agent::check_agent_sandbox(&choice) {
        Ok(None) => {}
        Ok(Some(proved)) => checks.push(ok(AGENT_SANDBOX, format!("Claude Code's: {proved}"))),
        Err(err) => checks.push(failed(
            AGENT_SANDBOX,
            format!("{err:#}"),
            "install or update what the detail names, then run `paja run --check` again",
        )),
    }
}

/// Claude Code's sandbox for the agents' own commands on the host.
const AGENT_SANDBOX: super::Name = (super::Part::Ahjo, "agent sandbox");

/// The check for `bwrap` (`program`): a probe that fails puts a run on the host, which a run the
/// person confirms still starts on; one that works confines the checks, and the agents are on
/// the host as [`on_host`] says.
fn bwrap(program: &str, said: &str, unattended: UnattendedHost) -> Check {
    match crate::sandbox::probe_bwrap(program) {
        Ok(()) => on_host(Why::Bwrap, said, unattended),
        Err(cause) => warning(
            SANDBOX,
            format!("{said}, but {cause}, so a run puts its checks on the host too"),
            format!(
                "fix `{program}` as the message says, or set {}=off to run the checks on the \
                 host without trying it",
                crate::sandbox::BWRAP_VAR
            ),
        ),
    }
}

/// The sandbox check where the agents run on the host (`why`, `said` by the choice): a warning,
/// since a run the person confirms still starts, that says whether unattended runs are
/// allowed (`unattended`) or will be refused.
fn on_host(why: Why, said: &str, unattended: UnattendedHost) -> Check {
    let said = match why {
        Why::Bwrap => format!("{said}, so agents run as this user, with your files and sign-ins"),
        _ => format!("{said}, so agents and checks run as this user, with your files and sign-ins"),
    };
    // Where nothing confines the checks on Linux, `bwrap` would.
    let hint = match (why, crate::sandbox::bwrap_hint()) {
        (Why::NotFound, Some(hint)) => format!("; {hint}"),
        _ => String::new(),
    };
    match unattended {
        UnattendedHost::Allow => warning(
            SANDBOX,
            format!("{said}; unattended runs start here too, as unattended-host is allow"),
            format!("{}{hint}", crate::sandbox::host_allowed_fix(why)),
        ),
        UnattendedHost::Refuse => warning(
            SANDBOX,
            format!(
                "{said}; unattended runs (Paja Desk, --every, --workers, --yes, no terminal) \
                 will be refused"
            ),
            format!("{}{hint}", crate::sandbox::unattended_host_fix(why)),
        ),
    }
}

/// Under `bwrap`, the check commands on `commit` (`rev` by name) whose program a check can't
/// read, as a warning; `None` when the checks don't run under `bwrap` or every one can.
pub(super) fn unreadable(repo: &Path, commit: &str, rev: &str) -> Option<Check> {
    if crate::sandbox::chosen().why != Why::Bwrap {
        return None;
    }
    let checks = lines(&show(repo, commit, crate::mestari::CHECKS_FILE).ok()??);
    let commands = show(repo, commit, crate::hook::COMMANDS_FILE).ok()?;
    let programs = crate::hook::Commands::parse(commands.as_deref())
        .ok()?
        .builder;
    let out_of_reach = crate::sandbox::unreadable_checks(&checks, &programs);
    (!out_of_reach.is_empty()).then(|| {
        warning(
            SANDBOX,
            format!(
                "under `bwrap` these check commands on {rev} can't find their program, which is \
                 outside the system, the toolchain and the folders of {}'s programs (a folder that \
                 is, holds or is inside your home folder or Paja's home, or is relative, is never \
                 readable): {}",
                crate::hook::COMMANDS_FILE,
                out_of_reach
                    .iter()
                    .map(|c| format!("`{c}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            format!(
                "list the program in {} on the default branch (its folder is then readable), move \
                 it out of your home folder, or set {}=off to run the checks on the host",
                crate::hook::COMMANDS_FILE,
                crate::sandbox::BWRAP_VAR
            ),
        )
    })
}
