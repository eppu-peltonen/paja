//! The harness's hook settings (Claude Code's `.claude/settings.json`): `leima hook` for each
//! tool call and `leima hook --stop` when a session stops, merged into what the file already
//! holds. This module alone knows the file's shape.

use anyhow::{bail, Context, Result};
use serde_json::{json, Map, Value};

/// Where Claude Code reads a repository's shared settings, from the top of the tree.
pub const PATH: &str = ".claude/settings.json";

/// The hook that judges each tool call, in open mode. `|| exit 2` blocks the call when `leima`
/// can't start, since Claude Code lets a call through on any other failure.
pub const PRE_TOOL_USE: &str = "leima hook || exit 2";
/// The seconds Claude Code gives the hook: room for the hook's own limit.
const PRE_TOOL_USE_TIMEOUT: u64 = 60;
/// The hook that runs the quick checks when a session stops.
pub const STOP: &str = "leima hook --stop";

/// The two hooks Leima needs, each with its event.
const HOOKS: [(&str, &str); 2] = [("PreToolUse", PRE_TOOL_USE), ("Stop", STOP)];

/// Which of Leima's hooks a settings file registers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Registered {
    pub pre_tool_use: bool,
    pub stop: bool,
}

/// The settings `text` names at `path`, as an object; an empty or missing file is an empty one.
fn parse(text: Option<&str>) -> Result<Map<String, Value>> {
    let text = text.unwrap_or_default();
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str(text).with_context(|| {
        format!("{PATH} is not JSON; fix it (or move it aside) and run `leima init` again")
    })? {
        Value::Object(map) => Ok(map),
        _ => bail!("{PATH} is not a JSON object; fix it and run `leima init` again"),
    }
}

/// Whether the entries of one hook event run `command`.
fn runs(entries: Option<&Value>, command: &str) -> bool {
    let Some(Value::Array(entries)) = entries else {
        return false;
    };
    entries.iter().any(|entry| {
        entry["hooks"]
            .as_array()
            .is_some_and(|hooks| hooks.iter().any(|h| h["command"].as_str() == Some(command)))
    })
}

/// Which of Leima's hooks `text` registers.
pub fn registered(text: Option<&str>) -> Result<Registered> {
    let settings = parse(text)?;
    let hooks = settings.get("hooks");
    let has = |event: &str, command| runs(hooks.and_then(|h| h.get(event)), command);
    Ok(Registered {
        pre_tool_use: has("PreToolUse", PRE_TOOL_USE),
        stop: has("Stop", STOP),
    })
}

/// `text` with Leima's two hooks added where missing, every other setting and hook kept; None
/// when it already has both.
pub fn with_hooks(text: Option<&str>) -> Result<Option<String>> {
    let mut settings = parse(text)?;
    let hooks = settings
        .entry("hooks")
        .or_insert_with(|| Value::Object(Map::new()));
    let Value::Object(hooks) = hooks else {
        bail!("`hooks` in {PATH} is not an object; fix it and run `leima init` again");
    };
    let mut changed = false;
    for (event, command) in HOOKS {
        if runs(hooks.get(event), command) {
            continue;
        }
        let entries = hooks
            .entry(event)
            .or_insert_with(|| Value::Array(Vec::new()));
        let Value::Array(entries) = entries else {
            bail!("`hooks.{event}` in {PATH} is not a list; fix it and run `leima init` again");
        };
        let mut entry = json!({"hooks": [{"type": "command", "command": command}]});
        if event == "PreToolUse" {
            entry["matcher"] = json!("*");
            entry["hooks"][0]["timeout"] = json!(PRE_TOOL_USE_TIMEOUT);
        }
        entries.push(entry);
        changed = true;
    }
    if !changed {
        return Ok(None);
    }
    let mut out = serde_json::to_string_pretty(&Value::Object(settings))?;
    out.push('\n');
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hooks_are_added_once_and_other_hooks_and_settings_are_kept() {
        let theirs = r#"{"model": "opus", "hooks": {"PreToolUse": [{"matcher": "Bash",
            "hooks": [{"type": "command", "command": "./audit.sh"}]}]}}"#;
        let merged = with_hooks(Some(theirs)).unwrap().unwrap();
        let value: Value = serde_json::from_str(&merged).unwrap();
        assert_eq!(value["model"], "opus");
        assert_eq!(value["hooks"]["PreToolUse"].as_array().unwrap().len(), 2);
        assert_eq!(
            value["hooks"]["PreToolUse"][0]["hooks"][0]["command"],
            "./audit.sh"
        );
        assert_eq!(
            registered(Some(&merged)).unwrap(),
            Registered {
                pre_tool_use: true,
                stop: true
            }
        );
        assert_eq!(with_hooks(Some(&merged)).unwrap(), None);
    }

    #[test]
    fn no_file_gets_both_hooks_and_a_broken_one_is_refused() {
        let fresh = with_hooks(None).unwrap().unwrap();
        assert!(fresh.contains(PRE_TOOL_USE) && fresh.contains(STOP));
        assert_eq!(
            registered(None).unwrap(),
            Registered {
                pre_tool_use: false,
                stop: false
            }
        );
        let err = with_hooks(Some("{not json")).unwrap_err();
        assert!(format!("{err:#}").contains("fix it"), "{err:#}");
        assert!(with_hooks(Some(r#"{"hooks": []}"#)).is_err());
    }
}
