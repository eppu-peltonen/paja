//! Whether a push can create, move or delete the release tags (`v*`, as the release workflow
//! uses), judged from the repository's active tag rulesets the forge reads (classic tag
//! protection is gone).

use super::super::{ok, warning, Check, Name, Part};
use crate::forge::{Forge, RulesUnreadable, TagRuleset};

const TAGS: Name = (Part::Ahjo, "tag protection");
/// The release workflow's tag pattern, `v*`, as the prefix the forge lists tags by.
const RELEASE_PREFIX: &str = "v";

/// The tag check; none when the repository has no release tags. `settings` is where its rules
/// are set.
pub(super) fn check(forge: &dyn Forge, settings: &str) -> Option<Check> {
    match forge.first_release_tag(RELEASE_PREFIX) {
        Ok(None) => None,
        Ok(Some(tag)) => Some(tag_check(&tag, forge.tag_rulesets(), settings)),
        Err(err) => Some(warning(
            TAGS,
            format!("can't tell whether the repository has release tags: {err}"),
            fix(settings),
        )),
    }
}

/// Whether the ruleset holds for the tag `tag` (`refs/tags/…`).
fn covers(ruleset: &TagRuleset, tag: &str) -> bool {
    let hit = |patterns: &[String]| patterns.iter().any(|p| ref_matches(p, tag));
    hit(&ruleset.include) && !hit(&ruleset.exclude)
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
fn gaps(tag: &str, rulesets: &[TagRuleset]) -> Vec<&'static str> {
    let covering: Vec<&TagRuleset> = rulesets.iter().filter(|r| covers(r, tag)).collect();
    [
        (covering.iter().any(|r| r.blocks_creation), "creating"),
        (covering.iter().any(|r| r.blocks_update), "moving"),
        (covering.iter().any(|r| r.blocks_deletion), "deleting"),
    ]
    .into_iter()
    .filter(|(blocked, _)| !blocked)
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
fn tag_check(
    tag: &str,
    rulesets: Result<Vec<TagRuleset>, RulesUnreadable>,
    settings: &str,
) -> Check {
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
    use super::{gaps, ref_matches, tag_check};
    use crate::forge::{RulesUnreadable, TagRuleset};

    const SETTINGS: &str = "https://github.com/acme/app/settings/rules";

    fn ruleset(include: &[&str], exclude: &[&str], blocks: [bool; 3]) -> TagRuleset {
        let owned = |l: &[&str]| l.iter().map(|s| s.to_string()).collect();
        TagRuleset {
            include: owned(include),
            exclude: owned(exclude),
            blocks_creation: blocks[0],
            blocks_update: blocks[1],
            blocks_deletion: blocks[2],
        }
    }

    const ALL: [bool; 3] = [true, true, true];

    #[test]
    fn release_tags_are_protected_only_by_a_ruleset_that_covers_them() {
        let tag = "refs/tags/v1.2.0";
        assert!(gaps(tag, &[ruleset(&["refs/tags/v*"], &[], ALL)]).is_empty());
        assert!(gaps(tag, &[ruleset(&["~ALL"], &[], ALL)]).is_empty());
        // Rules split across rulesets add up.
        let split = [
            ruleset(&["refs/tags/v*"], &[], [true, true, false]),
            ruleset(&["refs/tags/**"], &[], [false, false, true]),
        ];
        assert!(gaps(tag, &split).is_empty());
        // A ruleset for other tags, or one that excludes these, holds nothing for them.
        assert_eq!(
            gaps(tag, &[ruleset(&["refs/tags/release-*"], &[], ALL)]),
            vec!["creating", "moving", "deleting"]
        );
        assert_eq!(
            gaps(tag, &[ruleset(&["~ALL"], &["refs/tags/v1.*"], ALL)]).len(),
            3
        );
        assert_eq!(gaps(tag, &[]).len(), 3);
    }

    #[test]
    fn the_tag_check_names_what_a_push_can_still_do_and_the_fix() {
        let tag = "refs/tags/v1.2.0";
        let c = tag_check(tag, Ok(vec![ruleset(&["v*"], &[], ALL)]), SETTINGS);
        assert_eq!(c.status, Status::Ok, "{}", c.detail);
        let only_deletion = ruleset(&["v*"], &[], [false, false, true]);
        let c = tag_check(tag, Ok(vec![only_deletion]), SETTINGS);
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
        let c = tag_check(tag, Err(RulesUnreadable("HTTP 403".into())), SETTINGS);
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
}
