//! What Claude Code says a session spent: the usage fields of its result, the usage window it
//! reported, and the token counts of a session still running, read from its stream.
//!
//! The window: `claude -p --output-format stream-json --verbose` prints the account's rate-limit
//! state as `rate_limit_event` messages, whose `rate_limit_info` holds `status` (`allowed`,
//! `allowed_warning` or `rejected`) and `resetsAt` (epoch seconds) for the limit that binds now
//! (`rateLimitType`, such as `five_hour`), and `unifiedWindows`: each window by name, with its
//! `utilization` (the share used, 0 to 1), `resetsAt` and `status`. A top-level `utilization`
//! is read too, when there is one. [`super::fold_stream`] reduces the stream to the final
//! `result` message and adds the latest event's `rate_limit_info` to it unless the result has
//! one. A Claude Code whose result has no `rate_limit_info` leaves the window `None`.

use serde_json::Value;

use super::deny_list::stopped_in;
use super::stream::REFUSED;
use crate::mestari::usage::served_by;
use crate::mestari::Models;
use crate::run::{ModelUsage, StepUsage, WindowUse};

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
fn windows_of(info: &Value) -> std::collections::BTreeMap<String, WindowUse> {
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
pub(in crate::mestari) fn window_of(info: &Value) -> (Option<String>, Option<f64>, Option<u64>) {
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
            max_turns: Some(chosen.max_turns(role).into()),
            duration_ms: result["duration_ms"].as_u64(),
            session_id: result["session_id"].as_str().map(str::to_string),
            resumed: false,
            refused: serde_json::from_value(result[REFUSED].clone()).unwrap_or_default(),
            sent_back: stopped_in(result).sent_back,
            stop_problems: stopped_in(result).problems,
            fell_back: fallback.as_deref().is_some_and(|f| served_by(&models, f)),
            fallback,
            models,
        }
    }
}

/// The token counts of a running session, added up from the `assistant` messages of its
/// `stream-json` output as they come. Claude Code prints one message for each part of a model
/// reply, all with the reply's id and its usage so far, so each reply counts once, at the latest
/// figures it printed.
#[derive(Debug, Default)]
pub(in crate::mestari) struct LiveTally {
    /// The end of the output that isn't a whole line yet.
    partial: Vec<u8>,
    /// Each reply's input, output, cache read and cache creation tokens, by id.
    replies: std::collections::BTreeMap<String, [u64; 4]>,
    /// Replies that came without an id, added as they came.
    unnamed: [u64; 4],
}

impl LiveTally {
    /// Read the next bytes of the output.
    pub(in crate::mestari) fn feed(&mut self, bytes: &[u8]) {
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
    pub(in crate::mestari) fn counts(&self) -> [u64; 4] {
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
