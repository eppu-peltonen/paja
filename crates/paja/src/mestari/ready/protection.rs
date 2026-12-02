//! Whether GitHub keeps a push from going around Paja's loop: everything `paja run` reads from
//! the default branch is only as trustworthy as that branch, and a release is only as trustworthy
//! as its tag (`tags.rs`). The forge says what rules hold (`Forge::branch_rules`); this judges
//! them. Both checks are warnings at worst: Paja reports, the person sets.

use std::time::Duration;

use super::{ok, warning, Check, Name, Part};
use crate::ahjo::Untampered;
use crate::forge::{BranchRead, BranchRules, Forge, GhForge};
use crate::home::Home;

mod tags;

const BRANCH: Name = (Part::Ahjo, "branch protection");
/// How long one question to the forge may take.
const LIMIT: Duration = Duration::from_secs(20);

/// The branch and tag checks for the repository at `ok`, whose default branch is `branch`. No
/// tag check when the repository has no release tags.
pub(super) fn checks(home: &Home, ok: &Untampered, branch: &str) -> Vec<Check> {
    checks_from(&GhForge::new(home, ok).within(Some(LIMIT)), branch)
}

/// The branch check when no branch name is known, so GitHub can't be asked about its rules.
pub(super) fn unnamed_branch() -> Check {
    warning(
        BRANCH,
        "can't tell whether the default branch is protected: its name is unknown (gh didn't name \
         it and origin/HEAD doesn't point at a branch)",
        "run `git remote set-head origin -a`, then `paja run --check` again",
    )
}

fn checks_from(forge: &dyn Forge, branch: &str) -> Vec<Check> {
    let settings = match forge.repo_name() {
        Ok(name) => format!("https://github.com/{name}/settings/rules"),
        Err(_) => "the repository's Settings → Rules page on GitHub".to_string(),
    };
    let mut checks = vec![branch_check(branch, &forge.branch_rules(branch), &settings)];
    checks.extend(tags::check(forge, &settings));
    checks
}

/// Something the default branch's rules lack, or hold that would stop landing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gap {
    PullRequest,
    ForcePush,
    Deletion,
    StatusCheck,
    /// Classic protection that doesn't bind administrators.
    AdminsExempt,
    /// Approving reviews required: agents review, and nobody would be there to approve.
    Approvals(u64),
}

impl Gap {
    fn describe(self) -> String {
        match self {
            Gap::PullRequest => {
                "direct pushes are allowed (no rule requires a pull request)".into()
            }
            Gap::ForcePush => "force pushes are allowed".into(),
            Gap::Deletion => "the branch can be deleted".into(),
            Gap::StatusCheck => "no status check is required".into(),
            Gap::AdminsExempt => "administrators are exempt from the branch protection (enforce \
                                  admins is off), so a token that belongs to an admin can still \
                                  push straight to the branch"
                .into(),
            Gap::Approvals(n) => format!(
                "{n} approving review{} required, which will stop landing: agents review, and \
                 nobody would be there to approve",
                if n == 1 { " is" } else { "s are" }
            ),
        }
    }
}

/// What `rules` lack, in the order the fix names them.
fn gaps(rules: BranchRules) -> Vec<Gap> {
    let mut gaps = Vec::new();
    if !rules.pull_request {
        gaps.push(Gap::PullRequest);
    }
    if !rules.force_push_blocked {
        gaps.push(Gap::ForcePush);
    }
    if !rules.deletion_blocked {
        gaps.push(Gap::Deletion);
    }
    if !rules.status_check {
        gaps.push(Gap::StatusCheck);
    }
    if rules.admins_exempt {
        gaps.push(Gap::AdminsExempt);
    }
    if rules.approvals > 0 {
        gaps.push(Gap::Approvals(rules.approvals));
    }
    gaps
}

fn branch_fix(branch: &str, settings: &str) -> String {
    format!(
        "at {settings}, add a branch ruleset (or a classic branch protection rule) for {branch} \
         that requires a pull request before merging, with required approvals at 0 (agents \
         review; nobody would be there to approve), requires status checks to pass (your CI's \
         checks), and blocks force pushes and deletion, with no one allowed to bypass it. A \
         private repository needs a GitHub plan with branch rules"
    )
}

/// The branch check from the rules the forge could read.
fn branch_check(branch: &str, read: &BranchRead, settings: &str) -> Check {
    let gaps = gaps(read.rules);
    let said = gaps
        .iter()
        .map(|g| g.describe())
        .collect::<Vec<_>>()
        .join("; ");
    let why = read
        .unreadable
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ");
    if gaps.is_empty() {
        let mut detail = format!(
            "{branch} takes changes only through pull requests with a required status check, \
             and force pushes and deletion are blocked"
        );
        if !read.unreadable.is_empty() {
            // What couldn't be read may hold more rules, required approvals among them.
            detail.push_str(&format!(
                "; Paja couldn't read one source of rules ({why}), which may add more, such as \
                 required approvals that would stop landing"
            ));
        }
        return ok(BRANCH, detail);
    }
    if !read.unreadable.is_empty() {
        return warning(
            BRANCH,
            format!(
                "can't tell whether {branch} is protected: {why}; in what Paja could read, {said}"
            ),
            format!(
                "sign in to gh with an account that can see the repository's rules (an admin \
                 sees classic branch protection), or check them yourself: {}",
                branch_fix(branch, settings)
            ),
        );
    }
    warning(
        BRANCH,
        format!("on {branch}, {said}"),
        branch_fix(branch, settings),
    )
}

#[cfg(test)]
mod tests {
    use super::super::Status;
    use super::{branch_check, gaps, BranchRead, BranchRules, Check, Gap};
    use crate::forge::RulesUnreadable;

    const SETTINGS: &str = "https://github.com/acme/app/settings/rules";
    const PROTECTED: BranchRules = BranchRules {
        pull_request: true,
        approvals: 0,
        force_push_blocked: true,
        deletion_blocked: true,
        status_check: true,
        admins_exempt: false,
    };

    fn read(rules: BranchRules) -> BranchRead {
        BranchRead {
            rules,
            unreadable: Vec::new(),
        }
    }

    fn check(read: &BranchRead) -> Check {
        branch_check("main", read, SETTINGS)
    }

    fn denied() -> RulesUnreadable {
        RulesUnreadable("gh: Must have admin rights to Repository. (HTTP 404)".into())
    }

    #[test]
    fn a_fully_protected_branch_is_ok() {
        let c = check(&read(PROTECTED));
        assert_eq!(c.status, Status::Ok, "{}", c.detail);
        assert!(c.fix.is_none());
    }

    #[test]
    fn no_rules_at_all_is_a_warning_that_names_each_gap_and_the_fix() {
        let c = check(&read(BranchRules::default()));
        assert_eq!(c.status, Status::Warning);
        for gap in [
            "direct pushes are allowed",
            "force pushes are allowed",
            "can be deleted",
            "no status check",
        ] {
            assert!(c.detail.contains(gap), "{gap}: {}", c.detail);
        }
        let fix = c.fix.unwrap();
        assert!(fix.contains(SETTINGS), "{fix}");
        assert!(fix.contains("required approvals at 0"), "{fix}");
    }

    #[test]
    fn a_pull_request_rule_that_allows_force_pushes_names_only_what_is_missing() {
        let rules = BranchRules {
            force_push_blocked: false,
            ..PROTECTED
        };
        assert_eq!(gaps(rules), vec![Gap::ForcePush]);
        let c = check(&read(rules));
        assert_eq!(c.status, Status::Warning);
        assert_eq!(c.detail, "on main, force pushes are allowed");
    }

    #[test]
    fn protection_that_exempts_administrators_is_a_gap() {
        let rules = BranchRules {
            admins_exempt: true,
            ..PROTECTED
        };
        assert_eq!(gaps(rules), vec![Gap::AdminsExempt]);
        let c = check(&read(rules));
        assert_eq!(c.status, Status::Warning);
        assert!(
            c.detail.contains("administrators are exempt"),
            "{}",
            c.detail
        );
    }

    #[test]
    fn no_required_check_is_a_gap() {
        let rules = BranchRules {
            status_check: false,
            ..PROTECTED
        };
        assert_eq!(gaps(rules), vec![Gap::StatusCheck]);
    }

    #[test]
    fn required_approvals_would_stop_landing() {
        let one = BranchRules {
            approvals: 1,
            ..PROTECTED
        };
        let c = check(&read(one));
        assert_eq!(c.status, Status::Warning);
        assert!(
            c.detail
                .contains("1 approving review is required, which will stop landing"),
            "{}",
            c.detail
        );
        let two = BranchRules {
            approvals: 2,
            ..PROTECTED
        };
        assert!(check(&read(two)).detail.contains("2 approving reviews are"));
    }

    #[test]
    fn rules_that_cant_be_read_are_a_warning_that_says_so_unless_the_rest_already_protects() {
        let c = check(&BranchRead {
            rules: BranchRules::default(),
            unreadable: vec![denied()],
        });
        assert_eq!(c.status, Status::Warning);
        assert!(c.detail.starts_with("can't tell"), "{}", c.detail);
        assert!(c.detail.contains("admin rights"), "{}", c.detail);
        // Rules that already protect it don't need the source that couldn't be read.
        let c = check(&BranchRead {
            rules: PROTECTED,
            unreadable: vec![denied()],
        });
        assert_eq!(c.status, Status::Ok, "{}", c.detail);
        // Still ok, but it says one source went unread and may hold more.
        assert!(
            c.detail.contains("couldn't read one source") && c.detail.contains("admin rights"),
            "{}",
            c.detail
        );
        assert!(!check(&read(PROTECTED)).detail.contains("couldn't read"));
    }
}
