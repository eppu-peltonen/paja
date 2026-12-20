//! A comment Paja posts on a public issue or pull request: quoted text made fit for it
//! (redacted, mentions made inert, fences broken, cut to fit) and the file its body is passed to
//! `gh` in. Jono's `answer` and Mestari both post such comments, so this lives below both.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::redact::{public_places, redact, user_homes};

/// `text` made fit for a comment on a public issue: tokens redacted, the factory home, the
/// repository and the user's home named, not shown, mentions made inert so a quoted log or
/// review can't ping anyone, code fences made plain text, and cut to `max` characters. All
/// that is done first, so the cut counts the characters it adds. For the parts of a comment
/// that quote agent text or logs, so the frame around them (how to answer, how to undo) is
/// never what gets cut, and never renders as code.
pub fn redact_for_comment(text: &str, repo: &Path, factory_home: &Path, max: usize) -> String {
    let text = without_fences(&public_text(text, repo, factory_home));
    let count = text.chars().count();
    if count <= max {
        return text;
    }
    // The middle goes: a question's start says what it is about, and its end often holds the
    // root cause and what to do.
    let head: String = text.chars().take(max / 2).collect();
    let tail: String = text.chars().skip(count - max / 2).collect();
    // The tail can start mid-line, just before backticks that were not at a line's start.
    format!("{head}\n\n(cut short)\n\n{}", without_fences(&tail))
}

/// `text` fit to quote on a public issue as Markdown that renders, code fences included: tokens
/// redacted, the factory home, the repository and the user's home named, not shown, and
/// mentions made inert so it can't ping anyone. `<!--` is broken too, since it would hide the
/// rest of the text, the frame's instructions with it.
pub fn public_text(text: &str, repo: &Path, factory_home: &Path) -> String {
    let user_home = user_homes();
    inert(&redact(
        text,
        &public_places(factory_home, repo, &user_home),
    ))
}

/// [`public_text`] for a tool that runs with no factory home (`leima land`'s record): tokens
/// redacted, the repository and the user's home named, not shown, mentions and `<!--` broken.
pub fn public_text_in(text: &str, repo: &Path) -> String {
    let user_home = user_homes();
    let mut places = vec![(repo, "<repository>")];
    places.extend(user_home.iter().map(|dir| (dir.as_path(), "<home>")));
    inert(&redact(text, &places))
}

/// `text` with mentions made inert, so it can't ping anyone, and `<!--` broken, since it
/// would hide the rest of the text.
fn inert(text: &str) -> String {
    text.replace('@', "@\u{200b}")
        .replace("<!--", "<\u{200b}!--")
}

/// `text` with every line that would open or close a code fence (`` ``` `` or `~~~`, of any
/// length, after any indent) broken by a zero-width space, so quoted text can't leave a fence
/// open over what follows it, however it is cut.
fn without_fences(text: &str) -> String {
    text.split('\n')
        .map(|line| {
            let indent = line.len() - line.trim_start().len();
            let rest = &line[indent..];
            if rest.starts_with("```") || rest.starts_with("~~~") {
                format!("{}{}\u{200b}{}", &line[..indent], &rest[..1], &rest[1..])
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The most of one quoted part (a question, an answer, a reason) a comment shows: two or three
/// fit GitHub's limit with the frame around them.
pub const QUOTED_CHARS: usize = 20_000;

/// Write `body` to a new file of its own in `dir` (the factory home's `tmp`, out of the way of its
/// state), for a `gh ... --body-file`: a long body would not fit a Windows command line. The name
/// is unique to this call (the process id and a counter), and the file is created new, so two
/// posts at once, in one process or two, never share one. The caller removes it.
pub fn body_file(dir: &Path, stem: &str, body: &str) -> Result<PathBuf> {
    use std::io::Write as _;
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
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

/// GitHub's limit for a comment, in characters.
pub const GITHUB_COMMENT_CHARS: usize = 65_536;

// Three cut parts and a frame fit a GitHub comment.
const _: () = assert!(3 * (QUOTED_CHARS + 30) + 1_000 < GITHUB_COMMENT_CHARS);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_issue_comment_names_the_repository_and_hides_tokens() {
        let repo = Path::new("/work/acme-app");
        let token = format!("ghp_{}", "A1".repeat(12));
        let text = format!("test failed in /work/acme-app/src/lib.rs with {token}");
        let shown = redact_for_comment(&text, repo, Path::new("/srv/paja-home"), 1_000);
        assert_eq!(
            shown,
            "test failed in <repository>/src/lib.rs with <redacted>"
        );
    }

    #[test]
    fn an_escalation_comment_names_the_factory_home_and_mentions_no_one() {
        let repo = Path::new("/work/acme-app");
        let factory = Path::new("/srv/paja-home");
        let text = "see /srv/paja-home/envs/app-1/log and /work/acme-app/x, cc @octocat";
        assert_eq!(
            redact_for_comment(text, repo, factory, 100),
            "see <factory home>/envs/app-1/log and <repository>/x, cc @\u{200b}octocat"
        );
        // Inert mentions count toward the cut, so a log full of them still fits a comment.
        let mentions = redact_for_comment(&"@".repeat(65_536), repo, factory, 1_000);
        assert!(mentions.chars().count() <= 1_020, "too long");
        // The middle is cut: the start and the end stay.
        let long = format!("start\n{}\nend", "a".repeat(2_000));
        let shown = redact_for_comment(&long, repo, factory, 1_000);
        assert!(shown.starts_with("start\n"), "{shown}");
        assert!(shown.ends_with("\nend"), "{shown}");
        assert!(shown.contains("\n\n(cut short)\n\n"), "{shown}");
        assert!(shown.chars().count() <= 1_030, "too long");
        // No line of quoted text opens a fence, of any kind or length, so however it is cut
        // the frame after it never renders as code. Inline backticks stay.
        for fence in ["```", "````rust", "  ~~~", "~~~~"] {
            let shown = redact_for_comment(&format!("x\n{fence}\ny"), repo, factory, 100);
            assert!(
                !shown
                    .lines()
                    .any(|l| l.trim_start().starts_with("``") || l.trim_start().starts_with("~~")),
                "{shown:?}"
            );
        }
        // A cut that lands just before backticks in the middle of a line doesn't open one.
        let aimed = format!("{}x```yz", "a".repeat(1_000));
        let shown = redact_for_comment(&aimed, repo, factory, 10);
        assert!(!shown.lines().any(|l| l.starts_with("``")), "{shown:?}");
        assert_eq!(
            redact_for_comment("run `cargo test` ```now```", repo, factory, 100),
            "run `cargo test` ```now```"
        );
        // A comment marker can't hide the frame.
        assert!(!redact_for_comment("a <!-- b", repo, factory, 100).contains("<!--"));
    }
}
