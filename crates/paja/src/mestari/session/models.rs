//! Owns `.paja/models`: the model and effort each agent role runs on, its fallback model, the
//! most turns one session of a role may take and the usage-window shares, as the default
//! branch has them, with the person's choices from Paja's settings over the file's lines.
//!
//! A [`super::Request`] carries them to the agent. Used by every step that starts one, `usage`
//! and `ready`.

use std::path::Path;

use anyhow::{bail, Result};

use crate::home::Home;
use crate::mestari::{progress, read_from_base, WindowShares, MODELS_FILE};
use crate::settings::{plain_word, RoleModel, EFFORTS, ROLES};

/// Say on stderr that a `.paja/models` line names a role this Paja doesn't know, and that the
/// line is skipped. A warning, not an error: main may name a role a newer Paja added, and a
/// factory whose binary is older should keep working rather than fail every pass.
fn unknown_role(at: &str, role: &str) {
    progress(&format!(
        "{at}: unknown role {role:?}, so this line is skipped; this Paja knows {}. If the \
         role is new, install the newer Paja; if it is a typo, fix the line",
        ROLES.join(", ")
    ));
}

/// `.paja/models` as it is on the default branch: one line per role, `role model [effort]`, plus an optional
/// `fallback model` line. A role with no line runs on the account's default model.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Models {
    pub roles: std::collections::BTreeMap<String, RoleModel>,
    pub fallback: Option<String>,
    /// `max-turns <role> <n>` lines: the most turns one session of the role may take.
    pub max_turns: std::collections::BTreeMap<String, u32>,
    /// `window <percent>`: the share of the session (five-hour) usage window that counts as
    /// nearly used up.
    pub window: Option<u32>,
    /// `window weekly <percent>`: the same for a weekly (seven-day) window.
    pub window_weekly: Option<u32>,
    /// The roles of the lines skipped because this Paja doesn't know them, each once, in file
    /// order, so `paja run --check` can show them where an unattended factory's stderr would not.
    pub skipped: Vec<String>,
    /// The roles whose model the person chose in Paja's settings for this repository
    /// ([`Models::with_choices`]), which win over the file's line.
    pub chosen_in_settings: Vec<String>,
}

/// `.paja/models` as the default branch's commit `base` has it, with the models the person
/// chose for the repository `name` (`owner/name`) in Paja's settings over its lines. The
/// choices live in the home's event log, which agents can't reach, so a change under review
/// can no more pick its reviewers' models through them than through the file.
pub fn models_on(home: &Home, name: &str, repo: &Path, base: &str, branch: &str) -> Result<Models> {
    let models = Models::parse_on(
        &read_from_base(repo, base, MODELS_FILE)?.unwrap_or_default(),
        branch,
    )?;
    let events = home.events().read_all()?;
    Ok(models.with_choices(crate::settings::model_choices(&events, name)))
}

impl Models {
    /// Note a skipped line's role, once however many lines name it.
    fn skip(&mut self, role: &str) {
        if !self.skipped.iter().any(|r| r == role) {
            self.skipped.push(role.to_string());
        }
    }

    /// The used shares of the session and weekly usage windows from which Mestari starts no
    /// build: the person's `session-limit` and `weekly-limit` settings, else this file's
    /// `window` lines, else 90% and 95%.
    pub fn window_shares(&self, settings: &crate::settings::Settings) -> WindowShares {
        WindowShares {
            session: settings.session_limit_or(self.window),
            weekly: settings.weekly_limit_or(self.window_weekly),
        }
    }

    /// Read the file's text. `#` starts a comment line. A line naming a role this Paja doesn't
    /// know is skipped with a warning on stderr. Anything else that isn't a plain model name
    /// (and a known effort) is an error naming the line and the fix.
    #[cfg(test)]
    pub fn parse(text: &str) -> Result<Self> {
        Self::parse_on(text, "main")
    }

    /// [`Models::parse`], with errors naming the default branch the file was read from.
    pub fn parse_on(text: &str, branch: &str) -> Result<Self> {
        let mut models = Models::default();
        for (i, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let at = format!("{MODELS_FILE} on {branch}, line {}: {line:?}", i + 1);
            let words: Vec<&str> = line.split_whitespace().collect();
            let (role, rest) = (words[0], &words[1..]);
            if let Some(bad) = rest.iter().find(|w| !plain_word(w)) {
                bail!(
                    "{at}: {bad:?} is not a plain model or effort name; use names such as \
                     `sonnet` or `claude-opus-4-1` (letters, digits, `.`, `-`, `_`, `[`, `]`)"
                );
            }
            match role {
                "max-turns" => models.max_turns_line(rest, &at)?,
                "window" => models.window_line(rest, &at)?,
                "fallback" => models.fallback_line(rest, &at)?,
                _ => models.role_line(role, rest, &at)?,
            }
        }
        Ok(models)
    }

    /// A `max-turns <role> <turns>` line (`rest`, the words after `max-turns`), at `at`.
    fn max_turns_line(&mut self, rest: &[&str], at: &str) -> Result<()> {
        let (Some(named), Some(Ok(limit)), 2) = (
            rest.first(),
            rest.get(1).map(|n| n.parse::<u32>()),
            rest.len(),
        ) else {
            bail!("{at}: write it as `max-turns <role> <turns>`");
        };
        if !ROLES.contains(named) {
            unknown_role(at, named);
            self.skip(named);
            return Ok(());
        }
        if limit == 0 {
            bail!("{at}: a turn limit must be at least 1");
        }
        if self.max_turns.insert(named.to_string(), limit).is_some() {
            bail!("{at}: `max-turns {named}` is named twice; keep one line");
        }
        Ok(())
    }

    /// A `window <percent>` or `window weekly <percent>` line (`rest`, the words after
    /// `window`), at `at`.
    fn window_line(&mut self, rest: &[&str], at: &str) -> Result<()> {
        let shape = || {
            anyhow::anyhow!(
                "{at}: write it as `window <percent>` (the session window) or `window weekly \
                 <percent>`"
            )
        };
        let (weekly, number) = match rest {
            [number] => (false, number),
            ["weekly", number] => (true, number),
            _ => return Err(shape()),
        };
        let percent = number.parse::<u32>().map_err(|_| shape())?;
        if !(1..=100).contains(&percent) {
            bail!("{at}: the window share must be from 1 to 100 percent");
        }
        let (slot, line) = if weekly {
            (&mut self.window_weekly, "window weekly")
        } else {
            (&mut self.window, "window")
        };
        if slot.replace(percent).is_some() {
            bail!("{at}: `{line}` is named twice; keep one line");
        }
        Ok(())
    }

    /// A `fallback <model>` line (`rest`, the words after `fallback`), at `at`.
    fn fallback_line(&mut self, rest: &[&str], at: &str) -> Result<()> {
        let [model] = rest else {
            bail!("{at}: write it as `fallback <model>`");
        };
        if self.fallback.replace(model.to_string()).is_some() {
            bail!("{at}: `fallback` is named twice; keep one line");
        }
        Ok(())
    }

    /// A `<role> <model> [effort]` line, at `at`; one naming a role this Paja doesn't know is
    /// skipped with a warning.
    fn role_line(&mut self, role: &str, rest: &[&str], at: &str) -> Result<()> {
        if !ROLES.contains(&role) {
            unknown_role(at, role);
            self.skip(role);
            return Ok(());
        }
        let (model, effort) = match rest {
            [model] => (model, None),
            [model, effort] => (model, Some(effort.to_string())),
            _ => bail!("{at}: write it as `{role} <model> [effort]`"),
        };
        if let Some(effort) = effort.as_deref().filter(|e| !EFFORTS.contains(e)) {
            bail!(
                "{at}: unknown effort {effort:?}; use one of {}",
                EFFORTS.join(", ")
            );
        }
        let chosen = RoleModel {
            model: model.to_string(),
            effort,
        };
        if self.roles.insert(role.to_string(), chosen).is_some() {
            bail!("{at}: the role {role} is named twice; keep one line");
        }
        Ok(())
    }

    /// These models with the person's `choices` (role to model) over the file's lines.
    pub fn with_choices(mut self, choices: std::collections::BTreeMap<String, RoleModel>) -> Self {
        for (role, chosen) in choices {
            self.roles.insert(role.clone(), chosen);
            self.chosen_in_settings.push(role);
        }
        self
    }

    /// The most turns one session of the role may take: the file's `max-turns` line, or 80 for
    /// builders and 30 for reviewers. No session runs without a cap, so an agent going in
    /// circles can't spend the account's usage window.
    pub fn max_turns(&self, role: &str) -> u32 {
        self.max_turns
            .get(role)
            .copied()
            .unwrap_or(if matches!(role, "build" | "fix") {
                80
            } else {
                30
            })
    }

    /// The model line a role runs on: its own, or with no line of its own, for `arbiter` the
    /// `review` line and for `huolto-compare` the `survey` line.
    pub fn chosen(&self, role: &str) -> Option<&RoleModel> {
        self.roles.get(role).or_else(|| match role {
            "arbiter" => self.roles.get("review"),
            "huolto-compare" => self.roles.get("survey"),
            _ => None,
        })
    }

    /// The arguments Claude Code's sessions of a role get (`agent::claude_code::model_args`).
    #[cfg(test)]
    pub(in crate::mestari) fn args(&self, role: &str) -> Vec<String> {
        crate::mestari::agent::claude_code::model_args(self, role)
    }

    /// The `--fallback-model` a role gets: none for a role without a line (it runs on the
    /// account's default), and none for a role already on the fallback model, which Claude Code
    /// refuses.
    pub fn fallback_for(&self, role: &str) -> Option<&str> {
        let chosen = self.chosen(role)?;
        self.fallback.as_deref().filter(|f| *f != chosen.model)
    }
}
