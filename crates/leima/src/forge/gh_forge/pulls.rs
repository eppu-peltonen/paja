//! What `leima land` reads of one pull request through `gh`: its head, and its checks as they
//! stand now.

use anyhow::{bail, Context, Result};

use super::reads::{checks_ended, Ended};
use super::GhForge;
use crate::forge::{Checks, Pull};
use crate::gh::{output_within, program, tail};

impl GhForge<'_> {
    /// `gh pr view <which>`'s number, URL, head commit and head branch.
    pub(super) fn read_pull(&self, which: &str) -> Result<Pull> {
        let fields = "number,url,headRefOid,headRefName";
        let out = self.run(&["pr", "view", which, "--json", fields])?;
        serde_json::from_str(&out).with_context(|| {
            format!(
                "`{} pr view {which}` printed something that is not a pull request; check \
                 `gh auth status` and that {which} names an open pull request",
                program()
            )
        })
    }

    /// `gh pr checks <pr>` as it stands: it exits other than 0 while a check is pending or
    /// failed, and prints the list either way.
    pub(super) fn read_checks_now(&self, pr: &str) -> Result<Checks> {
        let read = ["pr", "checks", pr, "--json", "name,bucket,link"];
        let output = output_within(self.checkout, &read, self.limit)?;
        if !output.status.success() && tail(&output).contains("no checks reported") {
            return Ok(Checks::NoneYet);
        }
        Ok(
            match checks_ended(&String::from_utf8_lossy(&output.stdout)) {
                Some(Ended::Passed) => Checks::Passed,
                Some(Ended::Failed(checks)) => Checks::Failed { checks, log: None },
                Some(Ended::Cancelled(checks)) => Checks::Cancelled { checks },
                Some(Ended::Unfinished(rows)) => Checks::Running(rows),
                None => bail!(
                    "`{} {}` did not list the checks: {}; check `gh auth status`",
                    program(),
                    read.join(" "),
                    tail(&output)
                ),
            },
        )
    }
}
