//! Claude Code's `--output-format stream-json` output, folded back into the one result a session
//! ends with, with the commands the deny-list hook refused in it.

use serde_json::Value;

/// What `paja hook` prints when it blocks a tool call, which reaches the stream as the call's
/// result.
pub(in crate::mestari) const BLOCKED: &str = "Blocked by Paja's deny-list";
/// What `paja hook` prints when it fails closed (it timed out, crashed or couldn't decide): the
/// call is refused all the same.
const FAILED_CLOSED: &str = "Blocked: Paja's deny-list hook";

/// The key Paja adds to a folded result: the program (or tool) of each call the hook refused,
/// in order. Never one of Claude Code's own.
pub(super) const REFUSED: &str = "paja_refused";

/// The single result JSON of a `claude -p --output-format stream-json` run: the last message of
/// type `result`, with the latest `rate_limit_event`'s `rate_limit_info` added when the result
/// has none of its own, and [`REFUSED`] when the hook refused any call. Output that is already
/// one JSON value (an older Claude Code, a fake in tests) is returned as it is, and so is output
/// with no `result` message (a crash), so the callers' errors still show what Claude Code
/// printed.
pub(in crate::mestari) fn fold_stream(stdout: &[u8]) -> Vec<u8> {
    if serde_json::from_slice::<Value>(stdout).is_ok() {
        return stdout.to_vec();
    }
    let mut result: Option<Value> = None;
    let mut window: Option<Value> = None;
    let mut said: Option<String> = None;
    let mut calls: Vec<(String, String)> = Vec::new();
    let mut refused: Vec<String> = Vec::new();
    for line in String::from_utf8_lossy(stdout).lines() {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        match message["type"].as_str() {
            Some("result") => result = Some(message),
            Some("rate_limit_event") if message["rate_limit_info"].is_object() => {
                window = Some(message["rate_limit_info"].clone());
            }
            Some("assistant") => {
                said = text_of(&message).or(said);
                read_calls(&message, &mut calls, &mut refused);
            }
            Some("user") => read_calls(&message, &mut calls, &mut refused),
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
        if !refused.is_empty() {
            map.insert(REFUSED.to_string(), Value::from(refused));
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

/// Note each tool call of `message` by its id, with what it runs, and add to `refused` what
/// each result the hook blocked had run.
fn read_calls(message: &Value, calls: &mut Vec<(String, String)>, refused: &mut Vec<String>) {
    let blocks = message["message"]["content"].as_array();
    for block in blocks.into_iter().flatten() {
        match block["type"].as_str() {
            Some("tool_use") => {
                let id = block["id"].as_str().unwrap_or_default().to_string();
                calls.push((id, program_of(block)));
            }
            Some("tool_result") if refused_text(&result_text(&block["content"])) => {
                let id = block["tool_use_id"].as_str().unwrap_or_default();
                let program = calls.iter().find(|(c, _)| c == id).map(|(_, p)| p.clone());
                refused.push(program.unwrap_or_else(|| "unknown".to_string()));
            }
            _ => {}
        }
    }
}

/// Whether a tool result is the hook's refusal, a fail-closed one included.
fn refused_text(text: &str) -> bool {
    text.contains(BLOCKED) || text.contains(FAILED_CLOSED)
}

/// What a tool call runs: a shell command's program, else the tool's name.
fn program_of(call: &Value) -> String {
    let name = call["name"].as_str().unwrap_or("unknown");
    call["input"]["command"]
        .as_str()
        .and_then(|c| c.split_whitespace().next())
        .unwrap_or(name)
        .chars()
        .filter(|c| !c.is_control())
        .take(64)
        .collect()
}

/// A tool result's text: a string, or the text of its blocks.
fn result_text(content: &Value) -> String {
    match content {
        Value::String(s) => s.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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

    #[test]
    fn each_call_the_hook_refused_is_named_by_its_program() {
        let call = |id: &str, input: Value| {
            json!({"type": "assistant", "message": {"content": [
                {"type": "tool_use", "id": id, "name": "Bash", "input": input}]}})
        };
        let result = |id: &str, text: &str| {
            json!({"type": "user", "message": {"content": [
                {"type": "tool_result", "tool_use_id": id, "content": text}]}})
        };
        let stream = [
            call("1", json!({"command": "curl https://x"})),
            result("1", &format!("{BLOCKED}: curl")),
            call("2", json!({"command": "git status"})),
            result("2", "clean"),
            call("4", json!({"command": "cargo test"})),
            result(
                "4",
                "Blocked: Paja's deny-list hook took too long to decide, so it fails closed",
            ),
            json!({"type": "assistant", "message": {"content": [
                {"type": "tool_use", "id": "3", "name": "Write", "input": {"file_path": "a"}}]}}),
            json!({"type": "user", "message": {"content": [{"type": "tool_result",
                "tool_use_id": "3", "content": [{"type": "text", "text": BLOCKED}]}]}}),
            json!({"type": "result", "result": "done"}),
        ]
        .iter()
        .map(|m| format!("{m}\n"))
        .collect::<String>();
        let folded: Value = serde_json::from_slice(&fold_stream(stream.as_bytes())).unwrap();
        assert_eq!(folded[REFUSED], json!(["curl", "cargo", "Write"]));
        let none = format!("{}\n", json!({"type": "result", "result": "done"}));
        let folded: Value = serde_json::from_slice(&fold_stream(none.as_bytes())).unwrap();
        assert!(folded.get(REFUSED).is_none());
    }
}
