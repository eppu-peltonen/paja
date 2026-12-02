//! Text made safe to show in public: tokens redacted and local paths named, not shown. A
//! public comment (`comment.rs`) and a published transcript are both built on it.

use std::path::{Path, PathBuf};

mod tokens;
pub(crate) use tokens::redact_tokens;

/// The user's home folders (`HOME`, and `USERPROFILE` on Windows), which a public text names
/// as `<home>`.
pub(crate) fn user_homes() -> Vec<PathBuf> {
    ["HOME", "USERPROFILE"]
        .iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .collect()
}

/// The places a text Paja posts on a public issue names instead of showing: the factory home,
/// the repository and the user's home folders.
pub(crate) fn public_places<'a>(
    factory_home: &'a Path,
    repo: &'a Path,
    user_home: &'a [PathBuf],
) -> Vec<(&'a Path, &'a str)> {
    let mut places = vec![(factory_home, "<factory home>"), (repo, "<repository>")];
    places.extend(user_home.iter().map(|dir| (dir.as_path(), "<home>")));
    places
}

/// Tokens that look like credentials become `<redacted>`, and each path in `places` (and
/// anything under it) becomes its label. Longer paths go first, so a worktree under the factory
/// home is named as the factory home, not cut in half. A path is matched only where no letter
/// or digit follows it, so `/home/me` leaves `/home/meg` alone. A place under the user's
/// home (the last entry labelled `<home>`) is also matched in its `~/...` spelling.
pub(crate) fn redact(text: &str, places: &[(&Path, &str)]) -> String {
    let user_homes: Vec<String> = places
        .iter()
        .filter(|(_, label)| *label == "<home>")
        .map(|(path, _)| spelling(path))
        .collect();
    let mut spellings: Vec<(String, &str, bool)> = Vec::new();
    for (path, label) in places {
        let shown = spelling(path);
        // A `~/...` form under a Windows home is as case-insensitive as the home itself.
        let fold = is_windows_path(&shown);
        let mut forms = vec![shown.clone()];
        for user_home in &user_homes {
            if let Some(rest) = shown.strip_prefix(user_home.as_str()) {
                if rest.starts_with(['/', '\\']) {
                    forms.push(format!("~{rest}"));
                }
            }
        }
        for form in forms {
            // Both separators, since a finding may quote either spelling of a Windows path.
            for each in [form.replace('\\', "/"), form.replace('/', "\\"), form] {
                // A path of one or two characters (`/`, `C:`) would redact far too much.
                if each.len() > 2 {
                    spellings.push((each, *label, fold));
                }
            }
        }
    }
    spellings.sort_by_key(|(spelling, _, _)| std::cmp::Reverse(spelling.len()));
    spellings.dedup();
    let mut text = text.to_string();
    for (spelling, label, fold) in &spellings {
        text = replace_path(&text, spelling, label, *fold);
    }
    redact_tokens(&text)
}

/// `path` as text, without a trailing separator.
fn spelling(path: &Path) -> String {
    path.to_string_lossy()
        .trim_end_matches(['/', '\\'])
        .to_string()
}

/// Whether `path` is spelled the Windows way (a drive letter or a `\`), where case doesn't
/// matter.
fn is_windows_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    path.contains('\\') || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':')
}

/// The end of `needle` if `text` starts with it; with `fold`, letters match in any case (Unicode
/// included, char by char, so byte offsets stay those of `text`).
fn match_at(text: &str, needle: &str, fold: bool) -> Option<usize> {
    let mut chars = text.char_indices();
    for n in needle.chars() {
        let (_, t) = chars.next()?;
        if t != n && !(fold && t.to_lowercase().eq(n.to_lowercase())) {
            return None;
        }
    }
    Some(chars.next().map_or(text.len(), |(i, _)| i))
}

/// `text` with each `path` that ends at a boundary (anything but a letter or digit) replaced by
/// `label`. With `fold`, the path matches in any letter case, as Windows itself does: each
/// character of the text against the path's, by its lowercase form (so `İ` or the Kelvin sign
/// fold as Unicode says, not only ASCII letters).
///
/// Its cost is linear in the text: matches are found with `str::find`, in a lowercased copy
/// when folding, whose offsets are mapped back to the text's, and each is confirmed character by
/// character.
fn replace_path(text: &str, path: &str, label: &str, fold: bool) -> String {
    let matches = if fold {
        folded_matches(text, path)
    } else {
        text.match_indices(path)
            .map(|(at, found)| (at, found.len()))
            .collect()
    };
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    for (start, len) in matches {
        let end = start + len;
        // Only a letter or digit continues a name: `_` and `-` may be Markdown or punctuation
        // around the path, so a path before one is still redacted.
        let ends = !text[end..].starts_with(char::is_alphanumeric);
        out.push_str(&text[from..start]);
        out.push_str(if ends { label } else { &text[start..end] });
        from = end;
    }
    out.push_str(&text[from..]);
    out
}

/// Where `path` is in `text`, letters in any case, left to right and not overlapping: each
/// match's start and length in `text`.
fn folded_matches(text: &str, path: &str) -> Vec<(usize, usize)> {
    let needle: String = path.chars().flat_map(char::to_lowercase).collect();
    if needle.is_empty() {
        return Vec::new();
    }
    // The lowercased text, and for each of its offsets that starts a character of the text,
    // that character's offset in `text` (`NONE` elsewhere); and back from `text`'s offsets.
    const NONE: usize = usize::MAX;
    let mut folded = String::with_capacity(text.len());
    let mut to_text = Vec::with_capacity(text.len() + 1);
    let mut to_folded = vec![NONE; text.len() + 1];
    for (at, c) in text.char_indices() {
        to_folded[at] = folded.len();
        let before = folded.len();
        folded.extend(c.to_lowercase());
        to_text.push(at);
        to_text.resize(folded.len(), NONE);
        debug_assert!(folded.len() > before);
    }
    to_text.push(text.len());
    to_folded[text.len()] = folded.len();
    let mut found = Vec::new();
    let mut from = 0;
    while let Some(i) = folded[from..].find(&needle) {
        let at = from + i;
        let confirmed = match to_text[at] {
            NONE => None,
            start => match_at(&text[start..], path, true).map(|len| (start, len)),
        };
        match confirmed {
            Some((start, len)) => {
                found.push((start, len));
                from = to_folded[start + len];
            }
            None => from = at + folded[at..].chars().next().map_or(1, char::len_utf8),
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn findings_lose_tokens_and_local_paths() {
        let home = Path::new("/home/me/.paja");
        let repo = Path::new("/home/me/src/paja");
        let user = Path::new("/home/me");
        let places = [
            (home, "<factory home>"),
            (repo, "<repository>"),
            (user, "<home>"),
        ];
        // Built at run time, so secret scanners don't take the test's fake tokens for real ones.
        let token = format!("ghp_{}", "A1".repeat(12));
        let bearer = "b2".repeat(13);
        let text = format!(
            "See /home/me/.paja/envs/work-3/src/a.rs and /home/me/src/paja/b.rs, /home/me/notes, \
             token {token} and Authorization: Bearer {bearer}. Keep ghp_ and #12."
        );
        let shown = redact(&text, &places);
        assert_eq!(
            shown,
            "See <factory home>/envs/work-3/src/a.rs and <repository>/b.rs, <home>/notes, \
             token <redacted> and Authorization: Bearer <redacted>. Keep ghp_ and #12."
        );
    }

    #[test]
    fn redaction_covers_more_shapes_and_keeps_other_paths() {
        let user = Path::new("/home/me");
        let home = Path::new("/home/me/.paja");
        let places = [(home, "<factory home>"), (user, "<home>")];
        // Built at run time, so secret scanners don't take the test's fake tokens for real ones.
        let long = "c3".repeat(10);
        let key = format!("sk-{long}");
        let text = format!(
            "See ~/.paja/envs/x, /home/meg/a, _/home/me_, _~/.paja_, /home/me- and /home/me. Token: {long}, password={long}, \
             Bearer:{long}, key {key}, commit 0123456789abcdef0123 and a token of ours."
        );
        assert_eq!(
            redact(&text, &places),
            "See <factory home>/envs/x, /home/meg/a, _<home>_, _<factory home>_, <home>- and <home>. Token: <redacted>, \
             password=<redacted>, Bearer:<redacted>, key <redacted>, commit \
             0123456789abcdef0123 and a token of ours."
        );
    }

    #[test]
    fn quoted_dotted_and_base64_values_go_whole() {
        // Built at run time, so secret scanners don't take the test's fake tokens for real ones.
        let part = "d4".repeat(10);
        let jwt = format!("eyJ{part}.{part}.{part}");
        let base64 = format!("{part}+{part}/{part}==");
        let slashed = format!("/{part}+{part}");
        let text = format!(
            "\"token\": \"{part}\", password=\"{part}\", token, {part}, Bearer {jwt}. \
             secret {base64} and {jwt} alone; a token. Then the end. password: \"{slashed}\", \
             token `{part}`, token +ab and token /x."
        );
        assert_eq!(
            redact_tokens(&text),
            "\"token\": \"<redacted>\", password=\"<redacted>\", token, <redacted>, Bearer \
             <redacted>. secret <redacted> and <redacted> alone; a token. Then the end. \
             password: \"<redacted>\", token `<redacted>`, token +ab and token /x."
        );
    }

    #[test]
    fn windows_paths_match_in_any_case() {
        let home = Path::new(r"C:\Users\Me");
        let places = [(home, "<home>"), (Path::new("/home/Me"), "<home>")];
        let shown = redact(
            r"c:\users\me\.paja, C:/USERS/ME/x, C:\Users\Meg and /home/me/y",
            &places,
        );
        // Unix paths keep their case: `/home/me` is another directory than `/home/Me`.
        assert_eq!(
            shown,
            r"<home>\.paja, <home>/x, C:\Users\Meg and /home/me/y"
        );
    }

    #[test]
    fn more_shapes_of_secrets_go() {
        let long = "e5".repeat(10);
        let text = format!(
            r#"token=\"{long}\" "access_token": "{long}" GITHUB_TOKEN={long} client_secret={long} password: Abc$defghijklmnopqrstuvw password: a$b password hunter2 token=abc eyJhIjoxfQ.{long}.{long} a token of ours"#
        );
        assert_eq!(
            redact_tokens(&text),
            r#"token=\"<redacted>\" "access_token": "<redacted>" GITHUB_TOKEN=<redacted> client_secret=<redacted> password: <redacted> password: <redacted> password <redacted> token=<redacted> <redacted> a token of ours"#
        );
    }

    #[test]
    fn a_lead_before_prose_or_an_empty_value_redacts_nothing() {
        // Built at run time, so secret scanners don't take the test's fake values for real ones.
        let long = "f6".repeat(10);
        let (short, mixed) = (["Abc", "12"].concat(), ["My", "Pass"].concat());
        let text = format!(
            "the password field is empty; secret scanners flag it; \"password\": \"\", \"user\": \
             \"bob\"; a secret\nmanager; the password.\n\nNext paragraph; password: {short}; \
             secret {mixed}; api_key:\n  {long}; password:\n  {short}; secret\n\nfinally"
        );
        assert_eq!(
            redact_tokens(&text),
            "the password field is empty; secret scanners flag it; \"password\": \"\", \"user\": \
             \"bob\"; a secret\nmanager; the password.\n\nNext paragraph; password: <redacted>; \
             secret <redacted>; api_key:\n  <redacted>; password:\n  <redacted>; secret\n\nfinally"
        );
        // A value that opens with a run of quotes or backticks is still a value, not an empty
        // one, padded Markdown code spans included.
        let text = format!(
            "password = \"\"\"{short}\"\"\" and password: ``{short}`` and password: `` {short} `` x"
        );
        assert_eq!(
            redact_tokens(&text),
            "password = \"\"\"<redacted>\"\"\" and password: ``<redacted>`` and password: `` \
             <redacted> `` x"
        );
        // A fenced value after a lead still goes, blank lines before or inside the fence too.
        let text = format!(
            "Set the password:\n```\n{short}\n```\nThe password:\n\n```\n{short}\n```\n\
             password:\n```\n\n{short}\n```"
        );
        assert_eq!(
            redact_tokens(&text),
            "Set the password:\n```\n<redacted>\n```\nThe password:\n\n```\n<redacted>\n```\n\
             password:\n```\n\n<redacted>\n```"
        );
        // A line break alone doesn't end a lead: a shell line continuation, or a value on the
        // next line, still goes, as does one after a blank line. After an empty value a long value still goes.
        let text = format!(
            "login --password \\\n  {short} then token\n{long} then password: \"\", {long} and \
             secret\n\n{long}"
        );
        assert_eq!(
            redact_tokens(&text),
            "login --password \\\n  <redacted> then token\n<redacted> then password: \"\", \
             <redacted> and secret\n\n<redacted>"
        );
        // Known gap, taken on purpose: a short all-lowercase word right after a lead, with
        // nothing between, reads as prose ("the password field"), so it stays.
        assert_eq!(redact_tokens("password hunter"), "password hunter");
    }

    #[test]
    fn windows_paths_fold_unicode_and_tilde_forms() {
        let home = Path::new(r"C:\Users\Jürgen");
        let proj = Path::new(r"C:\Users\Jürgen\src\proj");
        let places = [(proj, "<repository>"), (home, "<home>")];
        let shown = redact(r"C:\USERS\JÜRGEN\x and ~/SRC/PROJ/y", &places);
        assert_eq!(shown, r"<home>\x and <repository>/y");
    }
    #[test]
    fn a_fence_info_string_after_a_lead_is_not_the_value() {
        let short = "hunter2x";
        let text = format!(
            "password:\n```text\n{short}\n```\nsecret:\n  ~~~ sh\n{short}\n~~~\ntoken:\n```\n{short}\n```"
        );
        assert_eq!(
            redact_tokens(&text),
            "password:\n```text\n<redacted>\n```\nsecret:\n  ~~~ sh\n<redacted>\n~~~\ntoken:\n```\n\
             <redacted>\n```"
        );
        // A token in the info line still goes; a one-line code span is the value itself.
        let gh = format!("{}{}", "ghp_", "a".repeat(36));
        assert_eq!(
            redact_tokens(&format!("password:\n```{gh}\n{short}\n```")),
            "password:\n```<redacted>\n<redacted>\n```"
        );
        assert_eq!(
            redact_tokens(&format!("password:\n```text {gh}\n{short}\n```")),
            "password:\n```text <redacted>\n<redacted>\n```"
        );
        // A value written on the fence's own line isn't a language name, so it goes, short or
        // long, after backticks or tildes, and the lead still reaches the next line.
        let long = "AbCdEfGh12345678ZZ";
        for fence in ["```", "~~~", "~~~ "] {
            for value in [short, long, "python3"] {
                assert_eq!(
                    redact_tokens(&format!("password:\n{fence}{value}\n{short}\n")),
                    format!("password:\n{fence}<redacted>\n<redacted>\n"),
                    "{fence}{value}"
                );
            }
        }
        assert_eq!(
            redact_tokens(&format!("password:\n```{short}```")),
            "password:\n```<redacted>```"
        );
    }

    #[test]
    fn redacting_a_long_finding_stays_fast() {
        let text = "word ".repeat(200_000);
        let started = std::time::Instant::now();
        assert_eq!(redact_tokens(&text), text);
        // Dotted runs after a lead word stay linear too.
        let dotted = format!("token {}", "a.".repeat(200_000));
        assert_eq!(redact_tokens(&dotted), "token <redacted>.");
        // A scan that re-read the text for every word would take minutes here.
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
    }

    #[test]
    fn redacting_paths_in_a_long_text_stays_fast() {
        // A path that matches part of itself, over text that nearly matches it at every
        // place: a scan that compared the path at each character reads the text a hundred
        // times over, which takes many seconds here even in a release build.
        let path = format!("{}/b", "/a".repeat(100));
        let text = format!("{}{path} x", "/a".repeat(1_000_000));
        let started = std::time::Instant::now();
        let shown = replace_path(&text, &path, "<home>", false);
        assert!(shown.ends_with("<home> x"));
        let upper = text.to_uppercase();
        let shown = replace_path(&upper, &path, "<home>", true);
        assert!(shown.ends_with("<home> X"));
        // Other letters than ASCII ones fold the same linear way.
        let path = format!("{}/ö", "/ä".repeat(100));
        let text = format!("{}{} x", "/Ä".repeat(500_000), path.to_uppercase());
        let shown = replace_path(&text, &path, "<home>", true);
        assert!(shown.ends_with("<home> x"));
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        // A folded path with other letters still matches in any case.
        assert_eq!(
            replace_path(r"C:\USERS\JÖHN\x", r"C:\Users\Jöhn", "<home>", true),
            r"<home>\x"
        );
        // Characters whose lowercase is longer (`İ`), before and after a folded path, keep
        // every offset right; the Kelvin sign folds to `k`, as before.
        assert_eq!(
            replace_path("İÄ C:\\USERS\\ME\\x İ end", r"C:\Users\me", "<home>", true),
            "İÄ <home>\\x İ end"
        );
        assert_eq!(
            replace_path("İC:\\USERS\\MİKE x", r"C:\Users\mike", "<home>", true),
            "İC:\\USERS\\MİKE x"
        );
        assert_eq!(
            replace_path(
                "at C:\\Users\\Mi\u{212A}e x",
                r"C:\Users\mike",
                "<home>",
                true
            ),
            "at <home> x"
        );
    }

    #[test]
    fn windows_paths_are_redacted_in_either_spelling() {
        let home = Path::new(r"C:\Users\me\.paja");
        let places = [(home, "<factory home>"), (Path::new("C:"), "<drive>")];
        let shown = redact(
            r"C:\Users\me\.paja\envs\x and C:/Users/me/.paja/y on C:",
            &places,
        );
        assert_eq!(shown, r"<factory home>\envs\x and <factory home>/y on C:");
    }
}
