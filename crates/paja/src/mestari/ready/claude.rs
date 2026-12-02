//! Whether the installed Claude Code is the latest release.

use serde_json::Value;

use super::{ok, run, text, warning, Check, CLAUDE};

/// Where the latest Claude Code release is looked up: an `http(s)` URL (fetched with `curl`) or a
/// file path, which holds the answer for tests and offline setups.
pub const LATEST_VAR: &str = "PAJA_CLAUDE_LATEST";
const LATEST_URL: &str = "https://registry.npmjs.org/@anthropic-ai/claude-code/latest";

/// The dotted number at the start of the first word that has one, e.g. `2.0.0` in
/// `2.0.0 (Claude Code)`.
fn parse_version(text: &str) -> Option<Vec<u64>> {
    text.split(|c: char| c.is_whitespace() || c == '"' || c == 'v')
        .find_map(|word| {
            let parts: Option<Vec<u64>> = word.split('.').map(|p| p.parse().ok()).collect();
            parts.filter(|p| p.len() >= 2)
        })
}

/// Whether version `a` comes before `b`, a missing part counting as 0, so `2.0` and `2.0.0` are
/// the same release.
fn older(a: &[u64], b: &[u64]) -> bool {
    let len = a.len().max(b.len());
    let padded = |v: &[u64]| {
        (0..len)
            .map(|i| v.get(i).copied().unwrap_or(0))
            .collect::<Vec<_>>()
    };
    padded(a) < padded(b)
}

/// The latest released version, or why it couldn't be found. Never waits more than a few seconds.
fn latest_version() -> std::result::Result<Vec<u64>, String> {
    let source = std::env::var(LATEST_VAR).unwrap_or_else(|_| LATEST_URL.to_string());
    let body = if source.starts_with("http://") || source.starts_with("https://") {
        let out = run(crate::platform::command("curl").args([
            "-fsS",
            "--connect-timeout",
            "3",
            "--max-time",
            "5",
            &source,
        ]))?;
        if !out.status.success() {
            return Err(text(&out));
        }
        String::from_utf8_lossy(&out.stdout).into_owned()
    } else {
        std::fs::read_to_string(&source).map_err(|e| format!("reading {source}: {e}"))?
    };
    // The registry answers JSON with a `version`; a plain version number works too.
    let version = serde_json::from_str::<Value>(&body)
        .ok()
        .and_then(|v| v["version"].as_str().map(str::to_string))
        .unwrap_or(body);
    parse_version(&version).ok_or_else(|| format!("no version in the answer: {}", version.trim()))
}

/// The Claude Code check: it runs, and is it current? Agents get Anthropic's safety updates only
/// through Claude Code updates, so an old one is a warning. A lookup that fails stays ok.
pub(super) fn claude_version(claude: &str, installed_text: String) -> Check {
    let Some(installed) = parse_version(&installed_text) else {
        return ok(CLAUDE, installed_text);
    };
    match latest_version() {
        Ok(latest) if older(&installed, &latest) => {
            let latest = latest
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(".");
            warning(
                CLAUDE,
                format!("{installed_text}; the latest release is {latest}"),
                format!(
                    "run `{claude} update`; agents get Anthropic's safety updates only through \
                     Claude Code updates"
                ),
            )
        }
        Ok(_) => ok(CLAUDE, format!("{installed_text} (up to date)")),
        Err(why) => ok(
            CLAUDE,
            format!("{installed_text} (could not check for a newer release: {why})"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::older;

    #[test]
    fn versions_of_different_lengths_compare_by_their_numbers() {
        assert!(!older(&[2, 0], &[2, 0, 0]));
        assert!(!older(&[2, 0, 0], &[2, 0]));
        assert!(older(&[2, 0], &[2, 0, 1]));
        assert!(older(&[1, 9, 9], &[2, 0]));
        assert!(!older(&[2, 1], &[2, 0, 9]));
    }
}
