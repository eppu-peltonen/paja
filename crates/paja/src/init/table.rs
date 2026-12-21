//! The stacks `paja init` sets up, from the agent or from Leima's built-in table of known stacks
//! (`leima::stacks`), and the linter's limits a stack's `--new` skeleton has, which the pull
//! request names.

use std::path::Path;

use super::{Check, Source};

/// One stack to set up, from the agent or from the table.
pub(super) struct Stack {
    pub(super) name: String,
    /// Relative to the repository root; `.` for the root.
    pub(super) dir: String,
    /// The manifest that shows the stack.
    pub(super) file: String,
    pub(super) checks: Vec<Check>,
    pub(super) commands: Vec<String>,
    pub(super) high_risk: Vec<String>,
    /// Names for the protected file: files that only configure a linter, formatter, type
    /// checker or test runner. A file that also holds what a builder must edit (a manifest) is
    /// only high risk.
    pub(super) protected: Vec<String>,
    /// GitHub Actions steps (YAML, indented for a step list) that prepare the checks' tools.
    pub(super) setup: String,
}

impl From<leima::stacks::Stack> for Stack {
    /// A table stack: its manifest backs every check.
    fn from(stack: leima::stacks::Stack) -> Stack {
        let checks = stack
            .checks
            .into_iter()
            .map(|command| Check {
                command,
                source: Source::Table,
                file: Some(stack.file.clone()),
            })
            .collect();
        Stack {
            name: stack.name,
            dir: stack.dir,
            file: stack.file,
            checks,
            commands: stack.commands,
            high_risk: stack.high_risk,
            protected: stack.protected,
            setup: stack.setup,
        }
    }
}

/// The built-in table: the stacks whose manifest files are in `root`.
pub(super) fn detect_stacks(root: &Path) -> Vec<Stack> {
    leima::stacks::detect(root)
        .into_iter()
        .map(Stack::from)
        .collect()
}

/// The linter's limits on function length, parameter count and complexity a stack's `--new`
/// skeleton has: each a file and the lines that set them there, by the stack's manifest.
pub(super) fn limits_of(file: &str) -> &'static [(&'static str, &'static str)] {
    match file.rsplit('/').next().unwrap_or(file) {
        "Cargo.toml" => &[
            (
                "clippy.toml",
                include_str!("../../templates/rust/clippy.toml.tmpl"),
            ),
            (
                "Cargo.toml",
                "[lints.clippy]\ncognitive_complexity = \"warn\"\ntoo_many_lines = \"warn\"\n",
            ),
        ],
        "package.json" => &[(
            "eslint.config.js",
            "    rules: {\n      \"max-lines-per-function\": [\"error\", { max: 80 }],\n      \
             \"max-params\": [\"error\", 5],\n      complexity: [\"error\", 15],\n    },\n",
        )],
        "pyproject.toml" | "requirements.txt" => &[(
            "pyproject.toml",
            "[tool.ruff.lint]\nextend-select = [\"C901\", \"PLR0913\", \"PLR0915\"]\n\n\
             [tool.ruff.lint.mccabe]\nmax-complexity = 15\n\n\
             [tool.ruff.lint.pylint]\nmax-args = 5\nmax-statements = 50\n",
        )],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_limits_named_for_a_project_are_the_ones_its_skeleton_has() {
        let skeletons = [
            (
                "Cargo.toml",
                "clippy.toml",
                include_str!("../../templates/rust/clippy.toml.tmpl"),
            ),
            (
                "Cargo.toml",
                "Cargo.toml",
                include_str!("../../templates/rust/Cargo.toml.tmpl"),
            ),
            (
                "package.json",
                "eslint.config.js",
                include_str!("../../templates/node/eslint.config.js.tmpl"),
            ),
            (
                "pyproject.toml",
                "pyproject.toml",
                include_str!("../../templates/python/pyproject.toml.tmpl"),
            ),
        ];
        for (manifest, file, template) in skeletons {
            let (_, lines) = limits_of(manifest)
                .iter()
                .find(|(f, _)| *f == file)
                .unwrap();
            // A Windows checkout may embed the templates with CRLF.
            assert!(
                template
                    .replace("\r\n", "\n")
                    .contains(&lines.replace("\r\n", "\n")),
                "{file}'s template lacks:\n{lines}"
            );
        }
        assert!(limits_of("go.mod").is_empty());
    }
}
