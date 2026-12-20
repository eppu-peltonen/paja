//! Git as Leima runs it, and a file as it is at one commit: the standard is read from a named
//! commit, never from a worktree a change could edit.

use std::path::Path;
use std::process::Command;

use anyhow::{bail, Context, Result};

/// Git with the owner's credentials. Code run in a worktree could plant hooks or a file-system
/// monitor for it to run, so those are always off.
pub fn command() -> Command {
    let mut cmd = crate::platform::command("git");
    // Ctrl-C on `paja run` stops it between steps; git must not die mid-command meanwhile.
    // Outside the terminal's process group git can't prompt (it would stop, waiting on the
    // terminal), so it fails instead of asking.
    crate::platform::own_process_group(&mut cmd);
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    // Leima never feeds git its own stdin (a call that has input pipes it). On Windows a git
    // that inherits a pipe another thread is reading (`paja mcp`'s requests, the stop lines of
    // a `paja run` started by Paja Desk or a pool) waits at start for that read to end, which
    // may be never.
    cmd.stdin(std::process::Stdio::null());
    // `/dev/null` works on Windows too: Git for Windows maps it to `NUL`.
    // Replacement refs would let code in a worktree change the history Leima judges.
    cmd.env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_GRAFT_FILE", "/dev/null");
    cmd.args([
        // The graft file above is turned off on purpose: no hint about it in error messages.
        "-c",
        "advice.graftFileDeprecated=false",
        "-c",
        "core.hooksPath=/dev/null",
        "-c",
        "core.fsmonitor=false",
        // Paths come back as plain text, so non-ASCII names still match high-risk entries.
        "-c",
        "core.quotePath=false",
    ]);
    cmd
}

/// The commit `rev` names in `repo`. `rev` is a ref name or a commit id; one that starts with
/// `-` or holds a `:` is refused, since it would be read as an option or a path in a tree.
pub fn commit_of(repo: &Path, rev: &str) -> Result<String> {
    resolve(repo, rev, rev)
}

/// [`commit_of`], with errors that say they came of reading `spec`.
fn resolve(repo: &Path, rev: &str, spec: &str) -> Result<String> {
    // Refused here rather than with `--end-of-options`, which an older git (before 2.30)
    // doesn't know, and a `:`, which would name a path inside the tree and not a commit: every
    // caller passes a ref name or a commit id.
    if rev.starts_with('-') || rev.contains(':') {
        bail!("reading {spec}: {rev:?} is not a revision; pass a branch name or a commit id");
    }
    // A full commit id names the same commit forever, so it is resolved once per process: a
    // run reads main's standard at the same commit before every step. Kept only when git
    // resolved it to itself: a tag's id, or a ref whose name merely looks like an id (a 64-hex
    // name in a SHA-1 repository, a 40-hex one in a SHA-256 repository), is asked every time.
    static RESOLVED: std::sync::Mutex<Option<std::collections::HashMap<String, String>>> =
        std::sync::Mutex::new(None);
    let resolved_ids = || {
        RESOLVED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    let full_id =
        matches!(rev.len(), 40 | 64) && rev.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if full_id {
        if let Some(commit) = resolved_ids()
            .as_ref()
            .and_then(|ids| ids.get(rev).cloned())
        {
            return Ok(commit);
        }
    }
    let commit = format!("{rev}^{{commit}}");
    let resolved = run_git(repo, &["rev-parse", "--verify", &commit])?;
    if !resolved.status.success() {
        return Err(git_failed(
            spec,
            repo,
            &format!("git rev-parse {commit}"),
            &resolved,
        ));
    }
    let commit = String::from_utf8_lossy(&resolved.stdout).trim().to_string();
    if full_id && commit == rev {
        let mut ids = resolved_ids();
        let ids = ids.get_or_insert_with(Default::default);
        if ids.len() >= 512 {
            ids.clear();
        }
        ids.insert(rev.to_string(), commit.clone());
    }
    Ok(commit)
}

/// A file as it is at `rev` in `repo`, or None if `rev` doesn't have it. Any other git failure
/// is an error: a settings or check file that can't be read must never count as an empty one.
/// `rev` is resolved to one commit first, so a branch that moves meanwhile can't mix two
/// trees. Whether that commit has the file is asked of `git ls-tree` (an empty listing), never
/// read from git's message text, which a translated or changed git words differently; the
/// content is then read from the very blob the listing names.
pub fn show_at(repo: &Path, rev: &str, path: &str) -> Result<Option<String>> {
    let spec = format!("{rev}:{path}");
    let commit = resolve(repo, rev, &spec)?;
    if path.contains('\0') || path.split('/').any(|part| matches!(part, "" | "." | "..")) {
        bail!("reading {spec}: name a file from the top of the tree, such as .paja/checks");
    }
    // A commit id names the same tree forever (replace refs and grafts are off for this git),
    // so each file at one is asked of git once per process: a run reads the same few standard
    // files from main again before every step, three or four gits each.
    type Seen = std::collections::HashMap<(String, String), Option<String>>;
    static SEEN: std::sync::Mutex<Option<Seen>> = std::sync::Mutex::new(None);
    let seen = || {
        SEEN.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    };
    let key = (commit.clone(), path.to_string());
    if let Some(file) = seen().as_ref().and_then(|seen| seen.get(&key)) {
        return Ok(file.clone());
    }
    let file = file_at(repo, &commit, path, &spec)?;
    let mut kept = seen();
    let kept = kept.get_or_insert_with(Seen::new);
    // A long-running process (`run --every`, `mcp`, Paja Desk) reads every new main: only the
    // latest few hundred files are worth keeping.
    if kept.len() >= 512 {
        kept.clear();
    }
    kept.insert(key, file.clone());
    Ok(file)
}

/// What a path in a commit's tree is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A regular file, executable or not.
    File,
    /// A symbolic link.
    Link,
    Folder,
    /// A submodule's commit, or anything else that is not one of the above.
    Other,
}

/// One path in a commit's tree, as [`listed`] lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    /// From the top of the tree, written with `/`.
    pub path: String,
    pub kind: Kind,
    /// The object it names, for [`blobs`].
    pub object: String,
}

/// Every path at and below each of `folders` (paths from the top of the tree) at `commit` (a
/// commit id), the folders' own entries among them: one git for what would be a git a path.
/// A folder the commit lacks lists nothing.
pub fn listed(repo: &Path, commit: &str, folders: &[&str]) -> Result<Vec<Listed>> {
    let spec = format!("{commit}:{}", folders.join(","));
    let mut args = vec![
        "--literal-pathspecs",
        "ls-tree",
        "-r",
        "-t",
        "--full-tree",
        "-z",
        commit,
        "--",
    ];
    args.extend_from_slice(folders);
    let output = run_git(repo, &args)?;
    if !output.status.success() {
        return Err(git_failed(&spec, repo, "git ls-tree", &output));
    }
    String::from_utf8_lossy(&output.stdout)
        .split('\0')
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            // `<mode> <type> <object>\t<path>`.
            let parsed = entry.split_once('\t').and_then(|(head, path)| {
                let mut fields = head.split(' ');
                let (mode, object) = (fields.next()?, fields.nth(1)?);
                let kind = match mode {
                    "100644" | "100755" => Kind::File,
                    "120000" => Kind::Link,
                    "040000" => Kind::Folder,
                    _ => Kind::Other,
                };
                Some(Listed {
                    path: path.to_string(),
                    kind,
                    object: object.to_string(),
                })
            });
            parsed.with_context(|| format!("reading {spec}: git ls-tree printed {entry:?}"))
        })
        .collect()
}

/// The content of each blob in `objects` (ids [`listed`] gave), in order, read by one git.
/// `spec` names what is read, for errors.
pub fn blobs(repo: &Path, objects: &[&str], spec: &str) -> Result<Vec<Vec<u8>>> {
    use std::io::Write;
    if objects.is_empty() {
        return Ok(Vec::new());
    }
    let mut child = command()
        .arg("-C")
        .arg(repo)
        .args(["cat-file", "--batch"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .context("running git (is it installed?)")?;
    // A few ids a line each: small enough to write whole before reading the answer.
    let input = objects
        .iter()
        .map(|id| format!("{id}\n"))
        .collect::<String>();
    child
        .stdin
        .take()
        .context("git cat-file has no input")?
        .write_all(input.as_bytes())
        .with_context(|| format!("reading {spec}: writing to git cat-file"))?;
    let output = child.wait_with_output()?;
    if !output.status.success() {
        return Err(git_failed(spec, repo, "git cat-file --batch", &output));
    }
    let mut rest = output.stdout.as_slice();
    objects
        .iter()
        .map(|id| {
            let (content, after) = batch_entry(rest, id).with_context(|| {
                format!("reading {spec}: git cat-file --batch gave no blob {id}; check the repository with `git fsck`")
            })?;
            rest = after;
            Ok(content)
        })
        .collect()
}

/// The first answer of `git cat-file --batch` in `out` (`<id> blob <size>\n<content>\n`), if it
/// is blob `id`, and what follows it.
fn batch_entry<'a>(out: &'a [u8], id: &str) -> Option<(Vec<u8>, &'a [u8])> {
    let end = out.iter().position(|b| *b == b'\n')?;
    let head = std::str::from_utf8(&out[..end]).ok()?;
    let mut fields = head.split(' ');
    if fields.next()? != id || fields.next()? != "blob" {
        return None;
    }
    let size: usize = fields.next()?.parse().ok()?;
    let body = out.get(end + 1..end + 1 + size)?;
    let after = out.get(end + 1 + size..)?.strip_prefix(b"\n")?;
    Some((body.to_vec(), after))
}

/// [`show_at`] once `rev` is resolved to `commit`, a commit id.
fn file_at(repo: &Path, commit: &str, path: &str, spec: &str) -> Result<Option<String>> {
    let mut path = path.to_string();
    // A symbolic link inside the tree (a CLAUDE.md that links to AGENTS.md, say) is followed
    // to the file it names in the same commit, five links deep at most. A link in the middle
    // of the path (a `.paja` that is itself a link) is an error: git lists nothing under it,
    // and the file must not read as missing when a checkout would have it.
    for links in 0..=5 {
        let entry = blob_at(repo, commit, &path, spec)?;
        if matches!(entry, Entry::Missing) {
            if let Some(folder) = not_a_folder(repo, commit, &path, spec)? {
                bail!(
                    "reading {spec}: {folder}, on the way to {path}, is a symbolic link or a file, \
                     not a folder; commit the folder itself in its place"
                );
            }
        }
        match entry {
            Entry::Missing if links == 0 => return Ok(None),
            // A link to nothing is never an empty settings file.
            Entry::Missing => bail!(
                "reading {spec}: it is a symbolic link to {path}, which that commit doesn't have; \
                 commit the file itself in its place"
            ),
            Entry::File(bytes) => {
                return String::from_utf8(bytes).map(Some).map_err(|_| {
                    anyhow::anyhow!("reading {spec}: it is not UTF-8 text; save it as UTF-8")
                })
            }
            Entry::Link(target) => path = link_target(&path, &target, spec)?,
        }
    }
    bail!("reading {spec}: it is a symbolic link more than five links deep; commit the file itself in its place")
}

/// The first leading part of `path` (`a` of `a/b/c`, then `a/b`) that the commit has as
/// something other than a folder, if any.
fn not_a_folder(repo: &Path, commit: &str, path: &str, spec: &str) -> Result<Option<String>> {
    let parts: Vec<&str> = path.split('/').collect();
    for end in 1..parts.len() {
        let prefix = parts[..end].join("/");
        let listed = run_git(
            repo,
            &[
                "--literal-pathspecs",
                "ls-tree",
                "--full-tree",
                "-z",
                commit,
                "--",
                &prefix,
            ],
        )?;
        if !listed.status.success() {
            return Err(git_failed(spec, repo, "git ls-tree", &listed));
        }
        let entry = String::from_utf8_lossy(&listed.stdout);
        match entry.split(' ').nth(1) {
            // Not there: nothing below it is either.
            None => return Ok(None),
            Some("tree") => {}
            Some(_) => return Ok(Some(prefix)),
        }
    }
    Ok(None)
}

/// What one path at a commit is.
enum Entry {
    Missing,
    File(Vec<u8>),
    /// A symbolic link, with the path it points to.
    Link(String),
}

/// `path` at `commit` (a commit id), from the top of the tree and with the path taken
/// literally, as `rev:path` names it.
fn blob_at(repo: &Path, commit: &str, path: &str, spec: &str) -> Result<Entry> {
    let listed = run_git(
        repo,
        &[
            "--literal-pathspecs",
            "ls-tree",
            "--full-tree",
            "-z",
            commit,
            "--",
            path,
        ],
    )?;
    if !listed.status.success() {
        return Err(git_failed(spec, repo, "git ls-tree", &listed));
    }
    let entries: Vec<&[u8]> = listed
        .stdout
        .split(|b| *b == 0)
        .filter(|e| !e.is_empty())
        .collect();
    // `<mode> <type> <object>\t<path>`: exactly the one entry asked for.
    let entry = match entries.as_slice() {
        [] => return Ok(Entry::Missing),
        [one] => String::from_utf8_lossy(one).into_owned(),
        _ => bail!("reading {spec}: {path} names a folder, not a file; name one file in it"),
    };
    let (head, listed_path) = entry
        .split_once('\t')
        .with_context(|| format!("reading {spec}: git ls-tree printed {entry:?}"))?;
    if listed_path != path {
        bail!(
            "reading {spec}: git lists it as {listed_path:?}; name the file from the top of the \
             tree, with no `.` or `..` parts and no trailing `/`"
        );
    }
    let fields: Vec<&str> = head.split(' ').collect();
    let [mode, kind, object] = fields.as_slice() else {
        bail!("reading {spec}: git ls-tree printed {entry:?}");
    };
    match *kind {
        "blob" => {}
        "tree" => bail!("reading {spec}: {path} is a folder, not a file; name one file in it"),
        "commit" => bail!(
            "reading {spec}: {path} is a submodule, not a file; commit the file itself in its place"
        ),
        other => bail!("reading {spec}: {path} is a {other}, not a file"),
    }
    let output = run_git(repo, &["cat-file", "blob", object])?;
    if !output.status.success() {
        return Err(git_failed(
            spec,
            repo,
            &format!("git cat-file blob {object}"),
            &output,
        ));
    }
    if *mode == "120000" {
        let target = String::from_utf8(output.stdout).map_err(|_| {
            anyhow::anyhow!("reading {spec}: {path} is a symbolic link to a name that isn't UTF-8")
        })?;
        return Ok(Entry::Link(target));
    }
    Ok(Entry::File(output.stdout))
}

/// The path, from the top of the tree, that a symbolic link at `link` pointing to `target`
/// names: relative to the link's folder, never outside the tree, and written plainly. A target
/// a checkout could read differently from this text (a `\\`, an empty, `.` or trailing `/`
/// part, a `..` after a name) is refused, not guessed at.
fn link_target(link: &str, target: &str, spec: &str) -> Result<String> {
    let refuse = |why: &str| {
        anyhow::anyhow!(
            "reading {spec}: {link} is a symbolic link to {target:?}, {why}; commit the file \
             itself in its place"
        )
    };
    if target.starts_with('/') || target.as_bytes().get(1) == Some(&b':') {
        return Err(refuse("outside the repository"));
    }
    if target.contains(['\\', '\0']) {
        return Err(refuse("which names a file differently on Windows and Unix"));
    }
    let mut parts: Vec<&str> = link.split('/').collect();
    parts.pop();
    let mut named = false;
    for part in target.split('/') {
        match part {
            "" | "." => return Err(refuse("which isn't a plain path to a file")),
            ".." if named => return Err(refuse("which isn't a plain path to a file")),
            ".." => {
                parts
                    .pop()
                    .ok_or_else(|| refuse("outside the repository"))?;
            }
            name => {
                named = true;
                parts.push(name);
            }
        }
    }
    if !named {
        return Err(refuse("a folder, not a file"));
    }
    Ok(parts.join("/"))
}

/// Run git in `repo`.
fn run_git(repo: &Path, args: &[&str]) -> Result<std::process::Output> {
    command()
        .arg("-C")
        .arg(repo)
        .args(args)
        .output()
        .context("running git (is it installed?)")
}

/// What `git args` printed in `repo`, trimmed, or an error naming the command and the folder.
pub fn stdout_of(repo: &Path, args: &[&str]) -> Result<String> {
    let output = run_git(repo, args)?;
    if !output.status.success() {
        bail!(
            "git {} failed in {}: {}; run it from a git checkout",
            args.join(" "),
            repo.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// The git directory every worktree of `repo` shares, where Leima keeps what it notes
/// (`leima/` in it): a worktree's own git directory would lose them with the worktree.
pub fn common_dir(repo: &Path) -> Result<std::path::PathBuf> {
    let common = stdout_of(
        repo,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    )?;
    Ok(std::path::PathBuf::from(common))
}

/// The error for a git command that failed while reading `spec`.
fn git_failed(spec: &str, repo: &Path, what: &str, output: &std::process::Output) -> anyhow::Error {
    anyhow::anyhow!(
        "reading {spec}: {what} failed in {}: {}; check that the revision exists there (`git \
         fetch`) and that the repository isn't damaged (`git fsck`)",
        repo.display(),
        String::from_utf8_lossy(&output.stderr).trim()
    )
}

/// The commit the ref named exactly `full` (`refs/remotes/origin/main`, say) points at, or None
/// when there is no such ref. Exactly: `git rev-parse` would fall back to a tag or branch named
/// `refs/remotes/origin/main` (`refs/tags/refs/remotes/origin/main`) when the ref is missing.
pub fn ref_commit(repo: &Path, full: &str) -> Result<Option<String>> {
    let found = run_git(repo, &["show-ref", "--verify", "--hash", full])?;
    if !found.status.success() {
        return Ok(None);
    }
    let object = String::from_utf8_lossy(&found.stdout).trim().to_string();
    let commit = run_git(
        repo,
        &[
            "rev-parse",
            "--verify",
            "-q",
            &format!("{object}^{{commit}}"),
        ],
    )?;
    Ok(commit
        .status
        .success()
        .then(|| String::from_utf8_lossy(&commit.stdout).trim().to_string()))
}

/// The refs that name the default branch, in the order they are tried, each with the short
/// name messages use.
pub const DEFAULT_REFS: [(&str, &str); 3] = [
    ("refs/remotes/origin/HEAD", "origin/HEAD"),
    ("refs/remotes/origin/main", "origin/main"),
    ("refs/heads/main", "main"),
];

/// The default branch of `repo` as git alone tells it, as its commit and the short name
/// messages use, or None when no ref names it: `origin/HEAD` (the remote's default branch,
/// whatever its name), else `origin/main`, else a local `main`. Never the branch checked out,
/// which may be the change under review. `origin/HEAD` must be trusted
/// ([`trusted_origin_head`]), or this errors. A harness that knows better (the forge's own
/// name for the branch) asks that first.
pub fn default_branch(repo: &Path, own: Option<Own>) -> Result<Option<(String, String)>> {
    trusted_origin_head(repo, own)?;
    // Full ref names: a short one such as `origin/main` would let a tag or branch of that name
    // (`refs/tags/origin/main`) stand in for the default branch.
    for (full, rev) in DEFAULT_REFS {
        if let Some(commit) = ref_commit(repo, full)? {
            return Ok(Some((commit, rev.to_string())));
        }
    }
    Ok(None)
}

/// The default branch's name on origin, as [`default_branch`] finds it: the branch a trusted
/// `origin/HEAD` points at, else `main`.
pub fn default_branch_name(repo: &Path) -> Result<String> {
    trusted_origin_head(repo, None)?;
    let head = run_git(repo, &["symbolic-ref", "-q", "refs/remotes/origin/HEAD"])?;
    let target = String::from_utf8_lossy(&head.stdout);
    let name = target.trim().strip_prefix("refs/remotes/origin/");
    Ok(name.unwrap_or("main").to_string())
}

/// Errors when `origin/HEAD` exists but can't be trusted to name the default branch: when it
/// isn't a symbolic ref (one written with `git update-ref`), or points outside
/// `refs/remotes/origin/` or at a branch the harness makes itself (`own`, such as Paja's
/// `paja/...`), which code in a worktree could push and point it at.
pub fn trusted_origin_head(repo: &Path, own: Option<Own>) -> Result<()> {
    let fix = "fix it with `git remote set-head origin -a`";
    let head = run_git(repo, &["symbolic-ref", "-q", "refs/remotes/origin/HEAD"])?;
    if !head.status.success() {
        // Not symbolic: refused if it exists at all.
        let exists = run_git(
            repo,
            &["show-ref", "--verify", "-q", "refs/remotes/origin/HEAD"],
        )?;
        if exists.status.success() {
            bail!(
                "origin/HEAD in {} is not a symbolic ref, so it is not trusted as the default \
                 branch; {fix}",
                repo.display()
            );
        }
        return Ok(());
    }
    let target = String::from_utf8_lossy(&head.stdout).trim().to_string();
    let Some(branch) = target.strip_prefix("refs/remotes/origin/") else {
        bail!(
            "origin/HEAD in {} points at {target}, outside refs/remotes/origin/, so it is not \
             trusted as the default branch; {fix}",
            repo.display()
        );
    };
    if let Some(own) = own.filter(|own| branch.starts_with(own.prefix)) {
        bail!(
            "origin/HEAD in {} points at {target}, one of {} own branches, so it is \
             not trusted as the default branch; {fix}",
            repo.display(),
            own.whose
        );
    }
    Ok(())
}

/// The branches a harness makes and pushes itself, which never name the default branch.
#[derive(Debug, Clone, Copy)]
pub struct Own<'a> {
    /// Their names' prefix (`paja/`).
    pub prefix: &'a str,
    /// Whose they are, as errors say it (`Paja's`).
    pub whose: &'a str,
}
