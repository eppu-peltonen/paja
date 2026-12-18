//! The agent roles, the models and efforts they may run on, and the person's choice of model
//! per role and repository (`settings.model` events). Mestari reads `.paja/models` against
//! these names, so they live here, below it.

use anyhow::{bail, Result};
use serde::Serialize;
use serde_json::{json, Value};

use super::EV_MODEL;
use crate::events::Event;
use crate::home::Home;

/// The roles `.paja/models` may name, besides `fallback`.
pub const ROLES: [&str; 13] = [
    "build",
    "fix",
    "review",
    "re-review",
    "review-2",
    "triage",
    "plan",
    "init",
    "arbiter",
    "spec",
    "survey",
    "huolto-compare",
    "interview",
];
/// The effort levels Claude Code takes.
pub const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// The model, and optionally the effort, one role runs on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleModel {
    pub model: String,
    pub effort: Option<String>,
}

/// Whether `word` is a plain model or effort name: letters, digits, `.`, `-`, `_`, `[`, `]`,
/// and no leading `-`, which would reach `claude` as a flag of its own.
pub fn plain_word(word: &str) -> bool {
    !word.is_empty()
        && !word.starts_with('-')
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | '[' | ']'))
}

/// The roles whose model can be chosen per repository: every `.paja/models` role but `init`,
/// which runs before Paja knows the repository by name. `interview` runs before there is a
/// repository at all, so the latest choice for it in any repository holds ([`latest_choice`]).
pub const MODEL_ROLES: [&str; 12] = [
    "build",
    "fix",
    "review",
    "re-review",
    "review-2",
    "triage",
    "plan",
    "arbiter",
    "spec",
    "survey",
    "huolto-compare",
    "interview",
];
/// The longest model name a choice may hold.
const MAX_MODEL_LEN: usize = 100;

/// What each role decides, for `paja settings models` and Paja Desk's Settings.
fn role_about(role: &str) -> &'static str {
    match role {
        "build" => "Builds the change in its first round, so it decides how the change is made.",
        "fix" => "Later build rounds: fixes what the reviewers named.",
        "review" => "The first full review of each round: decides whether the change lands.",
        "re-review" => "A normal-risk review of only the fix, against the earlier findings.",
        "review-2" => "The second reviewer of a high-risk change; both must agree.",
        "triage" => "`paja triage`: closes duplicate and already-fixed follow-ups.",
        "plan" => "The factory's planner: which files an item will touch, so workers don't collide.",
        "arbiter" => "Settles an escalation before it reaches you, when an agent can decide it.",
        "spec" => "Turns a few words from New work into a spec issue for you to edit and file.",
        "survey" => "`paja survey`: reads the whole codebase and drafts refactor specs to file.",
        "huolto-compare" => {
            "`paja huolto`: matches a run's problems to the record, checks the rest."
        }
        "interview" => {
            "`paja project`: a new project's questions and plan; your latest choice in any repository holds."
        }
        _ => "",
    }
}

/// The person's latest choice for `role` in any repository, when it still fits: for a role that
/// runs before there is a repository (`interview`).
pub fn latest_choice(events: &[Event], role: &str) -> Option<RoleModel> {
    let repo = events
        .iter()
        .rev()
        .filter(|e| e.kind == EV_MODEL && e.data["role"].as_str() == Some(role))
        .find_map(|e| e.data["repo"].as_str())?;
    model_choices(events, repo).remove(role)
}

/// The model the person chose for a role in a repository, or None for the repository's
/// `.paja/models`.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ModelChoice {
    pub role: &'static str,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub about: &'static str,
}

/// `paja settings models`: the model chosen for each role of one repository.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ModelsReport {
    /// The repository, `owner/name`.
    pub repo: String,
    /// Every role that can be chosen, in [`MODEL_ROLES`] order.
    pub roles: Vec<ModelChoice>,
    /// The model names Paja Desk offers; any other plain model name is taken too.
    pub suggested: Vec<&'static str>,
    /// The efforts a choice may name.
    pub efforts: Vec<&'static str>,
}

/// The models the person chose for `repo`'s roles in `events`: the latest `settings.model` of
/// each role, when it still fits (a known role, a plain model name, a known effort). A role
/// set back to its file, or never chosen, is missing. Repository names match in any case.
pub fn model_choices(
    events: &[Event],
    repo: &str,
) -> std::collections::BTreeMap<String, RoleModel> {
    let mut chosen = std::collections::BTreeMap::new();
    for event in events.iter().filter(|e| e.kind == EV_MODEL) {
        let same = event.data["repo"]
            .as_str()
            .is_some_and(|r| r.eq_ignore_ascii_case(repo));
        let Some(role) = event.data["role"].as_str().filter(|_| same) else {
            continue;
        };
        chosen.insert(role.to_string(), event.data.clone());
    }
    chosen
        .into_iter()
        .filter_map(|(role, data)| {
            let model = data["model"].as_str().filter(|m| model_fits(m))?;
            let effort = match &data["effort"] {
                Value::Null => None,
                Value::String(e) if EFFORTS.contains(&e.as_str()) => Some(e.clone()),
                _ => return None,
            };
            MODEL_ROLES.contains(&role.as_str()).then(|| {
                (
                    role,
                    RoleModel {
                        model: model.to_string(),
                        effort,
                    },
                )
            })
        })
        .collect()
}

fn model_fits(model: &str) -> bool {
    model.len() <= MAX_MODEL_LEN && plain_word(model)
}

/// The models chosen for `repo` in the home.
pub fn show_models(home: &Home, repo: &str) -> Result<ModelsReport> {
    Ok(models_report(&home.events().read_all()?, repo))
}

fn models_report(events: &[Event], repo: &str) -> ModelsReport {
    let chosen = model_choices(events, repo);
    ModelsReport {
        repo: repo.to_string(),
        roles: MODEL_ROLES
            .iter()
            .map(|role| {
                let choice = chosen.get(*role);
                ModelChoice {
                    role,
                    model: choice.map(|c| c.model.clone()),
                    effort: choice.and_then(|c| c.effort.clone()),
                    about: role_about(role),
                }
            })
            .collect(),
        suggested: vec!["fable", "opus", "sonnet", "haiku"],
        efforts: EFFORTS.to_vec(),
    }
}

/// Choose the model (and optionally the effort) `role` runs on in `repo`, or with no model put
/// it back to the repository's `.paja/models`, and return the repository's choices. The
/// choice is checked first, so a bad one changes nothing.
pub fn set_model(
    home: &Home,
    repo: &str,
    role: &str,
    model: Option<&str>,
    effort: Option<&str>,
) -> Result<ModelsReport> {
    let repo = repo.trim();
    let parts: Vec<&str> = repo.split('/').collect();
    if parts.len() != 2
        || parts
            .iter()
            .any(|p| p.is_empty() || p.chars().any(char::is_whitespace))
    {
        bail!("`{repo}` is not a repository name; name it as owner/name, as `paja work list` shows it");
    }
    let Some(role) = MODEL_ROLES.iter().find(|r| **r == role.trim()) else {
        bail!(
            "`{role}` is not a role whose model can be chosen here; the roles are {} (init \
             follows the repository's .paja/models)",
            MODEL_ROLES.join(", ")
        );
    };
    let model = model.map(str::trim).filter(|m| !m.is_empty());
    let effort = effort.map(str::trim).filter(|e| !e.is_empty());
    if let Some(model) = model {
        if !model_fits(model) {
            bail!(
                "`{model}` is not a plain model name; use an alias such as fable, opus or sonnet, \
                 or a full name such as claude-opus-5-5 (letters, digits, `.`, `-`, `_`, `[`, `]`)"
            );
        }
    } else if effort.is_some() {
        bail!("an effort needs a model; choose the model too, or leave both out for the repository's .paja/models");
    }
    if let Some(effort) = effort {
        if !EFFORTS.contains(&effort) {
            bail!(
                "unknown effort `{effort}`; use one of {}, or leave it out for the model's default",
                EFFORTS.join(", ")
            );
        }
    }
    {
        let lock = home.lock()?;
        home.events().append(
            &lock,
            EV_MODEL,
            json!({ "repo": repo, "role": role, "model": model, "effort": effort }),
        )?;
    }
    show_models(home, repo)
}

/// The text `paja settings models` prints: one line per role.
pub fn describe_models(report: &ModelsReport) -> String {
    let width = report.roles.iter().map(|r| r.role.len()).max().unwrap_or(0);
    let mut lines = vec![format!("models for {}:", report.repo)];
    lines.extend(report.roles.iter().map(|r| {
        let chosen = match (&r.model, &r.effort) {
            (Some(model), Some(effort)) => format!("{model} {effort}"),
            (Some(model), None) => model.clone(),
            (None, _) => "(.paja/models)".to_string(),
        };
        format!("  {:width$}  {chosen}", r.role)
    }));
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model_event(seq: u64, repo: &str, role: &str, model: Value, effort: Value) -> Event {
        Event {
            v: crate::events::EVENT_VERSION,
            seq,
            ts_ms: seq,
            kind: EV_MODEL.to_string(),
            data: json!({ "repo": repo, "role": role, "model": model, "effort": effort }),
        }
    }

    #[test]
    fn a_repositorys_latest_model_choice_per_role_wins_and_null_hands_it_back() {
        let events = [
            model_event(1, "acme/app", "build", json!("fable"), Value::Null),
            model_event(2, "acme/app", "plan", json!("opus"), json!("high")),
            model_event(3, "ACME/App", "plan", json!("sonnet"), Value::Null),
            model_event(4, "acme/app", "review", json!("opus"), Value::Null),
            model_event(5, "acme/app", "review", Value::Null, Value::Null),
            model_event(6, "acme/lib", "fix", json!("haiku"), Value::Null),
            // From another Paja: a role or effort this one doesn't take, a model with a flag.
            model_event(7, "acme/app", "init", json!("opus"), Value::Null),
            model_event(8, "acme/app", "fix", json!("opus"), json!("huge")),
            model_event(9, "acme/app", "triage", json!("--x"), Value::Null),
        ];
        let chosen = model_choices(&events, "acme/app");
        let shown: Vec<(&str, &str, Option<&str>)> = chosen
            .iter()
            .map(|(role, c)| (role.as_str(), c.model.as_str(), c.effort.as_deref()))
            .collect();
        assert_eq!(shown, [("build", "fable", None), ("plan", "sonnet", None)]);
        let report = models_report(&events, "acme/app");
        assert_eq!(report.roles.len(), MODEL_ROLES.len());
        assert!(report.roles.iter().all(|r| !r.about.is_empty()));
        let models = crate::mestari::Models::parse("build sonnet\nreview opus\n")
            .unwrap()
            .with_choices(chosen);
        assert_eq!(models.chosen("build").unwrap().model, "fable");
        assert_eq!(models.chosen("review").unwrap().model, "opus");
        assert_eq!(models.chosen_in_settings, ["build", "plan"]);
        // Aligned to the longest role, `huolto-compare`.
        assert!(describe_models(&report).contains("build           fable"));
    }

    #[test]
    fn the_latest_fitting_choice_for_a_role_in_any_repository_holds() {
        let events = [
            model_event(1, "acme/app", "interview", json!("sonnet"), Value::Null),
            model_event(2, "acme/lib", "interview", json!("fable"), json!("high")),
            model_event(3, "acme/app", "build", json!("haiku"), Value::Null),
        ];
        let chosen = latest_choice(&events, "interview").unwrap();
        assert_eq!(
            (chosen.model.as_str(), chosen.effort.as_deref()),
            ("fable", Some("high"))
        );
        // Set back to the file in that repository: no choice holds.
        let mut events = events.to_vec();
        events.push(model_event(
            4,
            "acme/lib",
            "interview",
            Value::Null,
            Value::Null,
        ));
        assert_eq!(latest_choice(&events, "interview"), None);
        assert_eq!(latest_choice(&[], "interview"), None);
    }

    #[test]
    fn every_models_role_but_init_can_be_chosen() {
        let roles: Vec<&str> = ROLES.into_iter().filter(|r| *r != "init").collect();
        assert_eq!(roles, MODEL_ROLES);
    }

    #[test]
    fn a_model_choice_is_checked_before_it_is_recorded() {
        let dir = tempfile::tempdir().unwrap();
        let home = Home::at(dir.path().join("home")).unwrap();
        for (repo, role, model, effort, says) in [
            ("acme", "build", Some("opus"), None, "owner/name"),
            ("acme/app", "init", Some("opus"), None, "init follows"),
            (
                "acme/app",
                "builder",
                Some("opus"),
                None,
                "the roles are build",
            ),
            ("acme/app", "build", Some("-p"), None, "plain model name"),
            (
                "acme/app",
                "build",
                Some("opus x"),
                None,
                "plain model name",
            ),
            (
                "acme/app",
                "build",
                Some("opus"),
                Some("huge"),
                "unknown effort",
            ),
            (
                "acme/app",
                "build",
                None,
                Some("high"),
                "an effort needs a model",
            ),
        ] {
            let err = set_model(&home, repo, role, model, effort)
                .unwrap_err()
                .to_string();
            assert!(err.contains(says), "{role} {model:?} {effort:?}: {err}");
        }
        for repo in ["a//b", "acme/my app", "/acme"] {
            assert!(
                set_model(&home, repo, "build", Some("opus"), None).is_err(),
                "{repo}"
            );
        }
        assert!(home.events().read_all().unwrap().is_empty());
        let set = set_model(&home, "acme/app", " plan ", Some(" fable "), Some("max")).unwrap();
        let plan = set.roles.iter().find(|r| r.role == "plan").unwrap();
        assert_eq!(
            (plan.model.as_deref(), plan.effort.as_deref()),
            (Some("fable"), Some("max"))
        );
        let reset = set_model(&home, "acme/app", "plan", None, None).unwrap();
        assert!(reset.roles.iter().all(|r| r.model.is_none()));
    }
}
