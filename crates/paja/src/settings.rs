//! Paja's settings: the person's own choices for this machine, so setting Paja up is filling in
//! Paja Desk's Settings (or `paja settings set`) rather than editing files and variables. They
//! are kept in the event log, as `settings.set` events: the latest one for a key is its value,
//! and a `null` value puts the key back to its default.
//!
//! - `session-limit` and `weekly-limit`: how much of the Claude plan's session (five-hour) and
//!   weekly (seven-day) usage windows may be used before Mestari starts no new build or claim.
//!   Set, they win over `window` and `window weekly` in a repository's `.paja/models`; unset,
//!   that file decides, else 90% and 95%. Changing one releases a usage-window hold already
//!   recorded, so the next build is judged by the new share.
//! - `check-every`: how often, in minutes, a Paja that Desk keeps running checks for new work
//!   while the queue is empty (`paja run --every`). 5 by default.
//! - `notifications`: whether Posti shows desktop notifications: `auto` (only when `paja` runs
//!   in a terminal), `desktop` (always, so runs Desk starts show them too) or `off`.
//!   `PAJA_NOTIFIER`, when set, wins.
//! - `push-url`: an `https://` URL, such as an ntfy topic, that Posti POSTs each notice to. It
//!   is kept in the event log, so one with a name or password (`user:secret@`) is refused.
//!   `PAJA_NOTIFY`, when set, wins; unset, `.paja/notify` on the default branch is used.
//!
//! The settings are the home's, not a repository's: they apply to every repository this home
//! runs. Agents Mestari starts run with a throwaway home, so they can't change them.
//!
//! One kind of choice is a repository's: the model (and effort) an agent role runs on there,
//! kept as `settings.model` events. A choice wins over the role's line in that repository's
//! `.paja/models`; without one the file decides. Like the file, it is out of reach of the
//! change under review, since it lives in the home's log.

use anyhow::{bail, Result};
use serde::Serialize;
use serde_json::{json, Value};

use crate::events::Event;
use crate::home::Home;

/// A setting changed: `{key, value}`, with `value` null for back to the default.
pub const EV_SET: &str = "settings.set";
/// The person chose the model a role runs on in a repository: `{repo, role, model, effort}`,
/// with `model` null for back to the repository's `.paja/models` (and `effort` null for the
/// model's default effort).
pub const EV_MODEL: &str = "settings.model";

/// The roles whose model can be chosen per repository: every `.paja/models` role but `init`,
/// which runs before Paja knows the repository by name.
pub const MODEL_ROLES: [&str; 9] = [
    "build",
    "fix",
    "review",
    "re-review",
    "review-2",
    "triage",
    "plan",
    "arbiter",
    "spec",
];
/// The longest model name a choice may hold.
const MAX_MODEL_LEN: usize = 100;

/// The used share of the session usage window from which Mestari starts no build, in percent,
/// when neither the settings nor `.paja/models` say otherwise.
pub const DEFAULT_SESSION_LIMIT: u32 = 90;
/// The same for a weekly usage window.
pub const DEFAULT_WEEKLY_LIMIT: u32 = 95;
/// How often a kept-running Paja checks for new work while the queue is empty, in minutes.
pub const DEFAULT_CHECK_EVERY: u32 = 5;
/// The longest `check-every`: a day.
const MAX_CHECK_EVERY: u32 = 24 * 60;

/// What kind of value a setting takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A whole number from `min` to `max`.
    Number { min: u32, max: u32 },
    /// One of these words.
    Choice(&'static [&'static str]),
    /// A push URL ([`crate::posti::check_push_url`]).
    Url,
}

/// One setting: its key, what it does, its kind and its default (null: none).
struct Spec {
    key: &'static str,
    about: &'static str,
    kind: Kind,
    default: fn() -> Value,
}

const NOTIFICATIONS: &[&str] = &["auto", "desktop", "off"];

const SPECS: &[Spec] = &[
    Spec {
        key: "session-limit",
        about: "Start no new build once the session (five-hour) usage window is this much used, \
                in percent. Unset, a repository's own `window` line in .paja/models decides, \
                else 90. Changing it releases a hold already made.",
        kind: Kind::Number { min: 1, max: 100 },
        default: || json!(DEFAULT_SESSION_LIMIT),
    },
    Spec {
        key: "weekly-limit",
        about: "Start no new build once a weekly (seven-day) usage window is this much used, in \
                percent. Unset, a repository's own `window weekly` line in .paja/models decides, \
                else 95. Changing it releases a hold already made.",
        kind: Kind::Number { min: 1, max: 100 },
        default: || json!(DEFAULT_WEEKLY_LIMIT),
    },
    Spec {
        key: "check-every",
        about: "How often, in minutes, a Paja that Desk keeps running (Keep running, Start) \
                checks for new work while the queue is empty.",
        kind: Kind::Number {
            min: 1,
            max: MAX_CHECK_EVERY,
        },
        default: || json!(DEFAULT_CHECK_EVERY),
    },
    Spec {
        key: "notifications",
        about: "Desktop notifications when a run needs you: auto (only when paja runs in a \
                terminal), desktop (always, so runs Desk starts show them too) or off. \
                PAJA_NOTIFIER, when set, wins.",
        kind: Kind::Choice(NOTIFICATIONS),
        default: || json!("auto"),
    },
    Spec {
        key: "push-url",
        about: "An https:// URL, such as an ntfy topic, that each notice is POSTed to, for your \
                phone. It is kept in Paja's event log, so it holds no password. PAJA_NOTIFY, when \
                set, wins; unset, .paja/notify on the default branch is used.",
        kind: Kind::Url,
        default: || Value::Null,
    },
];

fn spec(key: &str) -> Result<&'static Spec> {
    match SPECS.iter().find(|s| s.key == key) {
        Some(spec) => Ok(spec),
        None => bail!(
            "Paja has no setting `{key}`; the settings are {}",
            SPECS.iter().map(|s| s.key).collect::<Vec<_>>().join(", ")
        ),
    }
}

/// `value` as the setting's stored value, or an error naming the key, what it takes and how
/// to put it back to its default.
fn parse(spec: &Spec, value: &str) -> Result<Value> {
    let value = value.trim();
    match spec.kind {
        Kind::Number { min, max } => match value.trim_end_matches('%').trim().parse::<u32>() {
            Ok(n) if (min..=max).contains(&n) => Ok(json!(n)),
            _ => bail!(
                "`{}` takes a whole number from {min} to {max}, not `{value}`; `paja settings \
                 reset {}` puts it back to its default",
                spec.key,
                spec.key
            ),
        },
        Kind::Choice(words) => match words.iter().find(|w| w.eq_ignore_ascii_case(value)) {
            Some(word) => Ok(json!(word)),
            None => bail!(
                "`{}` takes one of {}, not `{value}`",
                spec.key,
                words.join(", ")
            ),
        },
        Kind::Url => {
            if value.is_empty() {
                bail!(
                    "`{}` takes a URL; to have none, use `paja settings reset {}`",
                    spec.key,
                    spec.key
                );
            }
            crate::posti::check_push_url(value)
                .map_err(|e| anyhow::anyhow!("`{}`: {e}", spec.key))?;
            if has_userinfo(value) {
                bail!(
                    "`{}` is kept in Paja's event log, which `paja log` prints, so it can't hold a \
                     name or password (`user:secret@`); use a URL without one, or PAJA_NOTIFY",
                    spec.key
                );
            }
            Ok(json!(value))
        }
    }
}

/// Whether `url` names a user or password before its host (`https://user:secret@host/`).
fn has_userinfo(url: &str) -> bool {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    authority.contains('@')
}

/// Whether a value read back from the log still fits its setting (a newer or older Paja may
/// have written another shape); one that doesn't counts as unset.
fn fits(spec: &Spec, value: &Value) -> bool {
    match (spec.kind, value) {
        (Kind::Number { min, max }, Value::Number(n)) => n
            .as_u64()
            .is_some_and(|n| (u64::from(min)..=u64::from(max)).contains(&n)),
        (Kind::Choice(words), Value::String(s)) => words.contains(&s.as_str()),
        (Kind::Url, Value::String(s)) => {
            crate::posti::check_push_url(s).is_ok() && !has_userinfo(s)
        }
        _ => false,
    }
}

/// The value each known setting has in `events`: its latest `settings.set`, when that still
/// fits it. A key reset to its default, or never set, is missing.
fn latest(events: &[Event]) -> std::collections::BTreeMap<&'static str, Value> {
    let mut values = std::collections::BTreeMap::new();
    for event in events.iter().filter(|e| e.kind == EV_SET) {
        let Some(spec) = event.data["key"].as_str().and_then(|k| spec(k).ok()) else {
            continue;
        };
        values.insert(spec.key, event.data["value"].clone());
    }
    values.retain(|key, value| spec(key).is_ok_and(|spec| fits(spec, value)));
    values
}

/// The sequence number of the latest change of `session-limit` or `weekly-limit`, if any: a
/// usage-window hold recorded before it is released (see `mestari::usage_pause_why`).
pub fn limits_changed_at(events: &[Event]) -> Option<u64> {
    events
        .iter()
        .filter(|e| e.kind == EV_SET)
        .filter(|e| {
            matches!(
                e.data["key"].as_str(),
                Some("session-limit" | "weekly-limit")
            )
        })
        .map(|e| e.seq)
        .max()
}

/// Whether desktop notifications show ([`Settings::notifications`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Notifications {
    /// Only when `paja` runs in a terminal.
    #[default]
    Auto,
    /// Always.
    Desktop,
    /// Never.
    Off,
}

/// The settings as the log has them; None is a setting left at its default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settings {
    pub session_limit: Option<u32>,
    pub weekly_limit: Option<u32>,
    pub check_every: Option<u32>,
    pub notifications: Option<Notifications>,
    pub push_url: Option<String>,
}

impl Settings {
    /// The settings `events` leave: the latest `settings.set` for each key that still fits it.
    pub fn from_events(events: &[Event]) -> Self {
        let values = latest(events);
        let get = |key: &str| values.get(key).cloned();
        let number = |key: &str| get(key).and_then(|v| v.as_u64()).map(|n| n as u32);
        Self {
            session_limit: number("session-limit"),
            weekly_limit: number("weekly-limit"),
            check_every: number("check-every"),
            notifications: get("notifications").map(|v| match v.as_str() {
                Some("desktop") => Notifications::Desktop,
                Some("off") => Notifications::Off,
                _ => Notifications::Auto,
            }),
            push_url: get("push-url").and_then(|v| v.as_str().map(str::to_string)),
        }
    }

    /// The home's settings.
    pub fn read(home: &Home) -> Result<Self> {
        Ok(Self::from_events(&home.events().read_all()?))
    }

    /// The session window's share: this setting, else `file` (`window` in `.paja/models`), else
    /// [`DEFAULT_SESSION_LIMIT`].
    pub fn session_limit_or(&self, file: Option<u32>) -> u32 {
        self.session_limit.or(file).unwrap_or(DEFAULT_SESSION_LIMIT)
    }

    /// A weekly window's share: this setting, else `file` (`window weekly` in `.paja/models`),
    /// else [`DEFAULT_WEEKLY_LIMIT`].
    pub fn weekly_limit_or(&self, file: Option<u32>) -> u32 {
        self.weekly_limit.or(file).unwrap_or(DEFAULT_WEEKLY_LIMIT)
    }

    /// How often a kept-running Paja checks for new work, in minutes.
    pub fn check_every(&self) -> u32 {
        self.check_every.unwrap_or(DEFAULT_CHECK_EVERY)
    }
}

/// One setting as `paja settings` shows it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Shown {
    pub key: &'static str,
    /// The value set, or null when it is at its default.
    pub value: Value,
    /// The default (null: none).
    pub default: Value,
    /// The values it takes: `{"min", "max"}` for a number, the words for a choice, `"url"`.
    pub takes: Value,
    pub about: &'static str,
}

/// `paja settings`: every setting, with its value, default and what it takes.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Report {
    pub settings: Vec<Shown>,
}

/// Every setting as the log has it.
pub fn show(home: &Home) -> Result<Report> {
    Ok(report(&home.events().read_all()?))
}

fn report(events: &[Event]) -> Report {
    let values = latest(events);
    Report {
        settings: SPECS
            .iter()
            .map(|spec| Shown {
                key: spec.key,
                value: values.get(spec.key).cloned().unwrap_or(Value::Null),
                default: (spec.default)(),
                takes: match spec.kind {
                    Kind::Number { min, max } => json!({ "min": min, "max": max }),
                    Kind::Choice(words) => json!(words),
                    Kind::Url => json!("url"),
                },
                about: spec.about,
            })
            .collect(),
    }
}

/// Set `key` to `value`, or with None put it back to its default, and return every setting.
/// The value is checked first, so a bad one changes nothing.
pub fn set(home: &Home, key: &str, value: Option<&str>) -> Result<Report> {
    let spec = spec(key)?;
    let value = match value {
        Some(value) => parse(spec, value)?,
        None => Value::Null,
    };
    {
        let lock = home.lock()?;
        home.events()
            .append(&lock, EV_SET, json!({ "key": spec.key, "value": value }))?;
    }
    show(home)
}

/// The text `paja settings` prints: one line per setting.
pub fn describe(report: &Report) -> String {
    let width = report
        .settings
        .iter()
        .map(|s| s.key.len())
        .max()
        .unwrap_or(0);
    let shown = |v: &Value| match v {
        Value::String(s) => s.clone(),
        Value::Null => "none".to_string(),
        other => other.to_string(),
    };
    report
        .settings
        .iter()
        .map(|s| {
            let value = if s.value.is_null() {
                format!("{} (default)", shown(&s.default))
            } else {
                shown(&s.value)
            };
            format!("{:width$}  {value}", s.key)
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// What each role decides, for `paja settings models` and Paja Desk's Settings.
fn role_about(role: &str) -> &'static str {
    match role {
        "build" => "Builds the change in its first round, so it decides how the change is made.",
        "fix" => "Later build rounds: fixes what the reviewers named.",
        "review" => "The first full review of each round: decides whether the change lands.",
        "re-review" => "A normal-risk review of only the fix, against the earlier findings.",
        "review-2" => "The second reviewer of a high-risk change; both must agree.",
        "triage" => "`paja triage`: closes duplicate and already-fixed follow-ups.",
        "plan" => "The pool's planner: which files an item will touch, so workers don't collide.",
        "arbiter" => "Settles an escalation before it reaches you, when an agent can decide it.",
        "spec" => "Turns a few words from New work into a spec issue for you to edit and file.",
        _ => "",
    }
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
) -> std::collections::BTreeMap<String, crate::mestari::RoleModel> {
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
                Value::String(e) if crate::mestari::EFFORTS.contains(&e.as_str()) => {
                    Some(e.clone())
                }
                _ => return None,
            };
            MODEL_ROLES.contains(&role.as_str()).then(|| {
                (
                    role,
                    crate::mestari::RoleModel {
                        model: model.to_string(),
                        effort,
                    },
                )
            })
        })
        .collect()
}

fn model_fits(model: &str) -> bool {
    model.len() <= MAX_MODEL_LEN && crate::mestari::plain_word(model)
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
        efforts: crate::mestari::EFFORTS.to_vec(),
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
        if !crate::mestari::EFFORTS.contains(&effort) {
            bail!(
                "unknown effort `{effort}`; use one of {}, or leave it out for the model's default",
                crate::mestari::EFFORTS.join(", ")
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

    fn set_event(seq: u64, key: &str, value: Value) -> Event {
        Event {
            v: crate::events::EVENT_VERSION,
            seq,
            ts_ms: seq,
            kind: EV_SET.to_string(),
            data: json!({ "key": key, "value": value }),
        }
    }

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
        assert!(describe_models(&report).contains("build      fable"));
    }

    #[test]
    fn every_models_role_but_init_can_be_chosen() {
        let roles: Vec<&str> = crate::mestari::ROLES
            .into_iter()
            .filter(|r| *r != "init")
            .collect();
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

    #[test]
    fn unset_settings_fall_back_to_the_file_and_then_the_defaults() {
        let none = Settings::default();
        assert_eq!(none.session_limit_or(None), 90);
        assert_eq!(none.weekly_limit_or(None), 95);
        assert_eq!(none.session_limit_or(Some(80)), 80);
        assert_eq!(none.weekly_limit_or(Some(85)), 85);
        assert_eq!(none.check_every(), 5);
        let set = Settings {
            session_limit: Some(70),
            weekly_limit: Some(99),
            check_every: Some(15),
            ..Settings::default()
        };
        // Set, the person's setting wins over the repository's file.
        assert_eq!(set.session_limit_or(Some(80)), 70);
        assert_eq!(set.weekly_limit_or(Some(85)), 99);
        assert_eq!(set.check_every(), 15);
    }

    #[test]
    fn the_latest_event_for_a_key_decides_and_null_resets_it() {
        let events = [
            set_event(1, "session-limit", json!(80)),
            set_event(2, "session-limit", json!(85)),
            set_event(3, "weekly-limit", json!(97)),
            set_event(4, "weekly-limit", Value::Null),
            set_event(5, "notifications", json!("desktop")),
            set_event(6, "push-url", json!("https://ntfy.sh/topic")),
        ];
        let settings = Settings::from_events(&events);
        assert_eq!(settings.session_limit, Some(85));
        assert_eq!(settings.weekly_limit, None);
        assert_eq!(settings.notifications, Some(Notifications::Desktop));
        assert_eq!(settings.push_url.as_deref(), Some("https://ntfy.sh/topic"));
        let shown = report(&events);
        let weekly = shown
            .settings
            .iter()
            .find(|s| s.key == "weekly-limit")
            .unwrap();
        assert_eq!(
            (weekly.value.clone(), weekly.default.clone()),
            (Value::Null, json!(95))
        );
    }

    #[test]
    fn a_value_that_no_longer_fits_and_an_unknown_key_count_as_unset() {
        let events = [
            set_event(1, "session-limit", json!(250)),
            set_event(2, "check-every", json!("soon")),
            set_event(3, "push-url", json!("http://example.com/x")),
            set_event(4, "from-a-newer-paja", json!(1)),
        ];
        assert_eq!(Settings::from_events(&events), Settings::default());
        assert_eq!(report(&events).settings.len(), SPECS.len());
    }

    #[test]
    fn values_are_checked_before_they_are_recorded() {
        let number = spec("session-limit").unwrap();
        assert_eq!(parse(number, "85").unwrap(), json!(85));
        assert_eq!(parse(number, " 85% ").unwrap(), json!(85));
        for bad in ["0", "101", "-5", "ninety", ""] {
            let err = parse(number, bad).unwrap_err().to_string();
            assert!(err.contains("from 1 to 100"), "{bad}: {err}");
        }
        let every = spec("check-every").unwrap();
        assert!(parse(every, "1440").is_ok());
        assert!(parse(every, "1441").is_err());
        let choice = spec("notifications").unwrap();
        assert_eq!(parse(choice, "Desktop").unwrap(), json!("desktop"));
        assert!(parse(choice, "loud")
            .unwrap_err()
            .to_string()
            .contains("auto, desktop, off"));
        let url = spec("push-url").unwrap();
        assert!(parse(url, "https://ntfy.sh/topic").is_ok());
        assert!(parse(url, "http://localhost:8080/x").is_ok());
        assert!(parse(url, "http://example.com/x").is_err());
        assert!(parse(url, "")
            .unwrap_err()
            .to_string()
            .contains("reset push-url"));
        let secret = ["https://me:", "pw", "@ntfy.example/t"].concat();
        assert!(parse(url, &secret)
            .unwrap_err()
            .to_string()
            .contains("event log"));
        assert!(parse(url, "https://ntfy.example/t?at=@x").is_ok());
        let err = spec("session").err().unwrap().to_string();
        assert!(err.contains("session-limit, weekly-limit"), "{err}");
    }
}
