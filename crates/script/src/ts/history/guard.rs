//! Bound parser work before passing untrusted text to the recursive TSX parser.
//! Ignore strings and comments when counting brackets. Only the single history
//! element can have children, so JSX cannot be used to hide recursive expressions.
use super::at;

pub(super) const SIZE: usize = 64 * 1024 * 1024;

pub(super) fn check(source: &str) -> Result<(), String> {
    if source.len() > SIZE {
        return Err("History source exceeds 64 MiB".into());
    }
    let mut input = source.char_indices().peekable();
    let mut stack = Vec::new();
    let mut in_body = false;
    let mut nested = false;
    let mut closing = false;
    let mut tokens = 0usize;
    let mut word = false;
    let mut preamble = ["export", "default"].into_iter();
    let mut root = false;
    while let Some((i, c)) = input.next() {
        if c.is_whitespace() {
            continue;
        }
        let next = input.peek().map(|(_, s)| *s);
        let err = |msg| at(source, i, msg);
        if in_body && stack.last() == Some(&'>') && !matches!(c, '<' | '{') {
            return Err(err("Expected a tag or a JSX comment"));
        }
        if c == '/' && matches!(next, Some('/' | '*')) {
            input.next();
            if next == Some('/') {
                input.find(|(_, c)| matches!(c, '\r' | '\n' | '\u{2028}' | '\u{2029}'));
            } else {
                loop {
                    let Some((_, c)) = input.next() else { return Err(err("Unterminated comment")) };
                    if c == '*' && input.next_if(|(_, s)| *s == '/').is_some() {
                        break;
                    }
                }
            }
            continue;
        }
        tokens += 1;
        if tokens > 4_000_000 {
            return Err(err("History source exceeds the parser memory budget"));
        }
        let previous_word = word;
        word = false;
        match c {
            '"' | '\'' => {
                let raw = stack.last() == Some(&'>');
                loop {
                    let Some((_, s)) = input.next() else { return Err(err("Unterminated string")) };
                    if s == c {
                        break;
                    }
                    if s == '\\' {
                        if raw {
                            return Err(err("Use braces for escaped strings"));
                        }
                        input.next();
                    }
                }
            }
            '<' => {
                if (!in_body && !matches!(stack.last(), None | Some(')'))) || nested {
                    return Err(err("Unexpected nested element"));
                }
                if !in_body {
                    if root || !source.get(i..).is_some_and(|s| s.starts_with("<history")) {
                        return Err(err("Expected a single history element"));
                    }
                    root = true;
                }
                if in_body && next == Some('/') {
                    input.next();
                    in_body = false;
                    closing = true;
                } else {
                    nested = in_body;
                    in_body = false;
                    stack.push('>');
                }
            }
            '/' if next == Some('>') && nested && stack.last() == Some(&'>') => {
                input.next();
                stack.pop();
                in_body = true;
                nested = false;
            }
            '>' if !nested && stack.last() == Some(&'>') => {
                // The outer opening and closing tags share one stack entry.
                if closing {
                    stack.pop();
                    closing = false;
                } else {
                    in_body = true;
                }
            }
            '(' if !in_body && !stack.contains(&'>') => stack.push(')'),
            '{' => stack.push('}'),
            '[' => stack.push(']'),
            ')' | '}' | ']' if stack.pop() == Some(c) => {}
            '=' if stack.last() == Some(&'>') => {}
            '-' if next.is_some_and(|v| v.is_ascii_digit()) => {}
            '+' | '.' if next.is_some_and(|v| v.is_ascii_digit()) => {}
            ',' | ':' | ';' => {}
            x if x.is_ascii_alphanumeric() || matches!(x, '_' | '$') => {
                if previous_word && stack.contains(&'}') {
                    return Err(err("Expected a literal value"));
                }
                while input.next_if(|(_, s)| s.is_ascii_alphanumeric() || matches!(s, '_' | '$')).is_some() {}
                if !stack.contains(&'>') {
                    let end = input.peek().map_or(source.len(), |(j, _)| *j);
                    if root || preamble.next() != source.get(i..end) {
                        return Err(err("Expected only export default and history"));
                    }
                }
                word = true;
            }
            _ => return Err(err("Unsupported syntax in literal history")),
        }
        if stack.len() > 32 {
            return Err(err("History literal nesting is too deep"));
        }
    }
    Ok(())
}
