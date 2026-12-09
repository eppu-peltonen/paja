//! The progress hook: a Claude Code `PostToolUse` hook (`paja hook --turns <cap>`) that tells
//! the agent how many of its turns it has used, at half, three quarters and nine tenths of its
//! limit, so it can pace its work and commit a working state before the end.
//!
//! It judges nothing (the deny-list hook before each call does) and never blocks: whatever goes
//! wrong, it says nothing and exits 0. The turn a call was made in is counted from the session's
//! transcript, whose path Claude Code passes: one turn per message of the agent's, as
//! `--max-turns` counts them. Only the first call of a turn speaks, so a turn of parallel calls
//! gets one line.

use std::process::ExitCode;

use serde_json::{json, Value};

/// Read one finished tool call on stdin and, at a mark, print the line Claude Code adds to the
/// agent's context.
pub fn run(cap: u32) -> ExitCode {
    let mut input = String::new();
    if std::io::Read::read_to_string(&mut std::io::stdin(), &mut input).is_ok() {
        if let Some(line) = line_for_call(&input, cap) {
            let added = json!({
                "hookSpecificOutput": {"hookEventName": "PostToolUse", "additionalContext": line}
            });
            println!("{added}");
        }
    }
    ExitCode::SUCCESS
}

/// The line for the call Claude Code describes in `input`, if its turn is at a mark of `cap`.
fn line_for_call(input: &str, cap: u32) -> Option<String> {
    let input: Value = serde_json::from_str(input).ok()?;
    let call = input["tool_use_id"].as_str()?;
    let transcript = std::fs::read_to_string(input["transcript_path"].as_str()?).ok()?;
    match turn_of(&transcript, call)? {
        Turn::First(turn) => line(turn, cap),
        Turn::Later => None,
    }
}

/// Where a call stands in its turn.
#[derive(Debug, PartialEq, Eq)]
enum Turn {
    /// The first call of the session's turn number this many.
    First(u32),
    /// A later call of a turn whose first call already spoke.
    Later,
}

/// The turn the tool call `call` was made in, read from `transcript` (Claude Code's JSONL): the
/// agent's messages, a subagent's left out, each one turn however many lines it takes.
fn turn_of(transcript: &str, call: &str) -> Option<Turn> {
    let mut turns = 0;
    let mut message: Option<String> = None;
    let mut called = false;
    for entry in transcript.lines() {
        let Ok(entry) = serde_json::from_str::<Value>(entry) else {
            continue;
        };
        if entry["type"] != "assistant" || entry["isSidechain"] == true {
            continue;
        }
        let id = entry["message"]["id"].as_str().map(str::to_string);
        if id.is_none() || id != message {
            turns += 1;
            message = id;
            called = false;
        }
        let content = entry["message"]["content"].as_array();
        for block in content.into_iter().flatten() {
            if block["type"] != "tool_use" {
                continue;
            }
            if block["id"] == call {
                return Some(if called {
                    Turn::Later
                } else {
                    Turn::First(turns)
                });
            }
            called = true;
        }
    }
    None
}

/// The line for turn `turn` of a session capped at `cap`: at the first turn at half, three
/// quarters and nine tenths of it, and nowhere else.
fn line(turn: u32, cap: u32) -> Option<String> {
    let cap64 = u64::from(cap);
    let marks = [cap64 / 2, cap64 * 3 / 4, cap64 * 9 / 10];
    (turn > 0 && marks.contains(&u64::from(turn))).then(|| format!("{turn} of {cap} turns used."))
}

#[cfg(test)]
mod tests {
    use super::{line, line_for_call, turn_of, Turn};
    use serde_json::json;

    /// One transcript line of the agent's: message `id` with the tool calls `calls`.
    fn said(id: &str, calls: &[&str], sidechain: bool) -> String {
        let content: Vec<_> = calls
            .iter()
            .map(|c| json!({"type": "tool_use", "id": c, "name": "Bash", "input": {}}))
            .collect();
        json!({"type": "assistant", "isSidechain": sidechain,
               "message": {"id": id, "role": "assistant", "content": content}})
        .to_string()
    }

    #[test]
    fn the_lines_come_at_half_three_quarters_and_nine_tenths() {
        let at: Vec<u32> = (0..=80).filter(|t| line(*t, 80).is_some()).collect();
        assert_eq!(at, [40, 60, 72]);
        assert_eq!(line(60, 80).as_deref(), Some("60 of 80 turns used."));
        assert_eq!(
            (0..=30)
                .filter(|t| line(*t, 30).is_some())
                .collect::<Vec<_>>(),
            [15, 22, 27]
        );
        // A cap too small for a mark says nothing at turn 0.
        assert!((0..=1).all(|t| line(t, 1).is_none()));
    }

    #[test]
    fn a_turn_is_one_message_however_many_lines_and_calls_it_takes() {
        let transcript = [
            json!({"type": "user", "message": {"content": "Build it."}}).to_string(),
            said("m1", &["t1"], false),
            json!({"type": "user", "message": {"content": [{"type": "tool_result"}]}}).to_string(),
            // A turn of two parallel calls, written as two lines of one message.
            said("m2", &["t2"], false),
            said("m2", &["t3"], false),
            // A subagent's message is no turn of the session.
            said("s1", &["t4"], true),
            "not json".to_string(),
            said("m3", &["t5", "t6"], false),
        ]
        .join("\n");
        assert_eq!(turn_of(&transcript, "t1"), Some(Turn::First(1)));
        assert_eq!(turn_of(&transcript, "t2"), Some(Turn::First(2)));
        assert_eq!(turn_of(&transcript, "t3"), Some(Turn::Later));
        assert_eq!(turn_of(&transcript, "t5"), Some(Turn::First(3)));
        assert_eq!(turn_of(&transcript, "t6"), Some(Turn::Later));
        assert_eq!(turn_of(&transcript, "t9"), None);
    }

    #[test]
    fn a_call_at_a_mark_gets_its_line_and_anything_unreadable_gets_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.jsonl");
        let lines: Vec<String> = (1..=3)
            .map(|n| said(&format!("m{n}"), &[&format!("t{n}")], false))
            .collect();
        std::fs::write(&path, lines.join("\n")).unwrap();
        let input = |call: &str| {
            json!({"hook_event_name": "PostToolUse", "tool_use_id": call,
                   "transcript_path": path.to_str().unwrap()})
            .to_string()
        };
        assert_eq!(
            line_for_call(&input("t2"), 4).as_deref(),
            Some("2 of 4 turns used.")
        );
        assert_eq!(line_for_call(&input("t1"), 4), None);
        assert_eq!(
            line_for_call(&input("t3"), 4).as_deref(),
            Some("3 of 4 turns used.")
        );
        assert_eq!(line_for_call("{}", 4), None);
        assert_eq!(line_for_call("not json", 4), None);
        let gone = json!({"tool_use_id": "t2", "transcript_path": "/no/such/file"}).to_string();
        assert_eq!(line_for_call(&gone, 4), None);
    }
}
