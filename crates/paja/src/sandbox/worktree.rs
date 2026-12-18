//! What the commands a worktree's steps run in the sandbox leave there: a build directory and a
//! temporary folder for each worktree, and the processes each step starts. Their names, and the
//! scripts that remove them once their step or worktree is done. See "Builds" in
//! `docs/design/architecture.md`.

use std::sync::atomic::{AtomicU64, Ordering};

use super::{script_hash, Disk};

/// Names the directory of [`TARGETS`] that cargo builds in for a command's working directory:
/// [`target_key`] of it. The wrapper turns it into `CARGO_TARGET_DIR` and removes it.
pub(super) const TARGET_VAR: &str = "PAJA_TARGET";

/// Where cargo builds in the sandbox, one directory per working directory: on the sandbox's own
/// disk, never in the mounted worktree. On a Windows host the mount loses files the compiler has
/// just written (`rust-lld: cannot open ....rcgu.o`), and cargo's file locks there can't be
/// relied on to keep two cargo processes in one target directory apart.
pub(super) const TARGETS: &str = "$HOME/.cache/paja-target";

/// The file in each of [`TARGETS`]' directories that names the working directory it builds for,
/// so [`PRUNE_TARGETS`] can remove the ones whose worktree is gone.
pub(super) const TARGET_DIR_FILE: &str = ".paja-dir";

/// Removes the build directories whose worktree no longer exists. Only real directories (no
/// symlinks) that name their worktree are touched, and only when nothing in their top two levels
/// changed for an hour (the wrapper rewrites `.paja-dir` on every command, and cargo writes under
/// `debug/` while it builds), so a mount that is missing for a moment never costs a worker that is
/// building its build. A worktree made again at the same path in the instant between the checks
/// and the removal loses its new build, which costs one rebuild. A `find` that fails keeps the
/// build. It never fails.
pub(super) const PRUNE_TARGETS: &str = r#"t="$HOME/.cache/paja-target"
if [ -d "$t" ] && [ ! -L "$t" ]; then
  for d in "$t"/*; do
    [ -d "$d" ] && [ ! -L "$d" ] && [ -f "$d/.paja-dir" ] && [ ! -L "$d/.paja-dir" ] || continue
    recent=$(find "$d" -maxdepth 2 -mmin -60 2>/dev/null) || continue
    [ -n "$recent" ] && continue
    w=$(cat "$d/.paja-dir")
    [ -n "$w" ] && [ ! -d "$w" ] && rm -rf "$d"
  done
fi
exit 0"#;

/// The directory name under [`TARGETS`] for the sandbox path `root`: its last component, made
/// safe for a file name, and a hash of the whole path, so two worktrees never share one.
pub(super) fn target_key(root: &str) -> String {
    let name: String = root
        .trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or_default()
        // A leading `.` would hide the directory from the prune's `*`.
        .trim_start_matches('.')
        .chars()
        .map(|c| match c {
            c if c.is_ascii_alphanumeric() || "-_.".contains(c) => c,
            _ => '_',
        })
        .take(64)
        .collect();
    format!("{name}-{}", &script_hash(root)[..12])
}

/// The folder in each of [`TARGETS`]' directories that commands get as `TMPDIR`, so what tests
/// leave there goes with the build directory instead of filling the sandbox's shared `/tmp`.
const TMP_DIR: &str = ".paja-tmp";

/// The wrapper's part that turns [`TARGET_VAR`] into `CARGO_TARGET_DIR` and `TMPDIR`, marks the
/// build directory with its working directory ([`TARGET_DIR_FILE`]) and removes the variable.
pub(super) fn wrap_build() -> String {
    format!(
        r#"if [ -n "${{{TARGET_VAR}:-}}" ]; then
  CARGO_TARGET_DIR="{TARGETS}/${{{TARGET_VAR}}}"; export CARGO_TARGET_DIR
  mkdir -p "$CARGO_TARGET_DIR" && pwd > "$CARGO_TARGET_DIR/{TARGET_DIR_FILE}" || true
  mkdir -p "$CARGO_TARGET_DIR/{TMP_DIR}" && TMPDIR="$CARGO_TARGET_DIR/{TMP_DIR}" && export TMPDIR
fi
unset {TARGET_VAR}"#
    )
}

/// The script that removes the build directory of `key` ([`target_key`]), its temporary folder
/// with it, at once: its worktree was just removed. `key` is a plain file name, so quoting it is
/// enough. It never fails.
pub(super) fn remove_build(key: &str) -> String {
    format!("d=\"{TARGETS}/{key}\"; [ -d \"$d\" ] && [ ! -L \"$d\" ] && rm -rf \"$d\"; exit 0")
}

/// The variable each step's command carries into the sandbox, set to its [`step_tag`]: every
/// process the step starts inherits it, also one handed over to the sandbox's first process, so
/// [`end_step`] finds them all and no other step's.
pub(super) const STEP_VAR: &str = "PAJA_STEP";

/// A tag no other step of this or any other Paja process has: the worktree's `key`, this
/// process's id and a count.
pub(super) fn step_tag(key: &str) -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    format!("{key}.{}.{n}", std::process::id())
}

/// The script that ends every process in the sandbox whose [`STEP_VAR`] is `tag` (a
/// [`step_tag`]: a plain file name), looked for a few times over, since one may start another
/// while the first is being ended. A process of another step or worktree is never touched. It
/// never fails.
pub(super) fn end_step(tag: &str) -> String {
    format!(
        r#"for round in 1 2 3; do
  for e in /proc/[0-9]*/environ; do
    p=${{e#/proc/}}; p=${{p%/environ}}
    [ "$p" = "$$" ] && continue
    tr '\0' '\n' < "$e" 2>/dev/null | grep -qxF '{STEP_VAR}={tag}' && kill -KILL "$p" 2>/dev/null
  done
done
exit 0"#
    )
}

/// How many of the largest directories [`disk_script`] names.
const LARGEST_SHOWN: usize = 5;

/// The script that prints the free space on the disk the builds and test files fill, in KiB, on
/// one line: all that deciding whether there is room needs, and cheap (no `du`).
pub(super) const FREE_SCRIPT: &str = r#"df -Pk "$HOME" | awk 'NR == 2 { print $4 }'"#;

/// [`FREE_SCRIPT`], then the largest build directories and folders in `/tmp`, largest first, as
/// `du -sk` does (KiB, a tab, the path), at most [`LARGEST_SHOWN`] of them. [`disk`] reads it.
pub(super) fn disk_script() -> String {
    format!(
        r#"{FREE_SCRIPT}
du -sk "{TARGETS}"/* /tmp/* /tmp/.[!.]* 2>/dev/null | sort -rn | head -n {LARGEST_SHOWN}"#
    )
}

/// What [`disk_script`] (or [`FREE_SCRIPT`], with no directories) printed, as a [`Disk`]; None
/// when the first line is no number.
pub(super) fn disk(printed: &str) -> Option<Disk> {
    let mut lines = printed.lines();
    let free = lines.next()?.trim().parse::<u64>().ok()? * 1024;
    let largest = lines
        .filter_map(|line| {
            let (size, path) = line.split_once('\t')?;
            Some((path.to_string(), size.trim().parse::<u64>().ok()? * 1024))
        })
        .take(LARGEST_SHOWN)
        .collect();
    Some(Disk { free, largest })
}

/// Removes, besides what [`PRUNE_TARGETS`] removes, the test folders older tests left in the
/// shared `/tmp` (the `.tmp*` ones test runs make) in which nothing changed for an hour: a
/// running step's test files are in its own temporary folder ([`TMP_DIR`]), never there. Only
/// real directories of the sandbox's user are touched. It never fails.
pub(super) const PRUNE_TMP: &str = r#"for d in /tmp/.tmp*; do
  [ -d "$d" ] && [ ! -L "$d" ] && [ -O "$d" ] || continue
  recent=$(find "$d" -mmin -60 2>/dev/null) || continue
  [ -n "$recent" ] && continue
  rm -rf "$d"
done
exit 0"#;

#[cfg(test)]
mod tests {
    use super::super::tests::shell_path;
    use super::super::wrap;
    use super::*;
    use std::path::Path;
    use std::process::Command;

    /// Runs `script` through the wrapper in `cwd` with `home` as `HOME`, as a command in the
    /// sandbox runs, with the build directory `target` names, and returns what it printed.
    fn wrapped(home: &Path, cwd: &Path, script: &str, target: Option<&str>) -> String {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", &wrap(), "sh", "sh", "-c", script])
            .current_dir(cwd)
            .env("HOME", shell_path(home))
            .env_remove("CARGO_TARGET_DIR")
            .env_remove("TMPDIR")
            .env_remove(TARGET_VAR);
        if let Some(key) = target {
            cmd.env(TARGET_VAR, key);
        }
        let out = cmd.output().unwrap();
        assert!(out.status.success(), "{out:?}");
        String::from_utf8(out.stdout).unwrap()
    }

    /// A worktree's commands keep their test files in its build directory, and removing the
    /// worktree removes both at once, leaving another worktree's alone.
    #[test]
    fn removing_a_worktree_removes_its_build_and_temporary_folder_only() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let seen = wrapped(
            home.path(),
            work.path(),
            "echo \"$TMPDIR\"; mktemp -d",
            Some("w-1"),
        );
        let mut lines = seen.lines();
        let tmp = lines.next().unwrap();
        assert!(
            tmp.ends_with(&format!("/paja-target/w-1/{TMP_DIR}")),
            "{seen}"
        );
        assert!(lines.next().unwrap().starts_with(tmp), "{seen}");
        wrapped(home.path(), work.path(), "mktemp -d", Some("w-2"));
        let targets = home.path().join(".cache").join("paja-target");
        assert!(targets.join("w-1").join(TMP_DIR).is_dir());

        wrapped(home.path(), work.path(), &remove_build("w-1"), None);
        assert!(
            !targets.join("w-1").exists(),
            "the removed worktree's build stayed"
        );
        assert!(
            targets.join("w-2").join(TMP_DIR).is_dir(),
            "another worktree's build went"
        );
        // Removing one that isn't there is no error.
        wrapped(home.path(), work.path(), &remove_build("w-1"), None);
    }

    /// A check that leaves a process running, also one handed over to the first process, has it
    /// ended when its step ends; another worktree's keeps running. (Linux: it reads `/proc`.)
    #[cfg(target_os = "linux")]
    #[test]
    fn ending_a_step_ends_what_it_left_running_and_nothing_else() {
        let start = |tag: &str| {
            // The subshell exits at once, so the `sleep` is handed over to the first process.
            let out = Command::new("sh")
                .args(["-c", "(sleep 300 >/dev/null 2>&1 & echo $!)"])
                .env(STEP_VAR, tag)
                .output()
                .unwrap();
            String::from_utf8(out.stdout).unwrap().trim().to_string()
        };
        let alive = |pid: &str| {
            Path::new(&format!("/proc/{pid}")).exists()
                && !std::fs::read_to_string(format!("/proc/{pid}/stat"))
                    .unwrap_or_default()
                    .contains(") Z ")
        };
        let mine = step_tag("w-1");
        let theirs = step_tag("w-2");
        let (left, other) = (start(&mine), start(&theirs));
        assert!(alive(&left) && alive(&other));
        let out = Command::new("sh")
            .args(["-c", &end_step(&mine)])
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let ended = (0..50).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(20));
            !alive(&left)
        });
        assert!(ended, "the step's leftover process still runs");
        assert!(alive(&other), "another worktree's process was ended");
        let _ = Command::new("sh").args(["-c", &end_step(&theirs)]).output();
    }

    #[test]
    fn pruning_looks_where_the_wrapper_builds() {
        assert!(
            PRUNE_TARGETS.contains(&format!("t=\"{TARGETS}\"")),
            "{PRUNE_TARGETS}"
        );
        assert!(
            PRUNE_TARGETS.contains(&format!("\"$d/{TARGET_DIR_FILE}\"")),
            "{PRUNE_TARGETS}"
        );
    }

    #[test]
    fn target_keys_differ_per_worktree_and_are_safe_file_names() {
        let a = target_key("/c/Users/x/.paja/envs/repo-1a2b3c-work-7");
        assert!(a.starts_with("repo-1a2b3c-work-7-"), "{a}");
        assert_ne!(a, target_key("/d/other/.paja/envs/repo-1a2b3c-work-7"));
        assert_eq!(a, target_key("/c/Users/x/.paja/envs/repo-1a2b3c-work-7"));
        let odd = target_key("/tmp/a b/$(x)\n/");
        assert!(
            odd.chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)),
            "{odd}"
        );
        assert!(!target_key("/w/.hidden").starts_with('.'));
    }

    /// Cargo in the sandbox builds on the sandbox's own disk, one directory per worktree, and the
    /// directories of removed worktrees are pruned while others stay.
    #[test]
    fn cargo_builds_outside_the_mount_and_gone_worktrees_lose_their_build() {
        let home = tempfile::tempdir().unwrap();
        let work = tempfile::tempdir().unwrap();
        let home_s = shell_path(home.path());
        let run = |cwd: &Path, script: &str, target: Option<&str>| {
            let mut cmd = Command::new("sh");
            cmd.args(["-c", &wrap(), "sh", "sh", "-c", script])
                .current_dir(cwd)
                .env("HOME", &home_s)
                .env_remove("CARGO_TARGET_DIR")
                .env_remove(TARGET_VAR);
            if let Some(key) = target {
                cmd.env(TARGET_VAR, key);
            }
            let out = cmd.output().unwrap();
            assert!(out.status.success(), "{out:?}");
            String::from_utf8(out.stdout).unwrap()
        };
        let seen = run(
            work.path(),
            "echo \"$CARGO_TARGET_DIR|${PAJA_TARGET-unset}\"",
            Some("w-1"),
        );
        let dir = home.path().join(".cache").join("paja-target").join("w-1");
        // Git Bash on Windows spells HOME its own way (`/tmp/...` for the temp directory), so
        // only the part under HOME is compared; the marker below shows where it landed.
        assert!(
            seen.trim().ends_with("/.cache/paja-target/w-1|unset"),
            "{seen}"
        );
        assert!(dir.join(TARGET_DIR_FILE).is_file());
        // Without a key nothing is set: a command outside a worktree builds where it would.
        assert_eq!(
            run(work.path(), "echo \"${CARGO_TARGET_DIR-none}\"", None).trim(),
            "none"
        );

        let kept = tempfile::tempdir().unwrap();
        run(kept.path(), "true", Some("w-2"));
        let unnamed = home.path().join(".cache").join("paja-target").join("w-3");
        std::fs::create_dir_all(&unnamed).unwrap();
        let removed = work.path().to_path_buf();
        drop(work);
        assert!(!removed.exists());
        // Used a moment ago, the build stays: the worktree may only look gone for now.
        run(kept.path(), PRUNE_TARGETS, None);
        assert!(dir.is_dir(), "a build in use was removed");
        // Both builds unused since 2000, their temporary folders too (tests writing there keep a
        // build in use): only whether its worktree is there decides.
        let targets = home.path().join(".cache").join("paja-target");
        run(
            &targets,
            "touch -t 200001010000 w-1/.paja-tmp w-1/.paja-dir w-1 w-2/.paja-tmp w-2/.paja-dir w-2",
            None,
        );
        run(kept.path(), PRUNE_TARGETS, None);
        assert!(!dir.exists(), "the gone worktree's build stayed");
        assert!(targets.join("w-2").join(TARGET_DIR_FILE).is_file());
        assert!(
            unnamed.is_dir(),
            "a directory that names no worktree was removed"
        );
    }

    /// Pruning never follows a symlink: not the build root, not a build directory, not a
    /// marker. (Unix only: Windows needs privileges to make symlinks.)
    #[cfg(unix)]
    #[test]
    fn pruning_never_follows_a_symlink() {
        use std::os::unix::fs::symlink;
        let home = tempfile::tempdir().unwrap();
        let sh = |script: &str| {
            let out = Command::new("sh")
                .args(["-c", script])
                .current_dir(home.path())
                .env("HOME", home.path())
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
        };
        // A stale build of a gone worktree, outside the build root.
        let elsewhere = home.path().join("elsewhere");
        let stale = elsewhere.join("b");
        std::fs::create_dir_all(&stale).unwrap();
        std::fs::write(stale.join(TARGET_DIR_FILE), "/gone/worktree\n").unwrap();
        sh("touch -t 200001010000 elsewhere/b/.paja-dir elsewhere/b");
        let root = home.path().join(".cache").join("paja-target");
        std::fs::create_dir_all(root.parent().unwrap()).unwrap();

        // The build root itself is a symlink.
        symlink(&elsewhere, &root).unwrap();
        sh(PRUNE_TARGETS);
        assert!(stale.is_dir(), "pruned through a symlinked build root");
        std::fs::remove_file(&root).unwrap();

        // A build directory that is a symlink, and one whose marker is.
        std::fs::create_dir_all(&root).unwrap();
        symlink(&stale, root.join("linked")).unwrap();
        let marked = root.join("marked");
        std::fs::create_dir_all(&marked).unwrap();
        symlink(stale.join(TARGET_DIR_FILE), marked.join(TARGET_DIR_FILE)).unwrap();
        sh("touch -h -t 200001010000 .cache/paja-target/linked .cache/paja-target/marked/.paja-dir .cache/paja-target/marked");
        sh(PRUNE_TARGETS);
        assert!(stale.is_dir(), "pruned through a symlinked build directory");
        assert!(
            root.join("linked").symlink_metadata().is_ok(),
            "removed a symlinked build directory"
        );
        assert!(marked.is_dir(), "pruned by a symlinked marker");
    }

    #[test]
    fn the_disk_reads_as_free_space_and_the_largest_directories() {
        let read =
            disk("1024\n2048\t/h/.cache/paja-target/w-1\n10\t/tmp/.tmpAb\nbad line\n").unwrap();
        assert_eq!(read.free, 1024 * 1024);
        assert_eq!(
            read.largest,
            [
                ("/h/.cache/paja-target/w-1".to_string(), 2048 * 1024),
                ("/tmp/.tmpAb".to_string(), 10 * 1024)
            ]
        );
        assert_eq!(disk(""), None);
        assert_eq!(disk("df: no such file\n"), None);
    }

    /// The script itself, against this machine's disk: a number first, then what it found.
    #[cfg(unix)]
    #[test]
    fn the_disk_script_prints_what_disk_reads() {
        let home = tempfile::tempdir().unwrap();
        let out = Command::new("sh")
            .args(["-c", &disk_script()])
            .env("HOME", home.path())
            .output()
            .unwrap();
        let printed = String::from_utf8(out.stdout).unwrap();
        let read = disk(&printed).unwrap_or_else(|| panic!("{printed}"));
        assert!(read.free > 0, "{printed}");
        assert!(read.largest.len() <= LARGEST_SHOWN, "{printed}");
    }

    /// The `/tmp` prune removes an old test folder and keeps one in use and one that isn't a
    /// test folder; it runs here against a `/tmp` of the test's own.
    #[cfg(unix)]
    #[test]
    fn pruning_tmp_removes_only_old_test_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().to_string_lossy().into_owned();
        let script = PRUNE_TMP.replace("/tmp/", &format!("{root}/"));
        assert_ne!(script, PRUNE_TMP);
        let sh = |script: &str| {
            let out = Command::new("sh")
                .args(["-c", script])
                .current_dir(tmp.path())
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
        };
        for dir in [".tmpOld/a", ".tmpNew/a", "kept/a"] {
            std::fs::create_dir_all(tmp.path().join(dir)).unwrap();
        }
        sh("touch -t 200001010000 .tmpOld/a .tmpOld kept/a kept");
        sh(&script);
        assert!(
            !tmp.path().join(".tmpOld").exists(),
            "the old test folder stayed"
        );
        assert!(
            tmp.path().join(".tmpNew").is_dir(),
            "a test folder in use went"
        );
        assert!(tmp.path().join("kept").is_dir(), "another folder went");
    }
}
