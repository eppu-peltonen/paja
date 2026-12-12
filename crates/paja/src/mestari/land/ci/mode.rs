//! `.paja/ci` on the default branch: whether landing waits for a pull request's CI (`required`,
//! the default, or `none`) and how long, and what required CI asks of the repository before an
//! item is claimed (an active workflow). The wait itself is `ci.rs`'s.

use anyhow::{anyhow, bail, Context, Result};

use crate::forge::Forge;
use crate::mestari::lines;

/// Whether the repository has CI Paja waits for before landing (`required` or `none`), read from
/// the base commit.
pub const CI_FILE: &str = ".paja/ci";

/// Whether the repository has CI Paja waits for before landing (`.paja/ci` on the default
/// branch).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CiMode {
    /// Wait for the pull request's CI checks to pass (the default).
    Required,
    /// No CI: land on Vasara's checks and the reviewers alone.
    None,
}

/// How long a run waits for a pull request's CI, in minutes, when `.paja/ci` names no `wait`.
const CI_WAIT_MINUTES: u64 = 120;
/// The longest `wait` `.paja/ci` may name, in minutes: a day.
const CI_WAIT_MAX: u64 = 1440;

/// `.paja/ci`'s text: `required` (also when the file is missing or empty) or `none`, and with
/// `required` an optional `wait <minutes>` line, how long a pull request's CI may take before
/// the run stops waiting and asks the person. Returns the mode and the wait in minutes; an
/// error says what is wrong with the file, for the caller to name the branch it was read from.
pub(crate) fn parse_ci(text: &str) -> std::result::Result<(CiMode, u64), String> {
    let mut mode = None;
    let mut wait = None;
    for line in lines(text) {
        let words: Vec<&str> = line.split_whitespace().collect();
        match words.as_slice() {
            [w @ ("required" | "none")] => {
                if mode.is_some() {
                    return Err(format!(
                        "has `{line}` after an earlier `required` or `none` line; keep one"
                    ));
                }
                mode = Some(if *w == "none" {
                    CiMode::None
                } else {
                    CiMode::Required
                });
            }
            ["wait", minutes] => {
                if wait.is_some() {
                    return Err(format!(
                        "has `{line}` after an earlier `wait` line; keep one"
                    ));
                }
                match minutes.parse::<u64>() {
                    Ok(m) if (1..=CI_WAIT_MAX).contains(&m) => wait = Some(m),
                    _ => {
                        return Err(format!(
                            "has `{line}`, but the wait is a whole number of minutes from 1 to \
                             {CI_WAIT_MAX}"
                        ))
                    }
                }
            }
            _ => {
                return Err(format!(
                    "must hold `required` or `none`, and with `required` an optional \
                     `wait <minutes>` line; `{line}` is not one of them"
                ))
            }
        }
    }
    let mode = mode.unwrap_or(CiMode::Required);
    if mode == CiMode::None && wait.is_some() {
        return Err("says `none` and names a `wait`, which only `required` has".to_string());
    }
    Ok((mode, wait.unwrap_or(CI_WAIT_MINUTES)))
}

impl CiMode {
    /// [`parse_ci`] of the file as `branch` has it, with an error naming the branch.
    pub(crate) fn parse(text: Option<&str>, branch: &str) -> Result<(CiMode, u64)> {
        parse_ci(text.unwrap_or_default())
            .map_err(|why| anyhow!("{CI_FILE} on {branch} {why}; fix it on {branch}"))
    }
}

/// With required CI the repository must have an active GitHub Actions workflow, or Paja would
/// wait for checks that never come. It checks that one exists, not that it runs on pull
/// requests: a repository whose workflows only run on push or on a schedule passes here and
/// then waits for CI that never reports.
pub(crate) fn require_workflow(forge: &dyn Forge) -> Result<()> {
    let found = forge.has_workflow().with_context(|| {
        format!(
            "listing the repository's workflows failed (a token without the `workflow` or \
             `repo` scope does this); fix the sign-in, or put `none` in {CI_FILE} on the default \
             branch to land on Vasara's checks and the reviewers alone"
        )
    })?;
    if !found {
        bail!(
            "this repository has no active GitHub Actions workflow, so Paja would wait for CI \
             that never comes; add a workflow that runs the checks on pull requests, or put \
             `none` in {CI_FILE} on the default branch to land on Vasara's checks and the \
             reviewers alone"
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{parse_ci, CiMode, CI_WAIT_MINUTES};

    #[test]
    fn the_ci_file_names_a_mode_and_a_wait() {
        let ok = |text: &str| parse_ci(text).unwrap();
        assert_eq!(ok(""), (CiMode::Required, CI_WAIT_MINUTES));
        assert_eq!(ok("# CI\nrequired\n"), (CiMode::Required, CI_WAIT_MINUTES));
        assert_eq!(ok("none\n"), (CiMode::None, CI_WAIT_MINUTES));
        assert_eq!(ok("required\nwait 30\n"), (CiMode::Required, 30));
        // `wait` alone means `required`, the default; the order of the lines doesn't matter.
        assert_eq!(ok("wait 1440\n"), (CiMode::Required, 1440));
        assert_eq!(ok("wait  45\nrequired\n"), (CiMode::Required, 45));
        let err = |text: &str| parse_ci(text).unwrap_err();
        for bad in ["wait 0", "wait 1441", "wait -5", "wait 1.5", "wait soon"] {
            assert!(
                err(bad).contains("whole number of minutes from 1 to 1440"),
                "{bad}"
            );
        }
        for bad in ["wait", "wait 5 minutes", "optional", "required now"] {
            assert!(
                err(bad).contains("is not one of them"),
                "{bad}: {}",
                err(bad)
            );
        }
        for bad in ["required\nrequired", "required\nnone", "none\nrequired"] {
            let why = err(bad);
            assert!(
                why.contains("after an earlier `required` or `none` line; keep one"),
                "{why}"
            );
        }
        let why = err("wait 5\nwait 6");
        assert!(
            why.starts_with("has `wait 6` after an earlier `wait` line"),
            "{why}"
        );
        assert!(err("none\nwait 5").contains("only `required` has"));
        assert!(err("wait 5\nnone").contains("only `required` has"));
        let branch = CiMode::parse(Some("none\nwait 5\n"), "trunk").unwrap_err();
        assert!(
            format!("{branch}").starts_with(".paja/ci on trunk says `none`")
                && format!("{branch}").ends_with("fix it on trunk"),
            "{branch}"
        );
    }
}
