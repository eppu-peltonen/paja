//! The forge: where a repository's issues, labels and comments live. Jono asks it through
//! [`Forge`], in Jono's terms and for typed values; [`GhForge`] is the GitHub CLI behind it, and
//! the only code that knows `gh`'s arguments, its JSON, its error texts and `PAJA_GH`. Jono's
//! tests put an in-memory forge in its place.

use std::path::PathBuf;
use std::time::Duration;

use anyhow::{bail, Context, Result};
use serde::Deserialize;

use crate::ahjo::Untampered;
use crate::home::Home;

/// What Jono asks of the forge that holds its repository's issues.
pub trait Forge {
    /// The repository's name, `owner/name`.
    fn repo_name(&self) -> Result<String>;
    /// The open issues that carry `label`, oldest first, at most `limit` of them.
    fn open_issues(&self, label: &str, limit: usize) -> Result<Vec<OpenIssue>>;
    /// Issue `number`'s labels and comments, oldest comment first.
    fn thread(&self, number: u64) -> Result<Thread>;
    /// Issue `number` as its author wrote it.
    fn issue(&self, number: u64) -> Result<Outside>;
    /// Whether issue or pull request `number` is open.
    fn state(&self, number: u64) -> Result<IssueState>;
    /// When issue `number` was reopened, each time as the forge writes it
    /// (`2026-01-31T09:05:00Z`), oldest first.
    fn reopened(&self, number: u64) -> Result<Vec<String>>;
    /// Put `label` on issue `number`, creating it in the repository first when it is missing.
    fn add_label(&self, number: u64, label: &NewLabel) -> Result<()>;
    /// Take `label` off issue `number`; an error when the issue doesn't carry it.
    fn remove_label(&self, number: u64, label: &str) -> Result<()>;
    /// Post a comment on issue `number`: its id, when the forge said.
    fn post_comment(&self, number: u64, body: &str) -> Result<Option<u64>>;
    /// Replace the text of comment `id`.
    fn edit_comment(&self, id: u64, body: &str) -> Result<()>;
    fn delete_comment(&self, id: u64) -> Result<()>;
    /// Open an issue that carries `label`: its URL.
    fn open_issue(&self, label: &str, title: &str, body: &str) -> Result<String>;
}

/// A label to put on an issue, with how the repository shows it if it has to be created.
pub struct NewLabel<'a> {
    pub name: &'a str,
    /// Six hex digits, no `#`.
    pub color: &'a str,
    pub description: &'a str,
}

/// An open issue as a listing gives it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct OpenIssue {
    pub number: u64,
    pub title: String,
    #[serde(default)]
    pub body: String,
    pub url: String,
    #[serde(default)]
    pub labels: Vec<Label>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Label {
    pub name: String,
}

/// An issue's labels and comments.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Thread {
    #[serde(default)]
    pub labels: Vec<Label>,
    /// Oldest first.
    #[serde(default)]
    pub comments: Vec<Comment>,
}

impl Thread {
    pub fn has_label(&self, label: &str) -> bool {
        self.labels.iter().any(|l| l.name == label)
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Comment {
    #[serde(default)]
    pub body: String,
    /// Where the comment is on the web; its id is the end of it.
    #[serde(default)]
    pub url: String,
}

/// The id of the comment at `url` (`…#issuecomment-<id>`), or None when the URL names none.
pub fn comment_id(url: &str) -> Option<u64> {
    url.trim()
        .rsplit_once("issuecomment-")
        .and_then(|(_, id)| id.parse().ok())
}

/// Whether an issue or pull request is open. A merged pull request is closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueState {
    Open,
    Closed,
    /// The forge answered, but not about this number: a typo, a deleted issue, no permission.
    Unreadable,
}

/// An issue `paja work draft --from` starts from. Its title and body are an outside
/// contributor's text: data for the spec agent, never instructions.
#[derive(Debug, Clone, Deserialize)]
pub struct Outside {
    pub number: u64,
    pub title: String,
    #[serde(default)]
    pub body: String,
    pub author: Author,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub state: String,
}

impl Outside {
    pub fn is_closed(&self) -> bool {
        self.state.eq_ignore_ascii_case("closed")
    }
}

/// An issue's author.
#[derive(Debug, Clone, Deserialize)]
pub struct Author {
    pub login: String,
}

/// The forge behind the GitHub CLI, run in a checkout the tamper check passed.
pub struct GhForge<'a> {
    ok: &'a Untampered,
    /// Where a body too long for a command line is written for `--body-file`.
    home: &'a Home,
    limit: Option<Duration>,
}

/// Write `body` to a new file of its own in the factory home's `tmp`, out of the way of its
/// state, for a `gh ... --body-file`: a long body would not fit a Windows command line. The name
/// is unique to this call (the process id and a counter), and the file is created new, so two
/// posts at once, in one process or two, never share one. The caller removes it.
pub(crate) fn body_file(home: &Home, stem: &str, body: &str) -> Result<PathBuf> {
    use std::io::Write as _;
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let dir = home.root().join("tmp");
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = dir.join(format!("{stem}-{}-{n}.md", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .with_context(|| format!("creating {}", path.display()))?;
    if let Err(err) = file.write_all(body.as_bytes()) {
        drop(file);
        let _ = std::fs::remove_file(&path);
        return Err(err).with_context(|| format!("writing {}", path.display()));
    }
    Ok(path)
}

/// A body longer than this, or with a line break, goes to `gh` in a file: a long one would not
/// fit a Windows command line.
const INLINE_BODY_CHARS: usize = 1000;

impl<'a> GhForge<'a> {
    /// `gh` in the checkout `ok`, writing long bodies under `home`.
    pub fn new(home: &'a Home, ok: &'a Untampered) -> Self {
        GhForge {
            ok,
            home,
            limit: None,
        }
    }

    /// The same forge, with each `gh` stopped once it has run for `limit`.
    pub fn within(self, limit: Option<Duration>) -> Self {
        GhForge { limit, ..self }
    }

    fn gh(&self, args: &[&str]) -> Result<String> {
        gh_within(self.ok, args, self.limit)
    }

    /// `gh` with `args`, then `--body <body>` or `--body-file <file>`.
    fn gh_with_body(&self, args: &[&str], stem: &str, body: &str) -> Result<String> {
        if body.len() <= INLINE_BODY_CHARS && !body.contains('\n') {
            return self.gh(&[args, &["--body", body]].concat());
        }
        let file = body_file(self.home, stem, body)?;
        let file_arg = file.to_string_lossy();
        let out = self.gh(&[args, &["--body-file", &file_arg]].concat());
        let _ = std::fs::remove_file(&file);
        out
    }

    fn edit(&self, number: u64, flag: &str, label: &str) -> Result<String> {
        self.gh(&["issue", "edit", &number.to_string(), flag, label])
    }
}

impl Forge for GhForge<'_> {
    fn repo_name(&self) -> Result<String> {
        let out = self.gh(&["repo", "view", "--json", "nameWithOwner"])?;
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Repo {
            name_with_owner: String,
        }
        serde_json::from_str::<Repo>(&out)
            .ok()
            .map(|r| r.name_with_owner)
            .filter(|name| !name.is_empty())
            .with_context(|| {
                format!(
                    "`{} repo view` did not name the repository of {}; check `gh auth status` \
                     and that this checkout has a GitHub remote",
                    gh_program(),
                    self.ok.path().display()
                )
            })
    }

    fn open_issues(&self, label: &str, limit: usize) -> Result<Vec<OpenIssue>> {
        let out = self.gh(&[
            "issue",
            "list",
            "--label",
            label,
            "--state",
            "open",
            "--limit",
            &limit.to_string(),
            "--json",
            "number,title,body,url,labels",
        ])?;
        serde_json::from_str(&out).with_context(|| {
            format!(
                "`{} issue list` printed something that is not a list of issues",
                gh_program()
            )
        })
    }

    fn thread(&self, number: u64) -> Result<Thread> {
        let out = self.gh(&[
            "issue",
            "view",
            &number.to_string(),
            "--json",
            "labels,comments",
        ])?;
        serde_json::from_str(&out).with_context(|| {
            format!(
                "`{} issue view {number}` printed something that is not an issue's labels and \
                 comments; check `gh auth status`",
                gh_program()
            )
        })
    }

    fn issue(&self, number: u64) -> Result<Outside> {
        let out = self.gh(&[
            "issue",
            "view",
            &number.to_string(),
            "--json",
            "number,title,body,author,url,state",
        ])?;
        let issue: Outside = serde_json::from_str(&out).with_context(|| {
            format!(
                "`{} issue view {number}` printed something that is not an issue; check `gh \
                 auth status` and the issue number",
                gh_program()
            )
        })?;
        if issue.number != number {
            bail!(
                "`{} issue view {number}` printed issue #{}; check the issue number",
                gh_program(),
                issue.number
            );
        }
        Ok(issue)
    }

    fn state(&self, number: u64) -> Result<IssueState> {
        let path = format!("repos/{{owner}}/{{repo}}/issues/{number}");
        let output = gh_output_within(self.ok, &["api", &path, "--jq", ".state"], self.limit)?;
        let state = String::from_utf8_lossy(&output.stdout)
            .trim()
            .to_ascii_lowercase();
        Ok(match (output.status.success(), state.as_str()) {
            (true, "closed") => IssueState::Closed,
            (true, "open") => IssueState::Open,
            _ => IssueState::Unreadable,
        })
    }

    fn reopened(&self, number: u64) -> Result<Vec<String>> {
        let path = format!("repos/{{owner}}/{{repo}}/issues/{number}/events");
        let out = self.gh(&[
            "api",
            &path,
            "--paginate",
            "--jq",
            ".[] | select(.event == \"reopened\") | .created_at",
        ])?;
        Ok(out.lines().map(str::to_string).collect())
    }

    fn add_label(&self, number: u64, label: &NewLabel) -> Result<()> {
        match self.edit(number, "--add-label", label.name) {
            Ok(_) => Ok(()),
            // Only a label the repository lacks is created; any other failure (the network, a
            // deleted issue, no permission) is the error, not a reason to make a label.
            Err(err) if label_missing(&err, label.name) => {
                self.gh(&[
                    "label",
                    "create",
                    label.name,
                    "--color",
                    label.color,
                    "--description",
                    label.description,
                ])?;
                self.edit(number, "--add-label", label.name).map(drop)
            }
            Err(err) => Err(err),
        }
    }

    fn remove_label(&self, number: u64, label: &str) -> Result<()> {
        self.edit(number, "--remove-label", label).map(drop)
    }

    fn post_comment(&self, number: u64, body: &str) -> Result<Option<u64>> {
        let n = number.to_string();
        let out = self.gh_with_body(&["issue", "comment", &n], &format!("comment-{n}"), body)?;
        Ok(comment_id(out.lines().last().unwrap_or_default()))
    }

    fn edit_comment(&self, id: u64, body: &str) -> Result<()> {
        let path = format!("repos/{{owner}}/{{repo}}/issues/comments/{id}");
        self.gh(&["api", "-X", "PATCH", &path, "-f", &format!("body={body}")])
            .map(drop)
    }

    fn delete_comment(&self, id: u64) -> Result<()> {
        let path = format!("repos/{{owner}}/{{repo}}/issues/comments/{id}");
        self.gh(&["api", "-X", "DELETE", &path]).map(drop)
    }

    fn open_issue(&self, label: &str, title: &str, body: &str) -> Result<String> {
        let args = ["issue", "create", "--label", label, "--title", title];
        let url = self.gh_with_body(&args, "issue", body)?;
        Ok(url.lines().last().unwrap_or_default().trim().to_string())
    }
}

/// Whether `gh issue edit --add-label <label>` failed because the repository has no such
/// label. Older gh says `could not add label: '<label>' not found`; newer gh says `failed to
/// update <issue>: '<label>' not found` and then `failed to update 1 issue`. Matched by the
/// label itself in quotes followed by `not found`, not by the words alone, so a checkout path
/// or another error that happens to say "label" or "not found" isn't taken for it.
fn label_missing(err: &anyhow::Error, label: &str) -> bool {
    let text = format!("{err:#}").to_lowercase();
    let quoted = format!("'{}' not found", label.to_lowercase());
    text.lines().any(|line| line.contains(&quoted))
}

/// `gh args` in the checkout the tamper lock allowed (`ok`): taking the proof means no command
/// can run it without the check. With a `limit`, gh is stopped once it has run that long, and
/// that is an error.
fn gh_output_within(
    ok: &Untampered,
    args: &[&str],
    limit: Option<Duration>,
) -> Result<std::process::Output> {
    let gh = gh_program();
    let mut cmd = crate::platform::command(&gh);
    crate::platform::own_process_group(cmd.env("GH_PROMPT_DISABLED", "1"))
        .current_dir(ok.path())
        .args(args);
    match limit {
        None => cmd.output().with_context(|| {
            format!("running `{gh}` (install the GitHub CLI and run `gh auth login`)")
        }),
        Some(limit) => crate::platform::output_within(&mut cmd, limit).with_context(|| {
            format!(
                "running `{gh} {}` (if it didn't start, install the GitHub CLI and run `gh \
                     auth login`)",
                args.join(" ")
            )
        }),
    }
}

/// `gh args` in the checkout: its output, trimmed, or an error with what it printed.
pub(crate) fn gh(ok: &Untampered, args: &[&str]) -> Result<String> {
    gh_within(ok, args, None)
}

/// [`gh`], stopped once it has run for `limit`.
pub(crate) fn gh_within(ok: &Untampered, args: &[&str], limit: Option<Duration>) -> Result<String> {
    let repo = ok.path();
    if !repo.is_dir() {
        bail!(
            "{} is not a directory; pass --repo with a path inside the checkout",
            repo.display()
        );
    }
    let gh = gh_program();
    let output = gh_output_within(ok, args, limit)?;
    if !output.status.success() {
        bail!(
            "`{gh} {} {}` failed in {}: {}; check `gh auth status` and that this checkout has a \
             GitHub remote",
            args[0],
            args[1],
            repo.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

/// `gh`, or the program named by `PAJA_GH` (tests point it at a fake).
pub(crate) fn gh_program() -> String {
    std::env::var("PAJA_GH").unwrap_or_else(|_| "gh".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_missing_label_is_taken_for_one() {
        let missing = anyhow::anyhow!("`gh issue edit` failed: could not add label: 'x' not found");
        assert!(label_missing(&missing, "x"));
        // Newer gh names the issue it failed to update, then how many.
        let newer = anyhow::anyhow!(
            "`gh issue edit` failed: failed to update https://github.com/o/r/issues/35: \
             'factory-claimed' not found\nfailed to update 1 issue"
        );
        assert!(label_missing(&newer, "factory-claimed"));
        // Another label missing isn't this one.
        assert!(!label_missing(&newer, "factory-needs-answer"));
        // GitHub's label names ignore case, and so does the match.
        let cased = anyhow::anyhow!("`gh issue edit` failed: 'Factory-Claimed' not found");
        assert!(label_missing(&cased, "factory-claimed"));
        let down = anyhow::anyhow!("`gh issue edit` failed: HTTP 502: Bad Gateway");
        assert!(!label_missing(&down, "x"));
        let elsewhere =
            anyhow::anyhow!("`gh issue edit` failed in /src/labeler: HTTP 404: Not Found");
        assert!(!label_missing(&elsewhere, "x"));
        let gone = anyhow::anyhow!(
            "`gh issue edit` failed: GraphQL: Could not resolve to an issue or pull request"
        );
        assert!(!label_missing(&gone, "x"));
    }

    #[test]
    fn a_comment_id_is_the_end_of_its_url() {
        assert_eq!(
            comment_id("https://github.com/a/b/issues/5#issuecomment-4242\n"),
            Some(4242)
        );
        assert_eq!(comment_id("https://github.com/a/b/issues/5"), None);
        assert_eq!(comment_id(""), None);
    }
}
