//! The edge of the structure check: the files git tracks at a commit, read from git objects
//! only, so no code of the branch runs.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::Path;

use anyhow::{bail, Context, Result};

use crate::ahjo;

/// The text of each regular file at `commit` for which `wanted` holds, by path. Symbolic links
/// and submodules aren't files of the tree's own, so they aren't read. Bytes that aren't UTF-8
/// are replaced, which keeps every line where it is.
pub(super) fn files_at(
    repo: &Path,
    commit: &str,
    wanted: impl Fn(&str) -> bool,
) -> Result<BTreeMap<String, String>> {
    if commit.starts_with('-') {
        bail!("{commit:?} is not a commit; pass a branch name or a commit id");
    }
    let tree = git(repo, &["ls-tree", "-r", "-z", "--full-tree", commit], None)?;
    let mut files = Vec::new();
    for entry in tree.split(|&b| b == 0).filter(|e| !e.is_empty()) {
        let entry = String::from_utf8_lossy(entry);
        let Some((head, path)) = entry.split_once('\t') else {
            bail!(
                "git ls-tree {commit} in {} printed {entry:?}",
                repo.display()
            );
        };
        let fields: Vec<&str> = head.split(' ').collect();
        if let ["100644" | "100755", "blob", object] = fields.as_slice() {
            if wanted(path) {
                files.push((path.to_string(), object.to_string()));
            }
        }
    }
    let mut objects: Vec<&str> = files.iter().map(|(_, o)| o.as_str()).collect();
    objects.sort_unstable();
    objects.dedup();
    let texts = blobs(repo, &objects)?;
    Ok(files
        .iter()
        .map(|(path, object)| (path.clone(), texts[object.as_str()].clone()))
        .collect())
}

/// The text of each file in the worktree at `repo` for which `wanted` holds, by path, as it is
/// on disk: the files git tracks or would add (`ls-files --cached --others
/// --exclude-standard`), those deleted since left out. Symbolic links aren't read, as at a
/// commit. Bytes that aren't UTF-8 are replaced.
pub(super) fn files_in_worktree(
    repo: &Path,
    wanted: impl Fn(&str) -> bool,
) -> Result<BTreeMap<String, String>> {
    let listed = git(
        repo,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ],
        None,
    )?;
    let mut files = BTreeMap::new();
    for path in listed.split(|&b| b == 0).filter(|p| !p.is_empty()) {
        let path = String::from_utf8_lossy(path).into_owned();
        if !wanted(&path) || files.contains_key(&path) {
            continue;
        }
        let full = repo.join(&path);
        let is_file = std::fs::symlink_metadata(&full).is_ok_and(|m| m.is_file());
        if !is_file {
            continue;
        }
        let bytes = std::fs::read(&full).with_context(|| format!("reading {}", full.display()))?;
        files.insert(path, String::from_utf8_lossy(&bytes).into_owned());
    }
    Ok(files)
}

/// The text of each blob, read in one `git cat-file --batch`.
fn blobs<'a>(repo: &Path, objects: &[&'a str]) -> Result<BTreeMap<&'a str, String>> {
    let mut texts = BTreeMap::new();
    if objects.is_empty() {
        return Ok(texts);
    }
    let input: String = objects.iter().map(|o| format!("{o}\n")).collect();
    let out = git(repo, &["cat-file", "--batch"], Some(input.as_bytes()))?;
    let mut rest = out.as_slice();
    for object in objects {
        let end = rest.iter().position(|&b| b == b'\n');
        let header = String::from_utf8_lossy(&rest[..end.unwrap_or(rest.len())]).into_owned();
        let size = match header.split(' ').collect::<Vec<_>>().as_slice() {
            [_, "blob", size] => size.parse::<usize>().ok(),
            _ => None,
        };
        let (Some(end), Some(size)) = (end, size) else {
            bail!(
                "git cat-file in {} printed {header:?} for {object}; check that the repository \
                 isn't damaged (`git fsck`)",
                repo.display()
            );
        };
        let body = rest
            .get(end + 1..end + 1 + size)
            .context("git cat-file's output ended early")?;
        texts.insert(*object, String::from_utf8_lossy(body).into_owned());
        rest = rest.get(end + 2 + size..).unwrap_or_default();
    }
    Ok(texts)
}

/// The commit `rev` names in `repo`.
pub(super) fn resolve(repo: &Path, rev: &str) -> Result<String> {
    if rev.starts_with('-') {
        bail!("{rev:?} is not a revision; pass a branch name or a commit id");
    }
    let out = git(
        repo,
        &["rev-parse", "--verify", "-q", &format!("{rev}^{{commit}}")],
        None,
    )
    .with_context(|| format!("{rev} names no commit in {}", repo.display()))?;
    Ok(String::from_utf8_lossy(&out).trim().to_string())
}

/// Run git in `repo`, with `input` on its stdin, and return its stdout.
fn git(repo: &Path, args: &[&str], input: Option<&[u8]>) -> Result<Vec<u8>> {
    let mut cmd = ahjo::git_command();
    cmd.arg("-C").arg(repo).args(args);
    cmd.stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if input.is_some() {
        cmd.stdin(std::process::Stdio::piped());
    }
    let mut child = cmd.spawn().context("running git (is it installed?)")?;
    let stdin = child.stdin.take();
    let output = std::thread::scope(|scope| {
        if let (Some(mut stdin), Some(input)) = (stdin, input) {
            // Written from its own thread, so git's output can't fill up while it waits.
            scope.spawn(move || stdin.write_all(input));
        }
        child.wait_with_output()
    })
    .context("running git (is it installed?)")?;
    if !output.status.success() {
        bail!(
            "git {} failed in {}: {}; check that the revision exists there (`git fetch`)",
            args.join(" "),
            repo.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(output.stdout)
}
