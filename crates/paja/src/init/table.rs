//! The built-in table of known stacks: the manifest files that show each one, the checks,
//! commands, high-risk paths and CI setup that go with it, and its [`Shape`] (the structure rules
//! and linter limits). The init agent is not limited to these; this is the fallback, and what
//! the built-in `--new` skeletons use.

use std::path::Path;

use super::shape::{Shape, Suppression};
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
    /// Names for `.paja/protected`: files that only configure a linter, formatter, type checker
    /// or test runner. A file that also holds what a builder must edit (a manifest) is only
    /// high risk.
    pub(super) protected: Vec<String>,
    /// GitHub Actions steps (YAML, indented for a step list) that prepare the checks' tools.
    pub(super) setup: String,
}

const FIX_LINT: &str = "fix what the linter reports instead of turning it off; if the rule is \
                        wrong here, ask the person";
const FIX_TYPES: &str = "fix the type error instead of ignoring it; if the types can't say it, \
                         ask the person";

const RUST: Shape = Shape {
    extensions: &["rs"],
    suppressions: &[Suppression {
        pattern: r"#!?\[(allow|expect)\(",
        fix: FIX_LINT,
    }],
    skip_from: Some(r"^#\[cfg\(test\)\]"),
    limits: &[
        (
            "clippy.toml",
            include_str!("../../templates/rust/clippy.toml.tmpl"),
        ),
        (
            "Cargo.toml",
            "[lints.clippy]\ncognitive_complexity = \"warn\"\ntoo_many_lines = \"warn\"\n",
        ),
    ],
};

const NODE: Shape = Shape {
    extensions: &["js", "jsx", "mjs", "cjs", "ts", "tsx"],
    suppressions: &[
        Suppression {
            pattern: "eslint-disable",
            fix: FIX_LINT,
        },
        Suppression {
            pattern: "@ts-ignore",
            fix: FIX_TYPES,
        },
    ],
    skip_from: None,
    limits: &[(
        "eslint.config.js",
        "    rules: {\n      \"max-lines-per-function\": [\"error\", { max: 80 }],\n      \
         \"max-params\": [\"error\", 5],\n      complexity: [\"error\", 15],\n    },\n",
    )],
};

const PYTHON: Shape = Shape {
    extensions: &["py"],
    suppressions: &[
        Suppression {
            pattern: r"#\s*noqa",
            fix: FIX_LINT,
        },
        Suppression {
            pattern: r"#\s*type:\s*ignore",
            fix: FIX_TYPES,
        },
    ],
    skip_from: None,
    limits: &[(
        "pyproject.toml",
        "[tool.ruff.lint]\nextend-select = [\"C901\", \"PLR0913\", \"PLR0915\"]\n\n\
         [tool.ruff.lint.mccabe]\nmax-complexity = 15\n\n\
         [tool.ruff.lint.pylint]\nmax-args = 5\nmax-statements = 50\n",
    )],
};

const GO: Shape = Shape {
    extensions: &["go"],
    suppressions: &[Suppression {
        pattern: r"//\s*nolint",
        fix: FIX_LINT,
    }],
    skip_from: None,
    limits: &[],
};

/// The shape of the stack whose manifest is `file` (a path from the repository root), from
/// the table or the agent alike; none for a stack the table doesn't know.
pub(super) fn shape_of(file: &str) -> Option<&'static Shape> {
    match file.rsplit('/').next().unwrap_or(file) {
        "Cargo.toml" => Some(&RUST),
        "package.json" => Some(&NODE),
        "pyproject.toml" | "requirements.txt" => Some(&PYTHON),
        "go.mod" => Some(&GO),
        _ => None,
    }
}

/// Table checks: the manifest backs them all.
fn table_checks(file: &str, commands: &[String]) -> Vec<Check> {
    commands
        .iter()
        .map(|command| Check {
            command: command.clone(),
            source: Source::Table,
            file: Some(file.to_string()),
        })
        .collect()
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// A stack's protected names: its `standard` configuration names always, so a builder can't add
/// one that overrides the settings kept elsewhere, and each of `others` that is a file in `root`.
fn protected(root: &Path, standard: &[&str], others: &[&str]) -> Vec<String> {
    let present = others.iter().filter(|name| root.join(name).is_file());
    strings(&standard.iter().chain(present).copied().collect::<Vec<_>>())
}

/// Node's linter, formatter and test runner configuration besides `eslint.config.js`.
const NODE_PROTECTED: &[&str] = &[
    "eslint.config.mjs",
    "eslint.config.cjs",
    "eslint.config.ts",
    ".eslintrc",
    ".eslintrc.js",
    ".eslintrc.cjs",
    ".eslintrc.json",
    ".eslintrc.yml",
    ".eslintrc.yaml",
    ".prettierrc",
    ".prettierrc.json",
    ".prettierrc.js",
    "prettier.config.js",
    "jest.config.js",
    "jest.config.ts",
    "vitest.config.js",
    "vitest.config.ts",
];

/// Python's linter, type checker and test runner configuration besides `ruff.toml`.
const PYTHON_PROTECTED: &[&str] = &[
    ".ruff.toml",
    "pytest.ini",
    "mypy.ini",
    ".mypy.ini",
    ".flake8",
    ".pylintrc",
    "pylintrc",
    ".coveragerc",
];

/// golangci-lint's configuration besides `.golangci.yml`.
const GO_PROTECTED: &[&str] = &[".golangci.yaml", ".golangci.toml", ".golangci.json"];

/// The built-in table: the stacks whose manifest files are in `root`.
pub(super) fn detect_stacks(root: &Path) -> Vec<Stack> {
    let has = |name: &str| root.join(name).is_file();
    let mut stacks = Vec::new();
    if has("Cargo.toml") {
        stacks.push(Stack {
            name: "rust".into(),
            dir: ".".into(),
            file: "Cargo.toml".into(),
            checks: table_checks(
                "Cargo.toml",
                &strings(&[
                    "cargo fmt --all --check",
                    "cargo clippy --all-targets -- -D warnings",
                    "cargo test",
                ]),
            ),
            commands: vec!["cargo".into()],
            high_risk: strings(&[
                "Cargo.toml",
                "Cargo.lock",
                ".cargo/",
                "rust-toolchain",
                "rustfmt.toml",
                ".rustfmt.toml",
                "clippy.toml",
                ".clippy.toml",
                "build.rs",
            ]),
            protected: protected(root, &crate::hook::RUST_NAMES, &[]),
            setup: String::new(),
        });
    }
    if has("package.json") {
        let (pm, install) = if has("pnpm-lock.yaml") {
            (
                "pnpm",
                "      - run: corepack enable\n      - run: pnpm install --frozen-lockfile\n",
            )
        } else if has("yarn.lock") {
            ("yarn", "      - run: yarn install --frozen-lockfile\n")
        } else if has("package-lock.json") {
            ("npm", "      - run: npm ci\n")
        } else {
            ("npm", "      - run: npm install\n")
        };
        let text = std::fs::read_to_string(root.join("package.json")).unwrap_or_default();
        let scripts = serde_json::from_str::<serde_json::Value>(&text)
            .ok()
            .and_then(|v| v.get("scripts").cloned())
            .unwrap_or_default();
        let script = |name: &str| scripts.get(name).and_then(|s| s.as_str());
        let mut checks = Vec::new();
        if script("test").is_some_and(|s| !s.contains("no test specified")) {
            checks.push(format!("{pm} test"));
        }
        if script("lint").is_some() {
            checks.push(format!("{pm} run lint"));
        }
        stacks.push(Stack {
            name: format!("node ({pm})"),
            dir: ".".into(),
            file: "package.json".into(),
            checks: table_checks("package.json", &checks),
            commands: vec![pm.into()],
            high_risk: strings(&[
                "package.json",
                "package-lock.json",
                "pnpm-lock.yaml",
                "yarn.lock",
                ".npmrc",
            ]),
            protected: protected(root, &["eslint.config.js"], NODE_PROTECTED),
            setup: format!(
                "      - uses: actions/setup-node@v4\n        with:\n          node-version: lts/*\n{install}"
            ),
        });
    }
    if has("pyproject.toml") || has("requirements.txt") {
        let ruff = has("ruff.toml")
            || std::fs::read_to_string(root.join("pyproject.toml"))
                .is_ok_and(|t| t.contains("[tool.ruff"));
        let mut checks = vec!["python -m pytest".to_string()];
        let mut commands = vec!["python".to_string()];
        if ruff {
            checks.push("ruff check .".into());
            commands.push("ruff".into());
        }
        let install = if has("requirements.txt") {
            "pip install -r requirements.txt"
        } else {
            "pip install ."
        };
        let file = if has("pyproject.toml") {
            "pyproject.toml"
        } else {
            "requirements.txt"
        };
        stacks.push(Stack {
            name: "python".into(),
            dir: ".".into(),
            file: file.into(),
            checks: table_checks(file, &checks),
            commands,
            high_risk: strings(&[
                "pyproject.toml",
                "requirements.txt",
                "setup.py",
                "setup.cfg",
                "tox.ini",
            ]),
            protected: protected(root, &["ruff.toml"], PYTHON_PROTECTED),
            setup: format!(
                "      - uses: actions/setup-python@v5\n        with:\n          python-version: \"3.x\"\n      \
                 - run: {install} pytest{}\n",
                if ruff { " ruff" } else { "" }
            ),
        });
    }
    if has("go.mod") {
        stacks.push(Stack {
            name: "go".into(),
            dir: ".".into(),
            file: "go.mod".into(),
            checks: table_checks("go.mod", &strings(&["go vet ./...", "go test ./..."])),
            commands: vec!["go".into()],
            high_risk: strings(&["go.mod", "go.sum"]),
            protected: protected(root, &[".golangci.yml"], GO_PROTECTED),
            setup: "      - uses: actions/setup-go@v5\n        with:\n          go-version-file: go.mod\n"
                .into(),
        });
    }
    stacks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::structure::Rule;

    #[test]
    fn each_built_in_stack_yields_structure_rules_that_parse() {
        for (manifest, skip) in [
            ("Cargo.toml", true),
            ("package.json", false),
            ("requirements.txt", false),
            ("go.mod", false),
        ] {
            let shape = shape_of(manifest).unwrap();
            let text = super::super::shape::structure_file(&[(".", shape)]);
            let rules = leima::kaava::structure::parse(&text, crate::init::STRUCTURE_FILE, "main")
                .unwrap_or_else(|e| panic!("{e:#}\n{text}"));
            let count = |f: fn(&Rule) -> bool| rules.iter().filter(|r| f(r)).count();
            assert_eq!(count(|r| matches!(r, Rule::FileLines { .. })), 1, "{text}");
            assert_eq!(
                count(|r| matches!(r, Rule::Forbid(_))),
                shape.suppressions.len() * shape.extensions.len(),
                "{text}"
            );
            assert_eq!(
                count(|r| matches!(r, Rule::SkipFrom { .. })),
                usize::from(skip)
            );
        }
        assert!(shape_of("apps/web/package.json").is_some());
        assert!(shape_of("build.zig").is_none());
    }

    #[test]
    fn the_suppression_rules_count_the_stacks_suppression_comments() {
        let rust = structure_rules("Cargo.toml");
        assert!(rust.contains(r"forbid **/*.rs #!?\[(allow|expect)\( -- fix what"));
        let node = structure_rules("package.json");
        assert!(node.contains("forbid **/*.tsx @ts-ignore -- fix the type error"));
        assert!(node.contains("forbid **/*.js eslint-disable -- "));
        let python = structure_rules("pyproject.toml");
        assert!(python.contains(r"forbid **/*.py #\s*noqa -- "));
        assert!(python.contains(r"forbid **/*.py #\s*type:\s*ignore -- "));
    }

    fn structure_rules(manifest: &str) -> String {
        super::super::shape::structure_file(&[(".", shape_of(manifest).unwrap())])
    }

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
            let (_, lines) = shape_of(manifest)
                .unwrap()
                .limits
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
    }
}
