use super::{Error, MAX_DEPTH, StubKind, at, digit, units::prefix, word_char};

#[derive(Clone, Copy)]
pub(super) struct Token<'a> {
    pub(super) text: &'a str,
    pub(super) start: usize,
}

// Length includes quotes. Comments and delimiters inside a string are ordinary text.
fn string_len(source: &str, rest: &str) -> Result<usize, Error> {
    let start = source.len() - rest.len();
    let mut escaped = false;
    for (i, c) in rest.char_indices().skip(1) {
        if escaped {
            if !matches!(c, '\\' | '"' | 'n' | 'r' | 't') {
                return Err(at(source, start + i, "invalid escape"));
            }
            escaped = false;
        } else if c == '"' {
            return Ok(i + 1);
        } else if c == '\\' {
            escaped = true;
        } else if c.is_control() {
            return Err(at(source, start + i, "control character in string"));
        }
    }
    Err(at(source, start, "unterminated string"))
}

// Consume a reserved block as a single token. Its units and operators may belong to a
// later profile. We still require balanced nesting and the shared comment/string rules.
fn stub_len(source: &str, mut rest: &str) -> Result<usize, Error> {
    let initial = rest.len();
    let mut stack = Vec::new();
    while let Some(c) = rest.chars().next() {
        let at_char = source.len() - rest.len();
        if rest.starts_with("//") {
            rest = rest.trim_start_matches(|c| c != '\n');
            continue;
        }
        if c == '"' {
            rest = &rest[string_len(source, rest)?..];
            continue;
        }
        match c {
            '{' => stack.push('}'),
            '[' => stack.push(']'),
            '(' => stack.push(')'),
            '}' | ']' | ')' => {
                if stack.pop() != Some(c) {
                    return Err(at(source, at_char, "mismatched delimiter in stub"));
                }
                if stack.is_empty() {
                    return Ok(initial - rest.len() + 1);
                }
            }
            _ => {}
        }
        if stack.len() > MAX_DEPTH {
            return Err(at(source, at_char, "nesting exceeds 64 levels"));
        }
        rest = &rest[c.len_utf8()..];
    }
    Err(at(source, source.len(), "unterminated stub"))
}

pub(super) fn lex(source: &str) -> Result<Vec<Token<'_>>, Error> {
    let mut tokens = Vec::new();
    let mut rest = source;
    let mut depth = 0usize;
    let mut braces = 0usize;
    let mut boundary = true;
    let mut stub = false;
    let mut pd = false;
    let mut header = true;
    while let Some(first) = rest.chars().next() {
        let start = source.len() - rest.len();
        if rest.starts_with("//") {
            rest = rest.trim_start_matches(|c| c != '\n');
            continue;
        }
        if matches!(first, ' ' | '\t' | '\r') || (first == '\n' && depth > 0) {
            rest = rest.trim_start_matches(first);
            continue;
        }
        let len = if first == '"' {
            string_len(source, rest)?
        } else if first == '{' && stub && depth == 0 {
            stub = false;
            stub_len(source, rest)?
        } else if digit(first) {
            let (number, unit, tail) = prefix(rest, pd).ok_or_else(|| at(source, start, "invalid number or unknown unit"))?;
            // "in" before a numeric range introduces bounds, otherwise it is inches.
            let bound = tail.trim_start_matches([' ', '\t']);
            if unit == "in"
                && bound.starts_with(|c: char| digit(c) || matches!(c, '+' | '-'))
                && prefix(bound, pd).is_some_and(|(_, _, rest)| rest.trim_start_matches([' ', '\t']).starts_with(".."))
            {
                number.len()
            } else {
                rest.len() - tail.len()
            }
        } else if word_char(first) {
            rest.len() - rest.trim_start_matches(word_char).len()
        } else if matches!(rest.get(..2), Some(".." | "==" | "!=" | "<=" | ">=" | "&&" | "||" | "->")) {
            2
        } else if "\n@{}[](),.:;=~+-*/<>!%".contains(first) || (pd && first == '&') {
            1
        } else {
            return Err(at(source, start, "unexpected character"));
        };
        let (text, tail) = rest.split_at(len);
        if boundary && braces == 0 && depth == 0 {
            stub = StubKind::keyword(text).is_some();
        }
        boundary = matches!(text, "\n" | ";");
        match text {
            "(" | "[" => depth += 1,
            ")" | "]" => depth = depth.saturating_sub(1),
            "{" => braces += 1,
            "}" => braces = braces.saturating_sub(1),
            _ => {}
        }
        if depth > MAX_DEPTH || braces > MAX_DEPTH {
            return Err(at(source, start, "nesting exceeds 64 levels"));
        }
        if header && text != "\n" {
            pd = text == "partdown";
            header = false;
        }
        tokens.push(Token { text, start });
        rest = tail;
    }
    Ok(tokens)
}
