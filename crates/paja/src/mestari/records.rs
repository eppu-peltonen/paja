//! Owns the transcripts of `paja run`'s agent steps, published when `.paja/open` on the default
//! branch says `sessions = full`. Each step's stream-json is rendered as Markdown, redacted
//! (failing closed: a transcript Paja can't make safe is left out, with the reason), capped in
//! size and committed to the orphan branch `paja-records` on origin as
//! `records/<issue>/<round>-<role>.md`. The commit is built with git plumbing in the item's
//! repository, never checked out, and pushed with a lease on the tip Paja saw, so Paja only ever
//! adds commits on top. Publishing never stops the run: every failure is recorded as
//! `published: false` with its reason.
//!
//! High risk: this is secrets handling.
//!
//! Used by: `mod`, `arbiter`, `record`.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde_json::{json, Value};

use super::agent::{git_identity, take_streams};
use super::progress::progress;
use super::{record, vcs::git_command};
use crate::comment::redact_for_comment;
use crate::home::Home;
use crate::jono::WorkItem;
use crate::redact::{redact, redact_tokens, user_homes};
use crate::run::EV_TRANSCRIPT;

/// The branch transcripts are committed to, in the item's own repository.
pub(super) const RECORDS_BRANCH: &str = "paja-records";
/// [`RECORDS_BRANCH`] as a full ref: the only ref this module ever pushes.
const RECORDS_REF: &str = "refs/heads/paja-records";
/// The most bytes of one tool call's result a transcript shows.
const RESULT_CAP: usize = 8 * 1024;
/// The most bytes a transcript holds, its last line saying how much was left out.
const TRANSCRIPT_CAP: usize = 256 * 1024;
/// Room kept under a cap for the line that says how much was left out.
const MARKER_ROOM: usize = 256;
/// How often a push is tried: the first, and up to three more when the tip moved meanwhile.
const PUSH_TRIES: usize = 4;
/// What a step's record says when its session changed git's configuration.
const TAMPERED_REASON: &str =
    "the repository's git configuration was changed during the step, so Paja ran no git for it";
/// What a step's record says when the repository is already locked by the tamper lock.
const LOCKED_REASON: &str =
    "the repository is locked because git's configuration was changed during a run, so Paja ran \
     no git for it";
/// What `paja hook` prints when it blocks a tool call.
const BLOCKED: &str = "Blocked by Paja's deny-list";
/// The end of a private key block's first line. Written in two parts, so this file is not itself
/// a private key to the scan that reads it in a transcript.
const PRIVATE_KEY: &str = concat!("PRIVATE", " KEY-----");
/// Who commits a transcript: Paja, not the person, whose name stays out of the branch.
const IDENTITY: [(&str, &str); 4] = [
    ("GIT_AUTHOR_NAME", "Paja"),
    ("GIT_AUTHOR_EMAIL", "paja@localhost"),
    ("GIT_COMMITTER_NAME", "Paja"),
    ("GIT_COMMITTER_EMAIL", "paja@localhost"),
];

/// What a step's `reviewer` number counts for `role`: the second arbiter's seat for the
/// arbiter (`arbiter/second.rs`), a reviewer's otherwise.
fn seat_name(role: &str) -> &'static str {
    if role == "arbiter" {
        "Arbiter"
    } else {
        "Reviewer"
    }
}

/// The agent step a transcript is of.
pub(super) struct Step<'a> {
    pub(super) item: &'a WorkItem,
    pub(super) round: u32,
    pub(super) role: &'a str,
    pub(super) reviewer: Option<u32>,
    /// How many reviewers the round has: with more than one, each has a file of its own.
    pub(super) reviewers: Option<u32>,
    pub(super) model: Option<String>,
}

impl Step<'_> {
    /// Where the transcript goes on [`RECORDS_BRANCH`].
    pub(super) fn path(&self) -> String {
        let reviewer = match (self.reviewer, self.reviewers) {
            (Some(n), Some(of)) if of > 1 => format!("-{n}"),
            _ => String::new(),
        };
        format!(
            "records/{}/{}-{}{reviewer}.md",
            self.item.number, self.round, self.role
        )
    }

    fn header(&self, sessions: usize) -> String {
        let mut out = format!(
            "# Transcript of #{}, round {}: {}\n\n- Issue: #{} ({})\n- Round: {}\n- Role: {}\n",
            self.item.number,
            self.round,
            self.role,
            self.item.number,
            self.item.repo,
            self.round,
            self.role
        );
        if let Some(n) = self.reviewer {
            out.push_str(&format!("- {}: {n}\n", seat_name(self.role)));
        }
        if sessions > 1 {
            out.push_str(&format!(
                "- Sessions: {sessions}, each under its own heading, in the order they ran\n"
            ));
        }
        out.push_str(&format!(
            "- Model: {}\n\nRedacted by Paja: local paths, credential-shaped values and the \
             values of the agent's environment are replaced, and the input and result of each call \
             the deny-list hook blocked are left out.\n\n",
            self.model.as_deref().unwrap_or("(default)")
        ));
        out
    }
}

/// What a transcript has redacted: places (named by a label) and environment values.
struct Redaction {
    places: Vec<(PathBuf, &'static str)>,
    /// (value, name), longest value first.
    env: Vec<(String, String)>,
}

impl Redaction {
    /// The places and values to redact from a step that ran in `worktree` of `repo`: the
    /// factory home, the repository, the worktree, the agent's own throwaway home (`scratches`, one per session),
    /// their spellings in the sandbox when one ran the step, the user's home and the values of
    /// Paja's environment, which the agent's comes from. An error when one can't be told.
    fn for_step(
        home: &Home,
        repo: &Path,
        worktree: &Path,
        scratches: &[&Path],
    ) -> std::result::Result<Self, String> {
        let mut paths = vec![
            (home.root().to_path_buf(), "<paja-home>"),
            (repo.to_path_buf(), "<repo>"),
            (worktree.to_path_buf(), "<worktree>"),
        ];
        for scratch in scratches {
            paths.push((scratch.to_path_buf(), "<agent-home>"));
        }
        let sandbox = crate::sandbox::current();
        for (path, label) in paths.clone() {
            let inside = sandbox
                .spelled_inside(&path)
                .map_err(|_| format!("Paja can't tell how the sandbox spells the {label} path"))?;
            paths.extend(inside.map(|inside| (PathBuf::from(inside), label)));
        }
        paths.extend(sandbox.kept_home().map(|kept| (kept, "<agent-home>")));
        let mut env: Vec<(String, String)> = std::env::vars_os()
            .filter_map(|(name, value)| Some((name.into_string().ok()?, value.into_string().ok()?)))
            .collect();
        env.extend(
            git_identity(worktree)
                .into_iter()
                .map(|(name, value)| (name.to_string(), value)),
        );
        Self::new(paths, user_homes(), env)
    }

    /// The redaction of `paths` (each with its label), the user's `homes` and the values in
    /// `env` (name, value) of at least 8 characters. An error when no home is known or a path
    /// is empty.
    pub(super) fn new(
        paths: Vec<(PathBuf, &'static str)>,
        homes: Vec<PathBuf>,
        env: Vec<(String, String)>,
    ) -> std::result::Result<Self, String> {
        if homes.iter().all(|h| h.as_os_str().is_empty()) {
            return Err(
                "Paja can't tell the user's home directory (HOME, or USERPROFILE on \
                        Windows, is not set), so it can't be redacted"
                    .to_string(),
            );
        }
        let mut places = Vec::new();
        let all = paths
            .into_iter()
            .chain(homes.into_iter().map(|h| (h, "<home>")));
        for (path, label) in all {
            let spelled = path.to_string_lossy().into_owned();
            if spelled.trim().is_empty() {
                return Err(format!(
                    "Paja can't tell the {label} path, so it can't be redacted"
                ));
            }
            if let Ok(canonical) = path.canonicalize() {
                if canonical != path {
                    places.push((canonical, label));
                }
            }
            // A Windows path inside JSON text has its separators doubled.
            if spelled.contains('\\') {
                places.push((PathBuf::from(spelled.replace('\\', "\\\\")), label));
            }
            places.push((path, label));
        }
        let mut env: Vec<(String, String)> = env
            .into_iter()
            .filter(|(_, value)| value.trim().len() >= 8)
            .map(|(name, value)| (value, name))
            .collect();
        env.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.cmp(b)));
        env.dedup_by(|a, b| a.0 == b.0);
        Ok(Self { places, env })
    }

    /// `text` with every place, credential shape and environment value replaced.
    fn apply(&self, text: &str) -> String {
        let places: Vec<(&Path, &str)> = self
            .places
            .iter()
            .map(|(path, label)| (path.as_path(), *label))
            .collect();
        let mut text = redact(text, &places);
        text = redact_private_keys(&text);
        text = redact_url_users(&text);
        for (value, name) in &self.env {
            if text.contains(value.as_str()) {
                text = text.replace(value.as_str(), &format!("<env:{name}>"));
            }
        }
        text
    }
}

/// `text` with each whole private key block replaced. A block with no end is left for the
/// rescan, which then refuses the transcript.
fn redact_private_keys(text: &str) -> String {
    const BEGIN: &str = "-----BEGIN ";
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(BEGIN) {
        let after = &rest[at..];
        let line = &after[..after.find('\n').unwrap_or(after.len())];
        let end = after.find("-----END ").and_then(|e| {
            after[e..]
                .find(PRIVATE_KEY)
                .map(|k| e + k + PRIVATE_KEY.len())
        });
        match end.filter(|_| line.contains(PRIVATE_KEY)) {
            Some(end) => {
                out.push_str(&rest[..at]);
                out.push_str("<redacted private key>");
                rest = &after[end..];
            }
            None => {
                out.push_str(&rest[..at + BEGIN.len()]);
                rest = &rest[at + BEGIN.len()..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// Where a URL's authority holds `user:password@`: each (start, end) of the part before `@`.
fn url_users(text: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(i) = text[from..].find("://") {
        let start = from + i + 3;
        let tail = &text[start..];
        let end = tail
            .find(|c: char| {
                c.is_whitespace() || matches!(c, '/' | '"' | '\'' | '`' | '<' | '>' | '\\' | ')')
            })
            .unwrap_or(tail.len());
        if let Some(at) = tail[..end].rfind('@') {
            if tail[..at].contains(':') {
                found.push((start, start + at));
            }
        }
        from = start;
    }
    found
}

/// `text` with every `user:password@` in a URL replaced.
fn redact_url_users(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (start, end) in url_users(text) {
        out.push_str(&text[from..start]);
        out.push_str("<redacted>");
        from = end;
    }
    out.push_str(&text[from..]);
    out
}

/// What credential shape `text` still holds, if any: the scan after redaction.
fn credential_in(text: &str) -> Option<&'static str> {
    if text.contains(PRIVATE_KEY) {
        return Some("a private key block");
    }
    if !url_users(text).is_empty() {
        return Some("a user and password in a URL");
    }
    if redact_tokens(text) != text {
        return Some("a credential-shaped value");
    }
    None
}

/// The messages of a stream-json session, one JSON object per line. Output that is one JSON
/// value as a whole (an older Claude Code) is one message.
fn messages(stream: &[u8]) -> std::result::Result<Vec<Value>, String> {
    let text = std::str::from_utf8(stream)
        .map_err(|_| "the session's stream is not UTF-8 text".to_string())?;
    if text.trim().is_empty() {
        return Err("the session printed nothing".to_string());
    }
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Value>(line) {
            Ok(message) if message.is_object() => out.push(message),
            _ => {
                return match serde_json::from_str::<Value>(text) {
                    Ok(whole) if whole.is_object() => Ok(vec![whole]),
                    _ => Err(format!(
                        "line {} of the session's stream is not a JSON message",
                        i + 1
                    )),
                }
            }
        }
    }
    Ok(out)
}

/// A tool result's text: a string, or the text blocks of a list (other blocks named).
fn result_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .map(|block| match block["text"].as_str() {
                Some(text) => text.to_string(),
                None => format!("[{}]", block["type"].as_str().unwrap_or("content")),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// A tool call's input as lines of `key: value`, strings as they are.
fn input_text(input: &Value) -> String {
    match input {
        Value::Object(map) => map
            .iter()
            .map(|(key, value)| match value {
                Value::String(text) => format!("{key}: {text}"),
                other => format!("{key}: {other}"),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// `text` in a code fence longer than any run of backticks in it.
fn fenced(text: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for c in text.chars() {
        run = if c == '`' { run + 1 } else { 0 };
        longest = longest.max(run);
    }
    let fence = "`".repeat((longest + 1).max(3));
    format!("{fence}text\n{}\n{fence}\n\n", text.trim_end_matches('\n'))
}

/// `text` cut to at most `max` bytes at a line boundary when it is longer, ending with a line
/// that says how many bytes of `what` were left out.
fn cap(text: &str, max: usize, what: &str) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max.saturating_sub(MARKER_ROOM);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let end = match text[..end].rfind('\n') {
        Some(at) if at > 0 => at + 1,
        _ => end,
    };
    let left = text.len() - end;
    let kept = text[..end].trim_end_matches('\n');
    // A cut inside a code fence would leave the marker and what follows it as code.
    let close = open_fence(kept)
        .map(|fence| format!("\n{fence}"))
        .unwrap_or_default();
    format!("{kept}{close}\n\n({left} bytes of {what} left out)\n")
}

/// The fence that is still open at the end of `text`, if any: a line of three or more backticks
/// (with an info string) opens one, and a line of at least as many backticks alone closes it.
/// [`fenced`] uses a fence longer than any run inside, so nothing within is taken for either.
fn open_fence(text: &str) -> Option<String> {
    let mut open: Option<usize> = None;
    for line in text.lines() {
        let ticks = line.chars().take_while(|c| *c == '`').count();
        match open {
            None if ticks >= 3 => open = Some(ticks),
            Some(n) if ticks >= n && line.trim_end().len() == ticks => open = None,
            _ => {}
        }
    }
    open.map(|n| "`".repeat(n))
}

/// One line for a model-given name (a tool's), so it can't break the Markdown around it.
fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// The Markdown of a session's messages, each tool result redacted and capped already.
fn body(messages: &[Value], redaction: &Redaction) -> String {
    let content = |m: &Value| -> Vec<Value> {
        m["message"]["content"]
            .as_array()
            .cloned()
            .unwrap_or_default()
    };
    let mut results: HashMap<String, (String, bool)> = HashMap::new();
    let mut calls: HashSet<String> = HashSet::new();
    for m in messages {
        for block in content(m) {
            match (m["type"].as_str(), block["type"].as_str()) {
                (Some("user"), Some("tool_result")) => {
                    let id = block["tool_use_id"]
                        .as_str()
                        .unwrap_or_default()
                        .to_string();
                    let text = result_text(&block["content"]);
                    results.insert(id, (text, block["is_error"] == true));
                }
                (Some("assistant"), Some("tool_use")) => {
                    calls.insert(block["id"].as_str().unwrap_or_default().to_string());
                }
                _ => {}
            }
        }
    }
    let shown_result = |text: &str, error: bool| {
        let heading = if error { "Result (error)" } else { "Result" };
        let text = cap(&redaction.apply(text), RESULT_CAP, "this result");
        format!("#### {heading}\n\n{}", fenced(&text))
    };
    let blocked_line =
        "Paja's deny-list hook blocked this call; its input and result are left out.\n\n";
    let mut out = String::new();
    for m in messages {
        let kind = m["type"].as_str();
        match kind {
            Some("assistant") => {
                for block in content(m) {
                    match block["type"].as_str() {
                        Some("text") => {
                            let text = block["text"].as_str().unwrap_or_default().trim();
                            if !text.is_empty() {
                                out.push_str(&format!("## Assistant\n\n{text}\n\n"));
                            }
                        }
                        Some("tool_use") => {
                            let name = one_line(block["name"].as_str().unwrap_or("unknown"));
                            out.push_str(&format!("### Tool call: {name}\n\n"));
                            let id = block["id"].as_str().unwrap_or_default();
                            match results.get(id) {
                                Some((text, _)) if text.contains(BLOCKED) => {
                                    out.push_str(blocked_line);
                                }
                                result => {
                                    out.push_str(&fenced(&input_text(&block["input"])));
                                    match result {
                                        Some((text, error)) => {
                                            out.push_str(&shown_result(text, *error))
                                        }
                                        None => out.push_str("(No result came back.)\n\n"),
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            Some("user") => {
                // A result whose call isn't in the stream still shows, where it came.
                for block in content(m) {
                    let id = block["tool_use_id"].as_str().unwrap_or_default();
                    if block["type"] != "tool_result" || calls.contains(id) {
                        continue;
                    }
                    out.push_str("### Result of a call not in the stream\n\n");
                    let text = result_text(&block["content"]);
                    if text.contains(BLOCKED) {
                        out.push_str(blocked_line);
                    } else {
                        out.push_str(&shown_result(&text, block["is_error"] == true));
                    }
                }
            }
            Some("result") | None => {
                if let Some(text) = m["result"].as_str().filter(|t| !t.trim().is_empty()) {
                    out.push_str(&format!("## Final result\n\n{}\n\n", text.trim()));
                }
                if let Some(structured) = m.get("structured_output").filter(|v| !v.is_null()) {
                    let pretty = serde_json::to_string_pretty(structured).unwrap_or_default();
                    out.push_str(&format!("## Structured output\n\n{}", fenced(&pretty)));
                }
            }
            // System and init messages, `rate_limit_event`s and anything else are left out.
            _ => {}
        }
    }
    out
}

/// The redacted, capped Markdown transcript of a step's stream, or why it can't be published.
/// Never a part of one: any failure is the reason alone.
#[cfg(test)]
fn transcript(
    stream: &[u8],
    step: &Step,
    redaction: &Redaction,
) -> std::result::Result<String, String> {
    transcript_of(&[stream], step, redaction)
}

/// [`transcript`] of a step that ran one session or more, each under a heading of its own.
fn transcript_of(
    streams: &[&[u8]],
    step: &Step,
    redaction: &Redaction,
) -> std::result::Result<String, String> {
    transcript_with(streams, step, redaction, |text| text)
}

/// [`transcript_of`], with `tamper` run on the redacted text before the rescan: a test seam.
fn transcript_with(
    streams: &[&[u8]],
    step: &Step,
    redaction: &Redaction,
    tamper: impl FnOnce(String) -> String,
) -> std::result::Result<String, String> {
    if streams.is_empty() {
        return Err("the step left no session stream to publish".to_string());
    }
    let mut body_text = String::new();
    for (i, stream) in streams.iter().enumerate() {
        let messages = messages(stream).map_err(|why| {
            if streams.len() > 1 {
                format!("session {} of {}: {why}", i + 1, streams.len())
            } else {
                why
            }
        })?;
        if streams.len() > 1 {
            body_text.push_str(&format!("# Session {} of {}\n\n", i + 1, streams.len()));
        }
        body_text.push_str(&body(&messages, redaction));
    }
    let body = redaction.apply(&body_text);
    let text = cap(
        &format!("{}{body}", step.header(streams.len())),
        TRANSCRIPT_CAP,
        "the transcript",
    );
    let text = tamper(text);
    if let Some(what) = credential_in(&text) {
        return Err(format!(
            "{what} was still in the transcript after redaction"
        ));
    }
    Ok(text)
}

/// `git -C repo` with `env` set.
fn git_with(repo: &Path, env: &[(&str, &std::ffi::OsStr)], args: &[&str]) -> Result<String> {
    let output = git_command()
        .arg("-C")
        .arg(repo)
        .envs(env.iter().copied())
        .args(args)
        .output()
        .context("running git (is it installed?)")?;
    if !output.status.success() {
        bail!(
            "git {} failed: {}",
            args.first().copied().unwrap_or_default(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// The tip of [`RECORDS_BRANCH`] on origin, or None when there is no such branch.
fn remote_tip(repo: &Path) -> Result<Option<String>> {
    let listed = git_with(repo, &[], &["ls-remote", "--heads", "origin", RECORDS_REF])?;
    // `ls-remote` matches patterns by trailing path parts, so only the exact refname counts.
    Ok(listed.lines().find_map(|line| {
        let (sha, name) = line.split_once('\t')?;
        (name.trim() == RECORDS_REF).then(|| sha.trim().to_string())
    }))
}

/// A file of its own under `tmp`, unique to this call.
fn scratch_file(tmp: &Path, stem: &str) -> Result<PathBuf> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    std::fs::create_dir_all(tmp).with_context(|| format!("creating {}", tmp.display()))?;
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    Ok(tmp.join(format!(
        "{stem}-{}-{}-{n}",
        std::process::id(),
        crate::events::now_ms()
    )))
}

/// A commit on `tip` (none: a root commit) whose tree is `tip`'s with `blob` at `path`, built
/// on a temporary index in `tmp`: nothing is checked out and no ref is written.
fn commit_on(
    repo: &Path,
    tmp: &Path,
    tip: Option<&str>,
    blob: &str,
    path: &str,
    message: &str,
) -> Result<String> {
    let index = scratch_file(tmp, "records-index")?;
    let built = (|| {
        let mut env: Vec<(&str, &std::ffi::OsStr)> = vec![("GIT_INDEX_FILE", index.as_os_str())];
        env.extend(IDENTITY.iter().map(|(k, v)| (*k, std::ffi::OsStr::new(*v))));
        match tip {
            Some(tip) => git_with(repo, &env, &["read-tree", tip])?,
            None => git_with(repo, &env, &["read-tree", "--empty"])?,
        };
        git_with(
            repo,
            &env,
            &[
                "update-index",
                "--add",
                "--cacheinfo",
                &format!("100644,{blob},{path}"),
            ],
        )?;
        let tree = git_with(repo, &env, &["write-tree"])?;
        // Paja's own commit: never signed, whatever the repository's `commit.gpgSign` says.
        let mut args = vec!["commit-tree", "--no-gpg-sign", tree.as_str()];
        if let Some(tip) = tip {
            args.extend(["-p", tip]);
        }
        args.extend(["-m", message]);
        git_with(repo, &env, &args)
    })();
    let _ = std::fs::remove_file(&index);
    let mut lock = index.into_os_string();
    lock.push(".lock");
    let _ = std::fs::remove_file(lock);
    built
}

/// Commit `text` as `path` on top of [`RECORDS_BRANCH`]'s tip on origin and push it, leased on
/// that tip, from `repo`; try again on the new tip, up to [`PUSH_TRIES`] in all, when the tip
/// moved meanwhile. `before_push` runs before each push (a test seam). Returns the commit.
fn publish(
    repo: &Path,
    tmp: &Path,
    path: &str,
    text: &str,
    message: &str,
    before_push: &mut dyn FnMut(),
) -> Result<String> {
    let file = scratch_file(tmp, "transcript")?;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&file)
        .and_then(|mut out| std::io::Write::write_all(&mut out, text.as_bytes()))
        .context("writing the transcript to a temporary file")?;
    let blob = git_with(
        repo,
        &[],
        &[
            "hash-object",
            "-w",
            "--no-filters",
            "--",
            &file.to_string_lossy(),
        ],
    );
    let _ = std::fs::remove_file(&file);
    let blob = blob?;
    for _ in 0..PUSH_TRIES {
        let tip = remote_tip(repo)?;
        if let Some(tip) = &tip {
            // The tip's objects, without writing any ref or FETCH_HEAD.
            git_with(
                repo,
                &[],
                &[
                    "fetch",
                    "-q",
                    "--no-write-fetch-head",
                    "--refmap=",
                    "origin",
                    RECORDS_REF,
                ],
            )?;
            if git_with(repo, &[], &["cat-file", "-e", &format!("{tip}^{{commit}}")]).is_err() {
                // It moved between the look and the fetch: look again.
                continue;
            }
        }
        let commit = commit_on(repo, tmp, tip.as_deref(), &blob, path, message)?;
        before_push();
        let lease = format!(
            "--force-with-lease={RECORDS_REF}:{}",
            tip.as_deref().unwrap_or_default()
        );
        let pushed = git_with(
            repo,
            &[],
            &[
                "push",
                "-q",
                "origin",
                &format!("{commit}:{RECORDS_REF}"),
                &lease,
            ],
        );
        match pushed {
            Ok(_) => return Ok(commit),
            Err(err) => {
                // Another worker published meanwhile: build on its commit. Anything else (a
                // refusal, the network) fails as it is.
                let now = remote_tip(repo).ok();
                if now.is_some_and(|now| now != tip) {
                    continue;
                }
                return Err(err);
            }
        }
    }
    bail!("{RECORDS_BRANCH} kept moving on origin while Paja published ({PUSH_TRIES} tries)")
}

/// Why a transcript was not published, as the run record shows it: origin's address (which
/// git's own errors name, and which may be a local path) is `<origin>`, any `user:password@` in
/// a URL is redacted, and the rest is redacted as a public comment is, on one line.
fn reason_shown(reason: &str, repo: &Path, factory_home: &Path) -> String {
    let mut reason = reason.to_string();
    for remote in ["get-url", "get-url --push"] {
        let mut args = vec!["remote"];
        args.extend(remote.split(' '));
        args.push("origin");
        if let Ok(url) = git_with(repo, &[], &args) {
            if url.len() > 2 {
                reason = reason.replace(&url, "<origin>");
            }
        }
    }
    let reason = redact_url_users(&reason);
    let reason = redact_for_comment(&reason, repo, factory_home, 1_000);
    reason.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Publish the transcript of the agent step that just ended in `worktree` of `repo` (the stream
/// [`take_streams`] kept), and record how it went as `run.transcript`. Never fails: a transcript
/// that can't be made safe or pushed is recorded as not published, with the reason, and said
/// on stderr.
pub(super) fn publish_step(home: &Home, repo: &Path, worktree: &Path, step: &Step, tampered: bool) {
    let kept = take_streams();
    let path = step.path();
    // A session that changed git's configuration, or a repository already locked for it, gets
    // no git at all: publishing would run the configuration the agent planted, with Mestari's
    // credentials (see `ahjo::Tampered`). The step is not published, and the tamper stop that
    // follows takes over.
    let locked = if tampered {
        Some(TAMPERED_REASON.to_string())
    } else {
        crate::ahjo::ensure_untampered(home, repo)
            .err()
            .map(|_| LOCKED_REASON.to_string())
    };
    let outcome = (|| -> std::result::Result<String, String> {
        if let Some(reason) = locked.clone() {
            return Err(reason);
        }
        let scratches: Vec<&Path> = kept.iter().filter_map(|k| k.scratch.as_deref()).collect();
        let redaction = Redaction::for_step(home, repo, worktree, &scratches)?;
        let streams: Vec<&[u8]> = kept.iter().map(|k| k.stdout.as_slice()).collect();
        let text = transcript_of(&streams, step, &redaction)?;
        let message = format!(
            "Transcript of #{}, round {}: {}\n\n{path}",
            step.item.number, step.round, step.role
        );
        publish(
            repo,
            &home.root().join("tmp"),
            &path,
            &text,
            &message,
            &mut || {},
        )
        .map_err(|err| format!("pushing {RECORDS_BRANCH} to origin failed: {err:#}"))
    })();
    let who = match step.reviewer {
        Some(n) => format!(
            "{} {n} ({})",
            seat_name(step.role).to_lowercase(),
            step.role
        ),
        None => step.role.to_string(),
    };
    let mut data = json!({
        "repo": step.item.repo, "number": step.item.number, "round": step.round,
        "role": step.role, "reviewer": step.reviewer, "published": outcome.is_ok(),
    });
    match outcome {
        Ok(commit) => {
            progress(&format!(
                "published the transcript of {who} as {path} on {RECORDS_BRANCH}"
            ));
            data["path"] = json!(path);
            data["commit"] = json!(commit);
        }
        Err(reason) => {
            // The reason is shown in the run record: no local path or credential in it either.
            // For a locked repository it is fixed text: no git runs there, not even to read the
            // remote's address.
            let reason = if locked.is_some() {
                reason
            } else {
                reason_shown(&reason, repo, home.root())
            };
            progress(&format!(
                "the transcript of {who} was not published: {reason}"
            ));
            data["reason"] = json!(reason);
        }
    }
    if let Err(err) = record(home, EV_TRANSCRIPT, data) {
        progress(&format!(
            "couldn't record whether the transcript of {who} was published: {err:#}"
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item() -> WorkItem {
        super::super::tests::work_item("acme/app", 5)
    }

    fn step(item: &WorkItem) -> Step<'_> {
        Step {
            item,
            round: 1,
            role: "build",
            reviewer: None,
            reviewers: None,
            model: Some("opus".to_string()),
        }
    }

    fn stream(messages: &[Value]) -> Vec<u8> {
        messages
            .iter()
            .map(|m| format!("{m}\n"))
            .collect::<String>()
            .into_bytes()
    }

    fn plain() -> Redaction {
        Redaction::new(
            vec![
                (PathBuf::from("/srv/factory"), "<paja-home>"),
                (PathBuf::from("/src/app"), "<repo>"),
                (PathBuf::from("/srv/factory/envs/app-1"), "<worktree>"),
            ],
            vec![PathBuf::from("/home/me")],
            Vec::new(),
        )
        .unwrap()
    }

    fn call(id: &str, name: &str, input: Value) -> Value {
        json!({"type": "assistant", "message": {"content": [
            {"type": "tool_use", "id": id, "name": name, "input": input}]}})
    }

    fn result(id: &str, content: Value) -> Value {
        json!({"type": "user", "message": {"content": [
            {"type": "tool_result", "tool_use_id": id, "content": content}]}})
    }

    fn said(text: &str) -> Value {
        json!({"type": "assistant", "message": {"content": [{"type": "text", "text": text}]}})
    }

    #[test]
    fn a_stream_renders_its_text_calls_and_matched_results_in_order() {
        let item = item();
        let messages = [
            json!({"type": "system", "subtype": "init", "session_id": "s-1", "tools": ["Bash"]}),
            json!({"type": "rate_limit_event", "rate_limit_info": {"status": "allowed"}}),
            said("I'll look at the files."),
            json!({"type": "assistant", "message": {"content": [
                {"type": "tool_use", "id": "t-1", "name": "Bash", "input": {"command": "ls"}},
                {"type": "tool_use", "id": "t-2", "name": "Read",
                    "input": {"file_path": "src/a.rs"}}]}}),
            // The results come back in the other order; each shows under its own call.
            result("t-2", json!([{"type": "text", "text": "fn a() {}"}])),
            result("t-1", json!("a.rs\nb.rs")),
            said("Both files are there."),
            json!({"type": "result", "subtype": "success", "result": "Built it.",
                "session_id": "s-1"}),
        ];
        let text = transcript(&stream(&messages), &step(&item), &plain()).unwrap();
        assert!(
            text.starts_with("# Transcript of #5, round 1: build\n"),
            "{text}"
        );
        for part in ["- Issue: #5 (acme/app)", "- Role: build", "- Model: opus"] {
            assert!(text.contains(part), "{part:?} in {text}");
        }
        assert!(!text.contains("Reviewer:"), "{text}");
        let order = [
            "## Assistant\n\nI'll look at the files.",
            "### Tool call: Bash\n\n```text\ncommand: ls\n```",
            "#### Result\n\n```text\na.rs\nb.rs\n```",
            "### Tool call: Read\n\n```text\nfile_path: src/a.rs\n```",
            "#### Result\n\n```text\nfn a() {}\n```",
            "## Assistant\n\nBoth files are there.",
            "## Final result\n\nBuilt it.",
        ];
        let mut at = 0;
        for part in order {
            let found = text[at..]
                .find(part)
                .unwrap_or_else(|| panic!("{part:?} not after {at} in:\n{text}"));
            at += found + part.len();
        }
        for left_out in ["init", "rate_limit", "s-1"] {
            assert!(!text.contains(left_out), "{left_out} in {text}");
        }
    }

    #[test]
    fn a_reviewers_one_value_result_shows_its_structured_output() {
        let item = item();
        let mut step = step(&item);
        step.role = "review";
        step.reviewer = Some(2);
        step.reviewers = Some(2);
        let out = json!({"is_error": false, "structured_output": {"verdict": "land"}});
        let text = transcript(out.to_string().as_bytes(), &step, &plain()).unwrap();
        assert!(text.contains("- Reviewer: 2"), "{text}");
        assert!(text.contains("## Structured output"), "{text}");
        assert!(text.contains("\"verdict\": \"land\""), "{text}");
        assert_eq!(step.path(), "records/5/1-review-2.md");
        step.reviewers = Some(1);
        assert_eq!(step.path(), "records/5/1-review.md");
    }

    #[test]
    fn local_paths_are_named_in_both_spellings() {
        let item = item();
        let redaction = Redaction::new(
            vec![
                (PathBuf::from("/srv/factory"), "<paja-home>"),
                (PathBuf::from("/src/app"), "<repo>"),
                (PathBuf::from("/srv/factory/envs/app-1"), "<worktree>"),
                (PathBuf::from(r"C:\paja\envs\app-1"), "<worktree>"),
            ],
            vec![PathBuf::from("/home/me"), PathBuf::from(r"C:\Users\me")],
            Vec::new(),
        )
        .unwrap();
        let messages = [
            said(
                "Paths: /srv/factory/events.jsonl, /src/app/Cargo.toml, \
                 /srv/factory/envs/app-1/src/a.rs, /home/me/.cargo, C:\\Users\\me\\x.txt, \
                 C:/Users/me/y.txt, C:/paja/envs/app-1/z.rs and C:\\paja\\envs\\app-1\\w.rs",
            ),
            call(
                "t-1",
                "Read",
                json!({"file_path": "C:\\Users\\me\\notes.md"}),
            ),
            result("t-1", json!("from /home/me/src")),
        ];
        let text = transcript(&stream(&messages), &step(&item), &redaction).unwrap();
        for part in [
            "<paja-home>/events.jsonl",
            "<repo>/Cargo.toml",
            "<worktree>/src/a.rs",
            "<home>/.cargo",
            "<home>\\x.txt",
            "<home>/y.txt",
            "<worktree>/z.rs",
            "<worktree>\\w.rs",
            "file_path: <home>\\notes.md",
            "from <home>/src",
        ] {
            assert!(text.contains(part), "{part:?} in {text}");
        }
        for gone in [
            "/srv/factory",
            "/src/app",
            "/home/me",
            "Users\\me",
            "Users/me",
            "paja\\envs",
        ] {
            assert!(!text.contains(gone), "{gone:?} in {text}");
        }
    }

    #[test]
    fn credential_shapes_are_redacted() {
        let item = item();
        let tail = "a1B2c3D4e5F6g7H8i9J0k1L2m3N4o5P6q7R8";
        let shapes = [
            format!("{}_{tail}", "ghp"),
            format!("{}_{tail}", "gho"),
            format!("{}_{tail}", "ghs"),
            format!("{}_{tail}", ["github", "pat"].join("_")),
            format!("{}-{tail}", "sk"),
            format!(
                "{}.{}.{}",
                "eyJhbGciOiJIUzI1NiJ9", "eyJzdWIiOiIxIn0", "c2lnbmF0dXJl"
            ),
        ];
        let bearer = format!("{} {tail}", "Bearer");
        let key = format!(
            "-----BEGIN RSA {PRIVATE_KEY}\nMIIEowIBAAKCAQEAx\nabc\n-----END RSA {PRIVATE_KEY}"
        );
        let url = format!("https://{}:{}@example.com/repo.git", "user", "hunter2pass");
        let mut said_text = shapes.join(" and ");
        said_text.push_str(&format!("\nAuthorization: {bearer}\n{key}\nclone {url}"));
        let messages = [
            said(&said_text),
            call(
                "t-1",
                "Bash",
                json!({"command": format!("curl -H '{bearer}' {url}")}),
            ),
            result("t-1", json!(format!("token={}", shapes[0]))),
        ];
        let text = transcript(&stream(&messages), &step(&item), &plain()).unwrap();
        for secret in shapes.iter().chain([&key, &url]) {
            assert!(!text.contains(secret.as_str()), "{secret} in {text}");
        }
        assert!(!text.contains(tail), "{text}");
        assert!(!text.contains("hunter2pass"), "{text}");
        assert!(!text.contains("MIIEowIBAAKCAQEAx"), "{text}");
        assert!(text.contains("<redacted private key>"), "{text}");
        assert!(
            text.contains("https://<redacted>@example.com/repo.git"),
            "{text}"
        );
        assert!(text.contains("<redacted>"), "{text}");
    }

    #[test]
    fn environment_values_of_eight_characters_or_more_are_redacted() {
        let item = item();
        let redaction = Redaction::new(
            vec![(PathBuf::from("/srv/factory"), "<paja-home>")],
            vec![PathBuf::from("/home/me")],
            vec![
                ("DEPLOY_SALT".to_string(), "pepper-and-salt".to_string()),
                ("SHORT".to_string(), "seven77".to_string()),
                ("BLANK".to_string(), "        ".to_string()),
            ],
        )
        .unwrap();
        let messages = [said("The salt is pepper-and-salt; short is seven77.")];
        let text = transcript(&stream(&messages), &step(&item), &redaction).unwrap();
        assert!(text.contains("The salt is <env:DEPLOY_SALT>;"), "{text}");
        assert!(text.contains("short is seven77."), "{text}");
    }

    #[test]
    fn a_call_the_hook_blocked_shows_neither_its_input_nor_its_result() {
        let item = item();
        let messages = [
            call(
                "t-1",
                "Bash",
                json!({"command": "git push origin secret-branch"}),
            ),
            result(
                "t-1",
                json!(format!(
                    "{BLOCKED}: `git push` is not allowed; pushing is Mestari's job"
                )),
            ),
            result("t-9", json!(format!("{BLOCKED}: curl to a strange host"))),
            json!({"type": "result", "result": "done"}),
        ];
        let text = transcript(&stream(&messages), &step(&item), &plain()).unwrap();
        assert!(text.contains("### Tool call: Bash"), "{text}");
        assert_eq!(
            text.matches("Paja's deny-list hook blocked this call")
                .count(),
            2,
            "{text}"
        );
        for gone in ["git push", "secret-branch", "strange host", BLOCKED] {
            assert!(!text.contains(gone), "{gone:?} in {text}");
        }
    }

    #[test]
    fn a_transcript_paja_cant_make_safe_is_not_published_with_a_reason() {
        let item = item();
        // A stream that can't be read.
        let broken = b"{\"type\": \"assistant\"}\nnot json at all\n";
        let reason = transcript(broken, &step(&item), &plain()).unwrap_err();
        assert!(reason.contains("line 2"), "{reason}");
        let reason = transcript(b"  \n", &step(&item), &plain()).unwrap_err();
        assert!(reason.contains("printed nothing"), "{reason}");
        // No home directory to redact.
        let reason = match Redaction::new(Vec::new(), Vec::new(), Vec::new()) {
            Err(reason) => reason,
            Ok(_) => panic!("a redaction without a home"),
        };
        assert!(reason.contains("home directory"), "{reason}");
        // A credential that survived redaction: nothing of the transcript comes back.
        let token = format!("{}_{}", "ghp", "z9Y8x7W6v5U4t3S2r1Q0p9O8n7M6l5K4j3I2");
        let messages = [said("fine text")];
        let reason = transcript_with(&[&stream(&messages)], &step(&item), &plain(), |text| {
            format!("{text}\n{token}")
        })
        .unwrap_err();
        assert!(reason.contains("credential-shaped value"), "{reason}");
        assert!(
            !reason.contains(&token) && !reason.contains("fine text"),
            "{reason}"
        );
        let key = format!("-----BEGIN {PRIVATE_KEY}\nabc");
        let reason = transcript(&stream(&[said(&key)]), &step(&item), &plain()).unwrap_err();
        assert!(reason.contains("private key"), "{reason}");
    }

    #[test]
    fn a_long_result_and_a_long_transcript_are_cut_with_a_marker() {
        let item = item();
        let line = "0123456789abcdefghijklmnopqrstuvwxyz ".repeat(3) + "\n";
        let long = line.repeat(1_000);
        let messages = [
            call("t-1", "Bash", json!({"command": "cat big.log"})),
            result("t-1", json!(long)),
            said("after the big result"),
        ];
        let text = transcript(&stream(&messages), &step(&item), &plain()).unwrap();
        let (shown, after) = text.split_once("bytes of this result left out)").unwrap();
        assert!(after.contains("after the big result"), "{after}");
        let kept = &shown[shown.find("#### Result").unwrap()..];
        assert!(kept.len() < RESULT_CAP + 200, "{}", kept.len());
        // Cut at a line's end.
        assert!(
            kept.contains(&format!("{}\n\n(", line.trim_end_matches('\n'))),
            "{kept}"
        );

        let messages: Vec<Value> = (0..60)
            .flat_map(|i| {
                let id = format!("t-{i}");
                [
                    call(&id, "Bash", json!({"command": "cat big.log"})),
                    result(&id, json!(long)),
                ]
            })
            .collect();
        let text = transcript(&stream(&messages), &step(&item), &plain()).unwrap();
        assert!(text.len() <= TRANSCRIPT_CAP, "{}", text.len());
        let last = text.trim_end().lines().last().unwrap();
        assert!(
            last.starts_with('(') && last.ends_with("bytes of the transcript left out)"),
            "{last}"
        );
        assert!(text.len() > TRANSCRIPT_CAP - 9 * 1024, "{}", text.len());
    }

    fn git_in(dir: &Path, args: &[&str]) -> String {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// A bare origin with a main branch, and a clone of it.
    fn origin_and_clone(tmp: &Path) -> (PathBuf, PathBuf) {
        let repo = super::super::tests::repo_with_commit(tmp, "app");
        let origin = tmp.join("origin.git");
        git_in(tmp, &["init", "-q", "--bare", "origin.git"]);
        git_in(
            &repo,
            &["remote", "add", "origin", origin.to_str().unwrap()],
        );
        git_in(&repo, &["push", "-q", "origin", "HEAD:refs/heads/main"]);
        (origin, repo)
    }

    #[test]
    fn each_publish_adds_a_commit_on_the_tip_and_a_moved_tip_is_built_on() {
        let tmp = tempfile::tempdir().unwrap();
        let (origin, repo) = origin_and_clone(tmp.path());
        let scratch = tmp.path().join("scratch");
        let main_before = git_in(&origin, &["rev-parse", "refs/heads/main"]);
        let first = publish(
            &repo,
            &scratch,
            "records/5/1-build.md",
            "one\n",
            "1",
            &mut || {},
        )
        .unwrap();
        assert_eq!(git_in(&origin, &["rev-parse", RECORDS_REF]), first);
        // The first commit has no parent: the branch is orphan.
        assert_eq!(
            git_in(&origin, &["rev-list", "--parents", "-n", "1", &first]),
            first
        );
        let second = publish(
            &repo,
            &scratch,
            "records/5/1-review.md",
            "two\n",
            "2",
            &mut || {},
        )
        .unwrap();
        assert_eq!(
            git_in(&origin, &["rev-parse", &format!("{second}^")]),
            first
        );
        assert_eq!(
            git_in(
                &origin,
                &["show", &format!("{second}:records/5/1-build.md")]
            ),
            "one"
        );

        // Another worker publishes between this one's look and its push: this one's push is
        // refused, and it builds on that worker's commit instead of overwriting it.
        let mut raced = None;
        let mut once = true;
        let third = publish(
            &repo,
            &scratch,
            "records/6/1-build.md",
            "three\n",
            "3",
            &mut || {
                if std::mem::take(&mut once) {
                    raced = Some(
                        publish(
                            &repo,
                            &scratch,
                            "records/7/1-build.md",
                            "other\n",
                            "o",
                            &mut || {},
                        )
                        .unwrap(),
                    );
                }
            },
        )
        .unwrap();
        let raced = raced.unwrap();
        assert_eq!(
            git_in(&origin, &["rev-parse", &format!("{raced}^")]),
            second
        );
        assert_eq!(git_in(&origin, &["rev-parse", &format!("{third}^")]), raced);
        assert_eq!(git_in(&origin, &["rev-parse", RECORDS_REF]), third);
        let files = git_in(&origin, &["ls-tree", "-r", "--name-only", &third]);
        assert_eq!(
            files.lines().collect::<Vec<_>>(),
            [
                "records/5/1-build.md",
                "records/5/1-review.md",
                "records/6/1-build.md",
                "records/7/1-build.md"
            ]
        );
        // Nothing else moved, and nothing is left behind in the scratch folder or the clone: no
        // branch of its own, its checkout and index untouched.
        assert_eq!(
            git_in(&origin, &["rev-parse", "refs/heads/main"]),
            main_before
        );
        assert_eq!(std::fs::read_dir(&scratch).unwrap().count(), 0);
        let head = git_in(&repo, &["rev-parse", "HEAD"]);
        assert_eq!(head, main_before);
        assert_eq!(
            git_in(
                &repo,
                &["for-each-ref", "--format=%(refname)", "refs/heads"]
            ),
            git_in(&repo, &["symbolic-ref", "HEAD"])
        );
        assert_eq!(git_in(&repo, &["status", "--porcelain"]), "");
        assert_eq!(git_in(&repo, &["ls-files"]), "f.txt");
    }

    #[test]
    fn a_cut_inside_a_code_fence_closes_it_before_the_marker() {
        let item = item();
        let line = "0123456789abcdefghijklmnopqrstuvwxyz\n";
        // One huge tool input, which is not capped on its own: the whole-transcript cap cuts it.
        let command = line.repeat(TRANSCRIPT_CAP / line.len() + 100);
        let messages = [call("t-1", "Bash", json!({ "command": command }))];
        let text = transcript(&stream(&messages), &step(&item), &plain()).unwrap();
        assert!(text.len() <= TRANSCRIPT_CAP, "{}", text.len());
        let tail: Vec<&str> = text.trim_end().lines().rev().take(3).collect();
        assert!(
            tail[0].ends_with("bytes of the transcript left out)"),
            "{tail:?}"
        );
        assert_eq!(tail[2], "```", "{tail:?}");
        assert_eq!(open_fence(&text), None);
        assert_eq!(
            open_fence("a\n````text\nx\n```\ny"),
            Some("````".to_string())
        );
        assert_eq!(open_fence("```text\nx\n```\n"), None);
    }

    #[test]
    fn a_repository_that_signs_commits_does_not_stop_a_transcript() {
        let tmp = tempfile::tempdir().unwrap();
        let (origin, repo) = origin_and_clone(tmp.path());
        // Signing is on, with a program that always fails: any attempt to sign would fail.
        git_in(&repo, &["config", "commit.gpgSign", "true"]);
        git_in(&repo, &["config", "tag.gpgSign", "true"]);
        git_in(&repo, &["config", "gpg.program", "false"]);
        let commit = publish(
            &repo,
            &tmp.path().join("scratch"),
            "records/5/1-build.md",
            "one\n",
            "1",
            &mut || {},
        )
        .unwrap();
        assert_eq!(git_in(&origin, &["rev-parse", RECORDS_REF]), commit);
        let raw = git_in(&origin, &["cat-file", "-p", &commit]);
        assert!(!raw.contains("gpgsig"), "{raw}");
        assert!(raw.contains("author Paja <paja@localhost>"), "{raw}");
    }

    #[test]
    fn a_step_with_more_than_one_session_shows_each_under_its_own_heading() {
        let item = item();
        let first = stream(&[
            said("first try"),
            json!({"type": "result", "result": "one"}),
        ]);
        let second = stream(&[
            said("second try"),
            json!({"type": "result", "result": "two"}),
        ]);
        let text = transcript_of(&[&first, &second], &step(&item), &plain()).unwrap();
        assert!(text.contains("- Sessions: 2"), "{text}");
        let at = |part: &str| {
            text.find(part)
                .unwrap_or_else(|| panic!("{part:?} in {text}"))
        };
        assert!(at("# Session 1 of 2") < at("first try"));
        assert!(at("first try") < at("## Final result\n\none"));
        assert!(at("## Final result\n\none") < at("# Session 2 of 2"));
        assert!(at("# Session 2 of 2") < at("second try"));
        assert!(at("second try") < at("## Final result\n\ntwo"));
        // One session has no session headings.
        let one = transcript_of(&[&first], &step(&item), &plain()).unwrap();
        assert!(
            !one.contains("Session") && !one.contains("Sessions:"),
            "{one}"
        );
        // One session that can't be read keeps the whole step unpublished, naming which.
        let reason = transcript_of(&[&first, b"nope\n"], &step(&item), &plain()).unwrap_err();
        assert!(reason.contains("session 2 of 2"), "{reason}");
        assert!(transcript_of(&[], &step(&item), &plain()).is_err());
    }

    #[test]
    fn a_push_origin_refuses_is_an_error_without_retries() {
        let tmp = tempfile::tempdir().unwrap();
        let (origin, repo) = origin_and_clone(tmp.path());
        let hook = origin.join("hooks").join("pre-receive");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::write(&hook, "#!/bin/sh\necho 'records are closed' >&2\nexit 1\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut pushes = 0;
        let err = publish(
            &repo,
            &tmp.path().join("scratch"),
            "records/5/1-build.md",
            "one\n",
            "1",
            &mut || pushes += 1,
        )
        .unwrap_err();
        assert!(format!("{err:#}").contains("records are closed"), "{err:#}");
        assert_eq!(pushes, 1);
    }
}
