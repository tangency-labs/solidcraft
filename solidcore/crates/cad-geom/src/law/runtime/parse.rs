//! Infix parser. Each group, function or unary minus consumes one of
//! 24 levels. Binary chains iterate at each of two precedence levels.

use super::{Error, MAX_NODES, Reason};

#[derive(Debug, Clone, Copy)]
pub(super) struct Node {
    pub offset: usize,
    pub op: Op,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Op {
    Num(f64),
    Var(usize),
    Add(usize, usize),
    Sub(usize, usize),
    Mul(usize, usize),
    Neg(usize),
    Sin(usize),
    Cos(usize),
    Ln(usize),
    Exp(usize),
    Sqrt(usize),
}

pub(super) fn function(name: &[u8]) -> Option<fn(usize) -> Op> {
    match name {
        b"sin" => Some(Op::Sin),
        b"cos" => Some(Op::Cos),
        b"ln" => Some(Op::Ln),
        b"exp" => Some(Op::Exp),
        b"sqrt" => Some(Op::Sqrt),
        _ => None,
    }
}

fn first(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}
fn rest(b: u8) -> bool {
    first(b) || b.is_ascii_digit()
}

pub(super) fn identifier(s: &str) -> bool {
    s.len() <= 1024 && s.bytes().next().is_some_and(first) && s.bytes().all(rest)
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
    tokens: usize,
    names: &'a [&'a str],
    code: Vec<Node>,
}

pub(super) fn compile(source: &str, names: &[&str], component: usize) -> Result<Vec<Node>, Error> {
    let mut p = Parser {
        bytes: source.as_bytes(),
        pos: 0,
        tokens: 0,
        names,
        code: Vec::new(),
    };
    if source.len() > 1024 {
        return Err(Error::Expression {
            component,
            offset: 1024,
            reason: Reason::Limit,
        });
    }
    p.sum(0).map_err(|reason| Error::Expression {
        component,
        offset: p.pos,
        reason,
    })?;
    if p.peek().is_some() {
        return Err(Error::Expression {
            component,
            offset: p.pos,
            reason: Reason::Trailing,
        });
    }
    Ok(p.code)
}

impl Parser<'_> {
    fn byte(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }
    fn peek(&mut self) -> Option<u8> {
        while self.byte().is_some_and(|b| b.is_ascii_whitespace()) {
            self.pos += 1;
        }
        self.byte()
    }
    fn take(&mut self) -> Result<usize, Reason> {
        if self.tokens >= 256 {
            return Err(Reason::Limit);
        }
        self.tokens += 1;
        let at = self.pos;
        self.pos += 1;
        Ok(at)
    }
    fn emit(&mut self, offset: usize, op: Op) -> Result<usize, Reason> {
        let i = self.code.len();
        if i >= MAX_NODES {
            return Err(Reason::Limit);
        }
        self.code.push(Node { offset, op });
        Ok(i)
    }
    fn sum(&mut self, depth: usize) -> Result<usize, Reason> {
        let mut a = self.product(depth)?;
        while let Some(b @ (b'+' | b'-')) = self.peek() {
            let offset = self.take()?;
            let rhs = self.product(depth)?;
            a = self.emit(
                offset,
                if b == b'+' {
                    Op::Add(a, rhs)
                } else {
                    Op::Sub(a, rhs)
                },
            )?;
        }
        Ok(a)
    }
    fn product(&mut self, depth: usize) -> Result<usize, Reason> {
        let mut a = self.atom(depth)?;
        while self.peek() == Some(b'*') {
            let offset = self.take()?;
            let rhs = self.atom(depth)?;
            a = self.emit(offset, Op::Mul(a, rhs))?;
        }
        Ok(a)
    }
    fn group(&mut self, depth: usize) -> Result<usize, Reason> {
        let a = self.sum(depth + 1)?;
        if self.peek() != Some(b')') {
            return Err(Reason::Close);
        }
        self.take()?;
        Ok(a)
    }
    fn atom(&mut self, depth: usize) -> Result<usize, Reason> {
        if depth > 24 {
            return Err(Reason::Limit);
        }
        let b = self.peek().ok_or(Reason::Operand)?;
        if !first(b) && !b.is_ascii_digit() && !matches!(b, b'.' | b'-' | b'(') {
            return Err(Reason::Operand);
        }
        let start = self.take()?;
        let op = if b == b'(' {
            return self.group(depth);
        } else if b == b'-' {
            Op::Neg(self.atom(depth + 1)?)
        } else if first(b) {
            while self.byte().is_some_and(rest) {
                self.pos += 1;
            }
            let word = self.bytes.get(start..self.pos).ok_or(Reason::Name)?;
            if let Some(i) = self.names.iter().position(|name| name.as_bytes() == word) {
                Op::Var(i)
            } else {
                let Some(op) = function(word) else {
                    self.pos = start;
                    return Err(Reason::Name);
                };
                if self.peek() != Some(b'(') {
                    return Err(Reason::Open);
                }
                self.take()?;
                op(self.group(depth)?)
            }
        } else {
            while matches!(self.byte(), Some(b'0'..=b'9' | b'.')) {
                self.pos += 1;
            }
            let literal = self
                .bytes
                .get(start..self.pos)
                .and_then(|s| std::str::from_utf8(s).ok());
            let Some(x) = literal
                .and_then(|s| s.parse::<f64>().ok())
                .filter(|x| x.is_finite())
            else {
                self.pos = start;
                return Err(Reason::Literal);
            };
            Op::Num(x)
        };
        self.emit(start, op)
    }
}
