//! Children precede parents in the arena. Long operator and member chains
//! therefore need neither recursive ownership nor recursive destruction.
use super::{Error, Parser, at, digit, word_char};
use std::collections::HashSet;
use std::ops::Range;

pub type ExprId = usize;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expr {
    pub span: Range<usize>,
    pub kind: ExprKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExprKind {
    Number,
    String,
    Boolean,
    Name,
    List(Vec<ExprId>),
    Group(ExprId),
    Unary { op: String, operand: ExprId },
    Binary { left: ExprId, op: String, right: ExprId },
    Call { callee: ExprId, args: Vec<Argument> },
    Member { base: ExprId, member: String },
    Index { base: ExprId, index: ExprId },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Argument {
    pub label: Option<String>,
    /// Exact keyword argument name, excluding the colon and adjacent trivia.
    pub label_span: Option<Range<usize>>,
    pub value: ExprId,
}

const COMPARISON: u8 = 3;

fn precedence(op: &str) -> Option<u8> {
    match op {
        ".." => Some(1),
        "||" => Some(1),
        "&&" => Some(2),
        "==" | "!=" | "<" | "<=" | ">" | ">=" => Some(COMPARISON),
        "+" | "-" => Some(4),
        "*" | "/" | "%" | "&" => Some(5),
        _ => None,
    }
}

impl<'a> Parser<'a> {
    fn node(&mut self, start: usize, kind: ExprKind) -> ExprId {
        let id = self.expressions.len();
        self.expressions.push(Expr { span: start..self.end, kind });
        id
    }

    pub(super) fn string_value(&mut self) -> ExprId {
        let start = self.token().start;
        self.advance();
        self.node(start, ExprKind::String)
    }

    pub(super) fn name_value(&mut self) -> ExprId {
        let start = self.token().start;
        self.advance();
        self.node(start, ExprKind::Name)
    }

    pub(super) fn expression(&mut self) -> Result<ExprId, Error> {
        self.binary(1)
    }

    // Recursion within a chain always moves to a strictly higher precedence.
    fn binary(&mut self, minimum: u8) -> Result<ExprId, Error> {
        let start = self.token().start;
        let mut left = self.prefix()?;
        let mut compared = false;
        let mut ranged = false;
        while let Some(level) = precedence(self.peek()) {
            if level < minimum {
                break;
            }
            if self.peek() == ".." {
                if ranged {
                    return Err(self.error("a range has two endpoints"));
                }
                ranged = true;
            }
            if level == COMPARISON && compared {
                return Err(self.error("use && between separate comparisons"));
            }
            compared = level == COMPARISON;
            let op = self.peek().to_owned();
            self.advance();
            let right = self.binary(level + 1)?;
            left = self.node(start, ExprKind::Binary { left, op, right });
        }
        Ok(left)
    }

    fn prefix(&mut self) -> Result<ExprId, Error> {
        if !(matches!(self.peek(), "+" | "-" | "!") || self.pd && self.peek() == "~") {
            return self.postfix();
        }
        let start = self.token().start;
        let op = self.peek().to_owned();
        self.advance();
        let operand = if op == "~" && matches!(self.peek(), "+" | "-") { self.prefix()? } else { self.postfix()? };
        Ok(self.node(start, ExprKind::Unary { op, operand }))
    }

    fn postfix(&mut self) -> Result<ExprId, Error> {
        let start = self.token().start;
        let kind = self.primary()?;
        let mut callable = matches!(kind, ExprKind::Name);
        let mut base = self.node(start, kind);
        loop {
            let kind = if self.take(".") {
                callable |= self.pd;
                let member = self.context_name()?.to_owned();
                ExprKind::Member { base, member }
            } else if self.take("[") {
                callable = false;
                let index = self.expression()?;
                self.need("]", "expected ']' after index")?;
                ExprKind::Index { base, index }
            } else if callable && self.take("(") {
                callable = false;
                let args = self.call_args()?;
                ExprKind::Call { callee: base, args }
            } else {
                return Ok(base);
            };
            base = self.node(start, kind);
        }
    }

    fn primary(&mut self) -> Result<ExprKind, Error> {
        if self.take("(") {
            let value = self.expression()?;
            self.need(")", "expected ')'")?;
            return Ok(ExprKind::Group(value));
        }
        if self.take("[") {
            let mut values = Vec::new();
            while !self.take("]") {
                let start = self.token().start;
                let entry = self.expression()?;
                if self.pd && self.take(":") {
                    let right = self.expression()?;
                    values.push(self.node(start, ExprKind::Binary { left: entry, op: ":".into(), right }));
                } else {
                    values.push(entry);
                }
                if self.take("]") {
                    break;
                }
                self.need(",", "expected ',' or ']'")?;
            }
            return Ok(ExprKind::List(values));
        }
        let kind = match self.peek() {
            text if text.starts_with(digit) => ExprKind::Number,
            text if text.starts_with('"') => ExprKind::String,
            "true" | "false" => ExprKind::Boolean,
            "kernel" if self.tokens.get(self.pos + 1).is_some_and(|t| t.text == ".") => {
                return Err(self.error("kernel calls require a future procedure profile"));
            }
            "part" | "assembly" | "sketch" | "drawing" => {
                self.advance();
                if !matches!(self.peek(), "." | "(") {
                    return Err(self.error("expected namespace member or constructor"));
                }
                return Ok(ExprKind::Name);
            }
            _ => {
                self.name()?;
                return Ok(ExprKind::Name);
            }
        };
        self.advance();
        Ok(kind)
    }

    fn context_name(&mut self) -> Result<&'a str, Error> {
        let s = self.peek();
        if !s.starts_with(word_char) || s.starts_with(digit) {
            return Err(self.error("expected identifier"));
        }
        self.advance();
        Ok(s)
    }

    fn call_args(&mut self) -> Result<Vec<Argument>, Error> {
        let mut args = Vec::new();
        let mut labels = HashSet::new();
        while !self.take(")") {
            let (label, label_span) = if self.labeled() {
                let offset = self.token().start;
                let name = self.context_name()?;
                if !labels.insert(name) {
                    return Err(at(self.source, offset, "duplicate argument"));
                }
                let span = offset..self.end;
                self.advance();
                (Some(name.to_owned()), Some(span))
            } else if !labels.is_empty() {
                return Err(self.error("positional argument after named argument"));
            } else {
                (None, None)
            };
            let value = self.expression()?;
            args.push(Argument { label, label_span, value });
            if self.take(")") {
                break;
            }
            self.need(",", "expected ',' or ')'")?;
        }
        Ok(args)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse_file;

    fn source(value: &str) -> String {
        format!("solidscript 1\npart Rail {{\nlet result = {value}\n}}")
    }

    #[test]
    fn precedence_and_associativity() {
        let text = source("a - b - c * -d.x[0] >= e && f != g || false");
        let doc = parse_file(&text).unwrap();
        let spans: Vec<_> = doc
            .expressions
            .iter()
            .filter(|expr| matches!(expr.kind, ExprKind::Binary { .. } | ExprKind::Unary { .. }))
            .map(|expr| &text[expr.span.clone()])
            .collect();
        assert_eq!(
            spans,
            [
                "a - b",
                "-d.x[0]",
                "c * -d.x[0]",
                "a - b - c * -d.x[0]",
                "a - b - c * -d.x[0] >= e",
                "f != g",
                "a - b - c * -d.x[0] >= e && f != g",
                "a - b - c * -d.x[0] >= e && f != g || false",
            ]
        );
    }

    #[test]
    fn contextual_names_and_arguments() {
        let text = source(r#"sketch.line("A", part: true, for: [1, 2,])[0].let"#);
        let doc = parse_file(&text).unwrap();
        let args = doc
            .expressions
            .iter()
            .find_map(|expr| match &expr.kind {
                ExprKind::Call { args, .. } => Some(args),
                _ => None,
            })
            .unwrap();
        assert_eq!(args[0].label, None);
        assert_eq!(args[1].label.as_deref(), Some("part"));
        assert_eq!(args[2].label.as_deref(), Some("for"));
    }

    #[test]
    fn invalid_expressions() {
        for value in ["f(x: 1, x: 2)", "f(a: 1, 2)", "f()()", "(f)()", "a[0]()", "a[]", "a < b == c", "!-x", "f(2: a)", "a.2"] {
            assert!(parse_file(&source(value)).is_err(), "{value}");
        }
    }

    #[test]
    fn long_flat_chain() {
        let text = source(&format!("{}1", "1+".repeat(10000)));
        assert_eq!(parse_file(&text).unwrap().expressions.len(), 20001);
    }
}
