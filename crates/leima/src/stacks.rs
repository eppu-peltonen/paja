//! The built-in table of known stacks: the manifest files that show each one (Rust, Node,
//! Python, Go, .NET), and the checks, commands, high-risk paths, protected names, CI setup and
//! [`Shape`] that go with it. `leima init` writes the standard from it, and `paja init` falls
//! back to it when its agent can't propose one. [`files`] gives the text of the standard's
//! files from what was found.

pub mod files;
mod shape;

use std::path::Path;

pub use shape::{structure_file, Shape, Suppression};

/// One stack the table recognised in a folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stack {
    pub name: String,
    /// Relative to the repository root; `.` for the root.
    pub dir: String,
    /// The manifest that shows the stack; it backs every check.
    pub file: String,
    /// The checks, one shell command each.
    pub checks: Vec<String>,
    /// The programs the checks run.
    pub commands: Vec<String>,
    pub high_risk: Vec<String>,
    /// Names of files that only configure a linter, formatter, type checker or test runner. A
    /// file that also holds what a builder must edit (a manifest) is only high risk.
    pub protected: Vec<String>,
    /// GitHub Actions steps (YAML, indented for a step list) that prepare the checks' tools.
    pub setup: String,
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
};

const GO: Shape = Shape {
    extensions: &["go"],
    suppressions: &[Suppression {
        pattern: r"//\s*nolint",
        fix: FIX_LINT,
    }],
    skip_from: None,
};

const DOTNET: Shape = Shape {
    extensions: &["cs"],
    suppressions: &[
        Suppression {
            pattern: r"#pragma\s+warning\s+disable",
            fix: FIX_LINT,
        },
        Suppression {
            pattern: r"SuppressMessage\(",
            fix: FIX_LINT,
        },
    ],
    skip_from: None,
};

/// The shape of the stack whose manifest is `file` (a path from the repository root); none for
/// a stack the table doesn't know.
pub fn shape_of(file: &str) -> Option<&'static Shape> {
    let name = file.rsplit('/').next().unwrap_or(file);
    match name {
        "Cargo.toml" => Some(&RUST),
        "package.json" => Some(&NODE),
        "pyproject.toml" | "requirements.txt" => Some(&PYTHON),
        "go.mod" => Some(&GO),
        _ if is_dotnet_manifest(name) => Some(&DOTNET),
        _ => None,
    }
}

/// A .NET solution or project file, or the SDK's pin.
fn is_dotnet_manifest(name: &str) -> bool {
    name == "global.json"
        || [".sln", ".slnx", ".csproj"]
            .iter()
            .any(|ending| name.len() > ending.len() && name.ends_with(ending))
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}

/// A stack's protected names: its `standard` configuration names always, so a builder can't
/// add one that overrides the settings kept elsewhere, and each of `others` that is a file in
/// `root`.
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

/// The analyzers' configuration of a .NET build besides `.editorconfig`.
const DOTNET_PROTECTED: &[&str] = &[".globalconfig", "Directory.Build.rsp"];

/// The stacks the table knows whose manifest files are in `root`.
pub fn detect(root: &Path) -> Vec<Stack> {
    let has = |name: &str| root.join(name).is_file();
    let mut stacks = Vec::new();
    if has("Cargo.toml") {
        stacks.push(rust(root));
    }
    if has("package.json") {
        stacks.push(node(root));
    }
    if has("pyproject.toml") || has("requirements.txt") {
        stacks.push(python(root));
    }
    if has("go.mod") {
        stacks.push(go(root));
    }
    if let Some(file) = dotnet_manifest(root) {
        stacks.push(dotnet(root, file));
    }
    stacks
}

fn rust(root: &Path) -> Stack {
    Stack {
        name: "rust".into(),
        dir: ".".into(),
        file: "Cargo.toml".into(),
        checks: strings(&[
            "cargo fmt --all --check",
            "cargo clippy --all-targets -- -D warnings",
            "cargo test",
        ]),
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
    }
}

fn node(root: &Path) -> Stack {
    let has = |name: &str| root.join(name).is_file();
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
    Stack {
        name: format!("node ({pm})"),
        dir: ".".into(),
        file: "package.json".into(),
        checks,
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
    }
}

fn python(root: &Path) -> Stack {
    let has = |name: &str| root.join(name).is_file();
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
    Stack {
        name: "python".into(),
        dir: ".".into(),
        file: file.into(),
        checks,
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
    }
}

fn go(root: &Path) -> Stack {
    Stack {
        name: "go".into(),
        dir: ".".into(),
        file: "go.mod".into(),
        checks: strings(&["go vet ./...", "go test ./..."]),
        commands: vec!["go".into()],
        high_risk: strings(&["go.mod", "go.sum"]),
        protected: protected(root, &[".golangci.yml"], GO_PROTECTED),
        setup:
            "      - uses: actions/setup-go@v5\n        with:\n          go-version-file: go.mod\n"
                .into(),
    }
}

/// The .NET manifest at the top of `root`: its first solution, else its first project, else
/// the SDK's pin, by name.
fn dotnet_manifest(root: &Path) -> Option<String> {
    let mut names: Vec<String> = std::fs::read_dir(root)
        .ok()?
        .filter_map(|entry| {
            let entry = entry.ok()?;
            entry.file_type().ok()?.is_file().then_some(())?;
            entry.file_name().into_string().ok()
        })
        .filter(|name| is_dotnet_manifest(name))
        .collect();
    names.sort();
    let rank = |name: &String| match name.rsplit('.').next() {
        Some("sln" | "slnx") => 0,
        Some("csproj") => 1,
        _ => 2,
    };
    names.into_iter().min_by_key(rank)
}

fn dotnet(root: &Path, file: String) -> Stack {
    let pinned = root.join("global.json").is_file();
    let version = if pinned {
        "          global-json-file: global.json\n"
    } else {
        "          dotnet-version: 8.0.x\n"
    };
    Stack {
        name: "dotnet".into(),
        dir: ".".into(),
        file,
        checks: strings(&[
            "dotnet format --verify-no-changes",
            "dotnet build -warnaserror",
            "dotnet test",
        ]),
        commands: vec!["dotnet".into()],
        high_risk: strings(&[
            "global.json",
            "Directory.Build.props",
            "Directory.Build.targets",
            "Directory.Packages.props",
            "NuGet.config",
        ]),
        protected: protected(root, &[".editorconfig"], DOTNET_PROTECTED),
        setup: format!("      - uses: actions/setup-dotnet@v4\n        with:\n{version}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_checks_follow_the_scripts_and_the_lockfile() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"scripts": {"test": "jest", "lint": "eslint ."}}"#,
        )
        .unwrap();
        std::fs::write(dir.path().join("pnpm-lock.yaml"), "").unwrap();
        let stacks = detect(dir.path());
        assert_eq!(stacks[0].name, "node (pnpm)");
        assert_eq!(stacks[0].checks, ["pnpm test", "pnpm run lint"]);
        assert_eq!(stacks[0].commands, ["pnpm"]);
    }

    #[test]
    fn npms_placeholder_test_script_is_no_check() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(
            dir.path().join("package.json"),
            r#"{"scripts": {"test": "echo \"Error: no test specified\" && exit 1"}}"#,
        )
        .unwrap();
        assert!(detect(dir.path())[0].checks.is_empty());
    }

    #[test]
    fn a_dotnet_solution_is_found_by_its_ending_and_pins_the_sdk_it_has() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("App.csproj"), "<Project/>").unwrap();
        std::fs::write(dir.path().join("App.sln"), "").unwrap();
        let stacks = detect(dir.path());
        assert_eq!(stacks.len(), 1);
        assert_eq!(stacks[0].file, "App.sln");
        assert!(stacks[0].setup.contains("dotnet-version"), "{stacks:?}");
        std::fs::write(dir.path().join("global.json"), "{}").unwrap();
        assert!(detect(dir.path())[0].setup.contains("global-json-file"));
        assert!(shape_of("src/App/App.csproj").is_some());
        assert!(shape_of(".csproj").is_none() && shape_of("build.zig").is_none());
    }

    #[test]
    fn nothing_known_is_no_stack() {
        let dir = tempfile::tempdir().unwrap();
        assert!(detect(dir.path()).is_empty());
    }
}
