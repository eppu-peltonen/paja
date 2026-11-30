//! What a step spent, and what the usage window looked like afterwards.
//!
//! The window: `claude -p --output-format stream-json --verbose` prints the account's rate-limit
//! state as `rate_limit_event` messages, whose `rate_limit_info` holds `status` (`allowed`,
//! `allowed_warning` or `rejected`) and `resetsAt` (epoch seconds) for the limit that binds now
//! (`rateLimitType`, such as `five_hour`), and `unifiedWindows`: each window by name, with its
//! `utilization` (the share used, 0 to 1), `resetsAt` and `status`. A top-level `utilization`
//! is read too, when there is one. `agent::fold_stream` reduces the stream to the final `result`
//! message and adds the latest event's `rate_limit_info` to it unless the result has one. Paja
//! records `status`, the used percent and the reset time on the step (`window_status`,
//! `window_used_percent`, `window_resets_at`; see [`window_of`] for which window's). A Claude Code
//! whose result has no `rate_limit_info` leaves all three `None`, and then nothing is held back:
//! the window is only ever judged on what was reported, and `paja run --check` warns while none of
//! the latest steps has a window.
//!
//! Every window the result names is kept too (`windows`: each one's used percent and reset time),
//! because the session (five-hour) and weekly (seven-day) windows are judged apart.
//!
//! Before a `build` or `fix` session, and before a new item is claimed, Mestari reads the latest
//! recorded state ([`window_nearly_used`]): a `rejected` status (the limit is hit), or a window
//! used at least its share. The `session-limit` setting sets the share for the session window
//! and `weekly-limit` the share for the weekly ones; unset, `window <percent>` and `window
//! weekly <percent>` in `.paja/models` on the default branch do, else 90 and 95. A warning
//! status alone holds nothing back: Claude Code warns well before a weekly window is full.

use super::*;

/// What one agent step spent, kept from the `claude -p` result. A field the result doesn't
/// have (an older Claude Code, a fake in tests) stays `None`: unknown, never zero.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct StepUsage {
    /// `build` or `review`.
    pub step: String,
    /// Which reviewer of the round (1 or 2), for a review.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewer: Option<u32>,
    /// The role's line in `.paja/models` (`build`, `fix`, `review` and so on).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// The model `.paja/models` asked for, or None for the account's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// What each model the session used spent, by model name (Claude Code's `modelUsage`).
    #[serde(default)]
    pub models: std::collections::BTreeMap<String, ModelUsage>,
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_input_tokens: Option<u64>,
    pub cache_creation_input_tokens: Option<u64>,
    /// Claude Code's estimate of the step's cost in US dollars.
    pub cost_usd: Option<f64>,
    pub num_turns: Option<u64>,
    pub duration_ms: Option<u64>,
    pub session_id: Option<String>,
    /// The step resumed an earlier session of the same run (a builder's fix round).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub resumed: bool,
    /// The `--fallback-model` the step was given, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback: Option<String>,
    /// The fallback model served part of the step: it spent something in `models`, so the role
    /// didn't run only on the model `.paja/models` chose for it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub fell_back: bool,
    /// The usage window's status as the step's result reported it (`allowed`, `allowed_warning`,
    /// `rejected`), if it reported one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_status: Option<String>,
    /// How much of the window was used, in percent, if the result said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_used_percent: Option<f64>,
    /// When the window resets, in milliseconds since the epoch, if the result said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_resets_at: Option<u64>,
    /// Each window the result named (`five_hour`, `seven_day` and so on), with its own share
    /// and reset time. Empty for a result that named none, and in steps recorded before it was
    /// kept.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub windows: std::collections::BTreeMap<String, WindowUse>,
}

/// One usage window's state as a step recorded it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WindowUse {
    /// The share used, in percent.
    pub used_percent: f64,
    /// When it resets, in milliseconds since the epoch.
    pub resets_at: u64,
}

/// The window lengths Paja tells apart: a session window lasts five hours, so one that resets
/// further out than this after the step is a weekly one.
const SESSION_SPAN_MS: u64 = 5 * 60 * 60 * 1000 + 10 * 60 * 1000;

/// A reset time Claude Code gave in epoch seconds or milliseconds, in milliseconds.
fn as_ms(n: u64) -> u64 {
    if n < 100_000_000_000 {
        n * 1000
    } else {
        n
    }
}

/// Every window `info` names under `unifiedWindows` that has a share and a reset time, by name.
/// With none, a top-level `utilization` and `resetsAt` count as one window, named by
/// `rateLimitType` (or `window`).
pub fn windows_of(info: &Value) -> std::collections::BTreeMap<String, WindowUse> {
    let read = |w: &Value| {
        Some(WindowUse {
            used_percent: w["utilization"].as_f64()? * 100.0,
            resets_at: as_ms(w["resetsAt"].as_u64()?),
        })
    };
    let mut windows: std::collections::BTreeMap<String, WindowUse> = info["unifiedWindows"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(name, w)| Some((name.clone(), read(w)?)))
        .collect();
    if windows.is_empty() {
        if let Some(window) = read(info) {
            let name = info["rateLimitType"].as_str().unwrap_or("window");
            windows.insert(name.to_string(), window);
        }
    }
    windows
}

/// The status, used percent and reset time (milliseconds since the epoch) a `rate_limit_info`
/// reports. The status is the top-level one, the limit that binds now. The used share is the
/// top-level `utilization` when there is one. Otherwise it comes from `unifiedWindows`: while the
/// status is a warning (or rejected), the binding window's (`rateLimitType`), with the top-level
/// reset time (or, without one, the binding window's own); else the fullest window's, with its
/// own reset time. These are what `paja run --check` shows; holds read the reset time
/// only for a `rejected` status, and the share only for a step recorded before each window was
/// kept ([`windows_of`] serves the rest). Every window counts, whichever model it is for, and
/// `isUsingOverage` (extra usage that keeps work going past a full window) is not read: both err
/// on holding back.
pub fn window_of(info: &Value) -> (Option<String>, Option<f64>, Option<u64>) {
    let status = info["status"].as_str().map(str::to_string);
    let top_reset = info["resetsAt"].as_u64().map(as_ms);
    if let Some(used) = info["utilization"].as_f64() {
        return (status, Some(used * 100.0), top_reset);
    }
    let windows = info["unifiedWindows"].as_object();
    let warned = status
        .as_deref()
        .is_some_and(|s| s.contains("warning") || s == "rejected");
    let binding = info["rateLimitType"]
        .as_str()
        .and_then(|kind| windows?.get(kind));
    if warned || windows.is_none() {
        let used = binding.and_then(|w| w["utilization"].as_f64());
        let resets = top_reset.or_else(|| binding.and_then(|w| w["resetsAt"].as_u64()).map(as_ms));
        return (status, used.map(|u| u * 100.0), resets);
    }
    // Only a window with its own reset time: another window's would end the hold too early.
    let fullest = windows
        .into_iter()
        .flat_map(|w| w.values())
        .filter_map(|w| Some((w["utilization"].as_f64()?, w["resetsAt"].as_u64()?)))
        .max_by(|a, b| a.0.total_cmp(&b.0));
    match fullest {
        Some((used, resets)) => (status, Some(used * 100.0), Some(as_ms(resets))),
        None => (status, None, top_reset),
    }
}

impl StepUsage {
    /// Whether the step's result reported the usage window at all.
    pub fn reports_window(&self) -> bool {
        self.window_status.is_some()
            || self.window_used_percent.is_some()
            || self.window_resets_at.is_some()
    }

    /// The agent steps the log's `run.round` events recorded, oldest first.
    pub fn recorded(events: &[crate::events::Event]) -> impl Iterator<Item = StepUsage> + '_ {
        events
            .iter()
            .filter(|e| e.kind == EV_ROUND)
            .filter_map(|e| e.data["steps"].as_array())
            .flatten()
            .filter_map(|s| serde_json::from_value::<StepUsage>(s.clone()).ok())
    }
}

/// Why the next build is held back: the window that is (nearly) used up and when it resets.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct WindowHold {
    /// When the hold ends, in milliseconds since the epoch.
    pub resets_at: u64,
    /// What holds it, for the person: `the weekly usage window is 96% used`.
    pub why: String,
    /// Claude Code's own limit holds it (a `rejected` status), not a share Paja chose.
    pub rejected: bool,
}

/// The shares the settings or `.paja/models` set: from these, a window counts as nearly used up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowShares {
    /// The session (five-hour) window's share, in percent.
    pub session: u32,
    /// A weekly (seven-day) window's share, in percent.
    pub weekly: u32,
}

/// Whether the latest step that reported the window says the next build should wait, and until
/// when: its status was `rejected` (the limit is hit) with a reset time still ahead, or a window
/// is used at least its share (the session's for a five-hour window, the weekly one's for a
/// seven-day window; a window of another name is a session window when it resets within about
/// five hours of the step) and resets after `now_ms`. With several, the hold lasts until the
/// latest of them resets. A warning status alone holds nothing back, and a state that has
/// already reset, or that has no reset time, never does.
pub fn window_nearly_used(
    events: &[crate::events::Event],
    now_ms: u64,
    shares: WindowShares,
) -> Option<WindowHold> {
    let (recorded_at, latest) = window_steps(events)
        .filter(|(_, s)| s.reports_window())
        .last()?;
    if latest.window_status.as_deref() == Some("rejected") {
        if let Some(resets_at) = latest.window_resets_at.filter(|&r| r > now_ms) {
            return Some(WindowHold {
                resets_at,
                why: super::REJECTED_WHY.to_string(),
                rejected: true,
            });
        }
    }
    // A step recorded before each window was kept has only the one it judged.
    let windows = if latest.windows.is_empty() {
        match (latest.window_used_percent, latest.window_resets_at) {
            (Some(used_percent), Some(resets_at)) => [(
                String::new(),
                WindowUse {
                    used_percent,
                    resets_at,
                },
            )]
            .into_iter()
            .collect(),
            _ => std::collections::BTreeMap::new(),
        }
    } else {
        latest.windows
    };
    windows
        .into_iter()
        .filter(|(_, w)| w.resets_at > now_ms)
        .filter_map(|(name, w)| {
            let session = window_is_session(&name, w.resets_at, recorded_at);
            let (share, kind) = if session {
                (shares.session, "session")
            } else {
                (shares.weekly, "weekly")
            };
            (w.used_percent >= f64::from(share)).then(|| WindowHold {
                resets_at: w.resets_at,
                why: format!(
                    "the {kind} usage window is {:.0}% used (Paja stops at {share}%; changing \
                     the {kind} limit in Paja Desk's Settings, or `paja settings set {kind}-limit \
                     <percent>`, releases this hold)",
                    w.used_percent
                ),
                rejected: false,
            })
        })
        .max_by_key(|hold| hold.resets_at)
}

/// Whether a window a step recorded at `recorded_at` is a session (five-hour) window rather than
/// a weekly one: by its name, else a window that resets within about five hours of the step.
pub(super) fn window_is_session(name: &str, resets_at: u64, recorded_at: u64) -> bool {
    if name.contains("five_hour") {
        true
    } else if name.contains("seven_day") {
        false
    } else {
        resets_at <= recorded_at.saturating_add(SESSION_SPAN_MS)
    }
}

/// The steps that may report the window, oldest first, each with when it was recorded: the
/// agent steps of `run.round` events and the usage checks of `usage.checked` events.
pub(super) fn window_steps(
    events: &[crate::events::Event],
) -> impl Iterator<Item = (u64, StepUsage)> + '_ {
    events.iter().flat_map(|e| {
        let steps: Vec<&Value> = match e.kind.as_str() {
            EV_ROUND => e.data["steps"].as_array().into_iter().flatten().collect(),
            // A failed check's step (a refusal without a reset time) is no reading.
            EV_USAGE_CHECKED if e.data["error"].is_null() => vec![&e.data["step"]],
            _ => Vec::new(),
        };
        steps
            .into_iter()
            .filter_map(|s| serde_json::from_value::<StepUsage>(s.clone()).ok())
            .map(move |s| (e.ts_ms, s))
            .collect::<Vec<_>>()
    })
}

/// A usage check was made: `{step, held, resets_at, why}` when Claude Code reported the window
/// (`step` is the check's [`StepUsage`], `held` whether the window holds builds back by the
/// shares of the moment, and `resets_at` and `why` the hold), or `{error}` when it couldn't
/// be read.
pub const EV_USAGE_CHECKED: &str = "usage.checked";

/// How often a pool that a usage window holds back checks the window again: a window can be
/// reset early, and only a session tells Paja so.
pub const USAGE_CHECK_EVERY_MS: u64 = 30 * 60 * 1000;

/// What a usage check found, as `paja pool check-usage` prints it.
#[derive(Debug, Clone, Serialize)]
pub struct UsageCheck {
    /// When it was made, in milliseconds since the epoch.
    pub checked_ms: u64,
    /// Claude Code's status for the limit that binds now (`allowed`, `allowed_warning`,
    /// `rejected`).
    pub status: Option<String>,
    /// Each window it named, with its used percent and reset time.
    pub windows: std::collections::BTreeMap<String, WindowUse>,
    /// What still holds new builds back, if anything; None releases a hold the log has.
    pub hold: Option<WindowHold>,
    /// What it spent, in US dollars (Claude Code's estimate).
    pub cost_usd: Option<f64>,
}

/// Check the account's usage window now with one tiny Claude Code session (see
/// [`agent::usage_check_result`]), judged by `shares`, and record it as `usage.checked`. A
/// check that finds no window over its share releases the holds recorded before it, so a
/// window reset early (or a share raised) lets work go on before the recorded reset time. A
/// check that fails is recorded with its error, and releases nothing; so is one Claude Code
/// refused at its own limit without a reset time ahead, which holds but can't say until when.
/// It runs in the sandbox this thread uses, if any (see [`agent::usage_check_result`]).
pub fn check_usage(home: &Home, shares: WindowShares) -> Result<UsageCheck> {
    let result = match agent::usage_check_result(&home.envs_dir()) {
        Ok(result) => result,
        Err(err) => {
            record_check(home, json!({ "error": format!("{err:#}") }))?;
            return Err(err);
        }
    };
    let step = StepUsage::from_result(
        "usage-check",
        None,
        &Models::default(),
        "usage-check",
        &result,
    );
    if !step.reports_window() {
        let err = anyhow!(
            "Claude Code's result reported no usage window, so Paja can't tell how much is \
             used; run `{} update`. Signed in with an API key or through a cloud provider \
             there is no window, and nothing is ever paused on one",
            agent::claude_program()
        );
        record_check(
            home,
            json!({ "error": format!("{err:#}"), "step": step.clone() }),
        )?;
        return Err(err);
    }
    let now = crate::events::now_ms();
    let probe = crate::events::Event {
        v: 1,
        seq: 0,
        ts_ms: now,
        kind: EV_USAGE_CHECKED.to_string(),
        data: json!({ "step": step }),
    };
    let hold = window_nearly_used(std::slice::from_ref(&probe), now, shares);
    // Refused at Claude Code's own limit (which needn't be one of the windows it names) is
    // never "allows work", even when no reset time ahead makes it a hold.
    let refused = step.window_status.as_deref() == Some("rejected")
        || result["api_error_status"].as_u64() == Some(429);
    if hold.is_none() && refused {
        let err = anyhow!(
            "Claude Code refused the usage check at its usage limit and gave no reset time \
             ahead, so the usage pause stays; Paja checks again in {} minutes",
            USAGE_CHECK_EVERY_MS / 60_000
        );
        record_check(home, json!({ "error": format!("{err:#}"), "step": step }))?;
        return Err(err);
    }
    let mut data = json!({ "step": step, "held": hold.is_some() });
    if let Some(hold) = &hold {
        data["resets_at"] = json!(hold.resets_at);
        data["why"] = json!(hold.why);
        // Refused by Claude Code itself, a changed share doesn't release it either.
        data["rejected"] = json!(hold.rejected || refused);
    }
    record_check(home, data)?;
    Ok(UsageCheck {
        checked_ms: now,
        status: step.window_status.clone(),
        windows: step.windows.clone(),
        hold,
        cost_usd: step.cost_usd,
    })
}

fn record_check(home: &Home, data: Value) -> Result<()> {
    let lock = home.lock()?;
    home.events().append(&lock, EV_USAGE_CHECKED, data)?;
    Ok(())
}

/// The seq of the latest usage check that found nothing holding builds back, if any: holds
/// recorded before it are released.
pub fn cleared_at(events: &[crate::events::Event]) -> Option<u64> {
    events
        .iter()
        .rev()
        .find(|e| e.kind == EV_USAGE_CHECKED && e.data["held"] == false)
        .map(|e| e.seq)
}

/// Whether a paused pool should check the window again: no usage check or step that reported
/// the window (a failed check included) was recorded in the last [`USAGE_CHECK_EVERY_MS`].
pub fn usage_check_due(events: &[crate::events::Event], now_ms: u64) -> bool {
    let latest = events
        .iter()
        .rev()
        .find(|e| {
            e.kind == EV_USAGE_CHECKED
                || e.kind == EV_ROUND
                    && e.data["steps"].as_array().is_some_and(|steps| {
                        steps.iter().any(|s| {
                            serde_json::from_value::<StepUsage>(s.clone())
                                .is_ok_and(|s| s.reports_window())
                        })
                    })
        })
        .map(|e| e.ts_ms);
    latest.is_none_or(|at| now_ms.saturating_sub(at) >= USAGE_CHECK_EVERY_MS)
}

/// What a running agent step spent so far, recorded while it runs so the person sees it grow:
/// `{repo, number, round, role, reviewer, call, input_tokens, output_tokens,
/// cache_read_input_tokens, cache_creation_input_tokens, cost_usd, done}`. `call` names one
/// `claude` session of the step (a step can start more than one, as a fresh build after a resume
/// that failed); each event holds that session's totals so far, so a later one replaces an
/// earlier one of the same call. `cost_usd` is null until the session ends: Claude Code says
/// what it cost only in its result, and not even then for a resumed session, whose result counts
/// the earlier rounds too. The figures are replaced by the round's own once `run.round` records
/// it. Not a `run.` event, so the activity Desk streams doesn't fill up with them.
pub const EV_USAGE_LIVE: &str = "usage.live";

/// How often a running agent step's spend is recorded, when it changed.
pub const LIVE_EVERY: std::time::Duration = std::time::Duration::from_secs(30);

/// How long a figure recorded while a session runs waits for the home lock before it is skipped.
const LIVE_LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// The token counts of a running session, added up from the `assistant` messages of its
/// `stream-json` output as they come. Claude Code prints one message for each part of a model
/// reply, all with the reply's id and its usage so far, so each reply counts once, at the latest
/// figures it printed.
#[derive(Debug, Default)]
pub(super) struct LiveTally {
    /// The end of the output that isn't a whole line yet.
    partial: Vec<u8>,
    /// Each reply's input, output, cache read and cache creation tokens, by id.
    replies: std::collections::BTreeMap<String, [u64; 4]>,
    /// Replies that came without an id, added as they came.
    unnamed: [u64; 4],
}

impl LiveTally {
    /// Read the next bytes of the output.
    pub(super) fn feed(&mut self, bytes: &[u8]) {
        self.partial.extend_from_slice(bytes);
        let Some(end) = self.partial.iter().rposition(|b| *b == b'\n') else {
            return;
        };
        let lines: Vec<u8> = self.partial.drain(..=end).collect();
        for line in String::from_utf8_lossy(&lines).lines() {
            let Ok(message) = serde_json::from_str::<Value>(line) else {
                continue;
            };
            if message["type"] != "assistant" {
                continue;
            }
            let usage = &message["message"]["usage"];
            if !usage.is_object() {
                continue;
            }
            let counts = [
                "input_tokens",
                "output_tokens",
                "cache_read_input_tokens",
                "cache_creation_input_tokens",
            ]
            .map(|key| usage[key].as_u64().unwrap_or(0));
            match message["message"]["id"].as_str() {
                Some(id) => {
                    let kept = self.replies.entry(id.to_string()).or_default();
                    for (kept, now) in kept.iter_mut().zip(counts) {
                        *kept = (*kept).max(now);
                    }
                }
                None => {
                    for (kept, now) in self.unnamed.iter_mut().zip(counts) {
                        *kept += now;
                    }
                }
            }
        }
    }

    /// The input, output, cache read and cache creation tokens so far.
    pub(super) fn counts(&self) -> [u64; 4] {
        self.replies
            .values()
            .chain(std::iter::once(&self.unnamed))
            .fold([0; 4], |mut sum, reply| {
                for (sum, n) in sum.iter_mut().zip(reply) {
                    *sum += n;
                }
                sum
            })
    }
}

/// The step of an item's run an agent belongs to, as [`EV_USAGE_LIVE`] records it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct LiveStep {
    pub repo: String,
    pub number: u64,
    pub round: u32,
    pub role: String,
    pub reviewer: Option<u32>,
}

/// Record what the session `call` of `step` spent so far.
pub(super) fn record_live(
    home: &Home,
    step: &LiveStep,
    call: &str,
    counts: [u64; 4],
    cost_usd: Option<f64>,
    done: bool,
) -> Result<()> {
    let [input, output, cache_read, cache_creation] = counts;
    // A figure on the way is only for show: written when the lock comes soon, else skipped, so
    // the step's wait (and a stop the person asks for) never waits long on it. The session's
    // final figures wait as any write does.
    let lock = if done {
        home.lock()?
    } else {
        home.lock_within(LIVE_LOCK_WAIT)?
    };
    home.events().append(
        &lock,
        EV_USAGE_LIVE,
        json!({
            "repo": step.repo, "number": step.number, "round": step.round, "role": step.role,
            "reviewer": step.reviewer, "call": call,
            "input_tokens": input, "output_tokens": output,
            "cache_read_input_tokens": cache_read, "cache_creation_input_tokens": cache_creation,
            "cost_usd": cost_usd, "done": done,
        }),
    )?;
    Ok(())
}

/// What an item's agent sessions spent, as [`EV_USAGE_LIVE`] recorded it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct LiveSpend {
    /// Input, output and cache tokens.
    pub tokens: u64,
    /// What the sessions that said so cost, in US dollars.
    pub cost_usd: f64,
    /// The tokens of sessions whose cost isn't known yet (still running, or resumed).
    pub uncosted_tokens: u64,
}

/// What `repo`'s item `number` spent in agent sessions recorded live after the event `after`
/// (its latest `run.round`, or the start of its worker): each session's latest figures added up.
pub fn live_spend(
    events: &[crate::events::Event],
    repo: &str,
    number: u64,
    after: u64,
) -> LiveSpend {
    let mut calls: std::collections::BTreeMap<&str, &Value> = std::collections::BTreeMap::new();
    for e in events.iter().filter(|e| {
        e.seq > after
            && e.kind == EV_USAGE_LIVE
            && e.data["repo"] == repo
            && e.data["number"] == number
    }) {
        if let Some(call) = e.data["call"].as_str() {
            calls.insert(call, &e.data);
        }
    }
    let mut spend = LiveSpend::default();
    for data in calls.values() {
        let tokens = [
            "input_tokens",
            "output_tokens",
            "cache_read_input_tokens",
            "cache_creation_input_tokens",
        ]
        .iter()
        .filter_map(|key| data[key].as_u64())
        .sum::<u64>();
        spend.tokens += tokens;
        match data["cost_usd"].as_f64() {
            Some(cost) => spend.cost_usd += cost,
            None => spend.uncosted_tokens += tokens,
        }
    }
    spend
}

/// The window shares a run of `repo` (named `name`) would judge by now: the settings, else
/// `.paja/models` on the default branch's tip `base`, else 90% and 95%.
pub fn shares_on(home: &Home, name: &str, repo: &Path, base: &str) -> Result<WindowShares> {
    let branch = RepoSettings::read(repo)?.branch;
    let models = models_on(home, name, repo, base, &branch)?;
    let events = home.events().read_all()?;
    Ok(models.window_shares(&crate::settings::Settings::from_events(&events)))
}

/// Whether `fallback` spent anything in a step's `models`. Claude Code names models by their
/// full id, so an alias such as `sonnet` matches any id that contains it.
pub(super) fn served_by(
    models: &std::collections::BTreeMap<String, ModelUsage>,
    fallback: &str,
) -> bool {
    models.iter().any(|(name, used)| {
        name.contains(fallback)
            && (used.output_tokens.is_some_and(|n| n > 0) || used.cost_usd.is_some_and(|c| c > 0.0))
    })
}

/// One model's share of a step, from Claude Code's `modelUsage`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ModelUsage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub cache_read_input_tokens: Option<u64>,
    pub cache_creation_input_tokens: Option<u64>,
    pub cost_usd: Option<f64>,
}

impl StepUsage {
    /// This step's own share of a resumed session. Claude Code reports `total_cost_usd` and
    /// `modelUsage` for the whole session so far, so the earlier result's values come off;
    /// `usage` already counts only this run.
    pub fn since(&self, earlier: &StepUsage) -> Self {
        fn less<T: std::ops::Sub<Output = T> + PartialOrd + Copy>(
            now: Option<T>,
            before: Option<T>,
        ) -> Option<T> {
            match (now, before) {
                (Some(now), Some(before)) if now >= before => Some(now - before),
                // Unknown, or a total that went down: say unknown, never guess.
                (Some(_), Some(_)) | (Some(_), None) | (None, _) => None,
            }
        }
        let mut step = self.clone();
        step.cost_usd = less(self.cost_usd, earlier.cost_usd);
        for (name, used) in &mut step.models {
            let before = earlier.models.get(name).cloned().unwrap_or(ModelUsage {
                input_tokens: Some(0),
                output_tokens: Some(0),
                cache_read_input_tokens: Some(0),
                cache_creation_input_tokens: Some(0),
                cost_usd: Some(0.0),
            });
            used.input_tokens = less(used.input_tokens, before.input_tokens);
            used.output_tokens = less(used.output_tokens, before.output_tokens);
            used.cache_read_input_tokens =
                less(used.cache_read_input_tokens, before.cache_read_input_tokens);
            used.cache_creation_input_tokens = less(
                used.cache_creation_input_tokens,
                before.cache_creation_input_tokens,
            );
            used.cost_usd = less(used.cost_usd, before.cost_usd);
        }
        step.resumed = true;
        // Judged on this step's own share: an earlier round's fallback doesn't carry over.
        step.fell_back = step
            .fallback
            .as_deref()
            .is_some_and(|f| served_by(&step.models, f));
        step
    }

    /// Read the usage fields from a `claude -p` JSON result.
    pub fn from_result(
        step: &str,
        reviewer: Option<u32>,
        chosen: &Models,
        role: &str,
        result: &Value,
    ) -> Self {
        let usage = &result["usage"];
        let models = result["modelUsage"]
            .as_object()
            .map(|models| {
                models
                    .iter()
                    .map(|(name, m)| {
                        let used = ModelUsage {
                            input_tokens: m["inputTokens"].as_u64(),
                            output_tokens: m["outputTokens"].as_u64(),
                            cache_read_input_tokens: m["cacheReadInputTokens"].as_u64(),
                            cache_creation_input_tokens: m["cacheCreationInputTokens"].as_u64(),
                            cost_usd: m["costUSD"].as_f64(),
                        };
                        (name.clone(), used)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let fallback = chosen.fallback_for(role).map(str::to_string);
        // The window, if the result reports it: see the module doc comment.
        let (window_status, window_used_percent, window_resets_at) =
            window_of(&result["rate_limit_info"]);
        StepUsage {
            windows: windows_of(&result["rate_limit_info"]),
            window_status,
            window_used_percent,
            window_resets_at,
            step: step.to_string(),
            reviewer,
            role: Some(role.to_string()),
            model: chosen.chosen(role).map(|m| m.model.clone()),
            input_tokens: usage["input_tokens"].as_u64(),
            output_tokens: usage["output_tokens"].as_u64(),
            cache_read_input_tokens: usage["cache_read_input_tokens"].as_u64(),
            cache_creation_input_tokens: usage["cache_creation_input_tokens"].as_u64(),
            cost_usd: result["total_cost_usd"].as_f64(),
            num_turns: result["num_turns"].as_u64(),
            duration_ms: result["duration_ms"].as_u64(),
            session_id: result["session_id"].as_str().map(str::to_string),
            resumed: false,
            fell_back: fallback.as_deref().is_some_and(|f| served_by(&models, f)),
            fallback,
            models,
        }
    }
}

/// What the recorded `run.round` steps of `session` add up to, or None when none was recorded
/// (a session that was killed before its result) or a figure is unknown.
pub(super) fn recorded_totals(
    events: &[crate::events::Event],
    repo: &str,
    number: u64,
    session: &str,
) -> Option<StepUsage> {
    fn plus<T: std::ops::Add<Output = T>>(a: Option<T>, b: Option<T>) -> Option<T> {
        Some(a? + b?)
    }
    let mut total: Option<StepUsage> = None;
    for event in crate::jono::item_events(events, repo, number).filter(|e| e.kind == EV_ROUND) {
        let Some(steps) = event.data["steps"].as_array() else {
            continue;
        };
        for step in steps {
            let Ok(step) = serde_json::from_value::<StepUsage>(step.clone()) else {
                continue;
            };
            if step.step != "build" || step.session_id.as_deref() != Some(session) {
                continue;
            }
            total = Some(match total {
                None => step,
                Some(mut sum) => {
                    sum.cost_usd = plus(sum.cost_usd, step.cost_usd);
                    for (name, used) in step.models {
                        let slot = sum.models.entry(name).or_insert_with(|| ModelUsage {
                            input_tokens: Some(0),
                            output_tokens: Some(0),
                            cache_read_input_tokens: Some(0),
                            cache_creation_input_tokens: Some(0),
                            cost_usd: Some(0.0),
                        });
                        slot.input_tokens = plus(slot.input_tokens, used.input_tokens);
                        slot.output_tokens = plus(slot.output_tokens, used.output_tokens);
                        slot.cache_read_input_tokens =
                            plus(slot.cache_read_input_tokens, used.cache_read_input_tokens);
                        slot.cache_creation_input_tokens = plus(
                            slot.cache_creation_input_tokens,
                            used.cache_creation_input_tokens,
                        );
                        slot.cost_usd = plus(slot.cost_usd, used.cost_usd);
                    }
                    sum
                }
            });
        }
    }
    total.map(|mut sum| {
        sum.session_id = Some(session.to_string());
        sum
    })
}

#[cfg(test)]
mod tests {
    use super::{EV_ROUND, EV_USAGE_CHECKED};
    use crate::events::Event;
    use serde_json::json;

    fn at(seq: u64, ts_ms: u64, kind: &str, data: serde_json::Value) -> Event {
        Event {
            v: 1,
            seq,
            ts_ms,
            kind: kind.to_string(),
            data,
        }
    }

    fn weekly(used: f64) -> serde_json::Value {
        json!({"step": "build", "window_status": "allowed",
            "windows": {"seven_day": {"used_percent": used, "resets_at": 900_000_000}}})
    }

    #[test]
    fn a_running_sessions_tokens_count_each_reply_once_at_its_latest_figures() {
        let reply = |id: Option<&str>, input: u64, output: u64| {
            let mut message = json!({"type": "assistant", "message": {"usage": {
                "input_tokens": input, "output_tokens": output,
                "cache_read_input_tokens": 100, "cache_creation_input_tokens": 1}}});
            if let Some(id) = id {
                message["message"]["id"] = json!(id);
            }
            format!("{message}\n")
        };
        let mut tally = super::LiveTally::default();
        let first = reply(Some("m-1"), 5, 1);
        // A line split across two reads counts once it is whole.
        let (head, tail) = first.split_at(20);
        tally.feed(head.as_bytes());
        assert_eq!(tally.counts(), [0; 4]);
        tally.feed(tail.as_bytes());
        assert_eq!(tally.counts(), [5, 1, 100, 1]);
        // The same reply again, further on: its latest figures, not both.
        tally.feed(reply(Some("m-1"), 5, 40).as_bytes());
        tally.feed(b"{\"type\": \"user\"}\nnot json\n");
        tally.feed(reply(Some("m-2"), 2, 3).as_bytes());
        tally.feed(reply(None, 1, 1).as_bytes());
        tally.feed(reply(None, 1, 1).as_bytes());
        assert_eq!(tally.counts(), [9, 45, 400, 4]);
    }

    #[test]
    fn live_spend_adds_each_sessions_latest_figures_after_the_given_event() {
        let live = |seq, number, call: &str, n: u64, cost: Option<f64>| {
            at(
                seq,
                0,
                super::EV_USAGE_LIVE,
                json!({"repo": "acme/app", "number": number, "call": call,
                       "input_tokens": n, "output_tokens": 0, "cache_read_input_tokens": 0,
                       "cache_creation_input_tokens": 0, "cost_usd": cost}),
            )
        };
        let events = [
            live(1, 4, "a", 50, Some(1.0)),
            live(2, 4, "b", 1, None),
            live(3, 4, "b", 7, None),
            live(4, 4, "c", 3, Some(0.25)),
            live(5, 5, "d", 1000, None),
        ];
        let spend = super::live_spend(&events, "acme/app", 4, 1);
        assert_eq!(spend.tokens, 10);
        assert_eq!(spend.uncosted_tokens, 7);
        assert!((spend.cost_usd - 0.25).abs() < 1e-9);
        assert_eq!(
            super::live_spend(&events, "other/app", 4, 0),
            super::LiveSpend::default()
        );
    }

    #[test]
    fn a_usage_check_is_the_latest_reading_of_the_window_and_clears_older_holds() {
        let shares = super::WindowShares {
            session: 90,
            weekly: 95,
        };
        let round = at(1, 1_000, EV_ROUND, json!({"steps": [weekly(97.0)]}));
        let held = super::window_nearly_used(std::slice::from_ref(&round), 2_000, shares);
        assert!(held.is_some_and(|h| h.why.contains("97% used")));
        // A later check read 1%: the window is judged on it.
        let check = at(
            2,
            3_000,
            EV_USAGE_CHECKED,
            json!({"step": weekly(1.0), "held": false}),
        );
        let events = [round.clone(), check];
        assert_eq!(super::window_nearly_used(&events, 4_000, shares), None);
        assert_eq!(super::cleared_at(&events), Some(2));
        // A failed check reads nothing and clears nothing.
        let failed = at(2, 3_000, EV_USAGE_CHECKED, json!({"error": "no result"}));
        let events = [round, failed];
        assert!(super::window_nearly_used(&events, 4_000, shares).is_some());
        assert_eq!(super::cleared_at(&events), None);
    }

    #[test]
    fn a_usage_check_is_due_once_the_latest_reading_is_half_an_hour_old() {
        let every = super::USAGE_CHECK_EVERY_MS;
        assert!(super::usage_check_due(&[], 0));
        let round = at(1, 1_000, EV_ROUND, json!({"steps": [weekly(97.0)]}));
        assert!(!super::usage_check_due(
            std::slice::from_ref(&round),
            1_000 + every - 1
        ));
        assert!(super::usage_check_due(
            std::slice::from_ref(&round),
            1_000 + every
        ));
        // A round whose steps reported no window isn't a reading; a failed check counts, so
        // the next waits its turn.
        let blind = at(2, 5_000, EV_ROUND, json!({"steps": [{"step": "build"}]}));
        assert!(super::usage_check_due(
            &[round.clone(), blind],
            1_000 + every
        ));
        let failed = at(3, 5_000, EV_USAGE_CHECKED, json!({"error": "no result"}));
        assert!(!super::usage_check_due(&[round, failed], 1_000 + every));
    }

    #[test]
    fn the_example_models_file_for_a_smaller_plan_parses() {
        let text = include_str!("../../../../docs/usage-models.example");
        let models = super::Models::parse(text).unwrap();
        assert_eq!(models.roles["build"].model, "sonnet");
        assert_eq!(models.roles["fix"].model, "haiku");
        assert_eq!(models.max_turns["build"], 50);
        let none = crate::settings::Settings::default();
        assert_eq!(models.window_shares(&none).session, 80);
        assert_eq!(models.window_shares(&none).weekly, 90);
    }

    #[test]
    fn the_window_is_read_from_the_unified_windows_claude_code_reports() {
        use super::window_of;
        use serde_json::json;
        // The shape a current Claude Code prints: no top-level utilization.
        let info = |status: &str, five: f64, seven: f64| {
            json!({"status": status, "resetsAt": 1_000, "rateLimitType": "five_hour",
                "isUsingOverage": false, "unifiedWindows": {
                    "five_hour": {"utilization": five, "resetsAt": 1_000, "status": status},
                    "seven_day": {"utilization": seven, "resetsAt": 9_000, "status": "allowed"}}})
        };
        let percent = |u: f64| Some(u * 100.0);
        // Allowed: the fullest window, with its own reset time.
        assert_eq!(
            window_of(&info("allowed", 0.66, 0.43)),
            (Some("allowed".into()), percent(0.66), Some(1_000_000))
        );
        assert_eq!(
            window_of(&info("allowed", 0.2, 0.95)),
            (Some("allowed".into()), percent(0.95), Some(9_000_000))
        );
        // A warning: the binding window, until the binding limit resets.
        assert_eq!(
            window_of(&info("allowed_warning", 0.91, 0.95)),
            (
                Some("allowed_warning".into()),
                percent(0.91),
                Some(1_000_000)
            )
        );
        // A top-level utilization is read as it is; a bare status keeps its reset time.
        assert_eq!(
            window_of(&json!({"status": "allowed", "utilization": 0.5, "resetsAt": 2})),
            (Some("allowed".into()), Some(50.0), Some(2_000))
        );
        assert_eq!(
            window_of(&json!({"status": "rejected", "resetsAt": 3})),
            (Some("rejected".into()), None, Some(3_000))
        );
        assert_eq!(window_of(&serde_json::Value::Null), (None, None, None));
        // A warning with no top-level reset waits for the binding window's own.
        let warned = json!({"status": "allowed_warning", "rateLimitType": "five_hour",
            "unifiedWindows": {"five_hour": {"utilization": 0.9, "resetsAt": 4}}});
        assert_eq!(window_of(&warned).2, Some(4_000));
        // A window with no reset time of its own is passed over for the fullest that has one.
        let unknown = json!({"status": "allowed", "resetsAt": 1, "unifiedWindows": {
            "five_hour": {"utilization": 0.3, "resetsAt": 1},
            "other": {"utilization": 0.99}}});
        assert_eq!(
            window_of(&unknown),
            (Some("allowed".into()), percent(0.3), Some(1_000))
        );
    }

    #[test]
    fn the_latest_reported_window_decides_whether_it_is_nearly_used() {
        use super::{window_nearly_used, Models, StepUsage, WindowShares};
        let none = Models::default();
        let shares = WindowShares {
            session: 90,
            weekly: 95,
        };
        let hour = 3_600_000u64;
        let now = 10 * hour;
        let step = |info: serde_json::Value| {
            let result = serde_json::json!({ "rate_limit_info": info });
            let step = StepUsage::from_result("build", None, &none, "build", &result);
            crate::events::Event {
                v: 1,
                seq: 1,
                ts_ms: now,
                kind: super::EV_ROUND.to_string(),
                data: serde_json::json!({ "steps": [step] }),
            }
        };
        let hold = |events: &[crate::events::Event], at: u64, shares: WindowShares| {
            window_nearly_used(events, at, shares).map(|h| h.resets_at)
        };
        let secs = |ms: u64| ms / 1000;
        // A warning alone holds nothing back, whatever window it is for.
        let warned = step(serde_json::json!({"status": "allowed_warning",
            "resetsAt": secs(now + hour)}));
        assert_eq!(hold(std::slice::from_ref(&warned), now, shares), None);
        // A rejected status is the limit itself: it holds until its reset.
        let rejected = step(serde_json::json!({"status": "rejected",
            "resetsAt": secs(now + 50 * hour)}));
        assert_eq!(
            hold(std::slice::from_ref(&rejected), now, shares),
            Some(now + 50 * hour)
        );
        assert_eq!(
            window_nearly_used(std::slice::from_ref(&rejected), now, shares).map(|h| h.why),
            Some("Claude Code's usage limit is reached".to_string())
        );
        // A top-level share that resets within five hours is the session window's: 90%.
        let used = step(serde_json::json!({"status": "allowed", "utilization": 0.91,
            "resetsAt": secs(now + hour)}));
        let used_only = std::slice::from_ref(&used);
        assert_eq!(hold(used_only, now, shares), Some(now + hour));
        let stricter = WindowShares {
            session: 95,
            ..shares
        };
        assert_eq!(hold(used_only, now, stricter), None);
        assert_eq!(hold(used_only, now + 2 * hour, shares), None);
        // One that resets days out is a weekly window's: 95%.
        let weekly = |used: f64| {
            step(
                serde_json::json!({"status": "allowed_warning", "utilization": used,
                "resetsAt": secs(now + 72 * hour)}),
            )
        };
        assert_eq!(hold(&[weekly(0.84)], now, shares), None);
        assert_eq!(hold(&[weekly(0.93)], now, shares), None);
        assert_eq!(hold(&[weekly(0.96)], now, shares), Some(now + 72 * hour));
        // Named windows are judged each by its own share; the later reset ends the hold.
        let named = |five: f64, seven: f64| {
            step(
                serde_json::json!({"status": "allowed", "rateLimitType": "five_hour",
                "resetsAt": secs(now + hour), "unifiedWindows": {
                    "five_hour": {"utilization": five, "resetsAt": secs(now + hour)},
                    "seven_day": {"utilization": seven, "resetsAt": secs(now + 72 * hour)}}}),
            )
        };
        assert_eq!(hold(&[named(0.2, 0.84)], now, shares), None);
        assert_eq!(hold(&[named(0.92, 0.84)], now, shares), Some(now + hour));
        assert_eq!(
            hold(&[named(0.2, 0.95)], now, shares),
            Some(now + 72 * hour)
        );
        assert_eq!(
            hold(&[named(0.92, 0.97)], now, shares),
            Some(now + 72 * hour)
        );
        let why = window_nearly_used(&[named(0.2, 0.96)], now, shares)
            .unwrap()
            .why;
        assert_eq!(
            why,
            "the weekly usage window is 96% used (Paja stops at 95%; changing the weekly limit in \
             Paja Desk's Settings, or `paja settings set weekly-limit <percent>`, releases this \
             hold)"
        );
        // Without a reset time, or with nothing reported, nothing is held back.
        let unknown = step(serde_json::json!({"status": "allowed", "utilization": 0.99}));
        assert_eq!(hold(&[unknown], now, shares), None);
        assert_eq!(hold(&[step(serde_json::json!(null))], now, shares), None);
        // A later report that the window is fine replaces an earlier full one.
        let fine = step(serde_json::json!({"status": "allowed", "utilization": 0.2,
            "resetsAt": secs(now + hour)}));
        assert_eq!(hold(&[used, fine], now, shares), None);
    }

    #[test]
    fn pajas_own_models_file_states_90_session_and_95_weekly() {
        // The lines themselves, not the defaults they equal.
        let text = include_str!("../../../../.paja/models");
        let models = super::Models::parse(text).unwrap();
        assert_eq!((models.window, models.window_weekly), (Some(90), Some(95)));
    }

    #[test]
    fn the_window_lines_set_the_session_and_weekly_shares() {
        let models = super::Models::parse("window 85\nwindow weekly 97\n").unwrap();
        let none = crate::settings::Settings::default();
        let shares = models.window_shares(&none);
        assert_eq!((shares.session, shares.weekly), (85, 97));
        let shares = super::Models::default().window_shares(&none);
        assert_eq!((shares.session, shares.weekly), (90, 95));
        // The person's settings win over the file's lines, each on its own.
        let set = crate::settings::Settings {
            weekly_limit: Some(99),
            ..crate::settings::Settings::default()
        };
        let shares = models.window_shares(&set);
        assert_eq!((shares.session, shares.weekly), (85, 99));
        let set = crate::settings::Settings {
            session_limit: Some(70),
            ..set
        };
        let shares = super::Models::default().window_shares(&set);
        assert_eq!((shares.session, shares.weekly), (70, 99));
        for bad in [
            "window\n",
            "window weekly\n",
            "window monthly 90\n",
            "window weekly 0\n",
            "window weekly 101\n",
            "window weekly 90\nwindow weekly 91\n",
        ] {
            let err = super::Models::parse(bad).unwrap_err().to_string();
            assert!(err.contains("window"), "{bad}: {err}");
        }
    }

    #[test]
    fn a_resumed_step_counts_only_its_own_spend() {
        use super::{Models, StepUsage};
        let none = Models::default();
        let first = StepUsage::from_result(
            "build",
            None,
            &none,
            "build",
            &serde_json::json!({"total_cost_usd": 0.5, "usage": {"input_tokens": 10},
                "modelUsage": {"m": {"inputTokens": 10, "costUSD": 0.5}}}),
        );
        let later = StepUsage::from_result(
            "build",
            None,
            &none,
            "fix",
            &serde_json::json!({"total_cost_usd": 0.75, "usage": {"input_tokens": 4},
                "modelUsage": {"m": {"inputTokens": 14, "costUSD": 0.75}}}),
        );
        let step = later.since(&first);
        assert!(step.resumed);
        assert_eq!(step.cost_usd, Some(0.25));
        // `usage` already counts only this run; `modelUsage` is the session's running total.
        assert_eq!(step.input_tokens, Some(4));
        assert_eq!(step.models["m"].input_tokens, Some(4));
        assert_eq!(step.models["m"].cost_usd, Some(0.25));
        // An earlier total that is unknown leaves this step's cost unknown, never a guess.
        let unknown = StepUsage::from_result("build", None, &none, "build", &serde_json::json!({}));
        assert_eq!(later.since(&unknown).cost_usd, None);
    }

    #[test]
    fn a_step_says_when_the_fallback_model_served_it() {
        use super::{Models, StepUsage};
        let models = Models::parse("build opus\nfix sonnet\nfallback sonnet\n").unwrap();
        let result = |sonnet_cost: f64| {
            serde_json::json!({"modelUsage": {
                "claude-opus-x": {"outputTokens": 5, "costUSD": 0.5},
                "claude-sonnet-x": {"outputTokens": 0, "costUSD": sonnet_cost}}})
        };
        let opus_only = StepUsage::from_result("build", None, &models, "build", &result(0.0));
        assert_eq!(opus_only.fallback.as_deref(), Some("sonnet"));
        assert!(!opus_only.fell_back);
        let fell = StepUsage::from_result("build", None, &models, "build", &result(0.1));
        assert!(fell.fell_back);
        // A role already on the fallback model gets none, so it never falls back.
        let fix = StepUsage::from_result("build", None, &models, "fix", &result(0.1));
        assert_eq!(fix.fallback, None);
        assert!(!fix.fell_back);
        // A resumed step is judged on its own share: the earlier fallback doesn't carry over.
        let later = StepUsage::from_result("build", None, &models, "build", &result(0.1));
        assert!(!later.since(&fell).fell_back);
        assert!(later.since(&opus_only).fell_back);
    }
}
