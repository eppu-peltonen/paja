//! What GitHub's rules say about the default branch and the release tags, as typed values.
//! `GhForge` is the only code that knows where GitHub keeps them (rulesets and classic branch
//! protection), their JSON and the text of gh's errors; `mestari/ready` judges the values.

use serde::de::IgnoredAny;
use serde::Deserialize;

use super::GhForge;

/// Why the rules couldn't be read: no permission to see them, a failed `gh`, or an answer that
/// isn't what GitHub documents. Carries the cause for the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RulesUnreadable(pub String);

impl std::fmt::Display for RulesUnreadable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RulesUnreadable {}

/// What the default branch's rules hold, from rulesets and classic protection together.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct BranchRules {
    /// Changes must come through a pull request.
    pub pull_request: bool,
    /// The most approving reviews any rule requires.
    pub approvals: u64,
    pub force_push_blocked: bool,
    pub deletion_blocked: bool,
    /// At least one status check is required.
    pub status_check: bool,
    /// Classic branch protection exists but doesn't bind administrators (`enforce_admins` is
    /// off), so a token that belongs to an admin can still push straight to the branch. Bypass
    /// lists of rulesets aren't read: the fix text asks for none.
    pub admins_exempt: bool,
}

impl BranchRules {
    /// Both sets of rules at once: a push has to pass each.
    pub fn and(self, other: BranchRules) -> BranchRules {
        BranchRules {
            pull_request: self.pull_request || other.pull_request,
            approvals: self.approvals.max(other.approvals),
            force_push_blocked: self.force_push_blocked || other.force_push_blocked,
            deletion_blocked: self.deletion_blocked || other.deletion_blocked,
            status_check: self.status_check || other.status_check,
            admins_exempt: self.admins_exempt || other.admins_exempt,
        }
    }
}

/// The default branch's rules as far as they could be read: what the readable sources hold, and
/// why each source that couldn't be read couldn't.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct BranchRead {
    pub rules: BranchRules,
    pub unreadable: Vec<RulesUnreadable>,
}

/// An active tag ruleset: the refs it covers and which pushes it stops there.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct TagRuleset {
    /// Ref patterns as GitHub writes them (`refs/tags/v*`, `~ALL`).
    pub include: Vec<String>,
    pub exclude: Vec<String>,
    pub blocks_creation: bool,
    pub blocks_update: bool,
    pub blocks_deletion: bool,
}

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

fn parse<T: for<'de> Deserialize<'de>>(body: &str, what: &str) -> Result<T, RulesUnreadable> {
    serde_json::from_str(body)
        .map_err(|e| RulesUnreadable(format!("GitHub's answer is not {what} ({e})")))
}

/// The rules the branch's rulesets put on it (`rules/branches/<branch>`).
fn from_rulesets(body: &str) -> Result<BranchRules, RulesUnreadable> {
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
    enforce_admins: Option<Enabled>,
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

/// The rules classic branch protection puts on the branch, from its JSON.
fn from_classic(body: &str) -> Result<BranchRules, RulesUnreadable> {
    let classic: Classic = parse(body, "a branch's protection")?;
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
        // Missing counts as not enforced, as for the other fields.
        admins_exempt: !classic.enforce_admins.is_some_and(|a| a.enabled),
    })
}

/// The rules the branch's rulesets and its classic protection hold together. Rulesets bind
/// administrators too, so classic protection's exemption of them (`admins_exempt`) counts only
/// when the rulesets alone leave a gap in what the check asks for.
fn combine(rulesets: BranchRules, classic: BranchRules) -> BranchRules {
    let covered = rulesets.pull_request
        && rulesets.force_push_blocked
        && rulesets.deletion_blocked
        && rulesets.status_check;
    BranchRules {
        admins_exempt: classic.admins_exempt && !covered,
        ..classic
    }
    .and(BranchRules {
        admins_exempt: false,
        ..rulesets
    })
}

/// `name` as a part of a URL path: everything but letters, digits, `-._~` and the `/` branch
/// names hold is percent-encoded, so a `#`, `?` or `%` in a branch name stays in the name.
fn path_part(name: &str) -> String {
    name.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// gh's answer for a branch with no classic protection: not an error, there are no rules.
fn classic_unprotected(err: &RulesUnreadable) -> bool {
    err.0.contains("Branch not protected")
}

fn first_tag(body: &str) -> Result<Option<String>, RulesUnreadable> {
    #[derive(Deserialize)]
    struct Ref {
        #[serde(rename = "ref")]
        name: String,
    }
    let refs: Vec<Ref> = parse(body, "a list of tags")?;
    Ok(refs.into_iter().next().map(|r| r.name))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Target {
    Tag,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Enforcement {
    Active,
    #[serde(other)]
    Other,
}

/// A ruleset as the list of them gives it.
#[derive(Debug, Deserialize)]
struct Summary {
    id: u64,
    target: Target,
    enforcement: Enforcement,
}

#[derive(Debug, Default, Deserialize)]
struct Ruleset {
    #[serde(default)]
    conditions: Conditions,
    #[serde(default)]
    rules: Vec<Rule>,
}

#[derive(Debug, Default, Deserialize)]
struct Conditions {
    #[serde(default)]
    ref_name: RefName,
}

#[derive(Debug, Default, Deserialize)]
struct RefName {
    #[serde(default)]
    include: Vec<String>,
    #[serde(default)]
    exclude: Vec<String>,
}

impl Ruleset {
    fn into_tag_ruleset(self) -> TagRuleset {
        let has = |kind| self.rules.iter().any(|r| r.kind == kind);
        TagRuleset {
            blocks_creation: has(RuleKind::Creation),
            blocks_update: has(RuleKind::Update),
            blocks_deletion: has(RuleKind::Deletion),
            include: self.conditions.ref_name.include,
            exclude: self.conditions.ref_name.exclude,
        }
    }
}

/// The ids of the active tag rulesets in the list of rulesets, one JSON object per line (what
/// `gh api --paginate --jq '.[]'` prints for every page).
fn active_tag_ids(lines: &str) -> Result<Vec<u64>, RulesUnreadable> {
    let mut ids = Vec::new();
    for line in lines.lines().filter(|l| !l.trim().is_empty()) {
        let s: Summary = parse(line, "a ruleset")?;
        if s.target == Target::Tag && s.enforcement == Enforcement::Active {
            ids.push(s.id);
        }
    }
    Ok(ids)
}

impl GhForge<'_> {
    fn api(&self, path: &str) -> Result<String, RulesUnreadable> {
        self.gh(&["api", path])
            .map_err(|e| RulesUnreadable(format!("{e:#}")))
    }

    pub(super) fn read_branch_rules(&self, branch: &str) -> BranchRead {
        let branch = path_part(branch);
        let rulesets = self
            .api(&format!("repos/{{owner}}/{{repo}}/rules/branches/{branch}"))
            .and_then(|body| from_rulesets(&body));
        let classic = match self.api(&format!(
            "repos/{{owner}}/{{repo}}/branches/{branch}/protection"
        )) {
            Ok(body) => from_classic(&body),
            Err(err) if classic_unprotected(&err) => Ok(BranchRules::default()),
            Err(err) => Err(err),
        };
        let mut read = BranchRead::default();
        match rulesets {
            Ok(rules) => read.rules = rules,
            Err(err) => read.unreadable.push(err),
        }
        match classic {
            Ok(rules) => read.rules = combine(read.rules, rules),
            Err(err) => read.unreadable.push(err),
        }
        read
    }

    pub(super) fn read_first_release_tag(
        &self,
        prefix: &str,
    ) -> Result<Option<String>, RulesUnreadable> {
        first_tag(&self.api(&format!(
            "repos/{{owner}}/{{repo}}/git/matching-refs/tags/{prefix}"
        ))?)
    }

    pub(super) fn read_tag_rulesets(&self) -> Result<Vec<TagRuleset>, RulesUnreadable> {
        // Every page, one ruleset per line: a repository with inherited rulesets can have more
        // than a page of them.
        let list = self
            .gh(&[
                "api",
                "repos/{owner}/{repo}/rulesets?includes_parents=true&per_page=100",
                "--paginate",
                "--jq",
                ".[]",
            ])
            .map_err(|e| RulesUnreadable(format!("{e:#}")))?;
        active_tag_ids(&list)?
            .into_iter()
            .map(|id| {
                let path = format!("repos/{{owner}}/{{repo}}/rulesets/{id}?includes_parents=true");
                let ruleset: Ruleset = parse(&self.api(&path)?, "a ruleset")?;
                Ok(ruleset.into_tag_ruleset())
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rulesets_are_read_into_the_rules_they_hold() {
        let full = r#"[
            {"type": "pull_request", "parameters": {"required_approving_review_count": 0}},
            {"type": "non_fast_forward"}, {"type": "deletion"},
            {"type": "required_status_checks", "parameters": {"required_status_checks": [{"context": "ci"}]}},
            {"type": "some_rule_github_adds_later", "parameters": {"x": 1}}
        ]"#;
        assert_eq!(
            from_rulesets(full).unwrap(),
            BranchRules {
                pull_request: true,
                approvals: 0,
                force_push_blocked: true,
                deletion_blocked: true,
                status_check: true,
                admins_exempt: false,
            }
        );
        assert_eq!(from_rulesets("[]").unwrap(), BranchRules::default());
        let reviews = r#"[{"type": "pull_request", "parameters": {"required_approving_review_count": 2}},
            {"type": "required_status_checks", "parameters": {"required_status_checks": []}}]"#;
        let rules = from_rulesets(reviews).unwrap();
        assert_eq!((rules.approvals, rules.status_check), (2, false));
        assert!(from_rulesets("nope").is_err());
    }

    #[test]
    fn classic_protection_is_read_into_the_rules_it_holds() {
        let classic = r#"{
            "required_status_checks": {"contexts": ["ci"], "checks": [{"context": "ci"}]},
            "required_pull_request_reviews": {"required_approving_review_count": 0},
            "allow_force_pushes": {"enabled": false},
            "allow_deletions": {"enabled": false},
            "enforce_admins": {"enabled": true}
        }"#;
        assert_eq!(
            from_classic(classic).unwrap(),
            BranchRules {
                pull_request: true,
                approvals: 0,
                force_push_blocked: true,
                deletion_blocked: true,
                status_check: true,
                admins_exempt: false,
            }
        );
        // Administrators the protection doesn't bind can still push: off, or missing, is exempt.
        let lax = classic.replace(r#""enabled": true"#, r#""enabled": false"#);
        assert!(from_classic(&lax).unwrap().admins_exempt);
        let silent = classic.replace(r#""enforce_admins": {"enabled": true}"#, r#""x": 1"#);
        assert!(from_classic(&silent).unwrap().admins_exempt);
        let open = r#"{"required_pull_request_reviews": {"required_approving_review_count": 1},
            "required_status_checks": {"contexts": [], "checks": []},
            "allow_force_pushes": {"enabled": true}}"#;
        let rules = from_classic(open).unwrap();
        assert!(rules.pull_request && !rules.force_push_blocked && !rules.status_check);
        assert!(!rules.deletion_blocked, "a missing field counts as allowed");
        assert_eq!(rules.approvals, 1);
        assert!(from_classic("").is_err());
        assert!(classic_unprotected(&RulesUnreadable(
            "`gh api x` failed: Branch not protected (HTTP 404)".into()
        )));
        assert!(!classic_unprotected(&RulesUnreadable(
            "Must have admin rights to Repository. (HTTP 403)".into()
        )));
    }

    #[test]
    fn the_first_release_tag_is_read_from_the_matching_refs() {
        assert_eq!(first_tag("[]").unwrap(), None);
        assert_eq!(
            first_tag(r#"[{"ref": "refs/tags/v0.1.0", "object": {}}]"#).unwrap(),
            Some("refs/tags/v0.1.0".into())
        );
        assert!(first_tag("").is_err());
    }

    #[test]
    fn only_active_tag_rulesets_are_fetched_and_each_is_read_into_what_it_blocks() {
        // One ruleset a line, from every page.
        let list = r#"{"id": 1, "target": "tag", "enforcement": "active"}
            {"id": 2, "target": "branch", "enforcement": "active"}
            {"id": 3, "target": "tag", "enforcement": "disabled"}
            {"id": 4, "target": "push", "enforcement": "evaluate"}
            {"id": 105, "target": "tag", "enforcement": "active"}
        "#;
        assert_eq!(active_tag_ids(list).unwrap(), vec![1, 105]);
        assert_eq!(active_tag_ids("").unwrap(), Vec::<u64>::new());
        let ruleset: Ruleset = serde_json::from_str(
            r#"{"conditions": {"ref_name": {"include": ["refs/tags/v*"], "exclude": ["refs/tags/v0*"]}},
                "rules": [{"type": "creation"}, {"type": "deletion"}]}"#,
        )
        .unwrap();
        assert_eq!(
            ruleset.into_tag_ruleset(),
            TagRuleset {
                include: vec!["refs/tags/v*".into()],
                exclude: vec!["refs/tags/v0*".into()],
                blocks_creation: true,
                blocks_update: false,
                blocks_deletion: true,
            }
        );
        assert!(active_tag_ids("nope").is_err());
    }

    #[test]
    fn classic_protection_that_exempts_admins_matters_only_when_rulesets_leave_a_gap() {
        let rulesets = BranchRules {
            pull_request: true,
            approvals: 0,
            force_push_blocked: true,
            deletion_blocked: true,
            status_check: true,
            admins_exempt: false,
        };
        let classic = BranchRules {
            pull_request: true,
            admins_exempt: true,
            ..BranchRules::default()
        };
        // The rulesets bind administrators and cover everything: nothing to warn about.
        assert_eq!(combine(rulesets, classic), rulesets);
        // Without the rulesets' help, the exemption is a gap, whatever else holds.
        let partial = BranchRules {
            status_check: false,
            ..rulesets
        };
        assert!(combine(partial, classic).admins_exempt);
        assert!(combine(BranchRules::default(), classic).admins_exempt);
        // Approvals from either source still count.
        let reviews = BranchRules {
            approvals: 1,
            ..classic
        };
        assert_eq!(combine(rulesets, reviews).approvals, 1);
    }

    #[test]
    fn a_branch_name_goes_into_a_path_whole() {
        assert_eq!(path_part("main"), "main");
        assert_eq!(path_part("release/1.x_y-z~"), "release/1.x_y-z~");
        assert_eq!(path_part("a#b?c%d e"), "a%23b%3Fc%25d%20e");
        assert_eq!(path_part("é"), "%C3%A9");
    }
}
