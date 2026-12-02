//! Whether GitHub keeps a push from going around Paja's loop: everything `paja run` reads from
//! the default branch is only as trustworthy as that branch, and a release is only as trustworthy
//! as its tag (`tags.rs`). The default branch's rules are read from both places GitHub keeps
//! them, its rulesets (`rules/branches/<branch>`, readable with read access) and classic branch
//! protection (`branches/<branch>/protection`, readable by admins). Both checks are warnings at
//! worst: Paja reports, the person sets.

use std::path::Path;
use std::time::Duration;

use serde::de::IgnoredAny;
use serde::Deserialize;

use super::{ok, text, warning, Check, Name, Part};
use crate::ahjo::Untampered;
use crate::forge::Forge;
use crate::home::Home;

mod tags;

const BRANCH: Name = (Part::Ahjo, "branch protection");
/// How long one question to the forge may take.
const LIMIT: Duration = Duration::from_secs(20);

/// The branch and tag checks for the repository at `ok`, whose default branch is `branch`. No
/// tag check when the repository has no release tags.
pub(super) fn checks(home: &Home, ok: &Untampered, branch: &str) -> Vec<Check> {
    let dir = ok.path();
    let settings = match crate::forge::GhForge::new(home, ok).repo_name() {
        Ok(name) => format!("https://github.com/{name}/settings/rules"),
        Err(_) => "the repository's Settings → Rules page on GitHub".to_string(),
    };
    let rulesets = api(
        dir,
        &format!("repos/{{owner}}/{{repo}}/rules/branches/{branch}"),
    )
    .and_then(|body| from_rulesets(&body));
    let classic = from_classic(api(
        dir,
        &format!("repos/{{owner}}/{{repo}}/branches/{branch}/protection"),
    ));
    let mut checks = vec![branch_check(branch, rulesets, classic, &settings)];
    checks.extend(tags::check(dir, &settings));
    checks
}

/// `gh api <path>` in `dir`: its stdout, or what went wrong.
fn api(dir: &Path, path: &str) -> Result<String, String> {
    let gh = crate::gh::program();
    match crate::gh::output_within(dir, &["api", path], Some(LIMIT)) {
        Ok(out) if out.status.success() => Ok(String::from_utf8_lossy(&out.stdout).into_owned()),
        Ok(out) => Err(format!("`{gh} api {path}` failed: {}", text(&out))),
        Err(err) => Err(format!("{err:#}")),
    }
}

fn parse<T: for<'de> Deserialize<'de>>(body: &str, what: &str) -> Result<T, String> {
    serde_json::from_str(body).map_err(|e| format!("GitHub's answer is not {what} ({e})"))
}

/// What the default branch's rules hold, from rulesets and classic protection together.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct BranchRules {
    pull_request: bool,
    /// The most approving reviews any rule requires.
    approvals: u64,
    force_push_blocked: bool,
    deletion_blocked: bool,
    status_check: bool,
}

impl BranchRules {
    /// Both sets of rules at once: a push has to pass each.
    fn and(self, other: BranchRules) -> BranchRules {
        BranchRules {
            pull_request: self.pull_request || other.pull_request,
            approvals: self.approvals.max(other.approvals),
            force_push_blocked: self.force_push_blocked || other.force_push_blocked,
            deletion_blocked: self.deletion_blocked || other.deletion_blocked,
            status_check: self.status_check || other.status_check,
        }
    }
}

/// A ruleset rule's kind, as far as these checks care.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum RuleKind {
    PullRequest,
    NonFastForward,
    Deletion,
    RequiredStatusChecks,
    Creation,
    Update,
    #[serde(other)]
    Other,
}

#[derive(Debug, Deserialize)]
struct Rule {
    #[serde(rename = "type")]
    kind: RuleKind,
    #[serde(default)]
    parameters: Option<Parameters>,
}

#[derive(Debug, Default, Deserialize)]
struct Parameters {
    #[serde(default)]
    required_approving_review_count: u64,
    #[serde(default)]
    required_status_checks: Vec<IgnoredAny>,
}

/// The rules the default branch's rulesets put on it (`rules/branches/<branch>`).
fn from_rulesets(body: &str) -> Result<BranchRules, String> {
    let rules: Vec<Rule> = parse(body, "a list of branch rules")?;
    Ok(rules.iter().fold(BranchRules::default(), |held, rule| {
        let params = rule.parameters.as_ref();
        let this = match rule.kind {
            RuleKind::PullRequest => BranchRules {
                pull_request: true,
                approvals: params.map_or(0, |p| p.required_approving_review_count),
                ..BranchRules::default()
            },
            RuleKind::NonFastForward => BranchRules {
                force_push_blocked: true,
                ..BranchRules::default()
            },
            RuleKind::Deletion => BranchRules {
                deletion_blocked: true,
                ..BranchRules::default()
            },
            RuleKind::RequiredStatusChecks => BranchRules {
                status_check: params.is_some_and(|p| !p.required_status_checks.is_empty()),
                ..BranchRules::default()
            },
            RuleKind::Creation | RuleKind::Update | RuleKind::Other => BranchRules::default(),
        };
        held.and(this)
    }))
}

#[derive(Debug, Deserialize)]
struct Classic {
    required_status_checks: Option<ClassicChecks>,
    required_pull_request_reviews: Option<ClassicReviews>,
    allow_force_pushes: Option<Enabled>,
    allow_deletions: Option<Enabled>,
}

#[derive(Debug, Deserialize)]
struct ClassicChecks {
    #[serde(default)]
    contexts: Vec<IgnoredAny>,
    #[serde(default)]
    checks: Vec<IgnoredAny>,
}

#[derive(Debug, Deserialize)]
struct ClassicReviews {
    #[serde(default)]
    required_approving_review_count: u64,
}

#[derive(Debug, Deserialize)]
struct Enabled {
    enabled: bool,
}

/// The rules classic branch protection puts on the branch, from GitHub's reply to
/// `branches/<branch>/protection`: its body, or the error, where "Branch not protected" means
/// there are none.
fn from_classic(reply: Result<String, String>) -> Result<BranchRules, String> {
    let body = match reply {
        Ok(body) => body,
        Err(err) if err.contains("Branch not protected") => return Ok(BranchRules::default()),
        Err(err) => return Err(err),
    };
    let classic: Classic = parse(&body, "a branch's protection")?;
    // Classic protection says outright whether force pushes and deletion are allowed; a field
    // missing counts as allowed.
    let blocked = |allowed: &Option<Enabled>| allowed.as_ref().is_some_and(|a| !a.enabled);
    Ok(BranchRules {
        pull_request: classic.required_pull_request_reviews.is_some(),
        approvals: classic
            .required_pull_request_reviews
            .as_ref()
            .map_or(0, |r| r.required_approving_review_count),
        force_push_blocked: blocked(&classic.allow_force_pushes),
        deletion_blocked: blocked(&classic.allow_deletions),
        status_check: classic
            .required_status_checks
            .is_some_and(|c| !c.contexts.is_empty() || !c.checks.is_empty()),
    })
}

/// Something the default branch's rules lack, or hold that would stop landing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gap {
    PullRequest,
    ForcePush,
    Deletion,
    StatusCheck,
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

/// The branch check from what the rulesets and classic protection said, each the rules or why
/// they couldn't be read.
fn branch_check(
    branch: &str,
    rulesets: Result<BranchRules, String>,
    classic: Result<BranchRules, String>,
    settings: &str,
) -> Check {
    let mut held = BranchRules::default();
    let mut unread = Vec::new();
    for answer in [rulesets, classic] {
        match answer {
            Ok(rules) => held = held.and(rules),
            Err(err) => unread.push(err),
        }
    }
    let gaps = gaps(held);
    let said = gaps
        .iter()
        .map(|g| g.describe())
        .collect::<Vec<_>>()
        .join("; ");
    if gaps.is_empty() {
        return ok(
            BRANCH,
            format!(
                "{branch} takes changes only through pull requests with a required status \
                 check, and force pushes and deletion are blocked"
            ),
        );
    }
    if !unread.is_empty() {
        return warning(
            BRANCH,
            format!(
                "can't tell whether {branch} is protected: {}; in what Paja could read, {said}",
                unread.join("; ")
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
    use super::{branch_check, from_classic, from_rulesets, gaps, Check, Gap};

    const SETTINGS: &str = "https://github.com/acme/app/settings/rules";
    const PROTECTED: &str = r#"[
        {"type": "pull_request", "parameters": {"required_approving_review_count": 0}},
        {"type": "non_fast_forward"},
        {"type": "deletion"},
        {"type": "required_status_checks", "parameters": {"required_status_checks": [{"context": "ci"}]}},
        {"type": "some_rule_github_adds_later", "parameters": {"x": 1}}
    ]"#;

    fn check(rulesets: &str, classic: Result<String, String>) -> Check {
        branch_check(
            "main",
            from_rulesets(rulesets),
            from_classic(classic),
            SETTINGS,
        )
    }

    fn not_protected() -> Result<String, String> {
        Err("`gh api …/protection` failed: gh: Branch not protected (HTTP 404)".into())
    }

    #[test]
    fn a_fully_protected_branch_is_ok() {
        let c = check(PROTECTED, not_protected());
        assert_eq!(c.status, Status::Ok, "{}", c.detail);
        assert!(c.fix.is_none());
        // The same from classic protection alone.
        let classic = r#"{
            "required_status_checks": {"contexts": ["ci"], "checks": [{"context": "ci"}]},
            "required_pull_request_reviews": {"required_approving_review_count": 0},
            "allow_force_pushes": {"enabled": false},
            "allow_deletions": {"enabled": false}
        }"#;
        let c = check("[]", Ok(classic.into()));
        assert_eq!(c.status, Status::Ok, "{}", c.detail);
    }

    #[test]
    fn no_rules_at_all_is_a_warning_that_names_each_gap_and_the_fix() {
        let c = check("[]", not_protected());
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
        let rules = r#"[{"type": "pull_request", "parameters": {"required_approving_review_count": 0}},
            {"type": "required_status_checks", "parameters": {"required_status_checks": [{"context": "ci"}]}},
            {"type": "deletion"}]"#;
        assert_eq!(gaps(from_rulesets(rules).unwrap()), vec![Gap::ForcePush]);
        let classic = r#"{"required_pull_request_reviews": {"required_approving_review_count": 0},
            "required_status_checks": {"contexts": ["ci"], "checks": []},
            "allow_force_pushes": {"enabled": true}, "allow_deletions": {"enabled": false}}"#;
        assert_eq!(
            gaps(from_classic(Ok(classic.into())).unwrap()),
            vec![Gap::ForcePush]
        );
    }

    #[test]
    fn no_required_check_is_a_gap() {
        let rules = r#"[{"type": "pull_request"}, {"type": "non_fast_forward"}, {"type": "deletion"},
            {"type": "required_status_checks", "parameters": {"required_status_checks": []}}]"#;
        assert_eq!(gaps(from_rulesets(rules).unwrap()), vec![Gap::StatusCheck]);
    }

    #[test]
    fn required_approvals_would_stop_landing() {
        let rules = PROTECTED.replace(
            r#""required_approving_review_count": 0"#,
            r#""required_approving_review_count": 1"#,
        );
        let c = check(&rules, not_protected());
        assert_eq!(c.status, Status::Warning);
        assert!(
            c.detail
                .contains("1 approving review is required, which will stop landing"),
            "{}",
            c.detail
        );
        // Classic protection's approvals count too, whatever the rulesets say.
        let classic =
            r#"{"required_pull_request_reviews": {"required_approving_review_count": 2}}"#;
        let c = check(PROTECTED, Ok(classic.into()));
        assert!(c.detail.contains("2 approving reviews are"), "{}", c.detail);
    }

    #[test]
    fn rules_that_cant_be_read_are_a_warning_that_says_so_unless_the_rest_already_protects() {
        let denied =
            || Err::<String, _>("gh: Must have admin rights to Repository. (HTTP 404)".into());
        let c = check("[]", denied());
        assert_eq!(c.status, Status::Warning);
        assert!(c.detail.starts_with("can't tell"), "{}", c.detail);
        assert!(c.detail.contains("admin rights"), "{}", c.detail);
        // Rulesets that already protect it don't need the classic rules.
        assert_eq!(check(PROTECTED, denied()).status, Status::Ok);
        // An answer that isn't the rules is no ok either.
        let garbled = check("nope", not_protected());
        assert_eq!(garbled.status, Status::Warning);
        assert!(
            garbled.detail.starts_with("can't tell"),
            "{}",
            garbled.detail
        );
    }
}
