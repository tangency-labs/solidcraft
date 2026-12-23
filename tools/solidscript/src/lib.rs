//! Structural SolidScript v1 reader. Keep the original source alongside Document.
//! Ranges address that exact string, including any CRLFs and UTF-8 comments.
//! No evaluation, type checking, reference resolution or geometry is attempted.

#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)
)]

use std::collections::HashSet;
use std::fmt;
use std::ops::Range;

pub mod edit;

const MAX_BYTES: usize = 1024 * 1024;
const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    pub name: String,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Param,
    Let,
    Feature,
    Require,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub kind: Kind,
    /// Empty for an unlabeled requirement.
    pub name: String,
    /// Byte offsets excluding leading and trailing trivia.
    pub rhs: Range<usize>,
    pub id: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    pub line: usize,
    pub column: usize,
    pub message: &'static str,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.column, self.message)
    }
}

impl std::error::Error for Error {}

fn at(source: &str, offset: usize, message: &'static str) -> Error {
    let before = source.get(..offset).unwrap_or_default();
    let line = before.bytes().filter(|&b| b == b'\n').count() + 1;
    let column = before.rsplit('\n').next().map_or(1, |s| s.chars().count() + 1);
    Error {
        line,
        column,
        message,
    }
}

fn digit(c: char) -> bool {
    c.is_ascii_digit()
}

fn word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn sign(c: char) -> bool {
    matches!(c, '+' | '-')
}

fn digits(s: &str) -> Option<&str> {
    let tail = s.trim_start_matches(digit);
    (tail.len() < s.len()).then_some(tail)
}

// Return borrowed slices for the number, optional unit and unused suffix.
// Only ASCII prefixes are removed, so all split points are UTF-8 boundaries.
fn quantity_prefix(s: &str) -> Option<(&str, &str, &str)> {
    let mut tail = digits(s.strip_prefix(sign).unwrap_or(s))?;
    if let Some(fraction) = tail.strip_prefix('.') {
        tail = digits(fraction)?;
    }
    if let Some(exponent) = tail.strip_prefix(['e', 'E']) {
        tail = digits(exponent.strip_prefix(sign).unwrap_or(exponent))?;
    }
    let number = s.get(..s.len() - tail.len())?;
    let suffix = tail.trim_start_matches([' ', '\t']);
    let rest = suffix.trim_start_matches(word_char);
    let unit = suffix.get(..suffix.len() - rest.len())?;
    match unit {
        "" => Some((number, "", tail)),
        "mm" | "cm" | "m" | "in" | "ft" | "deg" | "rad" | "g" | "kg" => {
            Some((number, unit, rest))
        }
        _ => None,
    }
}

/// Recognize one signed literal, returning its exact number and unit spelling.
/// The unit is empty for a scalar. Whitespace is allowed only before a unit.
pub fn split_quantity(value: &str) -> Option<(&str, &str)> {
    let (number, unit, rest) = quantity_prefix(value)?;
    rest.is_empty().then_some((number, unit))
}

#[derive(Clone, Copy)]
struct Token<'a> {
    text: &'a str,
    start: usize,
}

fn lex(source: &str) -> Result<Vec<Token<'_>>, Error> {
    let mut tokens = Vec::new();
    let mut rest = source;
    let mut depth = 0usize;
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
        let len = if digit(first) {
            let (_, _, tail) = quantity_prefix(rest)
                .ok_or_else(|| at(source, start, "invalid number or unknown unit"))?;
            rest.len() - tail.len()
        } else if word_char(first) {
            rest.len() - rest.trim_start_matches(word_char).len()
        } else if matches!(rest.get(..2), Some("==" | "!=" | "<=" | ">=")) {
            2
        } else if "\n@{}[](),.:;=+-*/<>".contains(first) {
            1
        } else {
            return Err(at(source, start, "unexpected character"));
        };
        let (text, tail) = rest.split_at(len);
        match text {
            "(" | "[" => depth += 1,
            ")" | "]" => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth > MAX_DEPTH {
            return Err(at(source, start, "nesting exceeds 64 levels"));
        }
        tokens.push(Token { text, start });
        rest = tail;
    }
    Ok(tokens)
}

struct Parser<'a> {
    source: &'a str,
    tokens: Vec<Token<'a>>,
    pos: usize,
    end: usize,
}

impl<'a> Parser<'a> {
    fn token(&self) -> Token<'a> {
        self.tokens.get(self.pos).copied().unwrap_or(Token {
            text: "",
            start: self.source.len(),
        })
    }

    fn peek(&self) -> &'a str {
        self.token().text
    }

    fn error(&self, message: &'static str) -> Error {
        at(self.source, self.token().start, message)
    }

    fn advance(&mut self) {
        let token = self.token();
        self.end = token.start + token.text.len();
        self.pos += 1;
    }

    fn take(&mut self, text: &str) -> bool {
        if self.peek() != text {
            return false;
        }
        self.advance();
        true
    }

    fn need(&mut self, text: &str, message: &'static str) -> Result<(), Error> {
        self.take(text)
            .then_some(())
            .ok_or_else(|| self.error(message))
    }

    fn lines(&mut self) {
        while self.take("\n") {}
    }

    fn name(&mut self) -> Result<&'a str, Error> {
        let s = self.peek();
        if !s.starts_with(word_char) || s.starts_with(digit) {
            return Err(self.error("expected identifier"));
        }
        match s {
            "solidscript" | "part" | "param" | "let" | "require" | "fn" | "function" | "for"
            | "while" | "loop" | "if" | "else" | "return" | "break" | "continue" | "var" => {
                Err(self.error("reserved word"))
            }
            _ => {
                self.advance();
                Ok(s)
            }
        }
    }

    fn labeled(&self) -> bool {
        self.tokens
            .get(self.pos + 1)
            .is_some_and(|t| t.text == ":")
    }

    fn arguments(&mut self, close: &str) -> Result<(), Error> {
        if self.take(close) {
            return Ok(());
        }
        let mut labels = HashSet::new();
        loop {
            if close == ")" && self.labeled() {
                let offset = self.token().start;
                if !labels.insert(self.name()?) {
                    return Err(at(self.source, offset, "duplicate argument"));
                }
                self.advance(); // colon
            }
            self.expression()?;
            if self.take(close) {
                return Ok(());
            }
            self.need(",", "expected comma or closing delimiter")?;
            if self.take(close) {
                return Ok(());
            }
        }
    }

    fn operand(&mut self) -> Result<(), Error> {
        if matches!(self.peek(), "+" | "-") {
            self.advance();
        }
        if self.peek().starts_with(digit) {
            self.advance();
        } else if self.take("(") {
            self.expression()?;
            self.need(")", "expected ')'")?;
        } else if self.take("[") {
            self.arguments("]")?;
        } else {
            self.name()?;
            if self.take("(") {
                self.arguments(")")?;
            }
        }
        while self.take(".") {
            self.name()?;
        }
        Ok(())
    }

    // Recognize operator placement only. Infix chains do not grow the call stack.
    fn expression(&mut self) -> Result<(), Error> {
        self.operand()?;
        while matches!(
            self.peek(),
            "+" | "-" | "*" | "/" | "<" | ">" | "<=" | ">=" | "==" | "!="
        ) {
            self.advance();
            self.operand()?;
        }
        Ok(())
    }

    fn feature_id(&mut self) -> Result<u64, Error> {
        self.need("id", "expected id after '@'")?;
        self.need("(", "expected '(' after id")?;
        let id = self
            .peek()
            .parse::<u64>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| self.error("expected positive integer id"))?;
        self.advance();
        self.need(")", "expected ')' after id")?;
        Ok(id)
    }

    fn item(&mut self) -> Result<Item, Error> {
        let mut id = None;
        let kind = if self.take("param") {
            Kind::Param
        } else if self.take("let") {
            Kind::Let
        } else if self.take("require") {
            Kind::Require
        } else {
            if self.take("@") {
                id = Some(self.feature_id()?);
            }
            Kind::Feature
        };
        let name = if kind != Kind::Require {
            let name = self.name()?;
            self.need("=", "expected '=' after name")?;
            name
        } else if self.labeled() {
            let name = self.name()?;
            self.advance();
            name
        } else {
            ""
        };
        let start = self.token().start;
        self.expression()?;
        let rhs = start..self.end;
        if !self.take(";") && !matches!(self.peek(), "\n" | "}") {
            return Err(self.error("expected statement boundary"));
        }
        self.lines();
        Ok(Item {
            kind,
            name: name.into(),
            rhs,
            id,
        })
    }

    fn document(mut self) -> Result<Document, Error> {
        self.lines();
        self.need("solidscript", "expected solidscript header")?;
        self.need("1", "expected version 1")?;
        self.take(";");
        self.need("\n", "expected newline after version")?;
        self.lines();
        self.need("part", "expected part")?;
        let name = self.name()?.to_owned();
        self.need("{", "expected '{'")?;
        self.lines();
        let mut names = HashSet::new();
        let mut ids = HashSet::new();
        let mut items = Vec::new();
        while !self.take("}") {
            if self.peek().is_empty() {
                return Err(self.error("expected '}'"));
            }
            let offset = self.token().start;
            let item = self.item()?;
            if !item.name.is_empty() && !names.insert(item.name.clone()) {
                return Err(at(self.source, offset, "duplicate name"));
            }
            if item.id.is_some_and(|id| !ids.insert(id)) {
                return Err(at(self.source, offset, "duplicate id"));
            }
            items.push(item);
        }
        self.take(";");
        self.lines();
        if !self.peek().is_empty() {
            return Err(self.error("unexpected text after part"));
        }
        Ok(Document { name, items })
    }
}

/// Parse one part, limited to 1 MiB of source and 64 nested delimiters.
pub fn parse(source: &str) -> Result<Document, Error> {
    if source.len() > MAX_BYTES {
        return Err(at(source, 0, "source exceeds 1 MiB"));
    }
    Parser {
        source,
        tokens: lex(source)?,
        pos: 0,
        end: 0,
    }
    .document()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(body: &str) -> String {
        format!("solidscript 1\npart Rail {{\n{body}\n}}")
    }

    #[test]
    fn ranges_preserve_original_bytes() -> Result<(), Error> {
        let call = "hole(stock.top, // Ø\r\n at: linear(count: qty, center: [0mm, 0mm]))";
        let src = format!(
            "// 日本語\r\nsolidscript 1\r\npart Rail {{\r\n\
             param span = -120.5 mm  ; // length\r\n\
             let half = span / 2\r\n\
             stock = box(span, 36mm, 8mm)\r\n\
             @id(20) ports = {call}   // holes\r\n\
             require land: edge_margin(ports, stock) >= 7mm\r\n\
             require span != 0mm\r\n}}"
        );
        let doc = parse(&src)?;
        assert_eq!(doc.name, "Rail");
        let actual: Vec<_> = doc
            .items
            .iter()
            .map(|item| {
                (
                    item.kind,
                    item.name.as_str(),
                    item.id,
                    &src[item.rhs.clone()],
                )
            })
            .collect();
        assert_eq!(
            actual,
            [
                (Kind::Param, "span", None, "-120.5 mm"),
                (Kind::Let, "half", None, "span / 2"),
                (Kind::Feature, "stock", None, "box(span, 36mm, 8mm)"),
                (Kind::Feature, "ports", Some(20), call),
                (Kind::Require, "land", None, "edge_margin(ports, stock) >= 7mm"),
                (Kind::Require, "", None, "span != 0mm"),
            ]
        );
        Ok(())
    }

    #[test]
    fn quantities() {
        assert_eq!(split_quantity("+1.2E-5  kg"), Some(("+1.2E-5", "kg")));
        assert_eq!(split_quantity("-3"), Some(("-3", "")));
        for bad in ["", "1.", "e2", "1e-", "2mile", "1+2", "0mm ", " 3", "NaN"] {
            assert_eq!(split_quantity(bad), None, "{bad}");
        }
    }

    #[test]
    fn rejects_invalid_structure() {
        for body in [
            "param a = 1; let a = 2",
            "@id(1) a = f(); @id(01) b = f()",
            "@id(0) a = f()",
            "@id(18446744073709551616) a = f()",
            "a = f(a: 1, a: 2)",
            "param a = 2yd",
            "param a = 1 +",
            "let b = [a, 2)",
            "require label:",
            "x = a = 2",
            "for i in items {}",
            "fn f() {}",
            "x = while()",
            "a = f(,)",
            "} part Other {",
        ] {
            assert!(parse(&part(body)).is_err(), "{body}");
        }
        assert!(parse("solidscript 2\npart Rail {}").is_err());
        assert!(parse("solidscript 1\npart Rail {").is_err());
        let error = parse(&part("x = α")).unwrap_err();
        assert_eq!((error.line, error.column), (3, 5));
    }

    #[test]
    fn input_limits() {
        let nested = |n| part(&format!("x = {}1{}", "f(".repeat(n), ")".repeat(n)));
        assert!(parse(&nested(64)).is_ok());
        assert!(parse(&nested(65)).is_err());
        let mut src = part("");
        src.push_str(&" ".repeat(MAX_BYTES - src.len()));
        assert!(parse(&src).is_ok());
        src.push(' ');
        assert!(parse(&src).is_err());
    }
}
