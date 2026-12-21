//! Credentials found in text by their shape or by the word that leads them, redacted.

/// Prefixes of credentials that are safe to recognise by their start.
const TOKEN_PREFIXES: &[&str] = &[
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "ghr_",
    "github_pat_",
    "glpat-",
    "sk-",
    "AKIA",
    "xoxb-",
    "xoxp-",
    "npm_",
    "pypi-",
    // A JSON Web Token's header.
    "eyJ",
];

/// Words that introduce a credential: the next long value after one of them, past spaces,
/// quotes, backticks, `:`, `=` or `,`, is redacted whatever it looks like.
const TOKEN_LEADS: &[&str] = &["bearer", "token", "password", "secret", "apikey", "api_key"];

/// Leads that name a secret whatever follows: after one, even a short value is redacted. After
/// the others (`token`, `bearer`) a short value needs a `:`, `=` or a quote before it, since
/// "a token of ours" is prose.
const STRONG_LEADS: &[&str] = &["password", "secret", "apikey", "api_key"];

/// Whether `word` leads a credential, and if so whether it is a strong lead. A compound name
/// leads too when it ends in a lead after `_` or `-`: `access_token`, `GITHUB_TOKEN`.
fn lead_strength(word: &str) -> Option<bool> {
    if word.len() > 64 {
        return None;
    }
    let lower = word.to_ascii_lowercase();
    TOKEN_LEADS.iter().find_map(|lead| {
        let named = lower == *lead
            || lower
                .strip_suffix(lead)
                .is_some_and(|head| head.ends_with(['_', '-']));
        named.then(|| STRONG_LEADS.contains(lead))
    })
}

/// A JSON Web Token however short: `eyJ`, then three non-empty dotted parts.
fn is_jwt(value: &str) -> bool {
    value.starts_with("eyJ")
        && value.split('.').count() == 3
        && value.split('.').all(|p| !p.is_empty())
}

/// Whether `gap`, the text between a lead and the next word, ends the lead for a short value:
/// an empty quoted value (`"password": "", "user"`). A long value after the lead is redacted all
/// the same. A pair of quotes counts only as a whole value: not part of a longer run (`"""`),
/// and followed in the gap by a space, `,` or `;`. Backticks never count, since ``` `` x `` ```
/// opens a Markdown code span. Line breaks never count, blank lines included: a value often sits
/// after a blank line or in a fence, and redacting a word of prose is better than leaking one.
fn ends_lead(gap: &str) -> bool {
    let chars: Vec<char> = gap.chars().collect();
    (0..chars.len().saturating_sub(2)).any(|i| {
        let q = chars[i];
        matches!(q, '"' | '\'')
            && chars[i + 1] == q
            // Right after the lead it closes the key itself (`''password'', ''x''`).
            && i > 0
            && chars[i - 1] != q
            && (chars[i + 2].is_whitespace() || matches!(chars[i + 2], ',' | ';'))
    })
}

/// Whether `rest`, after `gap`, is the info string of a code fence opening on its own line: the
/// gap's last line is three or more backticks (after spaces) and the line's rest holds no
/// backtick (else it is a code span), or the line starts with three or more tildes.
fn opens_fence(gap: &str, rest: &str) -> bool {
    let Some(at) = gap.rfind('\n') else {
        return false;
    };
    let tail = gap[at + 1..].trim_start_matches(' ');
    let line = &rest[..rest.find('\n').unwrap_or(rest.len())];
    let backticks = tail.len() >= 3 && tail.chars().all(|c| c == '`') && !line.contains('`');
    let tildes = tail.is_empty() && line.starts_with("~~~");
    backticks || tildes
}

/// Whether `word` reads as a fence's language name (`text`, `sh`, `c++`, `objective-c`): up to
/// 15 lowercase ASCII letters and `+`, `#`, `-` or `.`, with no digit, so a value written after
/// the fence (`hunter2`, a random string) isn't taken for one. `python3` is redacted, which is
/// the side to err on.
fn language_tag(word: &str) -> bool {
    word.len() <= 15
        && word.starts_with(|c: char| c.is_ascii_lowercase())
        && word
            .chars()
            .all(|c| c.is_ascii_lowercase() || matches!(c, '+' | '#' | '-' | '.'))
}

/// The scan visits each word once, so its cost is linear in the text. A redacted value runs on
/// through `.`, `+`, `/` and `=`, so a dotted token (a JWT) or a base64 secret goes whole; after
/// a lead it runs to the next space, quote, backtick, comma or backslash, so symbols stay inside.
pub(crate) fn redact_tokens(text: &str) -> String {
    let token_char = |c: char| c.is_ascii_alphanumeric() || c == '_' || c == '-';
    let value_char = |c: char| token_char(c) || matches!(c, '.' | '+' | '/' | '=');
    let gap_char =
        |c: char| c.is_whitespace() || matches!(c, ':' | '=' | ',' | '"' | '\'' | '`' | '\\');
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    // Whether the previous word leads a credential (and whether strongly) and only spaces,
    // quotes (escaped or not), backticks, `:`, `=` or `,` came since.
    let mut led: Option<bool> = None;
    // Whether a `:`, `=` or quote came between the lead and now.
    let mut delimited = false;
    // Whether an empty value came since the lead: then only a long value counts.
    let mut ended = false;
    while !rest.is_empty() {
        let start = if led.is_some() {
            rest.find(|c: char| !gap_char(c))
        } else {
            rest.find(token_char)
        }
        .unwrap_or(rest.len());
        let gap = &rest[..start];
        out.push_str(gap);
        if led.is_some() && ends_lead(gap) {
            ended = true;
        }
        delimited |= gap
            .chars()
            .any(|c| matches!(c, ':' | '=' | '"' | '\'' | '`'));
        rest = &rest[start..];
        if rest.is_empty() {
            break;
        }
        // A fence opened after a lead: its info string (```` ```text ````, `~~~ sh`) names the
        // language, and the value is on the lines after it, so the lead carries on past the
        // line. A first word that doesn't look like a language name may be the value written
        // on the fence's own line, so it goes; the rest of the line is scanned on its own.
        if led.is_some() && opens_fence(gap, rest) {
            let line = &rest[..rest.find('\n').unwrap_or(rest.len())];
            let tag_at = line.len() - line.trim_start_matches(['~', ' ', '\t']).len();
            let tag_end = line[tag_at..]
                .find(char::is_whitespace)
                .map_or(line.len(), |i| tag_at + i);
            let tag = &line[tag_at..tag_end];
            out.push_str(&line[..tag_at]);
            out.push_str(if tag.is_empty() || language_tag(tag) {
                tag
            } else {
                "<redacted>"
            });
            out.push_str(&redact_tokens(&line[tag_end..]));
            rest = &rest[line.len()..];
            delimited = true;
            continue;
        }
        if let Some(strong) = led {
            // Only a lead starts this scan, and a redacted value is skipped, so each character
            // is still read a bounded number of times.
            let run_end = rest
                .find(|c: char| c.is_whitespace() || matches!(c, ',' | '"' | '\'' | '`' | '\\'))
                .unwrap_or(rest.len());
            let value = rest[..run_end].trim_end_matches(['.', ';', ')', ']', '}']);
            let starts_plain = value.starts_with(char::is_alphanumeric);
            // With nothing between, a strong lead's short value counts only when it isn't a
            // plain lowercase word: "password hunter2" is a secret, "password field" is prose.
            let wordlike = value.chars().all(|c| c.is_ascii_lowercase());
            let short_counts = !ended && starts_plain && (delimited || (strong && !wordlike));
            if value.len() >= 16 || short_counts {
                out.push_str("<redacted>");
                rest = &rest[value.len()..];
                led = None;
                continue;
            }
        }
        // A short value that starts with a symbol is left as it is, one character at a time.
        let end = match rest.find(|c: char| !token_char(c)).unwrap_or(rest.len()) {
            0 => rest.chars().next().map_or(0, char::len_utf8),
            end => end,
        };
        let word = &rest[..end];
        let prefixed = word.len() >= 16 && TOKEN_PREFIXES.iter().any(|p| word.starts_with(p));
        let value_end = if prefixed || word.starts_with("eyJ") {
            // The whole value, up to the first character no token holds; a sentence's full
            // stop stays outside it.
            rest[..rest.find(|c: char| !value_char(c)).unwrap_or(rest.len())]
                .trim_end_matches('.')
                .len()
        } else {
            0
        };
        if prefixed || (value_end > 0 && is_jwt(&rest[..value_end])) {
            out.push_str("<redacted>");
            rest = &rest[value_end..];
            led = None;
            continue;
        }
        out.push_str(word);
        led = lead_strength(word);
        delimited = false;
        ended = false;
        rest = &rest[end..];
    }
    out
}
