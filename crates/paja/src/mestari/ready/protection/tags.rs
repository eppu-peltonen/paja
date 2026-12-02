//! Whether a push can create, move or delete the release tags (`v*`, as the release workflow
//! uses), read from the repository's active tag rulesets (classic tag protection is gone).

use std::path::Path;

use serde::Deserialize;

use super::super::{ok, warning, Check, Name, Part};
use super::{api, parse, Rule, RuleKind};

const TAGS: Name = (Part::Ahjo, "tag protection");
/// The release workflow's tag pattern, `v*`, as the prefix the forge lists tags by.
const RELEASE_PREFIX: &str = "v";

/// The tag check for the repository at `dir`; none when it has no release tags. `settings` is
/// where its rules are set.
pub(super) fn check(dir: &Path, settings: &str) -> Option<Check> {
    let tags = api(
        dir,
        &format!("repos/{{owner}}/{{repo}}/git/matching-refs/tags/{RELEASE_PREFIX}"),
    )
    .and_then(|body| release_tag(&body));
    match tags {
        Ok(None) => None,
        Ok(Some(tag)) => Some(tag_check(&tag, rulesets(dir), settings)),
        Err(err) => Some(warning(
            TAGS,
            format!("can't tell whether the repository has release tags: {err}"),
            fix(settings),
        )),
    }
}

/// The active tag rulesets, each with its conditions and rules.
fn rulesets(dir: &Path) -> Result<Vec<Ruleset>, String> {
    let list = api(
        dir,
        "repos/{owner}/{repo}/rulesets?includes_parents=true&per_page=100",
    )?;
    let list: Vec<Summary> = parse(&list, "a list of rulesets")?;
    list.iter()
        .filter(|s| s.target == Target::Tag && s.enforcement == Enforcement::Active)
        .map(|s| {
            let path = format!(
                "repos/{{owner}}/{{repo}}/rulesets/{}?includes_parents=true",
                s.id
            );
            parse(&api(dir, &path)?, "a ruleset")
        })
        .collect()
}

/// The first release tag the forge lists (`git/matching-refs/tags/v`), if any.
fn release_tag(body: &str) -> Result<Option<String>, String> {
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

/// A tag ruleset's refs and rules.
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
    /// Whether the ruleset holds for the tag `tag` (`refs/tags/…`).
    fn covers(&self, tag: &str) -> bool {
        let hit = |patterns: &[String]| patterns.iter().any(|p| ref_matches(p, tag));
        hit(&self.conditions.ref_name.include) && !hit(&self.conditions.ref_name.exclude)
    }
}

/// Whether a ruleset's ref pattern (`refs/tags/v*`, `v*`, `~ALL`) matches the full ref `name`:
/// `*` matches within one `/`-separated part, `**` across them, `?` one character.
fn ref_matches(pattern: &str, name: &str) -> bool {
    if pattern == "~ALL" {
        return true;
    }
    let full = if pattern.starts_with("refs/") {
        pattern.to_string()
    } else {
        format!("refs/tags/{pattern}")
    };
    glob(full.as_bytes(), name.as_bytes())
}

fn glob(pattern: &[u8], text: &[u8]) -> bool {
    match pattern {
        [] => text.is_empty(),
        [b'*', b'*', rest @ ..] => (0..=text.len()).any(|i| glob(rest, &text[i..])),
        [b'*', rest @ ..] => (0..=text.len())
            .take_while(|&i| i == 0 || text[i - 1] != b'/')
            .any(|i| glob(rest, &text[i..])),
        [b'?', rest @ ..] => text.first().is_some_and(|&c| c != b'/') && glob(rest, &text[1..]),
        [c, rest @ ..] => text.first() == Some(c) && glob(rest, &text[1..]),
    }
}

/// What a push may still do to the release tag `tag`, by the rulesets that cover it.
fn gaps(tag: &str, rulesets: &[Ruleset]) -> Vec<&'static str> {
    let kinds: Vec<RuleKind> = rulesets
        .iter()
        .filter(|r| r.covers(tag))
        .flat_map(|r| r.rules.iter().map(|rule| rule.kind))
        .collect();
    [
        (RuleKind::Creation, "creating"),
        (RuleKind::Update, "moving"),
        (RuleKind::Deletion, "deleting"),
    ]
    .into_iter()
    .filter(|(kind, _)| !kinds.contains(kind))
    .map(|(_, doing)| doing)
    .collect()
}

fn fix(settings: &str) -> String {
    format!(
        "at {settings}, add a tag ruleset that targets `{RELEASE_PREFIX}*` and restricts \
         creations, updates and deletions, with whoever cuts releases on its bypass list"
    )
}

/// The tag check for the release tag `tag`, from the active tag rulesets or why they couldn't be
/// read.
fn tag_check(tag: &str, rulesets: Result<Vec<Ruleset>, String>, settings: &str) -> Check {
    let shown = tag.strip_prefix("refs/tags/").unwrap_or(tag);
    let rulesets = match rulesets {
        Ok(rulesets) => rulesets,
        Err(err) => {
            return warning(
                TAGS,
                format!("can't tell whether release tags such as {shown} are protected: {err}"),
                fix(settings),
            )
        }
    };
    let gaps = gaps(tag, &rulesets);
    if gaps.is_empty() {
        return ok(
            TAGS,
            format!(
                "a push can't create, move or delete release tags such as {shown} \
                 (`{RELEASE_PREFIX}*`)"
            ),
        );
    }
    warning(
        TAGS,
        format!(
            "no rule stops a push from {} release tags such as {shown} (`{RELEASE_PREFIX}*`)",
            gaps.join(", ")
        ),
        fix(settings),
    )
}

#[cfg(test)]
mod tests {
    use super::super::super::Status;
    use super::{gaps, ref_matches, release_tag, tag_check, Ruleset};

    const SETTINGS: &str = "https://github.com/acme/app/settings/rules";

    fn ruleset(include: &[&str], exclude: &[&str], rules: &[&str]) -> Ruleset {
        let rules: Vec<_> = rules
            .iter()
            .map(|r| serde_json::json!({"type": r}))
            .collect();
        serde_json::from_value(serde_json::json!({
            "conditions": {"ref_name": {"include": include, "exclude": exclude}},
            "rules": rules,
        }))
        .unwrap()
    }

    #[test]
    fn release_tags_are_protected_only_by_a_ruleset_that_covers_them() {
        let tag = "refs/tags/v1.2.0";
        let all = ["creation", "update", "deletion"];
        assert!(gaps(tag, &[ruleset(&["refs/tags/v*"], &[], &all)]).is_empty());
        assert!(gaps(tag, &[ruleset(&["~ALL"], &[], &all)]).is_empty());
        // Rules split across rulesets add up.
        let split = [
            ruleset(&["refs/tags/v*"], &[], &["creation", "update"]),
            ruleset(&["refs/tags/**"], &[], &["deletion"]),
        ];
        assert!(gaps(tag, &split).is_empty());
        // A ruleset for other tags, or one that excludes these, holds nothing for them.
        assert_eq!(
            gaps(tag, &[ruleset(&["refs/tags/release-*"], &[], &all)]),
            vec!["creating", "moving", "deleting"]
        );
        assert_eq!(
            gaps(tag, &[ruleset(&["~ALL"], &["refs/tags/v1.*"], &all)]).len(),
            3
        );
    }

    #[test]
    fn the_tag_check_names_what_a_push_can_still_do_and_the_fix() {
        let tag = "refs/tags/v1.2.0";
        let all = ["creation", "update", "deletion"];
        let c = tag_check(tag, Ok(vec![ruleset(&["v*"], &[], &all)]), SETTINGS);
        assert_eq!(c.status, Status::Ok, "{}", c.detail);
        let c = tag_check(
            tag,
            Ok(vec![ruleset(&["v*"], &[], &["deletion"])]),
            SETTINGS,
        );
        assert_eq!(c.status, Status::Warning);
        assert!(
            c.detail
                .contains("creating, moving release tags such as v1.2.0"),
            "{}",
            c.detail
        );
        let fix = c.fix.unwrap();
        assert!(
            fix.contains(SETTINGS) && fix.contains("restricts creations, updates and deletions"),
            "{fix}"
        );
        let c = tag_check(tag, Err("HTTP 403".into()), SETTINGS);
        assert_eq!(c.status, Status::Warning);
        assert!(c.detail.starts_with("can't tell"), "{}", c.detail);
    }

    #[test]
    fn a_ref_pattern_matches_as_github_s_does() {
        assert!(ref_matches("refs/tags/v*", "refs/tags/v1.0.0"));
        assert!(ref_matches("v*", "refs/tags/v1.0.0"));
        assert!(!ref_matches("refs/tags/v*", "refs/tags/v1/x"));
        assert!(ref_matches("refs/tags/**", "refs/tags/v1/x"));
        assert!(ref_matches("refs/tags/v?.0", "refs/tags/v1.0"));
        assert!(!ref_matches("refs/tags/x*", "refs/tags/v1.0"));
    }

    #[test]
    fn the_first_release_tag_is_read_from_the_matching_refs() {
        assert_eq!(release_tag("[]").unwrap(), None);
        assert_eq!(
            release_tag(r#"[{"ref": "refs/tags/v0.1.0", "object": {}}]"#).unwrap(),
            Some("refs/tags/v0.1.0".into())
        );
        assert!(release_tag("").is_err());
    }
}
