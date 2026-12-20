//! `leima land`: the one way a change merges. [`decide`] takes what was found about a pull
//! request's head commit (the commits, the stamp, the verdicts, CI, the standard) and returns
//! whether it may merge or what it still lacks, each with who supplies it. [`merge`] carries
//! the decision out on a [`Forge`], so nothing merges that [`decide`] refused, and a head that
//! moved after it was judged is refused by the forge.

use serde::Serialize;

use crate::forge::{Forge, MergeMethod, NewLabel, Unmerged};
use crate::review::{missing as reviews_missing, short, Given, Need};

#[cfg(test)]
mod tests;

/// How the head commit stands to the default branch's tip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Base {
    /// The branch contains the tip.
    Contains,
    /// It merges with the tip cleanly; `passed` is whether Vasara passed on the merged result.
    Clean { passed: bool },
    /// It doesn't merge with the tip.
    Conflicts,
}

/// The repository's CI on the head commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Ci {
    /// The repository has no CI.
    None,
    Passed,
    /// Not finished yet.
    Running,
    /// Failed or was cancelled: the checks that did, one per line.
    Failed(String),
}

/// What was found about the head commit of a pull request, for [`decide`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facts {
    /// The pull request's head commit.
    pub head: String,
    /// The local branch's commit.
    pub local: String,
    /// The remote branch's commit.
    pub remote: String,
    pub base: Base,
    /// The standard's commit the head's `leima check` stamp names, when it has one.
    pub stamp: Option<String>,
    /// The standard's commit: the default branch's tip now.
    pub standard: String,
    pub need: Need,
    pub given: Given,
    pub ci: Ci,
}

/// One thing a change lacks before it may land: what it is, and the command or the person
/// that supplies it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Missing {
    pub what: String,
    pub by: String,
}

/// Whether the change may merge.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case", tag = "decision")]
pub enum Decision {
    Merge,
    Refuse {
        missing: Vec<Missing>,
        /// The owner's approval is among what is missing (`needs-owner`).
        owner: bool,
    },
}

/// The label a refusal that waits for the owner puts on the pull request.
pub const NEEDS_OWNER: &str = "needs-owner";

/// Whether the change described by `facts` may merge, and if not, everything it lacks.
pub fn decide(facts: &Facts) -> Decision {
    let mut missing = same_commit(facts);
    missing.extend(base(facts.base));
    if facts.stamp.as_deref() != Some(facts.standard.as_str()) {
        missing.push(Missing {
            what: format!(
                "Vasara's pass on {} by the standard at {}",
                short(&facts.head),
                short(&facts.standard)
            ),
            by: "`leima check`, after fixing what it reports".into(),
        });
    }
    missing.extend(
        reviews_missing(facts.need, &facts.given)
            .into_iter()
            .map(|what| Missing {
                what,
                by: "a reviewer session, or the owner at a terminal".into(),
            }),
    );
    missing.extend(ci(&facts.ci));
    if missing.is_empty() {
        Decision::Merge
    } else {
        let owner = needs_owner(facts.need, &facts.given);
        Decision::Refuse { missing, owner }
    }
}

/// Whether the owner's approval is one of the things a change that needs `need` lacks.
fn needs_owner(need: Need, given: &Given) -> bool {
    let boundary = need == Need::Boundary && !given.boundary;
    let second = need != Need::Standard && given.approvals.len() == 1 && !given.owner;
    boundary || second
}

/// What is missing when the local branch, the remote branch and the pull request's head are
/// not one commit.
fn same_commit(facts: &Facts) -> Vec<Missing> {
    let mut missing = Vec::new();
    if facts.local != facts.remote {
        missing.push(Missing {
            what: format!(
                "the local branch ({}) and the remote one ({}) at one commit",
                short(&facts.local),
                short(&facts.remote)
            ),
            by: "`git push` (or `git pull` when the remote one is newer)".into(),
        });
    }
    if facts.remote != facts.head {
        missing.push(Missing {
            what: format!(
                "the pull request's head ({}) at the branch's commit ({})",
                short(&facts.head),
                short(&facts.remote)
            ),
            by: "waiting for the forge to see the push, then `leima land` again".into(),
        });
    }
    missing
}

/// What is missing for the branch to stand on the default branch's tip.
fn base(base: Base) -> Option<Missing> {
    let what = match base {
        Base::Contains | Base::Clean { passed: true } => return None,
        Base::Clean { passed: false } => {
            "Vasara's pass on the branch merged with the default \
                                          branch's tip"
        }
        Base::Conflicts => "a branch that merges with the default branch's tip",
    };
    Some(Missing {
        what: what.into(),
        by: "the builder: merge the default branch into the branch, then `leima check`".into(),
    })
}

/// What is missing while CI is not green.
fn ci(ci: &Ci) -> Option<Missing> {
    let what = match ci {
        Ci::None | Ci::Passed => return None,
        Ci::Running => "CI finished on the head commit".to_string(),
        Ci::Failed(checks) => format!("CI green on the head commit; failed:\n{checks}"),
    };
    Some(Missing {
        what,
        by: "the builder, or waiting for CI to finish".into(),
    })
}

/// How a pull request merged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Landed {
    pub method: MergeMethod,
}

/// Why [`merge`] didn't merge.
#[derive(Debug)]
pub enum NotLanded {
    /// The decision refused: the forge was asked nothing but, when the owner is needed, to label
    /// the pull request.
    Refused(Decision),
    /// The repository allows no merge method a change lands with.
    NoMethod,
    /// The forge refused the merge (the head moved, a conflict, a setting).
    Forge(Unmerged),
}

/// Carry `decision` out on `forge` for pull request `pr` (number `number`) of `repo`, whose
/// head was judged at `head`: merge by squash where the repository allows it, else the method
/// it allows, only while the head is still `head`. A refusal changes nothing but the
/// `needs-owner` label when the owner is needed.
pub fn merge(
    forge: &dyn Forge,
    repo: &str,
    pr: (&str, u64),
    head: &str,
    decision: Decision,
) -> Result<Landed, NotLanded> {
    if let Decision::Refuse { owner, .. } = &decision {
        if *owner {
            // The label is a pointer for the owner; the refusal stands without it.
            let _ = forge.add_label(pr.1, &needs_owner_label());
        }
        return Err(NotLanded::Refused(decision));
    }
    let settings = forge.settings().map_err(|error| {
        NotLanded::Forge(Unmerged {
            why: crate::forge::Unmergeable::Failed,
            error,
            advice: None,
        })
    })?;
    let method = settings.merge_method().ok_or(NotLanded::NoMethod)?;
    forge
        .merge_at(repo, pr.0, method, head)
        .map_err(NotLanded::Forge)?;
    Ok(Landed { method })
}

/// The `needs-owner` label, as it is made when the repository lacks it.
fn needs_owner_label() -> NewLabel<'static> {
    NewLabel {
        name: NEEDS_OWNER,
        color: "d93f0b",
        description: "Waits for the owner's approval (leima approve)",
    }
}
