//! The names agents never write, in two tiers. The built-in ones guard Paja itself and no file
//! removes them. The project's own come from `.paja/protected` on its default branch: the files
//! that configure the checks judging a change (a linter's, formatter's, type checker's or test
//! runner's own configuration). Mestari passes that list as `--protected`; without it the hook
//! uses the Rust names it always had. A name matches at any depth, in any letter case, and in
//! the forms Windows reads as the same file (8.3 short names, trailing dots, streams).

use std::path::Path;

use anyhow::{bail, Result};

/// Where the project names the files that configure its checks, read from the default branch.
pub const PROTECTED_FILE: &str = ".paja/protected";

/// Names that guard Paja itself; no `.paja/protected` can remove them.
pub const BUILT_IN: [&str; 4] = [".git", ".github", ".claude", ".gitattributes"];

/// The list when the project has no `.paja/protected`, or Mestari passes no `--protected`.
pub const RUST_NAMES: [&str; 7] = [
    ".cargo",
    "rust-toolchain",
    "rust-toolchain.toml",
    "rustfmt.toml",
    ".rustfmt.toml",
    "clippy.toml",
    ".clippy.toml",
];

/// The Rust names, as the list the hook uses when it is given none.
pub fn rust_names() -> Vec<String> {
    RUST_NAMES.map(String::from).to_vec()
}

/// Parse `.paja/protected`'s text, `None` when the file is missing: then the list is the Rust
/// names, as it was before the file existed. One name per line, `#` comments.
pub fn parse(text: Option<&str>) -> Result<Vec<String>> {
    parse_in(text, PROTECTED_FILE)
}

/// [`parse`] of the file at `path` (`.leima/protected`, say), which its errors name.
pub fn parse_in(text: Option<&str>, path: &str) -> Result<Vec<String>> {
    let Some(text) = text else {
        return Ok(rust_names());
    };
    let mut names: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if !valid_name(line) {
            bail!(
                "{path} line `{line}` is not one file or directory name (letters, \
                 digits, `.`, `_`, `-` or `+`; no path); fix it on the default branch"
            );
        }
        if names.iter().any(|n| n.eq_ignore_ascii_case(line)) {
            bail!(
                "{path} line `{line}` is listed twice; remove the repeat from the \
                 default branch"
            );
        }
        names.push(line.to_string());
    }
    Ok(names)
}

/// A bare name: no path, nothing a shell or Windows reads specially, not `.` or `..`.
fn valid_name(name: &str) -> bool {
    !name.chars().all(|c| c == '.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-+".contains(c))
}

/// How the list travels on the hook's command line: comma-terminated, as `--programs` does.
pub fn encode(names: &[String]) -> String {
    super::encode_programs(names)
}

pub(super) fn decode(text: &str) -> Result<Vec<String>> {
    if !text.ends_with(',') {
        bail!("`--protected {text}` is not a list Mestari wrote (comma-terminated)");
    }
    let names: Vec<String> = text
        .split(',')
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .collect();
    if let Some(bad) = names.iter().find(|n| !valid_name(n)) {
        bail!("`--protected` holds `{bad}`, which is not a plain file name");
    }
    Ok(names)
}

/// Every name a write is refused for: the built-in ones, then the project's.
fn every(list: &[String]) -> impl Iterator<Item = &str> {
    BUILT_IN
        .iter()
        .copied()
        .chain(list.iter().map(String::as_str))
}

/// A Windows 8.3 short name such as `GIT~1` or `RUST-T~1.TOM`: the start of a protected name
/// (leading dot dropped), then `~` and digits. After several names collide, NTFS keeps only
/// the first two letters and adds hex digits of a hash, eight characters in all with the `~`
/// and counter (`GI3F2A~1`, `GI3F2~10`), so any such stem whose first two letters start a
/// protected name counts too.
pub(super) fn short_name_of(word: &str, list: &[String]) -> bool {
    let upper = word.to_uppercase();
    let (stem, tail) = match upper.split_once('~') {
        Some(parts) => parts,
        None => return false,
    };
    let digits = tail.chars().take_while(char::is_ascii_digit).count();
    if stem.is_empty() || digits == 0 {
        return false;
    }
    let chars: Vec<char> = stem.chars().collect();
    // Eight characters in all: a longer counter shortens the hash (`GI3F2~10`, `GI3F~100`).
    let hashed = (chars.len() >= 3
        && chars.len() + 1 + digits == 8
        && chars[2..].iter().all(char::is_ascii_hexdigit))
    .then(|| chars[..2].iter().collect::<String>());
    every(list).any(|name| {
        let name = name.trim_start_matches('.').to_uppercase();
        name.starts_with(stem) || hashed.as_ref().is_some_and(|two| name.starts_with(two))
    })
}

/// `name` as Windows opens it: without a stream after `:` and without trailing dots and spaces.
pub(super) fn windows_name(name: &str) -> &str {
    name.split(':')
        .next()
        .unwrap_or(name)
        .trim_end_matches(['.', ' '])
}

/// A word that is, or could be shorthand for, a protected name: compared with Unicode's upper
/// case, as NTFS folds names (`ruſtfmt.toml` is `rustfmt.toml` there), and without what
/// Windows drops or reads as the same file: trailing dots and spaces (`clippy.toml.`) and a
/// stream after `:` (`clippy.toml::$DATA`).
pub(super) fn is_protected_word(word: &str, list: &[String]) -> bool {
    let word = windows_name(word);
    let upper = word.to_uppercase();
    short_name_of(word, list) || every(list).any(|name| name.to_uppercase() == upper)
}

/// Why a write to `full` (`inner` inside the worktree) is refused, if a part of it has a
/// protected name.
pub(super) fn refusal(inner: &Path, full: &Path, list: &[String]) -> Option<String> {
    let shown = crate::platform::shown(full);
    // Compared without case, for case-insensitive file systems (macOS's default, NTFS), and
    // with Unicode's upper case, as NTFS folds names: `ſ` is `S` there. Windows also opens
    // `clippy.toml.` and `clippy.toml::$DATA` as `clippy.toml`.
    let parts: Vec<String> = inner
        .components()
        .map(|c| windows_name(&c.as_os_str().to_string_lossy()).to_uppercase())
        .collect();
    let named = |name: &str| parts.contains(&name.to_uppercase());
    // Windows 8.3 short names (`GIT~1` for `.git`) reach the same files.
    if parts.iter().any(|part| short_name_of(part, list)) {
        return Some(format!(
            "{shown} is a Windows short name for configuration that agents never change; use \
             the full name"
        ));
    }
    let why = if named(".git") {
        "is git's own data or link to the repository"
    } else if named(".github") {
        "is CI configuration, which runs with the repository's secrets"
    } else if named(".claude") {
        "is Claude Code configuration for later sessions"
    } else if named(".gitattributes") {
        "decides how git shows and stores files, so it could hide a change from the reviewer"
    } else {
        let name = list.iter().find(|name| named(name))?;
        return Some(format!(
            "{shown} configures the checks that judge the change: `{name}` is listed in \
             {PROTECTED_FILE} on the default branch (Paja's Rust names when the project has \
             no such file); agents never change it"
        ));
    };
    Some(format!("{shown} {why}; agents never change it"))
}

#[cfg(test)]
mod tests {
    use super::super::{bounds_for, check, Args, Bounds, HookInput};
    use super::*;
    use serde_json::json;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    /// Whether the hook refuses a write of `path` in a worktree whose list is `list`.
    fn refused(list: &[&str], path: &str) -> Option<String> {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("work");
        std::fs::create_dir_all(&root).unwrap();
        let b = Bounds {
            protected: names(list),
            ..Bounds::new(Some(root.clone()), Some(tmp.path().join("home"))).unwrap()
        };
        let input = HookInput {
            tool_name: "Write".into(),
            tool_input: json!({"file_path": root.join(path), "content": ""}),
            cwd: root,
        };
        check(&input, &b).unwrap()
    }

    #[test]
    fn a_listed_name_is_refused_anywhere_in_any_case_and_by_its_short_name() {
        let list = [".eslintrc.json", "jest.config.js"];
        for path in [
            ".eslintrc.json",
            "packages/web/.eslintrc.json",
            ".ESLintRC.Json",
            "JEST.CONFIG.JS",
            "ESLINT~1.JSO",
            "packages/JEST~1.JS",
        ] {
            let why = refused(&list, path).unwrap_or_else(|| panic!("{path} was allowed"));
            assert!(
                why.contains(PROTECTED_FILE) || why.contains("short name"),
                "{path}: {why}"
            );
        }
        // Windows refuses a name ending in a dot as a spelling, before it looks at the list.
        let why = refused(&list, ".eslintrc.json.").unwrap();
        let expected = if cfg!(windows) {
            "ending in a dot"
        } else {
            PROTECTED_FILE
        };
        assert!(why.contains(expected), "{why}");
        let why = refused(&list, "src/.eslintrc.json").unwrap();
        assert!(why.contains("`.eslintrc.json`"), "{why}");
        assert!(why.contains("on the default branch"), "{why}");
    }

    #[test]
    fn an_unlisted_configuration_file_is_allowed() {
        let list = [".eslintrc.json"];
        for path in [
            "tsconfig.json",
            "pyproject.toml",
            "clippy.toml",
            "src/eslint.rs",
        ] {
            assert_eq!(refused(&list, path), None, "{path}");
        }
    }

    #[test]
    fn the_built_in_names_are_refused_with_an_empty_list() {
        for path in [
            ".git/config",
            ".github/workflows/ci.yml",
            ".claude/x",
            "a/.gitattributes",
        ] {
            assert!(refused(&[], path).is_some(), "{path} was allowed");
        }
        assert_eq!(refused(&[], "rustfmt.toml"), None);
    }

    #[test]
    fn without_protected_the_rust_names_are_refused_and_with_it_only_the_list() {
        let tmp = tempfile::tempdir().unwrap();
        let args = |protected: Option<&str>| Args {
            root: Some(tmp.path().into()),
            home: Some(tmp.path().join("h")),
            stamp: None,
            read_only: false,
            programs: Some("cargo,".into()),
            protected: protected.map(str::to_string),
            turns: None,
            stop: None,
        };
        assert_eq!(bounds_for(args(None)).unwrap().protected, rust_names());
        let given = bounds_for(args(Some("ruff.toml,"))).unwrap();
        assert_eq!(given.protected, names(&["ruff.toml"]));
        assert!(bounds_for(args(Some("ruff.toml"))).is_err());
        for path in ["clippy.toml", "crates/a/rustfmt.toml", ".cargo/config.toml"] {
            assert!(refused(&RUST_NAMES, path).is_some(), "{path} was allowed");
        }
    }

    #[test]
    fn the_file_is_names_and_comments_and_a_missing_one_is_the_rust_names() {
        assert_eq!(parse(None).unwrap(), rust_names());
        let text = "# lint\n.eslintrc.json\n\n  ruff.toml \n";
        assert_eq!(
            parse(Some(text)).unwrap(),
            names(&[".eslintrc.json", "ruff.toml"])
        );
        assert!(parse(Some("")).unwrap().is_empty());
        for bad in ["a/b", "a b", "..", "a,b", "A~1", "x:y", "a\nA"] {
            let why = parse(Some(bad)).unwrap_err().to_string();
            assert!(why.contains(PROTECTED_FILE), "{bad}: {why}");
        }
    }

    #[test]
    fn the_list_travels_comma_terminated() {
        let list = names(&["ruff.toml", ".flake8"]);
        assert_eq!(decode(&encode(&list)).unwrap(), list);
        assert!(decode(&encode(&[])).unwrap().is_empty());
        assert!(decode("ruff.toml").is_err());
        assert!(decode("a/b,").is_err());
    }
}
