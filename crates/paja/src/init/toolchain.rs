//! The toolchain a generated skeleton is built and checked with: the init agent's `setup`, a
//! POSIX shell script that installs the stack's programs in the sandbox. Paja hands it to the
//! sandbox the skeleton's agent and its checks run in, and writes it as the project's
//! `.paja/setup`, so later runs get the same toolchain. Without one the sandbox gets Rust only.

use serde_json::{json, Value};

use crate::mestari::problems::{report_problems, Reports};
use crate::sandbox::{SETUP_BIN, SETUP_SYSTEM};

/// The longest setup script, in characters.
const MAX_SETUP_CHARS: usize = 6_000;

/// The `setup` property of the init agent's programs answer.
pub fn schema_property() -> Value {
    json!({
        "type": "string",
        "maxLength": MAX_SETUP_CHARS,
        "description": "A POSIX sh script that installs the programs in the sandbox, or empty"
    })
}

/// What the init agent is asked about `setup`.
pub fn prompt() -> String {
    format!(
        "Also give `setup`: a POSIX sh script that installs those programs in the sandbox the \
         skeleton is written and checked in. The sandbox is {SETUP_SYSTEM}. Download each \
         toolchain's official release into `$HOME/.local` and link its programs into \
         `{SETUP_BIN}`, which is on `PATH`; install Rust, when it is needed, with rustup into \
         `$HOME/.cargo`. The sandbox's network lets through package registries, code hosts and \
         official download hosts (such as `dl.google.com`, `proxy.golang.org`, `github.com` \
         with `release-assets.githubusercontent.com`, `registry.npmjs.org`, `pypi.org` and \
         `static.rust-lang.org`) but blocks most project websites (`go.dev` among them), so \
         download from those hosts only, a GitHub release through \
         `https://github.com/<owner>/<repo>/releases/download/...` with `curl -fL`, and pin a \
         stable release you know exists rather than asking a website for the latest one. Start \
         with `set -e`, skip a program that is already on `PATH`, and install only what the \
         stacks need. Leave `setup` empty when Rust alone is needed: without a script the \
         sandbox gets Rust, with one it gets only what the script installs.\n\n{}\n",
        report_problems(Reports::Schema("problems"))
    )
}

/// The setup script in the init agent's `answer`: none when it is missing or blank, and none
/// when it is over [`MAX_SETUP_CHARS`] or holds a NUL, which the sandbox can't run as given.
pub fn parse(answer: &Value) -> Option<String> {
    let script = answer.get("setup").and_then(Value::as_str)?.trim();
    let usable =
        !script.is_empty() && script.chars().count() <= MAX_SETUP_CHARS && !script.contains('\0');
    usable.then(|| format!("{}\n", script.replace("\r\n", "\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setup_script_is_kept_with_lf_endings_and_a_blank_or_unusable_one_is_none() {
        let answer = json!({"setup": "set -e\r\ncurl -sSfL https://go.dev/dl/x | tar -xz\r\n  "});
        assert_eq!(
            parse(&answer).unwrap(),
            "set -e\ncurl -sSfL https://go.dev/dl/x | tar -xz\n"
        );
        for none in [
            json!({"programs": ["go"]}),
            json!({"setup": "  \n"}),
            json!({"setup": 3}),
            json!({"setup": "a\u{0}b"}),
            json!({"setup": "x".repeat(MAX_SETUP_CHARS + 1)}),
        ] {
            assert_eq!(parse(&none), None, "{none}");
        }
    }

    #[test]
    fn the_init_agents_are_told_how_to_report_a_problem() {
        let schema = report_problems(Reports::Schema("problems"));
        assert!(prompt().contains(&schema));
        assert!(crate::init::detect::prompt("abc").contains(&schema));
        assert!(crate::init::detect::schema()["properties"]["problems"].is_object());
        let programs = crate::init::generate::programs_prompt(&["rust".to_string()]);
        assert!(programs.contains(&schema));
        let listed = crate::init::generate::programs_schema();
        assert!(listed["properties"]["problems"].is_object());
        let skeleton =
            crate::init::generate::skeleton_prompt("app", &["rust".to_string()], &[], None);
        assert!(skeleton.contains(&report_problems(Reports::Line)));
    }

    #[test]
    fn the_prompt_says_where_the_toolchain_goes() {
        let text = prompt();
        assert!(
            text.contains("`$HOME/.local/bin`") && text.contains("no `sudo`"),
            "{text}"
        );
        assert!(text.contains("blocks most project websites"), "{text}");
        assert!(
            text.contains("`release-assets.githubusercontent.com`"),
            "{text}"
        );
    }
}
