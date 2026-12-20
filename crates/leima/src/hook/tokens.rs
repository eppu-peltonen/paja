//! The hook's reading of a shell command line: words and the few operators an agent's command
//! may use, refusing anything the shell would expand or treat specially.

/// One piece of a command line.
#[derive(Debug, PartialEq)]
pub(super) enum Token {
    /// A word, and whether bash could read it as an assignment: its first `=` is unquoted
    /// and nothing before it was quoted. So `RUST_LOG='x' cargo` sets `RUST_LOG`, while
    /// `'RUST_LOG=x' cargo` and `RUST_LOG"=x" cargo` run a program named `RUST_LOG=x`.
    Word {
        text: String,
        assigns: bool,
    },
    And,
    Pipe,
    StderrToStdout,
}

/// Split a command into words and the few operators allowed. Anything the shell would
/// expand or treat specially, outside single quotes, is an error.
pub(super) fn tokenize(command: &str) -> Result<Vec<Token>, String> {
    let mut tokens = Vec::new();
    let mut word = String::new();
    let mut in_word = false;
    // Per word: `None` until its first unquoted `=` or quote, then whether that came first.
    let mut assigns: Option<bool> = None;
    // The last character added to the word, if it was outside quotes.
    let mut bare: Option<char> = None;
    let mut chars = command.chars().peekable();
    let flush = |word: &mut String,
                 in_word: &mut bool,
                 assigns: &mut Option<bool>,
                 tokens: &mut Vec<Token>| {
        if *in_word {
            tokens.push(Token::Word {
                text: std::mem::take(word),
                assigns: assigns.take() == Some(true),
            });
            *in_word = false;
        }
    };
    while let Some(c) = chars.next() {
        let before = bare.take();
        match c {
            '\'' => {
                in_word = true;
                assigns.get_or_insert(false);
                loop {
                    match chars.next() {
                        Some('\'') => break,
                        Some(c) => word.push(c),
                        None => return Err("an unclosed quote".into()),
                    }
                }
            }
            '"' => {
                in_word = true;
                assigns.get_or_insert(false);
                loop {
                    match chars.next() {
                        Some('"') => break,
                        Some(c @ ('$' | '`' | '\\' | '!')) => {
                            return Err(format!("`{c}` inside double quotes (use single quotes)"));
                        }
                        Some(c) => word.push(c),
                        None => return Err("an unclosed quote".into()),
                    }
                }
            }
            ' ' | '\t' => flush(&mut word, &mut in_word, &mut assigns, &mut tokens),
            '&' if chars.peek() == Some(&'&') => {
                chars.next();
                flush(&mut word, &mut in_word, &mut assigns, &mut tokens);
                tokens.push(Token::And);
            }
            '|' if chars.peek() != Some(&'|') => {
                flush(&mut word, &mut in_word, &mut assigns, &mut tokens);
                tokens.push(Token::Pipe);
            }
            '2' if !in_word && next_is(&mut chars, ">&1") => {
                tokens.push(Token::StderrToStdout);
            }
            // Bash expands `~` after an unquoted `=` or `:` in any assignment-like word, not
            // only in a leading assignment: `git commit -m a=~` would put a home path in the
            // message. Refused after every bare `=` or `:`, which is stricter than bash.
            '~' if matches!(before, Some('=' | ':')) => {
                return Err(
                    "a `~` after `=` or `:`, which bash expands to a home directory (quote it)"
                        .into(),
                );
            }
            // `~` only inside a word (`HEAD~1`); at its start the shell would expand it.
            c if c.is_ascii_alphanumeric()
                || "-_./=:,+@%^".contains(c)
                || (c == '~' && in_word) =>
            {
                if c == '=' {
                    assigns.get_or_insert(true);
                }
                in_word = true;
                word.push(c);
                bare = Some(c);
            }
            '\n' => return Err("a newline".into()),
            c => return Err(format!("`{c}` outside quotes")),
        }
    }
    flush(&mut word, &mut in_word, &mut assigns, &mut tokens);
    Ok(tokens)
}

/// Consume `rest` from `chars` if it comes next and ends the word.
fn next_is(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, rest: &str) -> bool {
    let ahead: String = chars.clone().take(rest.len() + 1).collect();
    let ends = ahead.len() == rest.len() || ahead.ends_with([' ', '\t', '|', '&']);
    if ahead.starts_with(rest) && ends {
        for _ in 0..rest.len() {
            chars.next();
        }
        true
    } else {
        false
    }
}
