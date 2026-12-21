//! How [`super::GhForge`] reads what `gh` prints: its JSON, its tables and its error texts,
//! each into a typed value or a text for the person. No process runs here.

use serde::Deserialize;
use serde_json::Value;

use super::{MERGE, REBASE, SQUASH};
use crate::forge::{no_merge_method, Author, Label, OpenIssue, RepoSettings};

/// One entry of GitHub's REST listing `repos/{owner}/{repo}/issues`. The listing holds pull
/// requests too; theirs carry a `pull_request` key.
#[derive(Deserialize)]
struct RestIssue {
    number: u64,
    title: String,
    #[serde(default)]
    body: Option<String>,
    html_url: String,
    #[serde(default)]
    labels: Vec<Label>,
    /// Who opened it; null for a deleted account.
    #[serde(default)]
    user: Option<Author>,
    #[serde(default)]
    pull_request: Option<Value>,
}

/// The issues in what `gh api repos/{owner}/{repo}/issues --paginate` printed: one JSON array
/// per page, pull requests left out, at most `limit` of them. None when it printed no page or
/// something that is not one.
pub(super) fn parse_open_issues(out: &str, limit: usize) -> Option<Vec<OpenIssue>> {
    let mut pages = 0;
    let mut issues = Vec::new();
    for page in serde_json::Deserializer::from_str(out).into_iter::<Vec<RestIssue>>() {
        pages += 1;
        let entries = page.ok()?.into_iter();
        issues.extend(
            entries
                .filter(|i| i.pull_request.is_none())
                .map(|i| OpenIssue {
                    number: i.number,
                    title: i.title,
                    body: i.body.unwrap_or_default(),
                    url: i.html_url,
                    labels: i.labels,
                    author: i.user,
                }),
        );
    }
    issues.truncate(limit);
    (pages > 0).then_some(issues)
}

/// `value` as a URL query value: everything but letters, digits and `-._~` is
/// percent-encoded, so a space, `&`, `#` or `,` in a label stays in the label.
pub(super) fn query_value(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                char::from(b).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The default branch when `gh` names none.
const FALLBACK_BRANCH: &str = "main";

/// `gh repo view`'s answer. A field `gh` leaves out is not taken to forbid anything: the
/// branch is then `main` and squash merging is allowed.
pub(super) fn parse_settings(json: &str) -> Option<RepoSettings> {
    let v: Value = serde_json::from_str(json).ok()?;
    let branch = match v["defaultBranchRef"]["name"].as_str() {
        Some(name) if !name.is_empty() => name.to_string(),
        _ if v.get("defaultBranchRef").is_none() => FALLBACK_BRANCH.to_string(),
        _ => return None,
    };
    let flag = |key: &str, default: bool| v[key].as_bool().unwrap_or(default);
    Some(RepoSettings {
        branch,
        squash: flag("squashMergeAllowed", true),
        merge_commit: flag("mergeCommitAllowed", false),
        rebase: flag("rebaseMergeAllowed", false),
    })
}

/// Why `gh repo view`'s answer `v` says the signed-in account can't merge with `flag` in
/// `repo`: its permission there is below write, or the method is off. A field it leaves out
/// says nothing.
pub(super) fn merge_refusal(v: &Value, repo: &str, flag: &str) -> Option<String> {
    if let Some(permission) = v["viewerPermission"].as_str().filter(|p| !p.is_empty()) {
        if !matches!(permission, "ADMIN" | "MAINTAIN" | "WRITE") {
            return Some(format!(
                "The signed-in `gh` account has {permission} permission on {repo}, and merging \
                 needs write access. Give it write access (or sign `gh` in as an account that \
                 has it), then answer that it is changed."
            ));
        }
    }
    let methods = [
        (SQUASH, "squashMergeAllowed", "squash merging"),
        (REBASE, "rebaseMergeAllowed", "rebase merging"),
        (MERGE, "mergeCommitAllowed", "merge commits"),
    ];
    let off = |key: &str| v[key].as_bool() == Some(false);
    let (_, key, name) = methods.iter().find(|(f, ..)| *f == flag)?;
    if !off(key) {
        return None;
    }
    if methods.iter().all(|(_, key, _)| off(key)) {
        return Some(no_merge_method(repo));
    }
    Some(format!(
        "{repo} doesn't allow {name} now. Answer to land it with a method {repo} allows; the \
         next run picks one."
    ))
}

/// The bucket `gh pr checks --json bucket` puts a check in.
#[derive(Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
enum Bucket {
    Pass,
    Skipping,
    Fail,
    Cancel,
    Pending,
    /// One a later `gh` may add: never taken for green.
    #[serde(other)]
    Other,
}

impl Bucket {
    fn word(self) -> &'static str {
        match self {
            Bucket::Pass => "pass",
            Bucket::Skipping => "skipping",
            Bucket::Fail => "fail",
            Bucket::Cancel => "cancel",
            Bucket::Pending => "pending",
            Bucket::Other => "unknown",
        }
    }
}

/// One entry of `gh pr checks --json name,bucket,link`.
#[derive(Deserialize)]
struct CheckRow {
    #[serde(default)]
    name: Option<String>,
    bucket: Bucket,
    #[serde(default)]
    link: Option<String>,
}

/// How the checks `gh pr checks --json name,bucket,link` listed ended. Each text is one row
/// (`name`, bucket, `link`) per check it is about.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Ended {
    /// Every check is in the `pass` or `skipping` bucket.
    Passed,
    /// These failed: the code's to fix, so they come before any cancelled.
    Failed(String),
    /// These were cancelled, and none failed.
    Cancelled(String),
    /// These are still pending, or in a bucket Paja doesn't know, and none failed or was
    /// cancelled.
    Unfinished(String),
}

/// [`Ended`] for `json`, the output of `gh pr checks --json name,bucket,link`; None when it is
/// not a list of checks.
pub(super) fn checks_ended(json: &str) -> Option<Ended> {
    let checks: Vec<CheckRow> = serde_json::from_str(json).ok()?;
    let rows = |pick: &dyn Fn(Bucket) -> bool| {
        checks
            .iter()
            .filter(|c| pick(c.bucket))
            .map(|c| {
                let name = c.name.as_deref().filter(|n| !n.is_empty());
                let link = c.link.as_deref().unwrap_or_default();
                format!("{}\t{}\t{link}", name.unwrap_or("check"), c.bucket.word())
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let failed = rows(&|b| b == Bucket::Fail);
    let cancelled = rows(&|b| b == Bucket::Cancel);
    let unfinished = rows(&|b| matches!(b, Bucket::Pending | Bucket::Other));
    Some(if !failed.is_empty() {
        Ended::Failed(failed)
    } else if !cancelled.is_empty() {
        Ended::Cancelled(cancelled)
    } else if !unfinished.is_empty() {
        Ended::Unfinished(unfinished)
    } else {
        Ended::Passed
    })
}

/// The id of the first job a failed check's link in `checks` names (`…/job/<id>`).
pub(super) fn failed_job(checks: &str) -> Option<String> {
    let job = checks.split("/job/").nth(1)?;
    let job: String = job.chars().take_while(char::is_ascii_digit).collect();
    (!job.is_empty()).then_some(job)
}

/// The last table in `gh pr checks --watch`'s output: without a terminal it prints the whole
/// table again at each refresh, with a blank line between them.
pub(super) fn last_table(output: &str) -> &str {
    output
        .trim()
        .rsplit("\n\n")
        .map(str::trim)
        .find(|table| !table.is_empty())
        .unwrap_or_default()
}

/// `body` cut to at most `limit` characters, ending "(cut short)" when it was longer.
pub(super) fn cut_short(body: String, limit: usize) -> String {
    if body.chars().count() <= limit {
        return body;
    }
    let cut = "\n\n(cut short)";
    let mut kept: String = body.chars().take(limit - cut.chars().count()).collect();
    kept.push_str(cut);
    kept
}

/// Whether `gh issue edit --add-label <label>` failed because the repository has no such
/// label. Older gh says `could not add label: '<label>' not found`; newer gh says `failed to
/// update <issue>: '<label>' not found` and then `failed to update 1 issue`. Matched by the
/// label itself in quotes followed by `not found`, not by the words alone, so a checkout path
/// or another error that happens to say "label" or "not found" isn't taken for it.
pub(super) fn label_missing(err: &anyhow::Error, label: &str) -> bool {
    let text = format!("{err:#}").to_lowercase();
    let quoted = format!("'{}' not found", label.to_lowercase());
    text.lines().any(|line| line.contains(&quoted))
}

/// Whether `login` is a user account's, whose permission on a repository can be asked: letters,
/// digits, hyphens, and the `_` of a managed user's `name_shortcode`, all safe in a URL path.
/// An app's `name[bot]` is no user's.
pub(super) fn is_user_login(login: &str) -> bool {
    !login.is_empty()
        && login
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Whether `repo` is a repository's name, `owner/name`, as GitHub spells one: letters, digits,
/// `-`, `_` and `.`, neither part empty or starting with `-` or `.`, all safe in a URL path and
/// none taken for a flag.
pub(super) fn is_repo_name(repo: &str) -> bool {
    let part = |p: &str| {
        !p.is_empty()
            && !p.starts_with(['-', '.'])
            && p.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    repo.split_once('/')
        .is_some_and(|(owner, name)| part(owner) && part(name))
}

/// Whether an account's permission on a repository, as GitHub's collaborator permission answer
/// names it, lets it write there.
pub(super) fn permits_writing(permission: &str) -> bool {
    matches!(permission.trim(), "admin" | "maintain" | "write")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::MergeMethod;

    #[test]
    fn a_managed_users_login_is_asked_about_and_an_apps_is_not() {
        for yes in ["jane", "paja-bot", "jane_acme"] {
            assert!(is_user_login(yes), "{yes}");
        }
        for no in ["", "my-app[bot]", "a/b", "..", "a?b"] {
            assert!(!is_user_login(no), "{no}");
        }
    }

    #[test]
    fn only_admin_maintain_and_write_permit_writing() {
        for yes in ["admin", "maintain", "write\n"] {
            assert!(permits_writing(yes), "{yes}");
        }
        for no in ["read", "triage", "none", "", "WRITE"] {
            assert!(!permits_writing(no), "{no}");
        }
    }

    #[test]
    fn only_a_missing_label_is_taken_for_one() {
        let missing = anyhow::anyhow!("`gh issue edit` failed: could not add label: 'x' not found");
        assert!(label_missing(&missing, "x"));
        // Newer gh names the issue it failed to update, then how many.
        let newer = anyhow::anyhow!(
            "`gh issue edit` failed: failed to update https://github.com/o/r/issues/35: \
             'factory-claimed' not found\nfailed to update 1 issue"
        );
        assert!(label_missing(&newer, "factory-claimed"));
        // Another label missing isn't this one.
        assert!(!label_missing(&newer, "factory-needs-answer"));
        // GitHub's label names ignore case, and so does the match.
        let cased = anyhow::anyhow!("`gh issue edit` failed: 'Factory-Claimed' not found");
        assert!(label_missing(&cased, "factory-claimed"));
        let down = anyhow::anyhow!("`gh issue edit` failed: HTTP 502: Bad Gateway");
        assert!(!label_missing(&down, "x"));
        let elsewhere =
            anyhow::anyhow!("`gh issue edit` failed in /src/labeler: HTTP 404: Not Found");
        assert!(!label_missing(&elsewhere, "x"));
        let gone = anyhow::anyhow!(
            "`gh issue edit` failed: GraphQL: Could not resolve to an issue or pull request"
        );
        assert!(!label_missing(&gone, "x"));
    }

    #[test]
    fn a_merge_refusal_is_read_from_github_s_settings() {
        use serde_json::json;
        let why = |v: serde_json::Value, flag: &str| super::merge_refusal(&v, "o/r", flag);
        // Write access and the method allowed: not a refusal, whatever the error said.
        let fine = json!({"viewerPermission": "WRITE", "squashMergeAllowed": true});
        assert_eq!(why(fine, super::SQUASH), None);
        // Fields gh leaves out say nothing.
        assert_eq!(why(json!({}), super::SQUASH), None);
        for permission in ["READ", "TRIAGE"] {
            let v = json!({ "viewerPermission": permission });
            let text = why(v, super::SQUASH).unwrap();
            assert!(
                text.contains(&format!("has {permission} permission on o/r")),
                "{text}"
            );
        }
        // The method Paja chose was switched off, but another is still on: an answer is enough.
        for (flag, key, name) in [
            (super::SQUASH, "squashMergeAllowed", "squash merging"),
            (super::REBASE, "rebaseMergeAllowed", "rebase merging"),
            (super::MERGE, "mergeCommitAllowed", "merge commits"),
        ] {
            let v = json!({ "viewerPermission": "ADMIN", key: false });
            let text = why(v, flag).unwrap();
            assert!(
                text.contains(&format!("doesn't allow {name} now")),
                "{text}"
            );
            assert!(text.contains("the next run picks one"), "{text}");
        }
        // All three off: the setting to change.
        let none = json!({"squashMergeAllowed": false, "rebaseMergeAllowed": false,
                          "mergeCommitAllowed": false});
        assert!(why(none, super::REBASE)
            .unwrap()
            .contains("allow squash merging"));
        // An empty permission says nothing either.
        assert_eq!(why(json!({"viewerPermission": ""}), super::SQUASH), None);
        // Another method being off says nothing about this one.
        let v = json!({"viewerPermission": "ADMIN", "rebaseMergeAllowed": false});
        assert_eq!(why(v, super::SQUASH), None);
    }

    #[test]
    fn a_repository_name_is_owner_and_name_with_nothing_taken_for_a_flag() {
        for good in ["acme/app", "Acme-1/app.rs", "a_b/c-d.e"] {
            assert!(is_repo_name(good), "{good}");
        }
        for bad in [
            "", "acme", "acme/", "/app", "-x/app", "acme/-x", "acme/.x", "a/b/c", "a b/c", "a/b?c",
        ] {
            assert!(!is_repo_name(bad), "{bad}");
        }
    }

    #[test]
    fn repository_settings_gh_leaves_out_forbid_nothing() {
        let all = r#"{"defaultBranchRef": {"name": "trunk"}, "squashMergeAllowed": false,
                      "mergeCommitAllowed": true, "rebaseMergeAllowed": true}"#;
        let settings = parse_settings(all).unwrap();
        assert_eq!(settings.branch, "trunk");
        assert_eq!(settings.merge_method(), Some(MergeMethod::Rebase));
        let bare = parse_settings("{}").unwrap();
        assert_eq!(bare.branch, FALLBACK_BRANCH);
        assert_eq!(bare.merge_method(), Some(MergeMethod::Squash));
        // An empty repository: GitHub names no default branch.
        assert!(parse_settings(r#"{"defaultBranchRef": null}"#).is_none());
        assert!(parse_settings("not json").is_none());
    }

    #[test]
    fn a_failed_check_comes_first_and_only_the_last_table_is_kept() {
        let json = r#"[{"name": "lint", "bucket": "pass", "link": "l"},
                       {"name": "test", "bucket": "fail", "link": "https://e/actions/runs/7/job/8"},
                       {"name": "slow", "bucket": "cancel", "link": "c"}]"#;
        let Some(Ended::Failed(failed)) = checks_ended(json) else {
            panic!("expected the failed check");
        };
        assert_eq!(failed, "test\tfail\thttps://e/actions/runs/7/job/8");
        assert_eq!(failed_job(&failed).as_deref(), Some("8"));
        assert_eq!(failed_job("test\tfail\t"), None);
        assert_eq!(checks_ended("oops"), None);
        assert_eq!(checks_ended(r#"{"message": "Not Found"}"#), None);
        let watched = "Refreshing checks status every 10 seconds.\n\ncheck\tpending\t0\n\n\
                       check\tpending\t10s\nlint\tpass\t5s\n";
        assert_eq!(last_table(watched), "check\tpending\t10s\nlint\tpass\t5s");
        assert_eq!(last_table("  \n"), "");
    }

    #[test]
    fn only_passed_and_skipped_checks_are_green() {
        let green = r#"[{"name": "lint", "bucket": "pass", "link": "l"},
                        {"name": "docs", "bucket": "skipping", "link": ""}]"#;
        assert_eq!(checks_ended(green), Some(Ended::Passed));
        let cancelled = r#"[{"name": "lint", "bucket": "pass", "link": "l"},
                            {"name": "unity", "bucket": "cancel", "link": "https://e/job/9"}]"#;
        assert_eq!(
            checks_ended(cancelled),
            Some(Ended::Cancelled("unity\tcancel\thttps://e/job/9".into()))
        );
        // Still pending, or in a bucket a later gh adds: not green either.
        let pending = r#"[{"name": "lint", "bucket": "pending"}, {"bucket": "stale"}]"#;
        assert_eq!(
            checks_ended(pending),
            Some(Ended::Unfinished(
                "lint\tpending\t\ncheck\tunknown\t".into()
            ))
        );
    }

    #[test]
    fn open_issues_are_read_from_every_page_without_pull_requests() {
        let issue = |n: u64| {
            format!(
                r#"{{"number": {n}, "title": "T{n}", "body": "b{n}",
                     "html_url": "https://github.com/o/r/issues/{n}",
                     "labels": [{{"name": "paja", "color": "fff"}}],
                     "user": {{"login": "jane", "id": 1}}}}"#
            )
        };
        let pr = r#"{"number": 9, "title": "PR", "body": "", "html_url": "u", "labels": [],
                     "user": {"login": "jane"}, "pull_request": {"url": "p"}}"#;
        let orphan = r#"{"number": 3, "title": "T3", "body": null, "html_url": "u3",
                         "labels": [], "user": null}"#;
        // `--paginate` prints one array per page, back to back.
        let out = format!("[{}, {pr}]\n[{orphan},{}][]", issue(1), issue(2));
        let issues = parse_open_issues(&out, 100).unwrap();
        let numbers: Vec<u64> = issues.iter().map(|i| i.number).collect();
        assert_eq!(numbers, [1, 3, 2]);
        let first = &issues[0];
        assert_eq!(first.title, "T1");
        assert_eq!(first.body, "b1");
        assert_eq!(first.url, "https://github.com/o/r/issues/1");
        assert_eq!(first.labels[0].name, "paja");
        assert_eq!(first.author_login(), Some("jane"));
        assert_eq!(issues[1].body, "");
        assert_eq!(issues[1].author_login(), None);
        // Past `limit`, the rest is cut.
        let cut = parse_open_issues(&out, 2).unwrap();
        assert_eq!(cut.iter().map(|i| i.number).collect::<Vec<_>>(), [1, 3]);
        assert_eq!(parse_open_issues("[]", 10).unwrap(), []);
        for bad in ["", "not json", "[1]", "[]{}", r#"{"message": "Not Found"}"#] {
            assert!(parse_open_issues(bad, 10).is_none(), "{bad}");
        }
    }

    #[test]
    fn a_label_is_percent_encoded_as_a_query_value() {
        assert_eq!(query_value("paja"), "paja");
        assert_eq!(query_value("good first-issue"), "good%20first-issue");
        assert_eq!(query_value("a&b,c#d"), "a%26b%2Cc%23d");
        assert_eq!(query_value("ä"), "%C3%A4");
    }

    #[test]
    fn a_body_past_the_limit_is_cut_to_it_by_characters() {
        let body = "ä".repeat(100);
        let cut = super::cut_short(body.clone(), 50);
        assert_eq!(cut.chars().count(), 50);
        assert!(cut.ends_with("\n\n(cut short)"));
        assert!(cut.starts_with("ää"));
        assert_eq!(super::cut_short(body.clone(), 100), body);
    }
}
