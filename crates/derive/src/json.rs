//! `json!`: the same value as `serde_json::json!`, for much less compiled code.
//!
//! `serde_json::json!` turns every literal into code that builds it at run time: an insert per key,
//! a `to_value` per number. The engine's tests hold over 60,000 of them, and that code was most of
//! the memory and time their build took. Here every part that is written out in full (strings,
//! numbers, `true`, `false`, `null`, and arrays and objects of them) becomes one JSON text, read
//! back with `serde_json::from_str` when the test runs. Only Rust expressions inside it become
//! code, the code `serde_json::json!` writes for them (`serde_json::to_value(&expr).unwrap()`).
//!
//! The value is the same as `serde_json::json!`'s: a decimal literal reads back as the same number
//! (the workspace turns on serde_json's `float_roundtrip`), a key given twice keeps the last value,
//! and a key that is an expression is inserted in the order it was written. Anything that is not
//! JSON as written (a suffixed or underscored number, a char, a byte string) is an expression.

use proc_macro2::{Delimiter, Literal, Spacing, Span, TokenStream as Tokens, TokenTree};
use quote::quote;

/// A parsed `json!` value.
enum Node {
    /// Written out in full: its JSON text.
    Json(String),
    /// A Rust expression.
    Expr(Tokens),
    Array(Vec<Node>),
    Object(Vec<(Key, Node)>),
}

enum Key {
    /// A string literal: its value.
    Text(String),
    /// Any other key is an expression turned into a `String`, as `serde_json::json!` does.
    Expr(Tokens),
}

pub(crate) fn expand(input: Tokens) -> Tokens {
    let tokens: Vec<TokenTree> = input.into_iter().collect();
    match parse(&tokens, Span::call_site()) {
        Ok(node) => generate(&node),
        // Whatever this reader does not follow, serde_json's own macro still reads (or reports).
        Err(_) => {
            let input: Tokens = tokens.into_iter().collect();
            quote!(::serde_json::json!(#input))
        }
    }
}

type Error = (Span, &'static str);

fn parse(tokens: &[TokenTree], span: Span) -> Result<Node, Error> {
    match tokens {
        [] => Err((span, "json!: expected a value")),
        [TokenTree::Group(g)] if g.delimiter() == Delimiter::Bracket => {
            let inner: Vec<TokenTree> = g.stream().into_iter().collect();
            let items = split_commas(&inner)?;
            Ok(Node::Array(items.iter().map(|i| parse(i, g.span())).collect::<Result<_, _>>()?))
        }
        [TokenTree::Group(g)] if g.delimiter() == Delimiter::Brace => {
            let inner: Vec<TokenTree> = g.stream().into_iter().collect();
            let mut entries = Vec::new();
            for entry in split_commas(&inner)? {
                let colon = key_colon(entry).ok_or((g.span(), "json!: expected `key: value`"))?;
                let (key, value) = (&entry[..colon], &entry[colon + 1..]);
                let key = match key {
                    [] => return Err((g.span(), "json!: expected a key before `:`")),
                    [TokenTree::Literal(l)] => match string_value(l) {
                        Some(text) => Key::Text(text),
                        None => Key::Expr(key.iter().cloned().collect()),
                    },
                    _ => Key::Expr(unparen(key)),
                };
                entries.push((key, parse(value, g.span())?));
            }
            Ok(Node::Object(entries))
        }
        [TokenTree::Ident(i)] => Ok(match i.to_string().as_str() {
            "null" => Node::Json("null".into()),
            "true" => Node::Json("true".into()),
            "false" => Node::Json("false".into()),
            _ => Node::Expr(tokens.iter().cloned().collect()),
        }),
        [TokenTree::Literal(l)] => Ok(literal_json(l, false).map_or_else(|| Node::Expr(tokens.iter().cloned().collect()), Node::Json)),
        [TokenTree::Punct(p), TokenTree::Literal(l)] if p.as_char() == '-' => {
            Ok(literal_json(l, true).map_or_else(|| Node::Expr(tokens.iter().cloned().collect()), Node::Json))
        }
        _ => Ok(Node::Expr(unparen(tokens))),
    }
}

/// `(expr)` as `expr` (the generated code adds its own parentheses, and a second pair would be
/// linted); anything else as it is.
fn unparen(tokens: &[TokenTree]) -> Tokens {
    if let [TokenTree::Group(g)] = tokens
        && g.delimiter() == Delimiter::Parenthesis
        && !g.stream().into_iter().any(|t| matches!(t, TokenTree::Punct(p) if p.as_char() == ','))
    {
        return g.stream();
    }
    tokens.iter().cloned().collect()
}

/// The items between top-level commas; a trailing comma is allowed. Commas inside a turbofish
/// (`::<A, B>`) or a closure's parameters (`|a, b|`) do not split.
fn split_commas(tokens: &[TokenTree]) -> Result<Vec<&[TokenTree]>, Error> {
    let mut items = Vec::new();
    let mut start = 0;
    let mut angle = 0usize;
    let mut i = 0;
    while i < tokens.len() {
        if let TokenTree::Punct(p) = &tokens[i] {
            let c = p.as_char();
            let after_path = i >= 2
                && matches!((&tokens[i - 2], &tokens[i - 1]), (TokenTree::Punct(a), TokenTree::Punct(b)) if a.as_char() == ':' && b.as_char() == ':');
            if c == '<' && (angle > 0 || after_path) {
                angle += 1;
            } else if c == '>' && angle > 0 {
                angle -= 1;
            } else if c == '|' && angle == 0 && closure_start(&tokens[start..i]) {
                // Skip the parameters, to the closing `|`.
                if let Some(close) = tokens[i + 1..].iter().position(|t| matches!(t, TokenTree::Punct(q) if q.as_char() == '|')) {
                    i += close + 2;
                    continue;
                }
            } else if c == ',' && angle == 0 {
                if i == start {
                    return Err((p.span(), "json!: unexpected `,`"));
                }
                items.push(&tokens[start..i]);
                start = i + 1;
            }
        }
        i += 1;
    }
    if angle > 0 {
        return Err((Span::call_site(), "json!: unclosed `<`"));
    }
    if start < tokens.len() {
        items.push(&tokens[start..]);
    }
    Ok(items)
}

/// Whether a `|` after `before` (the item so far) opens a closure's parameters: it starts the
/// item or the value after a key's `:`, or follows `move`.
fn closure_start(before: &[TokenTree]) -> bool {
    match before.last() {
        None => true,
        Some(TokenTree::Ident(i)) => i == "move",
        Some(TokenTree::Punct(p)) => {
            p.as_char() == ':' && !(before.len() >= 2 && matches!(&before[before.len() - 2], TokenTree::Punct(q) if q.as_char() == ':'))
        }
        Some(_) => false,
    }
}

/// The `:` between an object entry's key and value: the first one that is not half of a `::`.
fn key_colon(tokens: &[TokenTree]) -> Option<usize> {
    let mut i = 0;
    while i < tokens.len() {
        if let TokenTree::Punct(p) = &tokens[i]
            && p.as_char() == ':'
        {
            let joined = p.spacing() == Spacing::Joint && matches!(tokens.get(i + 1), Some(TokenTree::Punct(q)) if q.as_char() == ':');
            if !joined {
                return Some(i);
            }
            i += 2;
            continue;
        }
        i += 1;
    }
    None
}

/// A string literal's value (`"..."` or a raw string), else `None`.
fn string_value(l: &Literal) -> Option<String> {
    syn::parse2::<syn::LitStr>(TokenTree::Literal(l.clone()).into()).ok().map(|s| s.value())
}

/// A literal's JSON text when it reads back as the value `serde_json::json!` gives it: a string,
/// or a number written as JSON writes it (no suffix, no `_`, no hex); `negative` when a `-` came
/// before it.
fn literal_json(l: &Literal, negative: bool) -> Option<String> {
    if !negative && let Some(text) = string_value(l) {
        return Some(json_string(&text));
    }
    let text = l.to_string();
    let (sign, digits) = match text.strip_prefix('-') {
        Some(rest) if !negative => ("-", rest),
        Some(_) => return None,
        None => (if negative { "-" } else { "" }, text.as_str()),
    };
    json_number(digits).then(|| format!("{sign}{digits}"))
}

/// Whether `s` is a JSON number without its sign: `0|[1-9][0-9]*`, then `.[0-9]+`, then
/// `[eE][+-]?[0-9]+`.
fn json_number(s: &str) -> bool {
    let b = s.as_bytes();
    let digits = |mut i: usize| {
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        (i > start).then_some(i)
    };
    let Some(mut i) = digits(0) else { return false };
    if b[0] == b'0' && i > 1 {
        return false;
    }
    if i < b.len() && b[i] == b'.' {
        let Some(j) = digits(i + 1) else { return false };
        i = j;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        let Some(j) = digits(i) else { return false };
        i = j;
    }
    i == b.len()
}

fn json_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// The node's JSON text when it is written out in full.
fn full_json(node: &Node) -> Option<String> {
    match node {
        Node::Json(text) => Some(text.clone()),
        Node::Expr(_) => None,
        Node::Array(items) => {
            let items = items.iter().map(full_json).collect::<Option<Vec<_>>>()?;
            Some(format!("[{}]", items.join(",")))
        }
        Node::Object(entries) => {
            let mut parts = Vec::with_capacity(entries.len());
            for (key, value) in entries {
                let Key::Text(key) = key else { return None };
                parts.push(format!("{}:{}", json_string(key), full_json(value)?));
            }
            Some(format!("{{{}}}", parts.join(",")))
        }
    }
}

fn generate(node: &Node) -> Tokens {
    if let Some(text) = full_json(node) {
        return match text.as_str() {
            "null" => quote!(::serde_json::Value::Null),
            "true" => quote!(::serde_json::Value::Bool(true)),
            "false" => quote!(::serde_json::Value::Bool(false)),
            _ => {
                let text = Literal::string(&text);
                quote!(::serde_json::from_str::<::serde_json::Value>(#text).unwrap())
            }
        };
    }
    match node {
        Node::Expr(e) => quote!(::serde_json::to_value(&(#e)).unwrap()),
        Node::Array(items) => {
            let items = items.iter().map(generate);
            quote!(::serde_json::Value::Array(::std::vec![#(#items),*]))
        }
        Node::Object(entries) => generate_object(entries),
        Node::Json(_) => quote!(::serde_json::Value::Null),
    }
}

/// An object with expressions in it. While every key so far is a string literal and no key
/// repeats, the entries written out in full go into one JSON text and the rest are inserted after
/// it (the keys differ, so the order does not matter); from the first expression key on, every
/// entry is inserted in the order written, as `serde_json::json!` does.
fn generate_object(entries: &[(Key, Node)]) -> Tokens {
    let literal_keys = entries.iter().take_while(|(k, _)| matches!(k, Key::Text(_))).count();
    let mut seen = std::collections::BTreeSet::new();
    let unique = entries[..literal_keys].iter().all(|(k, _)| matches!(k, Key::Text(t) if seen.insert(t.clone())));
    let prefix = if unique { literal_keys } else { 0 };
    let map = proc_macro2::Ident::new("__json_map", Span::mixed_site());
    let mut blob = Vec::new();
    let mut inserts = Vec::new();
    for (i, (key, value)) in entries.iter().enumerate() {
        if i < prefix
            && let (Key::Text(k), Some(text)) = (key, full_json(value))
        {
            blob.push(format!("{}:{}", json_string(k), text));
            continue;
        }
        let key = match key {
            Key::Text(k) => {
                let k = Literal::string(k);
                quote!(::std::string::String::from(#k))
            }
            Key::Expr(e) => quote!(::core::convert::Into::<::std::string::String>::into(#e)),
        };
        let value = generate(value);
        inserts.push(quote!(#map.insert(#key, #value);));
    }
    let start = if blob.is_empty() {
        quote!(::serde_json::Map::new())
    } else {
        let text = Literal::string(&format!("{{{}}}", blob.join(",")));
        quote!(::serde_json::from_str::<::serde_json::Map<::std::string::String, ::serde_json::Value>>(#text).unwrap())
    };
    quote!(::serde_json::Value::Object({
        let mut #map = #start;
        #(#inserts)*
        #map
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(src: &str) -> String {
        let tokens: Vec<TokenTree> = src.parse::<Tokens>().unwrap().into_iter().collect();
        full_json(&parse(&tokens, Span::call_site()).ok().unwrap()).unwrap_or_else(|| "<code>".into())
    }

    #[test]
    fn literals_become_one_json_text() {
        assert_eq!(text(r#"{"a": 1, "b": [true, null, -2.5e3], "c": "q\"\n", "d": {}}"#), r#"{"a":1,"b":[true,null,-2.5e3],"c":"q\"\n","d":{}}"#);
        assert_eq!(text(r##"r#"raw"#"##), r#""raw""#);
    }

    #[test]
    fn anything_not_json_as_written_is_code() {
        for src in ["1u8", "1_000", "0x10", "'c'", "b\"x\"", "1.", "x", "a + 1", "{\"a\": x}", "[1, f(2, 3)]", "{k: 1}", "01"] {
            assert_eq!(text(src), "<code>", "{src}");
        }
    }

    #[test]
    fn turbofish_and_closure_commas_do_not_split() {
        let tokens: Vec<TokenTree> = "a.collect::<Map<_, _>>(), m.map(|a, b| a), move |x, y| x".parse::<Tokens>().unwrap().into_iter().collect();
        assert_eq!(split_commas(&tokens).unwrap().len(), 3);
        assert_eq!(text("{\"v\": (0..2).map(|i, j| i).collect::<Map<_, _>>()}"), "<code>");
    }

    #[test]
    fn a_path_colon_is_not_the_key_colon() {
        let tokens: Vec<TokenTree> = "a::b: 1".parse::<Tokens>().unwrap().into_iter().collect();
        assert_eq!(key_colon(&tokens), Some(4));
    }
}
