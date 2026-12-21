//! Shared pre-parser budgets for compact static TSX. The editor and the compiler
//! parse the same untrusted input, even in builds without the TSX compiler.
//! Bound source storage and AST density separately. Whitespace and the contents of
//! comments and strings consume bytes without simulating nested expressions.

use super::strip;

pub(super) const MAX_BYTES: usize = super::TS_CEILING.source_bytes;
const MAX_TOKENS: usize = 1 << 20;
const MAX_DEPTH: usize = 64;
const MAX_EXPRESSION: usize = 128;

/// The recursive parser charges stack space on nested expressions, tags and unary
/// operators. Flat sequences and vectors reuse the same stack space. Oxc still
/// checks the grammar and each caller validates the AST for its own purposes.
pub(super) fn check(source: &str, run: Option<&crate::Run>) -> Result<(), String> {
    if source.len() > MAX_BYTES {
        return Err(format!("TSX exceeds the {MAX_BYTES} byte source budget"));
    }
    let stop = run.and_then(|r| r.stop.as_ref());
    let mut tokens = 0usize;
    let mut chars = source.char_indices().peekable();
    let mut delimiters: Vec<(char, usize, bool)> = Vec::new();
    let mut cost = 0usize;
    let mut inherited = 0usize;
    let mut in_word = false;
    let mut element_body = false;
    let mut check_at = 0;
    while let Some((offset, ch)) = chars.next() {
        if offset >= check_at {
            if stop.is_some_and(|stop| stop()) {
                return Err("TSX compilation cancelled".into());
            }
            check_at = offset + 4096;
        }
        let problem = |reason: &str| {
            let (l, c) = strip::line_col(source, offset);
            format!("{l}:{c}: {reason}")
        };
        if element_body && !ch.is_whitespace() && !matches!(ch, '<' | '{') {
            return Err(problem("expected a child element or JSX comment"));
        }
        if ch.is_alphanumeric() || matches!(ch, '_' | '$') {
            if !in_word {
                tokens += 1;
                if delimiters.is_empty()
                    && source.get(offset..).and_then(|s| s.strip_prefix("const")).is_some_and(|s| s.starts_with(char::is_whitespace))
                {
                    cost = 0;
                }
                cost += 1;
            }
            in_word = true;
        } else {
            in_word = false;
            if ch.is_whitespace() {
                continue;
            }
            tokens += 1;
            match ch {
                '"' | '\'' => loop {
                    match chars.next() {
                        Some((_, q)) if q == ch => break,
                        Some((_, '\\')) => {
                            if matches!(delimiters.last(), Some(('<', ..))) {
                                return Err(problem("use braces around escaped strings in JSX attributes"));
                            }
                            chars.next();
                        }
                        Some(_) => (),
                        None => return Err(problem("unterminated string")),
                    }
                },
                '/' if chars.next_if(|&(_, c)| c == '/').is_some() => {
                    chars.find(|&(_, c)| matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}'));
                }
                '/' if chars.next_if(|&(_, c)| c == '*').is_some() => {
                    while let Some((_, c)) = chars.next() {
                        if c == '*' && chars.next_if(|&(_, t)| t == '/').is_some() {
                            break;
                        }
                    }
                }
                '<' if chars.next_if(|&(_, c)| c == '/').is_some() => {
                    let Some(('<', previous, _)) = delimiters.pop() else { return Err(problem("unexpected closing tag")) };
                    inherited -= previous;
                    element_body = false;
                    cost = 0;
                }
                '/' if chars.next_if(|&(_, c)| c == '>').is_some() => {
                    let Some(('<', previous, body)) = delimiters.pop() else { return Err(problem("unexpected end of tag")) };
                    inherited -= previous;
                    element_body = body;
                    cost = previous;
                }
                '>' if matches!(delimiters.last(), Some(('<', ..))) => {
                    element_body = true;
                    cost = 0;
                }
                '(' | '[' | '{' | '<' => {
                    inherited += cost;
                    delimiters.push((ch, cost, element_body));
                    element_body = false;
                    cost = 0;
                }
                ')' | ']' | '}' => {
                    let Some((open, previous, body)) = delimiters.pop() else { return Err(problem("unexpected closing delimiter")) };
                    inherited -= previous;
                    element_body = body;
                    if !matches!((open, ch), ('(', ')') | ('[', ']') | ('{', '}')) {
                        return Err(problem("mismatched delimiters"));
                    }
                    cost = previous;
                }
                ',' | ';' => cost = 0,
                '/' | '`' | '!' | '~' | '?' | '|' | '&' | '^' | '%' | '\\' => return Err(problem("unsupported TSX operator")),
                _ => cost += 1,
            }
        }
        if tokens > MAX_TOKENS {
            return Err(problem("TSX exceeds the parser token budget"));
        }
        if delimiters.len() > MAX_DEPTH || inherited + cost > MAX_EXPRESSION {
            return Err(problem("TSX expression or tag nesting too deep"));
        }
    }
    Ok(())
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::ts::{joint_refs::Index, solid_code::Form};

    #[test]
    fn compact_readers_reject_excessive_source_density_or_depth_before_oxc() {
        let cases = [
            (" ".repeat(MAX_BYTES + 1), "byte source budget"),
            (";".repeat(MAX_TOKENS + 1), "token budget"),
            ("<part>".repeat(5000), "too deep"),
            ("(".repeat(5000), "too deep"),
            ("- /* ) */ ".repeat(5000), "too deep"),
            ("typeof /* ( */ ".repeat(5000), "too deep"),
            ("new (".repeat(5000), "too deep"),
            ("typeof typeof typeof (".repeat(55), "too deep"),
            (format!("<part>{{{}", "[".repeat(5000)), "too deep"),
        ];
        for (source, why) in cases {
            let error = check(&source, None).unwrap_err();
            assert!(error.contains(why), "{error}");
            assert!(Index::parse(&source).is_none());
            assert!(Form::parse(&source).is_none());
        }
    }

    #[test]
    fn comments_and_literals_do_not_consume_depth() {
        let punctuation = "([<==~!?- ".repeat(4096);
        let source = format!("/*{punctuation}*/\nconst name = \"{punctuation}\";\n//{punctuation}");
        assert!(check(&source, None).is_ok());
        assert!(check(&format!("{source}\n{}", "(".repeat(5000)), None).is_err());
    }
}
