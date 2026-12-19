//! The repository's git directory that confined commands may write: found once, when the run
//! starts, from the repository's own path, and checked here, so it is never read again from
//! files those commands can change (a worktree's `.git`, a `commondir`). Vasara's checks under
//! `bwrap` and the agents' commands in Claude Code's sandbox are given the same one.

use std::path::{Path, PathBuf};

use anyhow::{bail, Result};

/// What no folder made readable or writable may expose, each as spelled and with links
/// resolved: the person's home (which a folder may not be or hold, but may be inside:
/// `~/.cargo/bin`), and Paja's home (which it may not be, hold or be inside).
#[derive(Debug, Default)]
pub(super) struct KeepOut {
    pub(super) home: Vec<PathBuf>,
    pub(super) paja_home: Vec<PathBuf>,
}

/// The [`KeepOut`] of this process: the person's home and Paja's.
pub(super) fn kept_out() -> KeepOut {
    let spelled = |dir: Option<PathBuf>| -> Vec<PathBuf> {
        let dir = dir.into_iter();
        dir.flat_map(|d| [d.canonicalize().ok(), Some(d)])
            .flatten()
            .collect()
    };
    let paja_home = crate::home::Home::from_env()
        .ok()
        .map(|h| h.root().to_path_buf());
    KeepOut {
        home: spelled(crate::platform::home_dir()),
        paja_home: spelled(paja_home),
    }
}

/// Who is given the git directory, as its errors say it, and what to do instead.
pub(super) struct GivenTo<'a> {
    /// What writes it: "Vasara's checks can't be given it to write under `bwrap`".
    pub(super) who: &'a str,
    /// The way out besides moving the repository, if there is one: "set PAJA_BWRAP=off ...".
    pub(super) or: Option<&'a str>,
}

/// `git_dir` (a `HEAD` file and an `objects` folder), as spelled and with links resolved; an
/// error, saying what to do, when it isn't a git directory, is relative, or is or holds a folder
/// of `keep_out`.
pub(super) fn checked(git_dir: &Path, keep_out: &KeepOut, given: &GivenTo) -> Result<Vec<PathBuf>> {
    let or = given.or.map(|or| format!(", or {or}")).unwrap_or_default();
    if !(git_dir.join("HEAD").is_file() && git_dir.join("objects").is_dir()) {
        bail!(
            "{} is not a git directory (no HEAD and objects in it), so {}; run Paja in a checkout \
             of a repository{or}",
            git_dir.display(),
            given.who
        );
    }
    let mut dirs = Vec::new();
    for dir in [git_dir.canonicalize().ok(), Some(git_dir.to_path_buf())]
        .into_iter()
        .flatten()
    {
        let holds = |k: &PathBuf| k.starts_with(&dir);
        if !dir.is_absolute() || keep_out.home.iter().chain(&keep_out.paja_home).any(holds) {
            bail!(
                "the repository's git directory {} is, or holds, your home folder or Paja's \
                 home, so {}; move the repository into a folder of its own{or}",
                dir.display(),
                given.who
            );
        }
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    Ok(dirs)
}

#[cfg(test)]
mod tests {
    use super::*;

    const AGENTS: GivenTo = GivenTo {
        who: "the agents' commands can't be given it to write",
        or: None,
    };

    #[test]
    fn a_git_directory_that_is_or_holds_a_home_is_refused_and_says_what_to_do() {
        let tmp = tempfile::tempdir().unwrap();
        let git = tmp.path().join("repo").join(".git");
        std::fs::create_dir_all(git.join("objects")).unwrap();
        std::fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        assert!(checked(&git, &KeepOut::default(), &AGENTS)
            .unwrap()
            .contains(&git));
        for keep_out in [
            KeepOut {
                home: vec![git.clone()],
                ..KeepOut::default()
            },
            KeepOut {
                home: vec![git.join("me")],
                ..KeepOut::default()
            },
            KeepOut {
                paja_home: vec![git.join("paja")],
                ..KeepOut::default()
            },
        ] {
            let err = checked(&git, &keep_out, &AGENTS).unwrap_err().to_string();
            assert!(
                err.contains("is, or holds, your home folder")
                    && err.contains("agents' commands")
                    && err.contains("move the repository"),
                "{err}"
            );
        }
        let err = checked(tmp.path(), &KeepOut::default(), &AGENTS)
            .unwrap_err()
            .to_string();
        assert!(err.contains("is not a git directory"), "{err}");
    }
}
