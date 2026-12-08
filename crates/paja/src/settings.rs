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
//! - `unattended-host`: whether an unattended run, one nobody confirms, may start without a
//!   sandbox, its agents on this computer (`refuse`, the default, or `allow`); see
//!   `sandbox::may_start`.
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
use crate::sandbox::UnattendedHost;

mod models;
pub use models::{
    describe_models, latest_choice, model_choices, plain_word, set_model, show_models, ModelChoice,
    ModelsReport, RoleModel, EFFORTS, MODEL_ROLES, ROLES,
};

/// A setting changed: `{key, value}`, with `value` null for back to the default.
pub const EV_SET: &str = "settings.set";
/// The person chose the model a role runs on in a repository: `{repo, role, model, effort}`,
/// with `model` null for back to the repository's `.paja/models` (and `effort` null for the
/// model's default effort).
pub const EV_MODEL: &str = "settings.model";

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
    /// A push URL ([`check_push_url`]).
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
const UNATTENDED_HOST: &[&str] = &["refuse", "allow"];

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
    Spec {
        key: "unattended-host",
        about: "Matters only when there is no sandbox for the agents (Docker Sandboxes isn't \
                installed, or PAJA_SBX is off): they then run directly on this computer, as \
                you, with your files and sign-ins. A single paja run you start in a terminal \
                asks you first. Unattended runs don't: every run Paja Desk starts, paja run \
                --every, --workers or --yes, and a run started without a terminal, such as from \
                a script. refuse: unattended runs don't start until there is a sandbox. allow: \
                they start anyway, without a sandbox and without asking.",
        kind: Kind::Choice(UNATTENDED_HOST),
        default: || json!("refuse"),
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
            check_push_url(value).map_err(|e| anyhow::anyhow!("`{}`: {e}", spec.key))?;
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
        (Kind::Url, Value::String(s)) => check_push_url(s).is_ok() && !has_userinfo(s),
        _ => false,
    }
}

/// Whether `url` may be a push URL: `https://`, or `http://` only for this machine, since a
/// notice crosses the network. The error says what it must be.
pub fn check_push_url(url: &str) -> Result<(), String> {
    if url.starts_with("https://") || url.strip_prefix("http://").is_some_and(loopback) {
        return Ok(());
    }
    Err(
        "must start with https:// (http:// only for this machine: localhost, 127.x.x.x or \
         [::1]), since a notice crosses the network"
            .to_string(),
    )
}

/// Whether the rest of an `http://` URL names this machine: `localhost`, `127.x.x.x` or
/// `[::1]`, with or without a port.
fn loopback(rest: &str) -> bool {
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    // Credentials before an `@` don't name the host.
    let host = authority.rsplit('@').next().unwrap_or_default();
    let host = match host.strip_prefix('[') {
        Some(v6) => match v6.split_once(']') {
            Some((addr, port)) if port.is_empty() || port.starts_with(':') => {
                return addr == "::1" && port_ok(port);
            }
            _ => return false,
        },
        None => host,
    };
    let (name, port) = match host.split_once(':') {
        Some((name, port)) => (name, format!(":{port}")),
        None => (host, String::new()),
    };
    let ipv4 = name
        .parse::<std::net::Ipv4Addr>()
        .is_ok_and(|ip| ip.is_loopback());
    (name.eq_ignore_ascii_case("localhost") || ipv4) && port_ok(&port)
}

/// An empty port part, or `:` and digits.
fn port_ok(port: &str) -> bool {
    match port.strip_prefix(':') {
        None => port.is_empty(),
        Some(digits) => !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()),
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
    pub unattended_host: Option<UnattendedHost>,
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
            unattended_host: get("unattended-host").map(|v| match v.as_str() {
                Some("allow") => UnattendedHost::Allow,
                _ => UnattendedHost::Refuse,
            }),
        }
    }

    /// Whether an unattended run, one nobody confirms, may run on the host.
    pub fn unattended_host(&self) -> UnattendedHost {
        self.unattended_host.unwrap_or_default()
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_http_is_only_for_this_machine() {
        for ok in [
            "localhost",
            "localhost:8080/paja",
            "LOCALHOST/x",
            "127.0.0.1:80",
            "127.1.2.3/t",
            "[::1]:2586/t",
            "[::1]",
            "me:pw@localhost/t",
        ] {
            assert!(loopback(ok), "{ok}");
        }
        for bad in [
            "ntfy.example/paja",
            "localhost.example/t",
            "127.0.0.1.example/t",
            "localhost@ntfy.example/t",
            "[::2]/t",
            "[::1]x/t",
            "localhost:/t",
            "localhost:80x",
            "10.0.0.1/t",
            "",
        ] {
            assert!(!loopback(bad), "{bad}");
        }
    }

    fn set_event(seq: u64, key: &str, value: Value) -> Event {
        Event {
            v: crate::events::EVENT_VERSION,
            seq,
            ts_ms: seq,
            kind: EV_SET.to_string(),
            data: json!({ "key": key, "value": value }),
        }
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
            set_event(7, "unattended-host", json!("allow")),
        ];
        assert_eq!(
            Settings::from_events(&events[..6]).unattended_host(),
            UnattendedHost::Refuse
        );
        let settings = Settings::from_events(&events);
        assert_eq!(settings.unattended_host(), UnattendedHost::Allow);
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
