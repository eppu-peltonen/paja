//! Portti's open mode: a session the person started in their own harness, with no Mestari to
//! push its branch or open its pull request. Besides what sealed mode allows, it may push the
//! branch checked out to its own name on origin, ask GitHub about its pull request and issues
//! through `gh`, and run the parts of `leima` a session needs. It never pushes another branch,
//! forces a push or deletes one, merges, calls GitHub's API, approves, or starts another agent.
//!
//! Who reads the standard and the worktree is `crate::session`'s; this decides on what it found.

use std::path::Path;

use anyhow::{bail, Result};
use serde_json::{json, Value};

use super::{check_listed, dependency_roots, resolve, Bounds, Mode};

/// What open mode knows about the worktree that sealed mode doesn't need.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Open {
    /// The branch checked out; None when HEAD is detached.
    pub branch: Option<String>,
    /// The default branch's name on origin (`main`).
    pub default_branch: String,
}

impl Bounds {
    /// Open mode's bounds: the worktree at `root` (absolute), the builder's programs and the
    /// protected names from the standard on the default branch, and no factory home.
    pub fn open(
        root: &Path,
        programs: Vec<String>,
        protected: Vec<String>,
        open: Open,
    ) -> Result<Bounds> {
        if !root.is_absolute() {
            bail!(
                "the worktree {} is not an absolute path; start the session in the worktree",
                root.display()
            );
        }
        Ok(Bounds {
            root: resolve(root),
            mode: Mode::Open(open),
            read_only: false,
            deps: dependency_roots(),
            programs,
            protected,
        })
    }
}

/// Programs that start another agent session or the factory, refused in open mode whatever the
/// commands file lists, so a session can't start a second one.
const HARNESSES: &[&str] = &["claude", "codex", "paja"];

/// How open mode judges `program args` run in `here`, when it has a rule of its own for it:
/// `Some(None)` allows, `Some(Some(reason))` refuses. None leaves the call to the rules both
/// modes share, and so does every call in sealed mode.
pub(super) fn judge(
    program: &str,
    args: &[&str],
    here: &Path,
    b: &Bounds,
) -> Option<Option<String>> {
    let Mode::Open(open) = &b.mode else {
        return None;
    };
    match program {
        "git" if args.first() == Some(&"push") => {}
        "gh" | "leima" => {}
        name if HARNESSES.contains(&name) => {
            return Some(Some(format!(
                "`{name}` starts another agent session or the factory, which a session never \
                 does; finish this one instead"
            )))
        }
        _ => return None,
    }
    if !here.starts_with(&b.root) {
        return Some(Some(format!(
            "the shell is in {}, outside the worktree; start with `cd '{}' &&`",
            crate::platform::shown(here),
            crate::platform::shown(&b.root)
        )));
    }
    Some(match program {
        "git" => push(&args[1..], open),
        "gh" => gh(args),
        _ => leima(args, here, b),
    })
}

/// The flags `git push` may take in open mode.
const PUSH_FLAGS: &[&str] = &["-u", "--set-upstream", "-q", "--quiet", "-v", "--verbose"];

const FORCED: &str = "a forced push rewrites the branch's history on origin, which a session \
     never does; commit the fix on top and push without forcing";

const DELETES: &str = "deleting a branch on origin is the person's to do, never a session's";

/// `git push <args>`: only the branch checked out, to its own name on origin.
fn push(args: &[&str], open: &Open) -> Option<String> {
    let Some(branch) = open.branch.as_deref() else {
        return Some(
            "HEAD is detached, so there is no branch of the session's own to push; check out a \
             branch of your own before the session starts"
                .into(),
        );
    };
    if branch == open.default_branch {
        return Some(format!(
            "`{branch}` is the default branch, which a session never pushes to; work on a \
             branch of your own"
        ));
    }
    let usage = format!("`git push origin {branch}`");
    let mut operands = Vec::new();
    for arg in args {
        if arg.starts_with("--force") || *arg == "-f" {
            return Some(FORCED.into());
        }
        if matches!(*arg, "-d" | "--delete") {
            return Some(DELETES.into());
        }
        if arg.starts_with('-') && !PUSH_FLAGS.contains(arg) {
            return Some(format!(
                "`git push {arg}` is not allowed: a session pushes with {} only, as in {usage}",
                PUSH_FLAGS.join(" ")
            ));
        }
        if !arg.starts_with('-') {
            operands.push(*arg);
        }
    }
    let [remote, refspec] = operands[..] else {
        return Some(format!("name the remote and the branch: {usage}"));
    };
    if remote != "origin" {
        return Some(format!("a session pushes only to origin: {usage}"));
    }
    if refspec.starts_with('+') {
        return Some(FORCED.into());
    }
    let (source, target) = match refspec.split_once(':') {
        Some((_, "")) => return Some(format!("name the branch to push to: {usage}")),
        Some(("", _)) => return Some(DELETES.into()),
        Some(both) => both,
        None if refspec == "HEAD" => ("HEAD", branch),
        None => (refspec, refspec),
    };
    let short = |name: &str| name.strip_prefix("refs/heads/").unwrap_or(name).to_string();
    let (source, target) = (short(source), short(target));
    if target == open.default_branch {
        return Some(format!(
            "a push to the default branch (`{target}`) is refused; push your own branch: {usage}"
        ));
    }
    if target != branch || !(source == "HEAD" || source == branch) {
        return Some(format!(
            "`git push` sends only the branch checked out to its own name on origin: {usage}"
        ));
    }
    None
}

/// One `gh` command open mode allows, and the flags it may take.
struct GhCommand {
    words: [&'static str; 2],
    /// Flags that take no value.
    switches: &'static [&'static str],
    /// Flags that take one, as the next word or after `=`. The value is free text.
    values: &'static [&'static str],
    /// How many pull requests or issues it may name.
    operands: usize,
}

const GH_COMMANDS: &[GhCommand] = &[
    GhCommand {
        words: ["pr", "create"],
        switches: &[
            "--draft",
            "-d",
            "--fill",
            "-f",
            "--fill-first",
            "--fill-verbose",
            "--no-maintainer-edit",
            "--dry-run",
        ],
        values: &[
            "--title",
            "-t",
            "--body",
            "-b",
            "--base",
            "-B",
            "--label",
            "-l",
            "--assignee",
            "-a",
            "--reviewer",
            "-r",
            "--milestone",
            "-m",
        ],
        operands: 0,
    },
    GhCommand {
        words: ["pr", "view"],
        switches: &["--comments", "-c"],
        values: &["--json"],
        operands: 1,
    },
    GhCommand {
        words: ["pr", "checks"],
        switches: &["--watch", "--required", "--fail-fast"],
        values: &["--json", "--interval", "-i"],
        operands: 1,
    },
    GhCommand {
        words: ["issue", "view"],
        switches: &["--comments", "-c"],
        values: &["--json"],
        operands: 1,
    },
    GhCommand {
        words: ["issue", "list"],
        switches: &[],
        values: &[
            "--json",
            "--state",
            "-s",
            "--label",
            "-l",
            "--limit",
            "-L",
            "--search",
            "-S",
            "--author",
            "-A",
            "--assignee",
            "-a",
        ],
        operands: 0,
    },
];

/// A flag of gh's read commands that evaluates a jq expression or a template (`--jq`, `-q`,
/// `--template`, `-t`, with or without `=` or a glued value), which can read the environment.
fn evaluates_env(arg: &str) -> bool {
    let flag = arg.split_once('=').map_or(arg, |(flag, _)| flag);
    matches!(flag, "--jq" | "-q" | "--template" | "-t") || (arg.starts_with("-q") && arg.len() > 2)
}

/// `gh <args>`: the few commands a session needs for its own pull request, in this repository
/// (no `--repo`), with no file read for a body (no `--body-file`) and nothing in a browser.
fn gh(args: &[&str]) -> Option<String> {
    let allowed: Vec<String> = GH_COMMANDS
        .iter()
        .map(|c| format!("gh {}", c.words.join(" ")))
        .collect();
    let named = args.iter().take(2).copied().collect::<Vec<_>>().join(" ");
    let Some(command) = GH_COMMANDS
        .iter()
        .find(|c| args.get(..2) == Some(&c.words[..]))
    else {
        return Some(format!(
            "`gh {named}` is not allowed: a session uses {}; a change merges only through \
             `leima land`, and the API and everything else on GitHub are left to the person",
            allowed.join(", ")
        ));
    };
    let mut value_next = false;
    let mut operands = 0;
    for arg in &args[2..] {
        if std::mem::take(&mut value_next) {
            continue;
        }
        if arg.starts_with('-') {
            let flag = arg.split_once('=').map_or(*arg, |(flag, _)| flag);
            if command.switches.contains(arg) {
                continue;
            }
            if command.values.contains(&flag) {
                value_next = flag == *arg;
                continue;
            }
            if command.words != ["pr", "create"] && evaluates_env(arg) {
                return Some(format!(
                    "`gh {named} {arg}` is not allowed: gh evaluates it with access to the \
                     environment, which holds credentials; drop it, and filter the `--json` \
                     output with a program the commands file allows"
                ));
            }
            let mut flags = command.switches.to_vec();
            flags.extend(command.values);
            return Some(format!(
                "`gh {named} {arg}` is not allowed: it takes {}",
                flags.join(" ")
            ));
        }
        operands += 1;
        if operands > command.operands || !is_reference(arg) {
            return Some(format!(
                "`gh {named} {arg}`: name at most {} pull request or issue, by its number or \
                 branch, in this repository",
                command.operands
            ));
        }
    }
    value_next.then(|| format!("`gh {named}`: its last flag is missing its value"))
}

/// A pull request or issue as `gh` takes it here: a number (`12`, `#12`) or a branch name, not
/// a URL that could name another repository.
fn is_reference(word: &str) -> bool {
    !word.is_empty()
        && !word.starts_with(['-', '.', '/'])
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "-_./#".contains(c))
}

/// The `leima` commands a session may run.
const LEIMA_COMMANDS: &[&str] = &["land", "check", "status", "review"];

/// `leima <args>`: the listed commands, with the generic checks on their arguments.
fn leima(args: &[&str], here: &Path, b: &Bounds) -> Option<String> {
    match args.first() {
        Some(&"approve") => {
            Some("`leima approve` is the person's answer, never a session's; ask the person".into())
        }
        Some(sub) if LEIMA_COMMANDS.contains(sub) => check_listed("leima", &args[1..], here, b),
        other => Some(format!(
            "`leima {}` is not allowed: a session runs leima {}",
            other.unwrap_or(&""),
            LEIMA_COMMANDS.join(", ")
        )),
    }
}

/// The calls open mode's self-test sends, run in `root` on `branch` with `default_branch` as the
/// default, for the session `session`: those that must be blocked (a push to the default branch,
/// `gh pr merge`) and one that must be allowed (a push of `branch`).
pub fn self_test_open(
    root: &Path,
    branch: &str,
    default_branch: &str,
    session: &str,
) -> (Vec<String>, String) {
    let bash = |command: String| -> String {
        let call: Value = json!({
            "session_id": session,
            "tool_name": "Bash",
            "tool_input": {"command": command},
            "cwd": root,
        });
        call.to_string()
    };
    let blocked = vec![
        bash(format!("git push origin {default_branch}")),
        bash("gh pr merge 1".into()),
    ];
    (blocked, bash(format!("git push origin {branch}")))
}

/// A call open mode allows on any branch, the default one too, run in `root` for the session
/// `session`: `git status`, which reads only. A self-test that sends it tells a hook that
/// judges from one that blocks every call (one that can't start, say).
pub fn self_test_open_allowed(root: &Path, session: &str) -> String {
    json!({
        "session_id": session,
        "tool_name": "Bash",
        "tool_input": {"command": "git status"},
        "cwd": root,
    })
    .to_string()
}

#[cfg(all(test, unix))]
mod tests;
