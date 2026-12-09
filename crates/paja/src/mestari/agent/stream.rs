//! Claude Code's `--output-format stream-json` output, folded back into the one result a session
//! ends with.

use serde_json::Value;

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_folds_into_its_result_with_the_latest_window() {
        let stream = [
            r#"{"type":"system","subtype":"init"}"#,
            r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","utilization":0.5,"resetsAt":1}}"#,
            r#"{"type":"rate_limit_event","rate_limit_info":{"status":"allowed_warning","utilization":0.9,"resetsAt":2}}"#,
            r#"{"type":"result","is_error":false,"result":"done","num_turns":3}"#,
        ]
        .join("\n");
        let folded: Value = serde_json::from_slice(&fold_stream(stream.as_bytes())).unwrap();
        assert_eq!(folded["result"], "done");
        assert_eq!(folded["rate_limit_info"]["utilization"], 0.9);
        // A result's own object wins; a single JSON value and a stream with no result stay as is.
        let own = r#"{"type":"result","rate_limit_info":{"status":"allowed"}}"#;
        let both = format!(
            "{}\n{own}",
            r#"{"type":"rate_limit_event","rate_limit_info":{"status":"rejected"}}"#
        );
        let folded: Value = serde_json::from_slice(&fold_stream(both.as_bytes())).unwrap();
        assert_eq!(folded["rate_limit_info"]["status"], "allowed");
        assert_eq!(fold_stream(own.as_bytes()), own.as_bytes());
        assert_eq!(fold_stream(b"a\nb"), b"a\nb");
    }
}
