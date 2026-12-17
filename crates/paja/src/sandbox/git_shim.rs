//! The git shim: the `git` the sandbox's wrapper puts ahead of the real one when a worktree's
//! `.git` file names a host path the sandbox can't resolve, the variables that tell it where the
//! worktree is, and when a worktree needs it ([`redirect_from`]).

use anyhow::Result;

use super::translate;

/// The variables that tell the git shim where the worktree is, as the sandbox spells its paths.
pub(super) const WORKTREE_ROOT_VAR: &str = "PAJA_WT_ROOT";
pub(super) const WORKTREE_GITDIR_VAR: &str = "PAJA_WT_GITDIR";

/// A `git` that runs in the sandbox ahead of the real one when the worktree's `.git` file holds a
/// host path (`C:/.../.git/worktrees/x`) the sandbox can't resolve. A git command aimed at the
/// worktree (the current directory or the `-C` directories are inside it, after any other global
/// options) gets `--git-dir` and `--work-tree` in the sandbox's spelling; when the caller chose
/// its own work tree (`--work-tree` or a `GIT_WORK_TREE` naming another directory) it gets only
/// `--git-dir`, the repository git would find there itself. A caller that chose its own
/// repository (`--git-dir` or a `GIT_DIR` naming another directory) gets nothing added.
///
/// A git directory passed this way reaches the processes git starts as `GIT_DIR` and
/// `GIT_WORK_TREE`, so a nested git that does reach the shim could inherit the worktree's. Each is
/// decided on its own: an inherited `GIT_DIR` that is the worktree's git directory is cleared for
/// a command aimed outside the worktree, and an inherited `GIT_WORK_TREE` that is the worktree is
/// cleared for a command aimed outside it or at another repository of the caller's choosing,
/// and so is an inherited `GIT_INDEX_FILE` in the worktree's git directory. A value naming any
/// other directory is the caller's own and left alone. A caller that sets any of them to
/// the worktree's own can't be told from git handing it down, so it is treated the same way.
/// Git puts its own exec directory first on `PATH` for hooks and `!` aliases, so a git called
/// there usually runs the real git, not this shim. A relative value is read, as git reads it,
/// against the directory after any `-C`; git hands down absolute ones, except the `.` it gives
/// a hook as `GIT_WORK_TREE`, which a hook that runs git in another directory makes the
/// caller's own. Paths are compared by identity (`-ef`: each directory from the target up to
/// `/` against the root, and the git directories), not by spelling, so separators, case, short
/// names (`RUNNER~1`), symlinks and mount spellings don't matter. `clone` and `init` are never
/// redirected: they make a repository where their arguments say, so a test that clones from
/// inside the worktree gets a clone of its own, and an inherited worktree `GIT_DIR`,
/// `GIT_WORK_TREE` or `GIT_INDEX_FILE` is cleared for them. Only the subcommand as written
/// counts: an alias of them is redirected like any other command. A repository of its own
/// inside the worktree (one a test made there: a `.git` file, a `.git` directory holding a
/// `HEAD`, or a bare repository) is not the worktree, and commands in it are not redirected
/// either. An empty `.git` directory, which git passes over, doesn't count.
pub(super) const GIT_SHIM: &str = r#"#!/bin/sh
# Every path below runs PAJA_REAL_GIT: never this shim itself, which would run forever.
if [ -z "$PAJA_REAL_GIT" ] || [ "$PAJA_REAL_GIT" -ef "$0" ]; then
  echo "paja git shim: PAJA_REAL_GIT (${PAJA_REAL_GIT:-unset}) is not a real git; it would run this shim again" >&2
  exit 127
fi
dir=.
want=0
skip=0
gd=none
wt=none
fgd=0
fwt=0
gdv=
ix=none
sub=
for a in "$@"; do
  if [ "$want" = 2 ]; then
    gdv=$a
    want=0
    continue
  fi
  if [ "$want" = 1 ]; then
    dir=$(cd "$dir" 2>/dev/null && cd "$a" 2>/dev/null && pwd -P) || dir=/nonexistent-paja
    want=0
    continue
  fi
  if [ "$skip" = 1 ]; then
    skip=0
    continue
  fi
  case "$a" in
    -C) want=1 ;;
    -c|--namespace|--super-prefix|--config-env|--attr-source) skip=1 ;;
    --git-dir) fgd=1; want=2 ;;
    --work-tree) fwt=1; skip=1 ;;
    --git-dir=*) fgd=1; gdv=${a#--git-dir=} ;;
    --work-tree=*) fwt=1 ;;
    -*) ;;
    *) sub=$a; break ;;
  esac
done
# Git reads a relative value after any `-C`.
at() { case "$1" in /*) printf '%s' "$1" ;; *) printf '%s' "$dir/$1" ;; esac; }
if [ -n "${GIT_DIR:-}" ]; then
  if [ "$GIT_DIR" = "$PAJA_WT_GITDIR" ] || [ "$(at "$GIT_DIR")" -ef "$PAJA_WT_GITDIR" ]; then gd=inherited; else gd=own; fi
fi
if [ -n "${GIT_WORK_TREE:-}" ]; then
  if [ "$GIT_WORK_TREE" = "$PAJA_WT_ROOT" ] || [ "$(at "$GIT_WORK_TREE")" -ef "$PAJA_WT_ROOT" ]; then wt=inherited; else wt=own; fi
fi
if [ -n "${GIT_INDEX_FILE:-}" ] && [ "$(dirname "$(at "$GIT_INDEX_FILE")")" -ef "$PAJA_WT_GITDIR" ]; then ix=inherited; fi
# `clone` and `init` make a repository where their arguments say, not the one the current
# directory is in: the worktree's git directory and work tree must not reach them (a clone
# would refuse, or check out into the worktree), unless the caller chose them.
case "$sub" in
  clone|init)
    if [ "$fgd" = 0 ] && [ "$gd" = inherited ]; then unset GIT_DIR; fi
    if [ "$fwt" = 0 ] && [ "$wt" = inherited ]; then unset GIT_WORK_TREE; fi
    if [ "$ix" = inherited ]; then unset GIT_INDEX_FILE; fi
    exec "$PAJA_REAL_GIT" "$@"
    ;;
esac
if [ "$fgd" = 1 ] || [ "$gd" = own ]; then
  # The caller chose a repository: the worktree's inherited work tree and index belong to it
  # only when that is the worktree's own git directory.
  chosen=${gdv:-$GIT_DIR}
  if [ "$fgd" = 0 ] || { [ "$chosen" != "$PAJA_WT_GITDIR" ] && ! [ "$(at "$chosen")" -ef "$PAJA_WT_GITDIR" ]; }; then
    if [ "$wt" = inherited ]; then unset GIT_WORK_TREE; fi
    if [ "$ix" = inherited ]; then unset GIT_INDEX_FILE; fi
  fi
  exec "$PAJA_REAL_GIT" "$@"
fi
p=$(cd "$dir" 2>/dev/null && pwd -P)
while [ -n "$p" ]; do
  if [ "$p" -ef "$PAJA_WT_ROOT" ]; then
    if [ "$fwt" = 1 ] || [ "$wt" = own ]; then
      exec "$PAJA_REAL_GIT" --git-dir="$PAJA_WT_GITDIR" "$@"
    fi
    exec "$PAJA_REAL_GIT" --git-dir="$PAJA_WT_GITDIR" --work-tree="$PAJA_WT_ROOT" "$@"
  fi
  # A repository of its own inside the worktree (a test's clone, or a bare one), found the way
  # git's own search finds one: a `.git` file, a `.git` directory with a HEAD, or a git
  # directory itself.
  if [ -f "$p/.git" ] || [ -f "$p/.git/HEAD" ] || { [ -f "$p/HEAD" ] && [ -d "$p/objects" ] && [ -d "$p/refs" ]; }; then
    break
  fi
  [ "$p" = / ] && break
  p=$(dirname "$p")
done
if [ "$gd" = inherited ]; then unset GIT_DIR; fi
if [ "$wt" = inherited ]; then unset GIT_WORK_TREE; fi
if [ "$ix" = inherited ]; then unset GIT_INDEX_FILE; fi
exec "$PAJA_REAL_GIT" "$@""#;

/// The last line of [`GIT_SHIM`], the same in every release's shim, by which the wrapper knows a
/// `git` on `PATH` is a shim and not the real git.
pub(super) const SHIM_LAST: &str = r#"exec "$PAJA_REAL_GIT" "$@""#;

/// The worktree root and its git directory, both as the sandbox spells them, when `dot_git` (the
/// content of the worktree's `.git` file) points at a host path. `None` for a plain repository,
/// a relative gitdir (it resolves the same in the sandbox) or a host whose paths need no
/// translation.
pub(super) fn redirect_from(root: &str, dot_git: &str) -> Result<Option<(String, String)>> {
    let Some(gitdir) = dot_git
        .lines()
        .next()
        .and_then(|l| l.strip_prefix("gitdir:"))
        .map(str::trim)
    else {
        return Ok(None);
    };
    let translated = translate(gitdir)?;
    if translated == gitdir {
        return Ok(None);
    }
    Ok(Some((root.to_string(), translated)))
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::Command;

    use super::super::tests::shell_path;
    use super::*;

    #[test]
    fn a_host_gitdir_gets_the_sandbox_spelling() {
        let dot_git = "gitdir: C:/repo/.git/worktrees/w\n";
        if cfg!(windows) {
            assert_eq!(
                redirect_from("/c/envs/w", dot_git).unwrap(),
                Some((
                    "/c/envs/w".to_string(),
                    "/c/repo/.git/worktrees/w".to_string()
                ))
            );
        }
        // A relative gitdir resolves the same in the sandbox; a plain checkout has no file.
        assert_eq!(
            redirect_from("/w", "gitdir: ../repo/.git/worktrees/w\n").unwrap(),
            None
        );
        assert_eq!(redirect_from("/w", "not a gitdir file").unwrap(), None);
    }

    /// Run the git shim with a fake real git that prints the `GIT_DIR` and `GIT_WORK_TREE` it
    /// gets, from `cwd`, for worktree root `root_s` (as the sandbox would spell it).
    fn shim_sees(root_s: &str, cwd: &Path, args: &[&str]) -> String {
        shim_sees_with(root_s, cwd, args, None)
    }

    /// Like `shim_sees`, with `GIT_DIR` set in the shim's environment when given.
    fn shim_sees_with(root_s: &str, cwd: &Path, args: &[&str], git_dir: Option<&str>) -> String {
        let env: Vec<(&str, &str)> = git_dir.map(|g| ("GIT_DIR", g)).into_iter().collect();
        shim_sees_in(root_s, "/gitdirs/w", cwd, args, &env)
    }

    /// Like `shim_sees`, for the worktree git directory `gitdir_s` and with `env` set.
    fn shim_sees_in(
        root_s: &str,
        gitdir_s: &str,
        cwd: &Path,
        args: &[&str],
        env: &[(&str, &str)],
    ) -> String {
        let tools = tempfile::tempdir().unwrap();
        let slash = |p: &Path| p.display().to_string().replace('\\', "/");
        let shim = tools.path().join("shim");
        let real = tools.path().join("real");
        std::fs::write(&shim, GIT_SHIM).unwrap();
        std::fs::write(
            &real,
            "#!/bin/sh\ndir=; tree=; wt=\nfor a in \"$@\"; do case \"$a\" in --git-dir=*) dir=${a#--git-dir=} ;; --work-tree=*) tree=${a#--work-tree=} ;; esac; done\nif [ -n \"${GIT_WORK_TREE:-}\" ]; then wt=\" wt=$GIT_WORK_TREE\"; fi\nif [ -n \"${GIT_INDEX_FILE:-}\" ]; then wt=\"$wt ix=$GIT_INDEX_FILE\"; fi\necho \"dir=$dir tree=$tree env=${GIT_DIR:-}$wt\"\n",
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut cmd = Command::new("sh");
        cmd.arg(slash(&shim))
            .args(args)
            .current_dir(cwd)
            .env("PAJA_REAL_GIT", slash(&real))
            .env(WORKTREE_ROOT_VAR, root_s)
            .env(WORKTREE_GITDIR_VAR, gitdir_s)
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .envs(env.iter().copied());
        // A process another test forked while the fake git was still open for writing holds it
        // until that process execs, and running it meanwhile fails with "Text file busy": run
        // the shim again rather than read that as what it sees.
        for attempt in 1.. {
            let out = cmd.output().unwrap();
            let busy = String::from_utf8_lossy(&out.stderr).contains("Text file busy");
            if !busy || attempt == 50 {
                return String::from_utf8_lossy(&out.stdout).trim().to_string();
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        unreachable!("the loop returns by its 50th attempt")
    }

    #[test]
    fn the_git_shim_redirects_only_git_commands_aimed_at_the_worktree() {
        let root = tempfile::tempdir().unwrap();
        let sub = root.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        let other = tempfile::tempdir().unwrap();
        let root_s = shell_path(root.path());
        let hit = |out: String| out == format!("dir=/gitdirs/w tree={root_s} env=");
        let miss = |out: String| out == "dir= tree= env=";

        assert!(hit(shim_sees(&root_s, root.path(), &["status"])));
        assert!(hit(shim_sees(&root_s, &sub, &["status"])));
        assert!(miss(shim_sees(&root_s, other.path(), &["status"])));
        // `-C` moves the command into or out of the worktree.
        let sub_s = shell_path(&sub);
        let other_s = shell_path(other.path());
        assert!(hit(shim_sees(
            &root_s,
            other.path(),
            &["-C", &sub_s, "status"]
        )));
        assert!(miss(shim_sees(
            &root_s,
            root.path(),
            &["-C", &other_s, "status"]
        )));
        // Other global options before `-C` don't stop the scan.
        assert!(hit(shim_sees(
            &root_s,
            other.path(),
            &["-c", "k=v", "--no-pager", "-C", &sub_s, "status"]
        )));
        assert!(miss(shim_sees(
            &root_s,
            root.path(),
            &["--no-pager", "-c", "k=v", "-C", &other_s, "status"]
        )));
        // A `-C` after the subcommand belongs to the subcommand.
        assert!(miss(shim_sees(
            &root_s,
            other.path(),
            &["log", "-C", &sub_s]
        )));
        // A git directory the caller chose is left alone.
        assert!(miss(shim_sees(
            &root_s,
            root.path(),
            &["--git-dir", "/x", "status"]
        )));
    }

    #[test]
    fn the_git_shim_never_redirects_clone_init_or_a_repository_they_made() {
        let root = tempfile::tempdir().unwrap();
        let sub = root.path().join("sub");
        std::fs::create_dir(&sub).unwrap();
        let root_s = shell_path(root.path());
        let sub_s = shell_path(&sub);
        let miss = "dir= tree= env=";
        // From inside the worktree, as a test's `git clone` runs in the crate directory.
        for args in [
            &["clone", "-q", "/src", "/dst"][..],
            &["-c", "k=v", "clone", "/src", "/dst"],
            &["--attr-source", "HEAD", "clone", "/src", "/dst"],
            &["-C", &sub_s, "init", "-q", "/new"],
            &["init", "-q", "/new"],
        ] {
            assert_eq!(shim_sees(&root_s, &sub, args), miss, "{args:?}");
        }
        // The worktree's inherited git directory, work tree and index are cleared for them...
        // A real directory: the index is known by its directory's identity.
        let gitdir = tempfile::tempdir().unwrap();
        let gitdir_owned = shell_path(gitdir.path());
        let gitdir_s = gitdir_owned.as_str();
        let index = format!("{gitdir_s}/index");
        let inherited = [
            ("GIT_DIR", gitdir_s),
            ("GIT_WORK_TREE", root_s.as_str()),
            ("GIT_INDEX_FILE", index.as_str()),
        ];
        assert_eq!(
            shim_sees_in(
                &root_s,
                gitdir_s,
                root.path(),
                &["clone", "/s", "/d"],
                &inherited
            ),
            miss
        );
        // ...and a caller's own are kept.
        assert_eq!(
            shim_sees_in(
                &root_s,
                gitdir_s,
                root.path(),
                &["clone", "/s", "/d"],
                &[("GIT_DIR", "/x"), ("GIT_WORK_TREE", "/y")]
            ),
            "dir= tree= env=/x wt=/y"
        );
        // A repository made inside the worktree is its own: commands in it aren't redirected,
        // and the worktree's inherited git directory is cleared for them.
        let nested = sub.join("clone");
        std::fs::create_dir_all(nested.join(".git")).unwrap();
        // An empty `.git` is no repository: git passes over it, and so does the shim.
        assert_eq!(
            shim_sees(&root_s, &nested, &["log"]),
            format!("dir=/gitdirs/w tree={root_s} env=")
        );
        std::fs::write(nested.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        let deeper = nested.join("src");
        std::fs::create_dir(&deeper).unwrap();
        assert_eq!(shim_sees(&root_s, &nested, &["log"]), miss);
        assert_eq!(shim_sees(&root_s, &deeper, &["status"]), miss);
        assert_eq!(
            shim_sees(&root_s, root.path(), &["-C", &shell_path(&nested), "log"]),
            miss
        );
        assert_eq!(
            shim_sees_in(&root_s, gitdir_s, &nested, &["log"], &inherited),
            miss
        );
        // A worktree made with `git worktree add` or `clone --separate-git-dir` has a `.git`
        // file, and a bare repository is a git directory itself.
        let linked = sub.join("linked");
        std::fs::create_dir(&linked).unwrap();
        std::fs::write(linked.join(".git"), "gitdir: /elsewhere\n").unwrap();
        assert_eq!(shim_sees(&root_s, &linked, &["log"]), miss);
        let bare = sub.join("b.git");
        std::fs::create_dir_all(bare.join("objects")).unwrap();
        std::fs::create_dir_all(bare.join("refs")).unwrap();
        std::fs::write(bare.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        assert_eq!(shim_sees(&root_s, &bare, &["config", "x.y", "1"]), miss);
        // Only the subcommand counts: `clone` as an argument of another one is redirected.
        assert_eq!(
            shim_sees(&root_s, root.path(), &["log", "clone"]),
            format!("dir=/gitdirs/w tree={root_s} env=")
        );
    }

    #[test]
    fn the_git_shim_clears_an_inherited_git_dir_outside_the_worktree_only() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let root_s = shell_path(root.path());
        let other_s = shell_path(other.path());
        let inherited = Some("/gitdirs/w");
        let outside = "dir= tree= env=";
        // Git handed the worktree's git directory to a nested git aimed elsewhere: cleared.
        assert_eq!(
            shim_sees_with(&root_s, other.path(), &["status"], inherited),
            outside
        );
        assert_eq!(
            shim_sees_with(&root_s, root.path(), &["-C", &other_s, "status"], inherited),
            outside
        );
        // Inside the worktree it is still redirected.
        assert_eq!(
            shim_sees_with(&root_s, root.path(), &["status"], inherited),
            format!("dir=/gitdirs/w tree={root_s} env=/gitdirs/w")
        );
        // A caller's own GIT_DIR is left alone, inside the worktree or out.
        assert_eq!(
            shim_sees_with(&root_s, root.path(), &["status"], Some("/x")),
            "dir= tree= env=/x"
        );
        assert_eq!(
            shim_sees_with(&root_s, other.path(), &["status"], Some("/x")),
            "dir= tree= env=/x"
        );
    }

    #[test]
    fn the_git_shim_knows_the_inherited_git_directory_and_work_tree_by_identity() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let gitdirs = tempfile::tempdir().unwrap();
        let gitdir = gitdirs.path().join("w");
        std::fs::create_dir(&gitdir).unwrap();
        let root_s = shell_path(root.path());
        let gitdir_s = shell_path(&gitdir);
        // The same directories, spelled another way.
        let gitdir_other = format!("{}/./w", shell_path(gitdirs.path()));
        let root_other = format!("{root_s}/.");
        let sees = |cwd: &Path, env: &[(&str, &str)]| {
            shim_sees_in(&root_s, &gitdir_s, cwd, &["status"], env)
        };
        let outside = "dir= tree= env=";
        // Git handed the worktree's git directory down in another spelling: still cleared.
        assert_eq!(sees(other.path(), &[("GIT_DIR", &gitdir_other)]), outside);
        // An inherited GIT_WORK_TREE, with GIT_DIR or on its own, is cleared too.
        assert_eq!(
            sees(
                other.path(),
                &[("GIT_DIR", &gitdir_s), ("GIT_WORK_TREE", &root_s)]
            ),
            outside
        );
        assert_eq!(
            sees(other.path(), &[("GIT_WORK_TREE", &root_other)]),
            outside
        );
        // Inside the worktree it is redirected, the variable left as it was.
        assert_eq!(
            sees(root.path(), &[("GIT_WORK_TREE", &root_s)]),
            format!("dir={gitdir_s} tree={root_s} env= wt={root_s}")
        );
        // A work tree the caller chose is left alone; inside the worktree the command still gets
        // the worktree's git directory, which git would find there itself.
        let other_s = shell_path(other.path());
        assert_eq!(
            sees(root.path(), &[("GIT_WORK_TREE", &other_s)]),
            format!("dir={gitdir_s} tree= env= wt={other_s}")
        );
        assert_eq!(
            sees(other.path(), &[("GIT_WORK_TREE", &other_s)]),
            format!("dir= tree= env= wt={other_s}")
        );
        // Each variable is decided on its own: an inherited GIT_DIR beside the caller's own
        // GIT_WORK_TREE, or beside `--work-tree`, is still cleared outside the worktree.
        assert_eq!(
            sees(
                other.path(),
                &[("GIT_DIR", &gitdir_s), ("GIT_WORK_TREE", &other_s)]
            ),
            format!("dir= tree= env= wt={other_s}")
        );
        let flag = format!("--work-tree={other_s}");
        assert_eq!(
            shim_sees_in(
                &root_s,
                &gitdir_s,
                other.path(),
                &[&flag, "status"],
                &[("GIT_DIR", &gitdir_s)]
            ),
            format!("dir= tree={other_s} env=")
        );
        // Inside the worktree an inherited GIT_DIR in another spelling is still redirected.
        assert_eq!(
            sees(root.path(), &[("GIT_DIR", &gitdir_other)]),
            format!("dir={gitdir_s} tree={root_s} env={gitdir_other}")
        );
        // A repository the caller chose keeps its GIT_DIR, and loses the worktree's inherited
        // work tree, which isn't its.
        assert_eq!(
            sees(
                root.path(),
                &[("GIT_DIR", "/x"), ("GIT_WORK_TREE", &root_s)]
            ),
            "dir= tree= env=/x"
        );
        // So does `--git-dir` naming another repository, in either form; one naming the
        // worktree's own git directory keeps the work tree that goes with it.
        let flagged = |args: &[&str], env: &[(&str, &str)]| {
            shim_sees_in(&root_s, &gitdir_s, root.path(), args, env)
        };
        let inherited_tree = [("GIT_WORK_TREE", root_s.as_str())];
        assert_eq!(
            flagged(&["--git-dir=/x", "status"], &inherited_tree),
            "dir=/x tree= env="
        );
        assert_eq!(
            flagged(&["--git-dir", "/x", "status"], &inherited_tree),
            "dir= tree= env="
        );
        let own_dir = format!("--git-dir={gitdir_s}");
        assert_eq!(
            flagged(&[&own_dir, "status"], &inherited_tree),
            format!("dir={gitdir_s} tree= env= wt={root_s}")
        );
        let index = format!("{gitdir_s}/index");
        assert_eq!(
            flagged(
                &[&own_dir, "status"],
                &[("GIT_WORK_TREE", &root_s), ("GIT_INDEX_FILE", &index)]
            ),
            format!("dir={gitdir_s} tree= env= wt={root_s} ix={index}")
        );
        // A relative `GIT_WORK_TREE` is read after `-C` too: a hook's `.` is the worktree only
        // for a git run there.
        let other_s = other.path().to_str().unwrap();
        assert_eq!(
            flagged(&["-C", other_s, "status"], &[("GIT_WORK_TREE", ".")]),
            "dir= tree= env= wt=."
        );
        assert_eq!(
            flagged(&["status"], &[("GIT_WORK_TREE", ".")]),
            format!("dir={gitdir_s} tree={root_s} env= wt=.")
        );
        // A relative `--git-dir` is read after `-C`, as git reads it.
        let gitdirs_s = gitdirs.path().to_str().unwrap();
        assert_eq!(
            flagged(&["-C", gitdirs_s, "--git-dir=w", "status"], &inherited_tree),
            format!("dir=w tree= env= wt={root_s}")
        );
        assert_eq!(
            flagged(&["--git-dir", &gitdir_other, "status"], &inherited_tree),
            format!("dir= tree= env= wt={root_s}")
        );
        // An index file git handed down from the worktree's git directory goes with it.
        assert_eq!(
            sees(
                other.path(),
                &[("GIT_DIR", &gitdir_s), ("GIT_INDEX_FILE", &index)]
            ),
            outside
        );
        assert_eq!(
            sees(
                root.path(),
                &[("GIT_DIR", "/x"), ("GIT_INDEX_FILE", &index)]
            ),
            "dir= tree= env=/x"
        );
        // Inside the worktree it stays, beside the redirect.
        assert_eq!(
            sees(root.path(), &[("GIT_INDEX_FILE", &index)]),
            format!("dir={gitdir_s} tree={root_s} env= ix={index}")
        );
        // A symlink to the worktree's git directory is the same directory.
        #[cfg(unix)]
        {
            let link = gitdirs.path().join("link");
            std::os::unix::fs::symlink(&gitdir, &link).unwrap();
            let link_s = shell_path(&link);
            assert_eq!(sees(other.path(), &[("GIT_DIR", &link_s)]), outside);
        }
    }
}
