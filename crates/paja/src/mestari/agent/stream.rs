//! Claude Code's `stream-json` output, read back: the one final result a session's stream folds
//! into, with the commands the deny-list hook refused in it.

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
            Some("assistant" | "user") => read_calls(&message, &mut calls, &mut refused),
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
        if !refused.is_empty() {
            map.insert(REFUSED.to_string(), Value::from(refused));
        }
    }
    serde_json::to_vec(&result).unwrap_or_else(|_| stdout.to_vec())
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
