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
    let mut said: Option<String> = None;
    for line in String::from_utf8_lossy(stdout).lines() {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        match message["type"].as_str() {
            Some("result") => result = Some(message),
            Some("rate_limit_event") if message["rate_limit_info"].is_object() => {
                window = Some(message["rate_limit_info"].clone());
            }
            Some("assistant") => said = text_of(&message).or(said),
            _ => {}
        }
    }
    let Some(mut result) = result else {
        return stdout.to_vec();
    };
    if let Some(map) = result.as_object_mut() {
        if let Some(info) = window {
            map.entry("rate_limit_info").or_insert(info);
        }
        // A session stopped at its turn limit has no `result` text: what it said last stands in.
        // Any other result is folded as it is, so the agent's words never pass for Claude Code's.
        if map.get("subtype").and_then(Value::as_str) == Some("error_max_turns")
            && !map.get("result").is_some_and(Value::is_string)
        {
            if let Some(said) = said {
                map.insert("result".to_string(), Value::String(said));
            }
        }
    }
    serde_json::to_vec(&result).unwrap_or_else(|_| stdout.to_vec())
}

/// The text blocks of one of the agent's messages, joined; None when it holds no text.
fn text_of(message: &Value) -> Option<String> {
    let blocks = message["message"]["content"].as_array()?;
    let text: Vec<&str> = blocks
        .iter()
        .filter(|b| b["type"] == "text")
        .filter_map(|b| b["text"].as_str())
        .collect();
    (!text.is_empty()).then(|| text.join("\n"))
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

    #[test]
    fn a_session_at_its_turn_limit_keeps_what_it_said_last() {
        let said = |text: &str| {
            serde_json::json!({"type": "assistant", "message": {"content": [
                {"type": "text", "text": text}, {"type": "tool_use", "id": "t", "input": {}}]}})
            .to_string()
        };
        let calls_only = r#"{"type":"assistant","message":{"content":[{"type":"tool_use"}]}}"#;
        let stream = [
            said("Reading the parser."),
            said("Committed it.\nLeft: wire the CLI"),
            calls_only.to_string(),
            r#"{"type":"result","is_error":true,"subtype":"error_max_turns","num_turns":81}"#
                .to_string(),
        ]
        .join("\n");
        let folded: Value = serde_json::from_slice(&fold_stream(stream.as_bytes())).unwrap();
        assert_eq!(folded["result"], "Committed it.\nLeft: wire the CLI");
        assert_eq!(folded["subtype"], "error_max_turns");
        // Another error without text of its own gets none: only a turn-limit stop is filled in.
        let failed = format!(
            "{}\n{}",
            said("Retrying."),
            r#"{"type":"result","is_error":true,"subtype":"error_during_execution"}"#
        );
        let folded: Value = serde_json::from_slice(&fold_stream(failed.as_bytes())).unwrap();
        assert!(folded["result"].is_null(), "{folded}");
        // A result's own text wins.
        let own = format!(
            "{}\n{}",
            said("thinking"),
            r#"{"type":"result","result":"done"}"#
        );
        let folded: Value = serde_json::from_slice(&fold_stream(own.as_bytes())).unwrap();
        assert_eq!(folded["result"], "done");
    }
}
