//! Claude Code's `stream-json` output, read back: the one final result a session's stream folds
//! into.

use serde_json::Value;

/// What `paja hook` prints when it blocks a tool call, which reaches the stream as the call's
/// result.
pub(in crate::mestari) const BLOCKED: &str = "Blocked by Paja's deny-list";

/// The single result JSON of a `claude -p --output-format stream-json` run: the last message of
/// type `result`, with the latest `rate_limit_event`'s `rate_limit_info` added when the result
/// has none of its own. Output that is already one JSON value (an older Claude Code, a fake in
/// tests) is returned as it is, and so is output with no `result` message (a crash), so the
/// callers' errors still show what Claude Code printed.
pub(in crate::mestari) fn fold_stream(stdout: &[u8]) -> Vec<u8> {
    if serde_json::from_slice::<Value>(stdout).is_ok() {
        return stdout.to_vec();
    }
    let mut result: Option<Value> = None;
    let mut window: Option<Value> = None;
    for line in String::from_utf8_lossy(stdout).lines() {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        match message["type"].as_str() {
            Some("result") => result = Some(message),
            Some("rate_limit_event") if message["rate_limit_info"].is_object() => {
                window = Some(message["rate_limit_info"].clone());
            }
            _ => {}
        }
    }
    let Some(mut result) = result else {
        return stdout.to_vec();
    };
    if let (Some(info), Some(map)) = (window, result.as_object_mut()) {
        map.entry("rate_limit_info").or_insert(info);
    }
    serde_json::to_vec(&result).unwrap_or_else(|_| stdout.to_vec())
}
