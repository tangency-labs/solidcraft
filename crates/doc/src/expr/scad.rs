//! An expression written in OpenSCAD's language (#14193): lengths in millimetres, angles in
//! degrees, and the parameters it names as variables.
//!
//! The expression is read by the same grammar as [`super::Parser`], each part beside its value, so
//! a bare number takes the unit it has here (`width + 2` of a design in inches is
//! `width + 2 * 25.4`). What is written is worked out again as OpenSCAD would and has to give the
//! value the design has; anything else (a function OpenSCAD has no counterpart for, a rounding of
//! a remainder) is written as that value.

use super::{DocError, FOOT_MM, INCH_MM, Kind, MAX_ARGS, MAX_DEPTH, Result2, Tok, Value, add, call, is_length_unit, lex_spans, mul, pow, unit};
use cad_geom::det::DetMath;
use std::fmt::Write as _;

/// Degrees in a radian.
const DEGREES: f64 = 180.0 / std::f64::consts::PI;

/// An expression in OpenSCAD's language.
#[derive(Clone, Debug, PartialEq)]
pub enum Scad {
    Number(f64),
    /// A variable, with its value.
    Variable(String, f64),
    Minus(Box<Scad>),
    /// `+ - * /`, or a comparison: `<` and `>`, `l` for `<=`, `g` for `>=`, `=` and `!`.
    Binary(char, Box<Scad>, Box<Scad>),
    Call(&'static str, Vec<Scad>),
    /// `condition ? then : otherwise`.
    Choice(Box<[Scad; 3]>),
}

impl From<f64> for Scad {
    fn from(v: f64) -> Scad {
        Scad::Number(v)
    }
}

impl Scad {
    fn binary(op: char, a: Scad, b: Scad) -> Scad {
        match (op, &a, &b) {
            ('*', Scad::Number(x), _) if *x == 1.0 => b,
            ('*' | '/', _, Scad::Number(x)) if *x == 1.0 => a,
            ('+' | '-', _, Scad::Number(x)) if *x == 0.0 => a,
            ('+', Scad::Number(x), _) if *x == 0.0 => b,
            ('-', Scad::Number(x), _) if *x == 0.0 => b.negated(),
            // A step as deep as its plane is high ends at the plane below.
            ('-', ..) if a == b => Scad::Number(0.0),
            _ => Scad::Binary(op, Box::new(a), Box::new(b)),
        }
    }
    pub fn plus(self, b: impl Into<Scad>) -> Scad {
        Scad::binary('+', self, b.into())
    }
    pub fn less(self, b: impl Into<Scad>) -> Scad {
        Scad::binary('-', self, b.into())
    }
    pub fn times(self, b: impl Into<Scad>) -> Scad {
        Scad::binary('*', self, b.into())
    }
    pub fn over(self, b: impl Into<Scad>) -> Scad {
        Scad::binary('/', self, b.into())
    }
    /// Its negative, a number's or a double negative's written out.
    pub fn negated(self) -> Scad {
        match self {
            Scad::Number(v) => Scad::Number(-v),
            Scad::Minus(inner) => *inner,
            other => Scad::Minus(Box::new(other)),
        }
    }
    pub fn call(name: &'static str, arguments: Vec<Scad>) -> Scad {
        Scad::Call(name, arguments)
    }

    /// Whether it reads a variable, so that it follows the design's parameters.
    pub fn follows(&self) -> bool {
        match self {
            Scad::Number(_) => false,
            Scad::Variable(..) => true,
            Scad::Minus(a) => a.follows(),
            Scad::Binary(_, a, b) => a.follows() || b.follows(),
            Scad::Call(_, all) => all.iter().any(Scad::follows),
            Scad::Choice(all) => all.iter().any(Scad::follows),
        }
    }

    /// Its value as OpenSCAD works it out: angles in degrees, comparisons as 1 and 0.
    pub fn value(&self) -> f64 {
        match self {
            Scad::Number(v) | Scad::Variable(_, v) => *v,
            Scad::Minus(a) => -a.value(),
            Scad::Binary(op, a, b) => {
                let (x, y) = (a.value(), b.value());
                let truth = |yes: bool| if yes { 1.0 } else { 0.0 };
                match op {
                    '+' => x + y,
                    '-' => x - y,
                    '*' => x * y,
                    '/' => x / y,
                    '<' => truth(x < y),
                    '>' => truth(x > y),
                    'l' => truth(x <= y),
                    'g' => truth(x >= y),
                    '=' => truth(x == y),
                    '!' => truth(x != y),
                    _ => f64::NAN,
                }
            }
            Scad::Call(name, all) => {
                let v: Vec<f64> = all.iter().map(Scad::value).collect();
                match (*name, v.as_slice()) {
                    ("sin", [a]) => (a / DEGREES).det_sin(),
                    ("cos", [a]) => (a / DEGREES).det_cos(),
                    ("tan", [a]) => (a / DEGREES).det_tan(),
                    ("asin", [a]) => a.det_asin() * DEGREES,
                    ("acos", [a]) => a.det_acos() * DEGREES,
                    ("atan", [a]) => a.det_atan() * DEGREES,
                    ("atan2", [y, x]) => y.det_atan2(*x) * DEGREES,
                    ("sqrt", [a]) => a.sqrt(),
                    ("abs", [a]) => a.abs(),
                    ("sign", [a]) => {
                        if *a == 0.0 {
                            0.0
                        } else {
                            a.signum()
                        }
                    }
                    ("floor", [a]) => a.floor(),
                    ("ceil", [a]) => a.ceil(),
                    ("round", [a]) => a.round(),
                    ("exp", [a]) => a.det_exp(),
                    ("ln", [a]) => a.det_ln(),
                    ("log", [a]) => a.det_log10(),
                    ("pow", [a, b]) => a.det_powf(*b),
                    ("snapped", [a]) => snapped(*a),
                    ("to_one", [a]) => super::snap_to_one(*a),
                    ("remainder", [a, b]) => remainder(*a, *b),
                    ("slack", [a, b]) => 1e-9 * a.abs().max(b.abs()).max(1.0),
                    ("slack", [a, b, one]) => 1e-9 * a.abs().max(b.abs()).max(*one),
                    ("min", all) => all.iter().copied().fold(f64::INFINITY, f64::min),
                    ("max", all) => all.iter().copied().fold(f64::NEG_INFINITY, f64::max),
                    _ => f64::NAN,
                }
            }
            Scad::Choice(all) => {
                let [condition, then, otherwise] = all.as_ref();
                if condition.value() != 0.0 { then.value() } else { otherwise.value() }
            }
        }
    }

    /// How tightly it binds: a part that binds less than what it stands in gets parentheses.
    fn tightness(&self) -> u8 {
        match self {
            Scad::Choice(_) => 0,
            Scad::Binary('+' | '-', ..) => 2,
            Scad::Binary('*' | '/', ..) => 3,
            Scad::Binary(..) => 1,
            Scad::Minus(_) => 4,
            Scad::Number(v) if *v < 0.0 => 4,
            Scad::Number(_) | Scad::Variable(..) | Scad::Call(..) => 5,
        }
    }

    fn write(&self, out: &mut String, least: u8) {
        let wrap = self.tightness() < least;
        if wrap {
            out.push('(');
        }
        match self {
            Scad::Number(v) => {
                let _ = write!(out, "{}", literal(*v));
            }
            Scad::Variable(name, _) => out.push_str(name),
            Scad::Minus(a) => {
                out.push('-');
                a.write(out, 5);
            }
            Scad::Binary(op, a, b) => {
                let own = self.tightness();
                a.write(out, if own == 1 { 2 } else { own });
                out.push_str(match op {
                    'l' => " <= ",
                    'g' => " >= ",
                    '=' => " == ",
                    '!' => " != ",
                    '+' => " + ",
                    '-' => " - ",
                    '*' => " * ",
                    '/' => " / ",
                    '<' => " < ",
                    _ => " > ",
                });
                // What follows `-` or `/` keeps its parentheses, and so does a negative number.
                b.write(out, if matches!(op, '-' | '/') || b.tightness() == 4 { 5 } else { own + 1 });
            }
            Scad::Call(name, all) => {
                out.push_str(name);
                out.push('(');
                for (i, a) in all.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    a.write(out, 0);
                }
                out.push(')');
            }
            Scad::Choice(all) => {
                let [condition, then, otherwise] = all.as_ref();
                condition.write(out, 1);
                out.push_str(" ? ");
                then.write(out, 1);
                out.push_str(" : ");
                otherwise.write(out, 1);
            }
        }
        if wrap {
            out.push(')');
        }
    }
}

impl std::fmt::Display for Scad {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Scad::Number(v) = self {
            return f.write_str(&number(*v));
        }
        let mut out = String::new();
        self.write(&mut out, 0);
        f.write_str(&out)
    }
}

/// A number as short as it reads the same to a millionth of a thousandth, never `-0`.
pub fn number(v: f64) -> String {
    let near = (v * 1e9).round() / 1e9;
    let v = if near.is_finite() && v.abs() >= 1e-6 { near } else { v };
    let mut out = String::new();
    let _ = write!(out, "{}", if v == 0.0 { 0.0 } else { v });
    out
}

/// A number within an expression, which has to read back as the same number: `n * 0.9999999996`
/// rounded to nine places is `n * 1`, and floors to another whole number. Only the last digits a
/// change of unit leaves (`30 deg` is 29.999999999999996) go.
fn literal(v: f64) -> f64 {
    let short = format!("{v:.14e}").parse::<f64>().unwrap_or(v);
    let v = if (short - v).abs() <= 4.0 * f64::EPSILON * v.abs() { short } else { v };
    if v == 0.0 { 0.0 } else { v }
}

/// What the design's own functions do that OpenSCAD's do not, as functions of the file, each with
/// what it is for: rounding takes a number an ulp or two off a whole one as that whole number, `mod`
/// is never negative, and a comparison takes two values this close as equal. A function stands
/// after those that read it.
pub const FUNCTIONS: &[(&str, &str)] = &[
    (
        "remainder",
        "// What is left of a after whole steps of b, never negative: nothing where they fit but for rounding.\nfunction remainder(a, b) = abs(a / b) >= 1e12 ? rest(a, b) : snapped(a / b) == round(a / b) ? 0 : rest(a, b);",
    ),
    ("rest", "function rest(a, b) = a % b < 0 ? a % b + abs(b) : a % b;"),
    (
        "snapped",
        "// A number a rounding error away from a whole one, as that whole number.\nfunction snapped(x) = abs(x - round(x)) <= min(8.9e-16 * abs(round(x)), 0.125) ? round(x) : x;",
    ),
    (
        "to_one",
        "// A number a rounding error away from 1 or -1, as that one: past it asin and acos have no angle.\nfunction to_one(x) = abs(abs(x) - 1) <= 8.9e-16 ? sign(x) : x;",
    ),
    ("slack", "// How far apart two values may be and still count as equal.\nfunction slack(a, b, one = 1) = 1e-9 * max(abs(a), abs(b), one);"),
];

/// `snapped` of [`FUNCTIONS`], as [`call`] settles a number before it rounds it.
fn snapped(x: f64) -> f64 {
    let whole = x.round();
    if (x - whole).abs() <= (8.9e-16 * whole.abs()).min(0.125) { whole } else { x }
}

/// `remainder` of [`FUNCTIONS`], as [`call`] works out `mod`: past 1e12 the quotient has no fraction
/// left to judge, so the exact remainder stands.
fn remainder(a: f64, b: f64) -> f64 {
    let q = a / b;
    if q.abs() < 1e12 && snapped(q) == q.round() { 0.0 } else { a.rem_euclid(b) }
}

/// Whether two values are one value but for rounding.
fn same(a: f64, b: f64) -> bool {
    a.is_finite() && (a - b).abs() <= 1e-9 * a.abs().max(b.abs()).max(1.0)
}

/// `e` of kind `k` in OpenSCAD's language, `value` being what it comes to (millimetres, radians or
/// a number): a length in millimetres, an angle in degrees. `defaults` say what a bare number is,
/// and `lookup` gives a parameter's value and what to write for it. `value` as a number when the
/// expression cannot be written.
pub(crate) fn translated(e: &str, (k, value): (Kind, f64), defaults: super::Defaults, lookup: &dyn Fn(&str) -> Option<(Value, Scad)>) -> Scad {
    let plain = Scad::Number(if k == Kind::Angle { value * DEGREES } else { value });
    let read = || -> Result2<Scad> {
        let (toks, spans) = lex_spans(e)?.into_iter().map(|(t, a, b)| (t, (a, b))).unzip();
        let mut reader = Reader { toks, spans, pos: 0, depth: 0, lookup, defaults };
        let whole = reader.expr()?;
        if reader.pos < reader.toks.len() {
            return Err(unwritten());
        }
        Ok(if whole.is.unitless() && k != Kind::Unitless { whole.scaled(k, defaults).says } else { whole.says })
    };
    match read() {
        Ok(written) if written.follows() && same(written.value(), plain.value()) => written,
        _ => plain,
    }
}

fn unwritten() -> DocError {
    DocError::Expr("not written in OpenSCAD".into())
}

/// A value and what is written for it.
#[derive(Clone, Debug)]
struct Part {
    is: Value,
    says: Scad,
}

/// How much larger a value reads when its angles are in degrees.
fn in_degrees(v: &Value) -> f64 {
    match v.ang {
        0 => 1.0,
        1 => DEGREES,
        n => DEGREES.det_powf(f64::from(n)),
    }
}

impl Part {
    fn number(is: Value) -> Part {
        let says = Scad::Number(is.v * in_degrees(&is));
        Part { is, says }
    }
    /// A bare number read as a value of kind `k`.
    fn scaled(self, k: Kind, d: super::Defaults) -> Part {
        let is = Value::of_kind(k, self.is.v * d.scale(k));
        let factor = d.scale(k) * in_degrees(&is);
        let factor = if (factor - 1.0).abs() < 1e-12 { 1.0 } else { factor };
        Part { is, says: self.says.times(factor) }
    }
    /// It beside `other` in a sum or a comparison: a bare number takes the other's unit.
    fn beside(self, other: &Part, d: super::Defaults) -> Result2<Part> {
        if !self.is.unitless() || other.is.unitless() {
            return Ok(self);
        }
        match other.is.kind() {
            Some(k) => Ok(self.scaled(k, d)),
            // 0 is 0 in every unit; another number has no reading there.
            None if self.is.v == 0.0 => Ok(Part { is: Value { v: 0.0, ..other.is }, says: self.says }),
            None => Err(unwritten()),
        }
    }
}

/// [`super::Parser`]'s grammar, rule for rule.
struct Reader<'a> {
    toks: Vec<Tok>,
    spans: Vec<(usize, usize)>,
    pos: usize,
    depth: usize,
    lookup: &'a dyn Fn(&str) -> Option<(Value, Scad)>,
    defaults: super::Defaults,
}

impl Reader<'_> {
    fn op(&self, at: usize) -> Option<char> {
        match self.toks.get(at) {
            Some(Tok::Op(c)) => Some(*c),
            _ => None,
        }
    }
    fn deeper(&mut self) -> Result2<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH { Err(unwritten()) } else { Ok(()) }
    }
    fn expr(&mut self) -> Result2<Part> {
        self.deeper()?;
        let mut a = self.term()?;
        while let Some(c @ ('+' | '-')) = self.op(self.pos) {
            self.pos += 1;
            let b = self.term()?;
            let is = add(a.is, b.is, c == '-', self.defaults)?;
            let (x, y) = (a.clone().beside(&b, self.defaults)?, b.beside(&a, self.defaults)?);
            a = Part { is, says: Scad::binary(c, x.says, y.says) };
        }
        self.depth -= 1;
        Ok(a)
    }
    fn product(a: Part, b: Part, divided: bool) -> Result2<Part> {
        let is = mul(a.is, b.is, divided)?;
        Ok(Part { is, says: Scad::binary(if divided { '/' } else { '*' }, a.says, b.says) })
    }
    fn term(&mut self) -> Result2<Part> {
        let mut a = self.signed(true)?;
        loop {
            match self.toks.get(self.pos) {
                Some(Tok::Op(c @ ('*' | '/'))) => {
                    let divided = *c == '/';
                    self.pos += 1;
                    a = Self::product(a, self.signed(true)?, divided)?;
                }
                Some(Tok::Op('%')) => {
                    self.pos += 1;
                    let b = self.signed(true)?;
                    a = self.called("mod", vec![a, b])?;
                }
                Some(Tok::Id(_) | Tok::Num(_) | Tok::Op('(')) => a = Self::product(a, self.signed(true)?, false)?,
                _ => return Ok(a),
            }
        }
    }
    fn signed(&mut self, glue: bool) -> Result2<Part> {
        let Some(c @ ('+' | '-')) = self.op(self.pos) else { return self.power(glue) };
        self.pos += 1;
        self.deeper()?;
        let v = self.signed(glue)?;
        self.depth -= 1;
        Ok(if c == '-' { Part { is: Value { v: -v.is.v, ..v.is }, says: v.says.negated() } } else { v })
    }
    fn power(&mut self, glue: bool) -> Result2<Part> {
        let counted = matches!(self.toks.get(self.pos), Some(Tok::Num(_)));
        let at = self.pos;
        let mut base = self.atom()?;
        if glue && counted {
            if let (Some('/'), Some(Tok::Num(d))) = (self.op(self.pos), self.toks.get(self.pos + 1))
                && self.unit_at(self.pos + 2)
                && (!self.after_division(at) || self.closed_up(at, self.pos + 1))
            {
                let d = Part::number(Value::num(*d));
                self.pos += 2;
                base = Self::product(base, d, true)?;
            }
            if self.unit_at(self.pos) {
                let feet = matches!(self.toks.get(self.pos), Some(Tok::Id(id)) if is_length_unit(id, FOOT_MM));
                let u = self.power(false)?;
                let whole = Self::product(base, u, false)?;
                return if feet { self.with_inches(whole) } else { Ok(whole) };
            }
        }
        if self.op(self.pos) == Some('^') {
            self.pos += 1;
            self.deeper()?;
            let e = self.signed(false)?;
            self.depth -= 1;
            return Self::raised(base, e);
        }
        Ok(base)
    }
    fn raised(base: Part, e: Part) -> Result2<Part> {
        let is = pow(base.is, e.is)?;
        Ok(Part { is, says: Scad::call("pow", vec![base.says, e.says]) })
    }
    fn with_inches(&mut self, feet: Part) -> Result2<Part> {
        let start = self.pos;
        if feet.is.len != 1 || feet.is.ang != 0 || !matches!(self.toks.get(start), Some(Tok::Num(_))) {
            return Ok(feet);
        }
        let fraction = self.op(start + 1) == Some('/') && matches!(self.toks.get(start + 2), Some(Tok::Num(_)));
        if !matches!(self.toks.get(start + if fraction { 3 } else { 1 }), Some(Tok::Id(id)) if is_length_unit(id, INCH_MM)) {
            return Ok(feet);
        }
        let inches = self.power(true)?;
        if inches.is.len != 1 || inches.is.ang != 0 {
            self.pos = start;
            return Ok(feet);
        }
        Ok(Part { is: Value { v: feet.is.v + inches.is.v, ..feet.is }, says: feet.says.plus(inches.says) })
    }
    fn after_division(&self, i: usize) -> bool {
        let signs = (0..i).rev().take_while(|&k| matches!(self.op(k), Some('+' | '-'))).count();
        (i - signs).checked_sub(1).is_some_and(|k| self.op(k) == Some('/'))
    }
    fn closed_up(&self, a: usize, b: usize) -> bool {
        (a..b).all(|i| matches!((self.spans.get(i), self.spans.get(i + 1)), (Some(x), Some(y)) if x.1 == y.0))
    }
    fn unit_at(&self, i: usize) -> bool {
        matches!(self.toks.get(i), Some(Tok::Id(id)) if unit(id).is_some()) && self.op(i + 1) != Some('(')
    }
    fn atom(&mut self) -> Result2<Part> {
        let first = self.toks.get(self.pos).cloned();
        self.pos += 1;
        match first {
            Some(Tok::Num(v)) => Ok(Part::number(Value::num(v))),
            Some(Tok::Op('(')) => {
                let v = self.expr()?;
                self.pos += 1;
                if self.op(self.pos - 1) == Some(')') { Ok(v) } else { Err(unwritten()) }
            }
            Some(Tok::Id(id)) if self.op(self.pos) == Some('(') => {
                self.pos += 1;
                let mut arguments = Vec::new();
                if self.op(self.pos) == Some(')') {
                    self.pos += 1;
                    return Err(unwritten());
                }
                loop {
                    if arguments.len() >= MAX_ARGS {
                        return Err(unwritten());
                    }
                    arguments.push(self.expr()?);
                    self.pos += 1;
                    match self.op(self.pos - 1) {
                        Some(',') => {}
                        Some(')') => break,
                        _ => return Err(unwritten()),
                    }
                }
                self.called(&id, arguments)
            }
            // A point's coordinate (`p1.x`): only its value is known here.
            Some(Tok::Id(_)) if self.op(self.pos) == Some('.') => Err(unwritten()),
            Some(Tok::Id(id)) => {
                if matches!(id.as_str(), "pi" | "PI") {
                    let pi = std::f64::consts::PI;
                    return Ok(Part { is: Value::num(pi), says: Scad::Variable("PI".into(), pi) });
                }
                if let Some(u) = unit(&id) {
                    return Ok(Part::number(u));
                }
                (self.lookup)(&id).map(|(is, says)| Part { is, says }).ok_or_else(unwritten)
            }
            _ => Err(unwritten()),
        }
    }
    /// A function of these arguments, with its value from [`call`].
    fn called(&self, name: &str, arguments: Vec<Part>) -> Result2<Part> {
        let d = self.defaults;
        let values: Vec<Value> = arguments.iter().map(|a| a.is).collect();
        let is = call(name, &values, d)?;
        // Arguments that are compared or added read a bare number in the others' unit.
        let measured = arguments.iter().find(|a| !a.is.unitless()).cloned();
        let alike = |a: Part| match &measured {
            Some(m) => a.beside(m, d),
            None => Ok(a),
        };
        let one = |arguments: Vec<Part>| <[Part; 1]>::try_from(arguments).map(|[a]| a).map_err(|_| unwritten());
        let two = |arguments: Vec<Part>| <[Part; 2]>::try_from(arguments).map_err(|_| unwritten());
        let says = match name {
            "sin" | "cos" | "tan" => {
                let a = one(arguments)?;
                let a = if a.is.unitless() { a.scaled(Kind::Angle, d) } else { a };
                Scad::call(["sin", "cos", "tan"].into_iter().find(|n| *n == name).unwrap_or("sin"), vec![a.says])
            }
            "asin" | "acos" => {
                let x = Scad::call("to_one", vec![one(arguments)?.says]);
                Scad::call(if name == "asin" { "asin" } else { "acos" }, vec![x])
            }
            "atan" | "sqrt" | "abs" | "sign" | "exp" | "ln" | "log" => {
                let known = ["atan", "sqrt", "abs", "sign", "exp", "ln", "log"];
                Scad::call(known.into_iter().find(|n| *n == name).unwrap_or("abs"), vec![one(arguments)?.says])
            }
            "log10" => Scad::call("log", vec![one(arguments)?.says]),
            "floor" | "ceil" | "round" | "trunc" => {
                let a = one(arguments)?;
                // Rounded in the value's own unit, as `call` rounds it.
                let unit = match a.is.kind() {
                    Some(k) => d.scale(k) * in_degrees(&a.is),
                    None => return Err(unwritten()),
                };
                let unit = if (unit - 1.0).abs() < 1e-12 { 1.0 } else { unit };
                let inner = a.says.over(unit);
                let inner = if name == "round" { inner } else { Scad::call("snapped", vec![inner]) };
                let whole = match name {
                    "trunc" => Scad::call("sign", vec![inner.clone()]).times(Scad::call("floor", vec![Scad::call("abs", vec![inner])])),
                    "floor" => Scad::call("floor", vec![inner]),
                    "ceil" => Scad::call("ceil", vec![inner]),
                    _ => Scad::call("round", vec![inner]),
                };
                whole.times(unit)
            }
            "min" | "max" => {
                let all = arguments.into_iter().map(|a| alike(a).map(|a| a.says)).collect::<Result2<Vec<_>>>()?;
                Scad::call(if name == "min" { "min" } else { "max" }, all)
            }
            "pow" => {
                let [a, b] = two(arguments)?;
                Scad::call("pow", vec![a.says, b.says])
            }
            "atan2" | "hypot" | "mod" | "lt" | "le" | "gt" | "ge" | "eq" | "ne" => {
                let [a, b] = two(arguments)?;
                let (a, b) = (alike(a)?, alike(b)?);
                // A radian, which the design's comparisons measure angles in, is 57 degrees here.
                let one = in_degrees(&a.is);
                let (a, b) = (a.says, b.says);
                match name {
                    "atan2" => Scad::call("atan2", vec![a, b]),
                    "hypot" => Scad::call("sqrt", vec![a.clone().times(a).plus(b.clone().times(b))]),
                    "mod" => Scad::call("remainder", vec![a, b]),
                    _ => {
                        let mut near = vec![a.clone(), b.clone()];
                        if one != 1.0 {
                            near.push(one.into());
                        }
                        let near = Scad::call("slack", near);
                        let (op, x, y) = match name {
                            "lt" => ('<', a, b.less(near)),
                            "le" => ('l', a, b.plus(near)),
                            "gt" => ('>', a, b.plus(near)),
                            "ge" => ('g', a, b.less(near)),
                            "eq" => ('l', Scad::call("abs", vec![a.less(b)]), near),
                            _ => ('>', Scad::call("abs", vec![a.less(b)]), near),
                        };
                        Scad::Choice(Box::new([Scad::binary(op, x, y), Scad::Number(1.0), Scad::Number(0.0)]))
                    }
                }
            }
            "if" => {
                let [condition, then, otherwise] = <[Part; 3]>::try_from(arguments).map_err(|_| unwritten())?;
                let (x, y) = (then.clone().beside(&otherwise, d)?, otherwise.beside(&then, d)?);
                // `lt(a, b)` as a condition is `a < b`, not `(a < b ? 1 : 0) != 0`.
                let condition = match condition.says {
                    Scad::Choice(all) if matches!(&*all, [Scad::Binary(..), Scad::Number(a), Scad::Number(b)] if *a == 1.0 && *b == 0.0) => {
                        let [test, _, _] = *all;
                        test
                    }
                    other => Scad::binary('!', other, Scad::Number(0.0)),
                };
                Scad::Choice(Box::new([condition, x.says, y.says]))
            }
            _ => return Err(unwritten()),
        };
        Ok(Part { is, says })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Defaults, eval_with_defaults};
    use super::*;

    fn known(name: &str) -> Option<Value> {
        Some(match name {
            "width" => Value::length(40.0),
            "wall" => Value::length(2.5),
            "lean" => Value::angle(30.0 / DEGREES),
            "n" => Value::num(5.0),
            _ => return None,
        })
    }

    /// `e` written out for a design whose bare lengths are `len` mm.
    fn written(e: &str, k: Kind, len: f64) -> String {
        let d = Defaults { len, ..Defaults::default() };
        let value = eval_with_defaults(e, &|n| known(n).ok_or_else(unwritten), d).and_then(|v| v.to_kind_in(k, d)).unwrap();
        let out = translated(e, (k, value), d, &|n| known(n).map(|v| (v, Scad::Variable(n.into(), v.v * in_degrees(&v)))));
        assert!(same(out.value(), if k == Kind::Angle { value * DEGREES } else { value }), "{e}: {out}");
        out.to_string()
    }

    /// Units, precedence, products written side by side and the functions come out as OpenSCAD
    /// writes them, and each gives the value the design has (checked in `written`).
    #[test]
    fn an_expression_is_written_as_openscad_reads_it() {
        for (e, k, says) in [
            ("width / 2 - wall", Kind::Length, "width / 2 - wall"),
            ("width - (wall + 1)", Kind::Length, "width - (wall + 1)"),
            ("2 wall + 1 in", Kind::Length, "2 * wall + 25.4"),
            ("-width * 0.5", Kind::Length, "-width * 0.5"),
            ("width - -2", Kind::Length, "width - (-2)"),
            ("(width - 1) / (n - 1)", Kind::Length, "(width - 1) / (n - 1)"),
            ("width / (2 * n)", Kind::Length, "width / (2 * n)"),
            ("wall * tan(lean)", Kind::Length, "wall * tan(lean)"),
            ("lean / 2 + 5", Kind::Angle, "lean / 2 + 5"),
            ("max(width / 10, 3)", Kind::Length, "max(width / 10, 3)"),
            ("floor(width / 7 mm)", Kind::Unitless, "floor(snapped(width / 7))"),
            ("if(gt(width, 30), wall, 1)", Kind::Length, "width > 30 + slack(width, 30) ? wall : 1"),
            ("hypot(width, wall)", Kind::Length, "sqrt(width * width + wall * wall)"),
            ("n ^ 2", Kind::Unitless, "pow(n, 2)"),
            ("pi * wall", Kind::Length, "PI * wall"),
        ] {
            assert_eq!(written(e, k, 1.0), says, "{e}");
        }
    }

    /// In a design in inches a bare number beside a length is in inches, alone in a product it is
    /// not, and rounding is to whole inches, as the design works them out.
    #[test]
    fn bare_numbers_keep_the_designs_unit() {
        assert_eq!(written("width + 2", Kind::Length, 25.4), "width + 2 * 25.4");
        assert_eq!(written("width * 2", Kind::Length, 25.4), "width * 2");
        assert_eq!(written("ceil(width)", Kind::Length, 25.4), "ceil(snapped(width / 25.4)) * 25.4");
        assert_eq!(written("n", Kind::Length, 25.4), "n * 25.4");
    }

    /// What is written goes on giving the design's values when a parameter changes: a factor just
    /// below 1 keeps its digits, a remainder by a negative number is not negative, and a comparison
    /// takes nearly equal values as equal. Each of these comes to another number, and so to no
    /// expression at all, when it is written with OpenSCAD's own operators.
    #[test]
    fn rounding_remainders_and_comparisons_work_as_in_the_design() {
        for (e, says) in [
            ("floor(n * 0.9999999996)", "floor(snapped(n * 0.9999999996))"),
            ("mod(n, -7)", "remainder(n, -7)"),
            ("mod(-n, 7)", "remainder(-n, 7)"),
            ("if(eq(n, 5.0000000001), 10, 20)", "abs(n - 5.0000000001) <= slack(n, 5.0000000001) ? 10 : 20"),
            ("if(ne(n, 5.0000000001), 10, 20)", "abs(n - 5.0000000001) > slack(n, 5.0000000001) ? 10 : 20"),
            ("if(lt(n, 5.0000000001), 10, 20)", "n < 5.0000000001 - slack(n, 5.0000000001) ? 10 : 20"),
            ("if(ge(n, 5.0000000001), 10, 20)", "n >= 5.0000000001 - slack(n, 5.0000000001) ? 10 : 20"),
            ("if(le(n, 4.9999999999), 10, 20)", "n <= 4.9999999999 + slack(n, 4.9999999999) ? 10 : 20"),
            ("if(gt(n, 4.9999999999), 10, 20)", "n > 4.9999999999 + slack(n, 4.9999999999) ? 10 : 20"),
            ("if(eq(lean, 30 deg), 1, 2)", "abs(lean - 30) <= slack(lean, 30, 57.2957795130823) ? 1 : 2"),
        ] {
            assert_eq!(written(e, Kind::Unitless, 1.0), says, "{e}");
        }
        for (e, says) in [("asin(n / 5)", "asin(to_one(n / 5))"), ("acos(n / 5)", "acos(to_one(n / 5))")] {
            assert_eq!(written(e, Kind::Angle, 1.0), says, "{e}");
        }
        // Three steps of 7 but for an ulp leave nothing, and a quotient past 1e12 its exact rest.
        let ulp_below = 21.0_f64.next_down();
        for (a, b) in [(ulp_below, 7.0), (-ulp_below, 7.0), (5.0, -7.0), (-5.0, 7.0), (7e12 + 3.0, 7.0), (0.0, 7.0)] {
            let doc = super::super::modulo(Value::num(a), Value::num(b), Defaults::default()).unwrap().v;
            assert_eq!(Scad::call("remainder", vec![a.into(), b.into()]).value(), doc, "{a} by {b}");
        }
        // Three inches over one inch is an ulp below 3.
        let inches = Scad::call("floor", vec![Scad::call("snapped", vec![Scad::Number((3.0 * 25.4) / 25.4)])]);
        assert_eq!(inches.value(), 3.0);
    }

    /// What OpenSCAD has no word for, and what names no parameter, is its value.
    #[test]
    fn what_cannot_be_written_is_its_value() {
        assert_eq!(written("sinh(n) * wall", Kind::Length, 1.0), number(2.5 * 5.0_f64.det_sinh()));
        assert_eq!(written("3 in + 2", Kind::Length, 1.0), "78.2");
        assert_eq!(written("mod(width, 7)", Kind::Length, 1.0), "remainder(width, 7)");
        assert_eq!(number(-0.0), "0");
        assert_eq!(number(0.1 + 0.2), "0.3");
    }
}
