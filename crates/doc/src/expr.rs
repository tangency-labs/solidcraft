//! Parameter expressions: `2 * width + 5 mm`, `angle / 2`, `sqrt(a^2 + b^2)`, `atan2(h; w)`.
//!
//! Values carry a simple dimension (powers of length, angle and mass; a volume is a length³ and an
//! area a length²). Lengths are millimetres, angles radians and masses grams internally. A
//! unit-less number added to a dimensioned value takes that value's unit: the parameter's own
//! unit when it has one (`width + 5` adds 5 in for an inch parameter, `load + 1` 1 kg for a
//! kilogram one), else in its kind's default unit: millimetres, degrees, kilograms, mm³ and mm².
//! A unit-less final result takes the expected unit (`2` for an inch parameter is 2 in).
//! Trigonometric functions take an angle; a unit-less argument is read as degrees.

use cad_geom::det::DetMath;
use std::collections::BTreeMap;

use crate::DocError;

pub mod scad;
mod spread;
pub use spread::Spread;

/// What reading an expression gives.
type Result2<T> = Result<T, DocError>;

const MAX_LEN: usize = 4096;
const MAX_DEPTH: usize = 64;
const MAX_ARGS: usize = 64;

/// An expression a feature holds, as the user wrote it (`2 * width + 5 mm`): kept as text and
/// evaluated with the design's parameters. It is saved as a plain string, and reads as one
/// (`&expr` is a `&str`); it changes only as a whole (`*expr = new.into()`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
#[serde(transparent)]
pub struct Expr(String);

impl Expr {
    pub fn new(s: impl Into<String>) -> Self {
        Expr(s.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

impl std::ops::Deref for Expr {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for Expr {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl From<String> for Expr {
    fn from(s: String) -> Self {
        Expr(s)
    }
}

impl From<&str> for Expr {
    fn from(s: &str) -> Self {
        Expr(s.to_string())
    }
}

impl From<&String> for Expr {
    fn from(s: &String) -> Self {
        Expr(s.clone())
    }
}

impl From<Expr> for String {
    fn from(e: Expr) -> Self {
        e.0
    }
}

impl std::fmt::Display for Expr {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl PartialEq<str> for Expr {
    fn eq(&self, other: &str) -> bool {
        self.0 == other
    }
}

impl PartialEq<&str> for Expr {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

impl PartialEq<Expr> for String {
    fn eq(&self, other: &Expr) -> bool {
        *self == other.0
    }
}

impl PartialEq<String> for Expr {
    fn eq(&self, other: &String) -> bool {
        &self.0 == other
    }
}

/// What an expression must evaluate to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Length,
    Angle,
    Unitless,
    Mass,
    Volume,
    Area,
}

impl Kind {
    /// Every kind there is.
    pub const ALL: [Kind; 6] = [Kind::Length, Kind::Angle, Kind::Unitless, Kind::Mass, Kind::Volume, Kind::Area];

    pub fn from_unit(u: &str) -> Kind {
        unit_info(u).map(|(k, _)| k).unwrap_or(Kind::Length)
    }
    /// The unit a new parameter of this kind gets (`mm`, `deg`, `kg`, `mm³`, `mm²` or none). A
    /// mass shows in kilograms, though it is worked out in grams.
    pub fn default_unit(self) -> &'static str {
        match self {
            Kind::Length => "mm",
            Kind::Angle => "deg",
            Kind::Unitless => "",
            Kind::Mass => "kg",
            Kind::Volume => "mm³",
            Kind::Area => "mm²",
        }
    }
    /// The powers of length, angle and mass of a value of this kind.
    fn dims(self) -> Dims {
        match self {
            Kind::Length => [1, 0, 0],
            Kind::Angle => [0, 1, 0],
            Kind::Unitless => [0, 0, 0],
            Kind::Mass => [0, 0, 1],
            Kind::Volume => [3, 0, 0],
            Kind::Area => [2, 0, 0],
        }
    }
    /// The kind of a value with these powers, if it is of one (a length times an angle is not).
    fn of_dims(dims: Dims) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.dims() == dims)
    }
}

/// Units a parameter or an expression may use: name, kind and size (mm, radians, grams, mm³ or
/// mm²). A unit's name can't be a parameter's, but an older design can have a parameter called a
/// new unit word: a change that adds words renames those as the design opens, with a format step
/// of its own that keeps its words (as `mass-volume-and-area-units.rs` does). Left out on purpose:
/// `l`, `L` and `t` (common names of a length or a thickness), powers in ASCII such as `m3` (an M3
/// screw; `cm^3` works) and `oz` (a mass or a volume?).
pub const UNITS: &[(&str, Kind, f64)] = &[
    ("mm", Kind::Length, 1.0),
    ("cm", Kind::Length, 10.0),
    ("m", Kind::Length, 1000.0),
    ("um", Kind::Length, 0.001),
    ("µm", Kind::Length, 0.001),
    ("in", Kind::Length, 25.4),
    ("inch", Kind::Length, 25.4),
    ("ft", Kind::Length, 304.8),
    ("yd", Kind::Length, 914.4),
    ("km", Kind::Length, 1_000_000.0),
    ("mil", Kind::Length, 0.0254),
    ("nm", Kind::Length, 1e-6),
    ("deg", Kind::Angle, std::f64::consts::PI / 180.0),
    ("rad", Kind::Angle, 1.0),
    ("g", Kind::Mass, 1.0),
    ("kg", Kind::Mass, 1000.0),
    ("lb", Kind::Mass, 453.592_37),
    ("ml", Kind::Volume, 1000.0),
    ("mm³", Kind::Volume, 1.0),
    ("cm³", Kind::Volume, 1000.0),
    ("m³", Kind::Volume, 1e9),
    ("in³", Kind::Volume, 16_387.064),
    ("ft³", Kind::Volume, 28_316_846.592),
    ("mm²", Kind::Area, 1.0),
    ("cm²", Kind::Area, 100.0),
    ("m²", Kind::Area, 1e6),
    ("in²", Kind::Area, 645.16),
    ("ft²", Kind::Area, 92_903.04),
];

/// Functions an expression may call (name, signature) — for autocomplete and help.
pub const FUNCTIONS: &[(&str, &str)] = &[
    ("sin", "sin(angle)"),
    ("cos", "cos(angle)"),
    ("tan", "tan(angle)"),
    ("asin", "asin(x) → angle"),
    ("acos", "acos(x) → angle"),
    ("atan", "atan(x) → angle"),
    ("atan2", "atan2(y, x) → angle"),
    ("sqrt", "sqrt(x)"),
    ("abs", "abs(x)"),
    ("min", "min(a, b, …)"),
    ("max", "max(a, b, …)"),
    ("floor", "floor(x)"),
    ("ceil", "ceil(x)"),
    ("round", "round(x)"),
    ("if", "if(condition, then, else): `then` when the condition is not 0 (both branches are evaluated)"),
    ("lt", "lt(a, b): 1 when a < b, else 0 (same units)"),
    ("le", "le(a, b): 1 when a <= b, else 0"),
    ("gt", "gt(a, b): 1 when a > b, else 0"),
    ("ge", "ge(a, b): 1 when a >= b, else 0"),
    ("eq", "eq(a, b): 1 when a equals b (relative tolerance 1e-9), else 0"),
    ("ne", "ne(a, b): 1 when a differs from b, else 0"),
    ("exp", "exp(x)"),
    ("sinh", "sinh(x)"),
    ("cosh", "cosh(x)"),
    ("tanh", "tanh(x)"),
    ("asinh", "asinh(x)"),
    ("acosh", "acosh(x), x ≥ 1"),
    ("atanh", "atanh(x), −1 < x < 1"),
    ("ln", "ln(x)"),
    ("log", "log(x) (base 10)"),
    ("log10", "log10(x)"),
    ("sign", "sign(x)"),
    ("hypot", "hypot(a, b)"),
    ("pow", "pow(x, n)"),
    ("trunc", "trunc(x)"),
    ("mod", "mod(a, b)"),
];

/// Constants an expression may use.
pub const CONSTANTS: &[&str] = &["pi", "PI"];

/// Kind and size (mm, radians, grams, mm³ or mm² per unit) of a parameter's unit; empty means
/// unit-less.
pub fn unit_info(u: &str) -> Option<(Kind, f64)> {
    match u.trim() {
        "" | "none" | "unitless" => Some((Kind::Unitless, 1.0)),
        "°" | "degree" | "degrees" => Some((Kind::Angle, std::f64::consts::PI / 180.0)),
        t => {
            let t = canonical_unit(t);
            UNITS.iter().find(|(n, _, _)| *n == t).map(|(_, k, s)| (*k, *s))
        }
    }
}

/// The spelling `UNITS` lists a unit under. The micro prefix is typed as the micro sign (U+00B5,
/// what the Option key gives on a Mac) or as the Greek letter mu (U+03BC, what a Greek layout and
/// most text on the web use): both are a micrometre.
pub(crate) fn canonical_unit(name: &str) -> &str {
    if name == "\u{3bc}m" { "\u{b5}m" } else { name }
}

/// Why `u` can't be a parameter's unit (None = it is one), naming every unit [`UNITS`] has.
pub fn unit_problem(u: &str) -> Option<String> {
    if unit_info(u).is_some() {
        return None;
    }
    let names: Vec<&str> = UNITS.iter().map(|(name, _, _)| *name).collect();
    Some(format!("unknown unit `{u}` ({} or none)", names.join(", ")))
}

/// How unit-less numbers are read: by default in each kind's default unit (`Kind::default_unit`:
/// millimetres, degrees, kilograms, mm³ and mm²), so a bare number means what it shows as.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Defaults {
    /// Millimetres per unit-less length number.
    pub len: f64,
    /// Radians per unit-less angle number.
    pub ang: f64,
    /// Grams per unit-less mass number (1000 by default: kilograms).
    pub mass: f64,
    /// Cubic millimetres per unit-less volume number.
    pub vol: f64,
    /// Square millimetres per unit-less area number.
    pub area: f64,
}

impl Default for Defaults {
    fn default() -> Self {
        Defaults { len: 1.0, ang: std::f64::consts::PI / 180.0, mass: 1000.0, vol: 1.0, area: 1.0 }
    }
}

impl Defaults {
    /// Defaults for a parameter with this unit (`in` reads bare numbers as inches, `kg` as
    /// kilograms); the document's length unit covers lengths for the other kinds.
    pub fn for_unit(unit: &str, doc_len: f64) -> Defaults {
        // An area or a volume follows the length, as its square or cube.
        let mut d = Defaults { len: doc_len, area: doc_len * doc_len, vol: doc_len * doc_len * doc_len, ..Defaults::default() };
        match unit_info(unit) {
            Some((Kind::Length, s)) => d.len = s,
            Some((Kind::Angle, s)) => d.ang = s,
            Some((Kind::Mass, s)) => d.mass = s,
            Some((Kind::Volume, s)) => d.vol = s,
            Some((Kind::Area, s)) => d.area = s,
            _ => {}
        }
        d
    }
    /// The size of a unit-less number read as a value of kind `k`.
    fn scale(self, k: Kind) -> f64 {
        match k {
            Kind::Length => self.len,
            Kind::Angle => self.ang,
            Kind::Unitless => 1.0,
            Kind::Mass => self.mass,
            Kind::Volume => self.vol,
            Kind::Area => self.area,
        }
    }
}

/// A value's powers of length, angle and mass, in that order (`[-3, 0, 1]` is a density).
type Dims = [i8; 3];

/// The names of the powers, in [`Dims`] order.
const POWERS: [&str; 3] = ["length", "angle", "mass"];

/// A dimensioned value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Value {
    pub v: f64,
    pub len: i8,
    pub ang: i8,
    pub mass: i8,
}

impl Value {
    /// `x` (in mm, radians, grams, mm³ or mm²) as a value of kind `k`.
    pub fn of_kind(k: Kind, x: f64) -> Value {
        Value::with_dims(x, k.dims())
    }
    pub fn num(v: f64) -> Value {
        Value::of_kind(Kind::Unitless, v)
    }
    pub fn length(mm: f64) -> Value {
        Value::of_kind(Kind::Length, mm)
    }
    pub fn angle(rad: f64) -> Value {
        Value::of_kind(Kind::Angle, rad)
    }
    pub fn mass(g: f64) -> Value {
        Value::of_kind(Kind::Mass, g)
    }
    /// The value's powers. Units are compared through these alone, so a later power is one more
    /// field here.
    fn dims(&self) -> Dims {
        [self.len, self.ang, self.mass]
    }
    fn same_dims(&self, other: &Value) -> bool {
        self.dims() == other.dims()
    }
    /// A number with these powers.
    fn with_dims(v: f64, [len, ang, mass]: Dims) -> Value {
        Value { v, len, ang, mass }
    }
    pub fn unitless(&self) -> bool {
        self.dims() == [0; 3]
    }
    /// The value's kind, if it is a plain length, angle, mass, volume, area or number (a density
    /// is none of them).
    pub fn kind(&self) -> Option<Kind> {
        Kind::of_dims(self.dims())
    }
    /// Convert to the expected kind (mm, radians, grams, mm³ or mm²); unit-less numbers are read
    /// in the default units.
    pub fn to_kind(self, k: Kind) -> Result<f64, DocError> {
        self.to_kind_in(k, Defaults::default())
    }
    /// Convert to the expected kind, reading a unit-less result in the given defaults.
    pub fn to_kind_in(self, k: Kind, d: Defaults) -> Result<f64, DocError> {
        let out = if self.kind() == Some(k) {
            self.v
        } else if self.unitless() {
            self.v * d.scale(k)
        } else {
            let hint = if k == Kind::Unitless && self.dims() == Kind::Length.dims() {
                " (a count needs a unit-less value: divide by a length, e.g. `floor(L / (210 mm))`)"
            } else if k == Kind::Length && self.len > 1 && self.ang == 0 && self.mass == 0 {
                " (a length needs a 1D value: divide by a length, e.g. `(L * L) / (1 mm)`, or set the parameter's Unit to none in Parameters)"
            } else {
                ""
            };
            return Err(DocError::Expr(format!("expected {}, got {}{hint}", kind_word(k), self.describe())));
        };
        if out.is_finite() { Ok(out) } else { Err(DocError::Expr("result is not a finite number".into())) }
    }
    /// "a length", "an angle", "a value in length^-3·mass"…
    pub fn describe(&self) -> String {
        match self.kind() {
            Some(k) => kind_word(k).to_string(),
            None => {
                let pow = |name: &str, n: i8| match n {
                    0 => String::new(),
                    1 => name.to_string(),
                    _ => format!("{name}^{n}"),
                };
                let parts: Vec<String> = POWERS.into_iter().zip(self.dims()).map(|(name, n)| pow(name, n)).filter(|s| !s.is_empty()).collect();
                format!("a value in {}", parts.join("·"))
            }
        }
    }
}

pub(crate) fn kind_word(k: Kind) -> &'static str {
    match k {
        Kind::Length => "a length",
        Kind::Angle => "an angle",
        Kind::Unitless => "a unit-less number",
        Kind::Mass => "a mass",
        Kind::Volume => "a volume",
        Kind::Area => "an area",
    }
}

/// A number in the given unit (e.g. 50.8 mm in `in` is 2, 500 g in `kg` 0.5); a unit of another
/// kind than the value's, or an unknown one, leaves it as is.
pub fn value_in_unit(v: Value, unit: &str) -> f64 {
    match unit_info(unit) {
        Some((k, s)) if v.kind() == Some(k) && s != 0.0 => v.v / s,
        _ => v.v,
    }
}

/// The number a reply reports for a value: millimetres for a length, degrees for an angle,
/// grams for a mass, mm³ for a volume, mm² for an area, as-is for a unit-less or compound
/// value. One meaning of `value` in every reply (#10747).
pub fn reported_value(v: Value) -> f64 {
    match v.kind() {
        Some(Kind::Angle) => v.v.to_degrees(),
        _ => v.v,
    }
}

/// The number a person would read for `v`: the shortest decimal that reads back after
/// rounding off the last few bits (12 significant digits), so `30 deg` stored as
/// 29.999999999999996 reports 30 and `0.1 + 0.2` reports 0.3. Only what is *reported*
/// is rounded; stored values and evaluation keep full precision (#10747).
pub fn round_reported(v: f64) -> f64 {
    if !v.is_finite() {
        return v;
    }
    // `:.11e` keeps 12 significant digits; parsing back gives the f64 nearest that decimal,
    // which serializes as the shortest form that reads back to it.
    // `+ 0.0` turns a negative zero (`-0`, `0 * -3`, the negative of a zero parameter) into a plain zero, which a
    // reply would otherwise print as `-0.0`.
    format!("{v:.11e}").parse().unwrap_or(v) + 0.0
}

fn unit(name: &str) -> Option<Value> {
    let name = canonical_unit(name);
    UNITS.iter().find(|(n, _, _)| *n == name).map(|(_, k, s)| Value::of_kind(*k, *s))
}

const INCH_MM: f64 = 25.4;
const FOOT_MM: f64 = 304.8;

/// Whether `id` names a length unit of this size in millimetres, whatever its spelling (`in` and
/// `inch`).
fn is_length_unit(id: &str, mm: f64) -> bool {
    unit(id).is_some_and(|u| u.len == 1 && u.ang == 0 && u.v == mm)
}

fn is_constant(id: &str) -> bool {
    CONSTANTS.contains(&id)
}

/// What kind of word the expression language reserves `name` as: `unit`, `constant` or
/// `function` (None: free for a parameter).
pub fn reserved_kind(name: &str) -> Option<&'static str> {
    if unit(name).is_some() {
        Some("unit")
    } else if is_constant(name) {
        Some("constant")
    } else if FUNCTIONS.iter().any(|(f, _)| *f == name) {
        Some("function")
    } else {
        None
    }
}

/// Is this a name the expression language reserves (unit, constant or function)?
pub fn is_reserved(name: &str) -> bool {
    reserved_kind(name).is_some()
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Id(String),
    Op(char),
}

/// Tokens with their byte ranges in the source.
fn lex_spans(s: &str) -> Result<Vec<(Tok, usize, usize)>, DocError> {
    if s.len() > MAX_LEN {
        return Err(DocError::Expr("expression too long".into()));
    }
    // Each character as the grammar reads it ([`ascii_form`]), at its byte offset in `s`: the
    // spans still point into the text as typed.
    let cs: Vec<(usize, char)> = s.char_indices().map(|(b, c)| (b, ascii_form(c))).collect();
    let at = |i: usize| cs.get(i).map(|x| x.0).unwrap_or(s.len());
    let mut i = 0;
    let mut out = Vec::new();
    // Parentheses open at this point, innermost last, true for a function call's: a comma directly
    // in a call separates its arguments, and anywhere else can only be a decimal comma (#9408).
    let mut parens: Vec<bool> = Vec::new();
    // A single leading `=` marks the text as a formula (`=d3`, #4681) and is not part of it.
    if let Some(k) = cs.iter().position(|(_, c)| !c.is_whitespace())
        && cs.get(k).is_some_and(|(_, c)| *c == '=')
    {
        i = k + 1;
    }
    // A value typed as a definition, `name = expression` (#4071), is worth its expression: the
    // name is what it defines, not part of it (`Document::define_inline` stores it apart).
    if i == 0
        && definition(s).is_some()
        && let Some(eq) = s.find('=')
    {
        i = cs.iter().position(|(b, _)| *b > eq).unwrap_or(cs.len());
    }
    // So is one kept halved, `(name = expression) / 2` (a diameter kept as a radius, #34233):
    // the bytes from the name to its `=` are left out. And one kept as a factor ([`sized_definition`]).
    let named = halved_definition(s).or_else(|| sized_definition(s).map(|(name, rhs, _)| (name, rhs))).and_then(|_| {
        let open = s.len() - s.trim_start().len();
        let eq = s.get(open + 1..)?.find('=')? + open + 1;
        Some(open + 1..=eq)
    });
    while let Some(&(byte, c)) = cs.get(i) {
        if named.as_ref().is_some_and(|r| r.contains(&byte)) {
            i += 1;
            continue;
        }
        if c.is_whitespace() {
            i += 1;
        } else if c.is_ascii_digit() || c == '.' || leading_decimal_comma(&cs, i, in_call(&parens), out.last()) {
            let st = i;
            // A leading decimal comma (`,5` for 0,5, #2966) starts the number as `.5` would.
            let leading_comma = c == ',';
            if leading_comma {
                i += 1;
            }
            while cs.get(i).is_some_and(|(_, c)| c.is_ascii_digit() || *c == '.') {
                i += 1;
            }
            // A decimal comma (`2,5 mm`, as typed with a numeric keypad in many locales, #1347):
            // a comma between digits, in a number with no point, not directly in a function call
            // (there a comma separates arguments: `max(1,2)`).
            let digit = |k: usize| cs.get(k).is_some_and(|(_, c)| c.is_ascii_digit());
            let has_point = cs.get(st..i).is_some_and(|ds| ds.iter().any(|(_, c)| *c == '.'));
            if !in_call(&parens)
                && !leading_comma
                && !has_point
                && digit(i.wrapping_sub(1))
                && cs.get(i).is_some_and(|(_, c)| *c == ',')
                && digit(i + 1)
            {
                i += 1;
                while digit(i) {
                    i += 1;
                }
            }
            // Exponent: 1e-3 (but not `2em`).
            if cs.get(i).is_some_and(|(_, c)| *c == 'e' || *c == 'E') {
                let sign = cs.get(i + 1).is_some_and(|(_, c)| *c == '-' || *c == '+');
                let digit_at = if sign { i + 2 } else { i + 1 };
                if cs.get(digit_at).is_some_and(|(_, c)| c.is_ascii_digit()) {
                    i = digit_at;
                    while cs.get(i).is_some_and(|(_, c)| c.is_ascii_digit()) {
                        i += 1;
                    }
                }
            }
            let t: String = cs.get(st..i).map(|ds| ds.iter().map(|(_, c)| *c).collect()).unwrap_or_default();
            let v: f64 = t.replace(',', ".").parse().map_err(|_| DocError::Expr(format!("bad number `{t}`")))?;
            // A mixed number, as imperial sizes are written (`2 1/8"` is 2.125 in, #1802): a whole
            // number, then a proper fraction of whole numbers, is one value, not `2 × 1/8`.
            if t.chars().all(|c| c.is_ascii_digit())
                && let Some((fraction, end)) = mixed_fraction(&cs, i, in_call(&parens))
            {
                out.push((Tok::Num(v + fraction), at(st), at(end)));
                i = end;
                continue;
            }
            out.push((Tok::Num(v), at(st), at(i)));
        } else if c.is_alphabetic() || c == '_' || c == 'µ' {
            let st = i;
            while cs.get(i).is_some_and(|(_, c)| c.is_alphanumeric() || *c == '_') {
                i += 1;
            }
            // Only .x and .y select sketch coordinates. Keep those as member tokens
            // even outside sketches. A qualified parameter is one identifier and one
            // source span for lookup, dependency scans and reference rewrites.
            let first_end = i;
            let mut leaf = st;
            while cs.get(i).is_some_and(|(_, c)| *c == '.') && cs.get(i + 1).is_some_and(|(_, c)| c.is_alphabetic() || *c == '_') {
                i += 1;
                leaf = i;
                while cs.get(i).is_some_and(|(_, c)| c.is_alphanumeric() || *c == '_') {
                    i += 1;
                }
            }
            let id = |a, b| (Tok::Id(s.get(at(a)..at(b)).unwrap_or_default().to_string()), at(a), at(b));
            if leaf != st && matches!(s.get(at(leaf)..at(i)), Some("x" | "y")) {
                out.push(id(st, first_end));
                let mut dot = first_end;
                while dot < i {
                    out.push((Tok::Op('.'), at(dot), at(dot + 1)));
                    let start = dot + 1;
                    dot = start;
                    while dot < i && cs.get(dot).is_some_and(|(_, c)| *c != '.') {
                        dot += 1;
                    }
                    out.push(id(start, dot));
                }
            } else {
                out.push(id(st, i));
            }
        } else if c == '°' {
            out.push((Tok::Id("deg".into()), at(i), at(i + 1)));
            i += 1;
        } else if c == '"' || c == '″' {
            // Inch and foot marks (`1"`, `2'`, #1502), straight or as primes.
            out.push((Tok::Id("in".into()), at(i), at(i + 1)));
            i += 1;
        } else if c == '\'' || c == '′' {
            out.push((Tok::Id("ft".into()), at(i), at(i + 1)));
            i += 1;
        } else if c == '×' || c == '·' {
            out.push((Tok::Op('*'), at(i), at(i + 1)));
            i += 1;
        } else if c == '÷' {
            out.push((Tok::Op('/'), at(i), at(i + 1)));
            i += 1;
        } else if c == '−' {
            out.push((Tok::Op('-'), at(i), at(i + 1)));
            i += 1;
        } else if c == ';' {
            // Some CAD tools separate function arguments with `;` in some locales.
            out.push((Tok::Op(','), at(i), at(i + 1)));
            i += 1;
        } else if "+-*/^(),%".contains(c) {
            match c {
                '(' => parens.push(matches!(out.last(), Some((Tok::Id(_), _, _)))),
                ')' => {
                    parens.pop();
                }
                _ => {}
            }
            out.push((Tok::Op(c), at(i), at(i + 1)));
            i += 1;
        } else {
            // Comparisons are functions here, not operators: name them, or `if(n > 0, …)` reads
            // as if expressions could not choose at all.
            let equals = |k: usize| cs.get(k).is_some_and(|(_, d)| *d == '=');
            let compares = matches!(c, '<' | '>' | '!') || (c == '=' && (equals(i + 1) || i.checked_sub(1).is_some_and(equals)));
            let hint = if compares { COMPARE_HINT } else { "" };
            return Err(DocError::Expr(format!("unexpected `{c}`{hint}")));
        }
    }
    Ok(out)
}

/// Follows the refusal of a comparison operator (`<`, `>`, `!`, `==`).
const COMPARE_HINT: &str =
    ": compare with functions, gt(a, b), lt, ge, le, eq or ne (1 when true, else 0), and choose with if(condition, then, else)";

/// The ASCII character a full-width form stands for, as Japanese, Chinese and Korean input
/// methods type them (#25525): the digits, `.` and `,`, the operators `+ - * / ^ %`, the
/// parentheses, and the ideographic space. Any other character, letters included, stays as it
/// is, so names and units keep their rules (`５ ｍｍ` is no unit).
fn ascii_form(c: char) -> char {
    match c {
        // The full-width block mirrors ASCII 0xFEE0 higher.
        '\u{FF05}' | '\u{FF08}'..='\u{FF19}' | '\u{FF3E}' => char::from_u32(u32::from(c) - 0xFEE0).unwrap_or(c),
        '\u{3000}' => ' ',
        _ => c,
    }
}

/// Whether the innermost open parenthesis is a function call's.
fn in_call(parens: &[bool]) -> bool {
    parens.last() == Some(&true)
}

/// Whether the comma at `i` starts a number, as a leading decimal comma (`,5` for 0,5, #2966).
/// It must not be directly in a function call (`in_call`: there a comma separates arguments, as
/// for any decimal comma), be followed by a digit, and stand where an operand is expected: at the
/// start or right after `( + - * / ^`. A comma after a number, name, `)` or `%` keeps its meaning
/// (`2 ,5` and `1,5,3` stay errors).
fn leading_decimal_comma(cs: &[(usize, char)], i: usize, in_call: bool, prev: Option<&(Tok, usize, usize)>) -> bool {
    !in_call
        && cs.get(i).is_some_and(|(_, c)| *c == ',')
        && cs.get(i + 1).is_some_and(|(_, c)| c.is_ascii_digit())
        && match prev {
            None => true,
            Some((Tok::Op(op), _, _)) => "(+-*/^".contains(*op),
            Some(_) => false,
        }
}

/// The proper fraction of a mixed number whose whole part ends at `i`: spaces, digits, `/`,
/// digits, with nothing after them that would continue the number (`2 1/8.5`, `2 1/8e3`, a
/// decimal comma: `2 1/8,5`). Its value and where it ends. `in_call`: directly in a function call
/// there (a comma separates arguments: `max(2 1/8,1)`).
fn mixed_fraction(cs: &[(usize, char)], mut i: usize, in_call: bool) -> Option<(f64, usize)> {
    let digits = |from: usize| cs.get(from..).map_or(0, |rest| rest.iter().take_while(|(_, c)| c.is_ascii_digit()).count());
    let space = i;
    while cs.get(i).is_some_and(|(_, c)| *c == ' ' || *c == '\t') {
        i += 1;
    }
    let numerator = digits(i);
    if i == space || numerator == 0 || !cs.get(i + numerator).is_some_and(|(_, c)| *c == '/') {
        return None;
    }
    let denominator = digits(i + numerator + 1);
    let end = i + numerator + 1 + denominator;
    let next = |k: usize| cs.get(end + k).map(|(_, c)| *c);
    let continues = matches!(next(0), Some('.'))
        || (!in_call && matches!(next(0), Some(',')) && next(1).is_some_and(|c| c.is_ascii_digit()))
        || (matches!(next(0), Some('e' | 'E')) && next(1).is_some_and(|c| c.is_ascii_digit() || c == '-' || c == '+'));
    if denominator == 0 || continues {
        return None;
    }
    // Compared as digits, not as floats: long ones round to the same float (#1802 review).
    let digits_of = |from: usize, len: usize| -> Option<String> {
        let s: String = cs.get(from..from + len)?.iter().map(|(_, c)| *c).collect();
        Some(s.trim_start_matches('0').to_string())
    };
    let (n, d) = (digits_of(i, numerator)?, digits_of(i + numerator + 1, denominator)?);
    let proper = !d.is_empty() && (n.len(), n.as_str()) < (d.len(), d.as_str());
    let value = |t: &str| if t.is_empty() { Some(0.0) } else { t.parse::<f64>().ok() };
    if !proper {
        return None;
    }
    Some((value(&n)? / value(&d)?, end))
}

fn lex(s: &str) -> Result<Vec<Tok>, DocError> {
    Ok(lex_spans(s)?.into_iter().map(|(t, _, _)| t).collect())
}

/// Why `s`, as someone typed it, looks like a number with a thousands separator, naming what it
/// would be read as: a space inside the digits is a product, as `2 3` is 6 (`1 000` is 0, `2 500`
/// is 1000), and a second decimal mark starts a number to multiply by (`1,000.5` is 0.5).
///
/// Evaluating reads all of these as before, so that a saved design builds as it did. A command
/// refuses them where the value is given.
pub fn thousands_separator(s: &str) -> Option<String> {
    let toks = lex_spans(s).ok()?;
    let read = |a: usize, b: usize| -> String { s.get(a..b).unwrap_or_default().chars().map(ascii_form).collect() };
    toks.windows(2).find_map(|pair| {
        let [(Tok::Num(before), ps, pe), (Tok::Num(_), st, en)] = pair else { return None };
        let second = read(*st, *en);
        if pe == st && second.starts_with('.') {
            let run: String = s.get(*ps..)?.chars().take_while(|c| matches!(ascii_form(*c), '0'..='9' | '.' | ',')).collect();
            return Some(format!("bad number `{run}`: a number has one decimal mark, and no thousands separator"));
        }
        if !s.get(*pe..*st).is_some_and(|gap| !gap.is_empty() && gap.chars().all(char::is_whitespace)) {
            return None;
        }
        let digits = |t: &str| t.chars().take_while(char::is_ascii_digit).count();
        let first = read(*ps, *pe);
        let group = second.split(char::is_whitespace).next().unwrap_or_default();
        if !(1..=3).contains(&first.len()) || digits(&first) != first.len() || digits(group) != 3 {
            return None;
        }
        let prev = s.get(*ps..*pe)?;
        let by: f64 = group.replace(',', ".").parse().ok()?;
        Some(format!(
            "`{prev} {group}` multiplies {prev} by {group} ({}); for {prev}{group} write the digits without a space, and use `*` to multiply",
            before * by
        ))
    })
}

/// Is the identifier token at `i` a function's name, called (followed by `(`)?
fn is_call(toks: &[Tok], i: usize) -> bool {
    matches!(toks.get(i + 1), Some(Tok::Op('(')))
}

/// Is the identifier token at `i` a reference to a parameter (not a call, unit or constant)?
fn is_reference(toks: &[Tok], i: usize, id: &str) -> bool {
    !is_call(toks, i) && unit(id).is_none() && !is_constant(id) && !is_member_part(toks, i)
}

/// Is the identifier token at `i` part of a name with dots (a point's coordinate, `p1.x`)?
/// Such a name is never a parameter's.
fn is_member_part(toks: &[Tok], i: usize) -> bool {
    matches!(toks.get(i + 1), Some(Tok::Op('.'))) || matches!(i.checked_sub(1).and_then(|k| toks.get(k)), Some(Tok::Op('.')))
}

/// Identifiers an expression refers to (excluding units, constants and functions).
pub fn references(s: &str) -> Vec<String> {
    // Every evaluation fingerprints every feature by the parameters its expressions name, so the
    // same short expressions are asked about on every command: the answers are kept (per thread,
    // bounded) instead of being lexed again.
    thread_local! {
        static SEEN: std::cell::RefCell<std::collections::HashMap<String, Vec<String>>> = std::cell::RefCell::new(std::collections::HashMap::new());
    }
    if let Some(hit) = SEEN.with(|seen| seen.borrow().get(s).cloned()) {
        return hit;
    }
    let out = scan_references(s);
    SEEN.with(|seen| {
        let mut seen = seen.borrow_mut();
        if seen.len() >= 1 << 16 {
            seen.clear();
        }
        seen.insert(s.to_string(), out.clone());
    });
    out
}

/// [`references`], worked out.
fn scan_references(s: &str) -> Vec<String> {
    let Ok(toks) = lex(s) else { return Vec::new() };
    let mut out: Vec<String> = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        if let Tok::Id(id) = t
            && is_reference(&toks, i, id)
            && !out.contains(id)
        {
            out.push(id.clone());
        }
    }
    out
}

/// The points an expression reads the coordinate of: the point's name and the coordinate
/// (`x` or `y`), each once. A coordinate is never a parameter reference.
pub fn point_members(s: &str) -> Vec<(String, String)> {
    // The points are looked up on every solve, over the same expressions: the answers are kept
    // (per thread, bounded) as [`references`] keeps its.
    thread_local! {
        static SEEN: std::cell::RefCell<std::collections::HashMap<String, Vec<(String, String)>>> = std::cell::RefCell::new(std::collections::HashMap::new());
    }
    if let Some(hit) = SEEN.with(|seen| seen.borrow().get(s).cloned()) {
        return hit;
    }
    let out = scan_point_members(s);
    SEEN.with(|seen| {
        let mut seen = seen.borrow_mut();
        if seen.len() >= 1 << 16 {
            seen.clear();
        }
        seen.insert(s.to_string(), out.clone());
    });
    out
}

/// [`point_members`], worked out.
fn scan_point_members(s: &str) -> Vec<(String, String)> {
    let Ok(toks) = lex(s) else { return Vec::new() };
    let mut out: Vec<(String, String)> = Vec::new();
    let mut i = 0;
    while i < toks.len() {
        let Some(Tok::Id(first)) = toks.get(i).cloned() else {
            i += 1;
            continue;
        };
        let mut segments = vec![first];
        let mut j = i + 1;
        while matches!(toks.get(j), Some(Tok::Op('.'))) {
            let Some(Tok::Id(next)) = toks.get(j + 1).cloned() else { break };
            segments.push(next);
            j += 2;
        }
        if segments.len() > 1 {
            let last = segments.len() - 1;
            let member = segments.get(last).cloned().unwrap_or_default();
            let point = segments[..last].join(".");
            if !out.contains(&(point.clone(), member.clone())) {
                out.push((point, member));
            }
            i = j;
            continue;
        }
        i += 1;
    }
    out
}

/// The expression with every reference to `old` renamed to `new` (text otherwise kept).
pub fn rename_reference(s: &str, old: &str, new: &str) -> String {
    rename_references(s, &|name| (name == old).then_some(new))
}

/// Substitute original references simultaneously, retaining token boundaries.
pub fn rename_references<'a>(s: &str, lookup: &dyn Fn(&str) -> Option<&'a str>) -> String {
    rename_where(s, lookup, is_reference)
}

/// Render a diagnostic formula with its parameter names replaced. A definition or point
/// member has additional user text, and an unknown function name is not safe to share.
pub fn share_formula(s: &str, mut replace: impl FnMut(&str) -> String) -> Option<String> {
    if definition(s).is_some() || halved_definition(s).is_some() || sized_definition(s).is_some() {
        return None;
    }
    let spans = lex_spans(s).ok()?;
    let tokens: Vec<_> = spans.iter().map(|(token, _, _)| token.clone()).collect();
    let mut result = String::with_capacity(s.len());
    let mut last = 0;
    for (index, (token, start, end)) in spans.iter().enumerate() {
        let Tok::Id(name) = token else { continue };
        if is_member_part(&tokens, index) || (is_call(&tokens, index) && reserved_kind(name) != Some("function")) {
            return None;
        }
        if is_reference(&tokens, index, name) {
            result.push_str(s.get(last..*start)?);
            result.push_str(&replace(name));
            last = *end;
        }
    }
    result.push_str(s.get(last..)?);
    Some(result)
}

/// [`rename_reference`] as a build in which `old` was not a unit read the expression: every
/// `old` that isn't called is renamed (`2 g` was 2 × the parameter `g`). It renames an older
/// design's parameter named after what is now a unit.
pub fn rename_word(s: &str, old: &str, new: &str) -> String {
    rename_where(s, &|name| (name == old).then_some(new), |toks, i, _| !is_call(toks, i))
}

/// `s` with each identifier `old` that `rename` (tokens, its index, `old`) picks replaced by `new`.
fn rename_where<'a>(s: &str, lookup: &dyn Fn(&str) -> Option<&'a str>, rename: impl Fn(&[Tok], usize, &str) -> bool) -> String {
    let Ok(spans) = lex_spans(s) else { return s.to_string() };
    let toks: Vec<Tok> = spans.iter().map(|(t, _, _)| t.clone()).collect();
    let mut out = String::with_capacity(s.len());
    let mut last = 0;
    for (i, (t, a, b)) in spans.iter().enumerate() {
        if let Tok::Id(id) = t
            && let Some(new) = lookup(id)
            && rename(toks.as_slice(), i, id.as_str())
        {
            out.push_str(s.get(last..*a).unwrap_or_default());
            // Written straight after a number, a name that starts like an exponent would join it:
            // `2x` with `x` renamed to `e3` would read as 2000. A space keeps the product.
            let after_number = i.checked_sub(1).and_then(|k| spans.get(k)).is_some_and(|(t, _, end)| matches!(t, Tok::Num(_)) && end == a);
            if after_number && joins_number(new, s.get(*a..*b).unwrap_or_default(), s.get(*b..).unwrap_or_default()) {
                out.push(' ');
            }
            out.push_str(new);
            last = *b;
        }
    }
    out.push_str(s.get(last..).unwrap_or_default());
    out
}

/// Whether the name `new`, written where `old` was straight after a number and before `rest`,
/// would change how that number reads, so that a space has to keep them apart. `e` or `E` and then
/// a digit, or a sign and a digit, is the number's exponent (`2e3`, `2e+1`). `e` or `E` and then a
/// sign alone is no exponent, but a mixed number (`2 1/8`) stops being one there
/// ([`mixed_fraction`]); where `old` stood so already, a space would make it one.
fn joins_number(new: &str, old: &str, rest: &str) -> bool {
    // Whether `name` and the text after it start as an exponent, and as what stops a mixed number.
    let starts = |name: &str| {
        let mut cs = name.chars().chain(rest.chars()).map(ascii_form);
        let e = matches!(cs.next(), Some('e' | 'E'));
        let (second, third) = (cs.next(), cs.next());
        let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
        let sign = matches!(second, Some('+' | '-'));
        (e && (digit(second) || (sign && digit(third))), e && (digit(second) || sign))
    };
    let (exponent, stops_mixed) = starts(new);
    exponent || (stops_mixed && !starts(old).1)
}

/// Is the expression just a number (with an optional unit), like `20`, `20 mm` or `-1.5 in`?
pub fn is_literal(s: &str) -> bool {
    #[cfg(test)]
    crate::eval::cost_tests::count_literal_read();
    // A definition names its value: it is not just a number, whatever it defines (#4071).
    if definition(s).is_some() {
        return false;
    }
    let Ok(toks) = lex(s) else { return false };
    let toks: &[Tok] = match toks.first() {
        Some(Tok::Op('-' | '+')) => toks.get(1..).unwrap_or_default(),
        _ => &toks,
    };
    match toks {
        [Tok::Num(_)] => true,
        [Tok::Num(_), Tok::Id(u)] => unit(u).is_some(),
        _ => false,
    }
}

/// `e`'s value when it means the same whatever unit the design is in, `None` when a number in it
/// is read as a length, an area or a volume without a unit of its own (`max(w, 1)`, `n + 1 mm`
/// with `n` a count). This is so for every value of the parameters: both branches of an `if`
/// count, and so does a number that makes no difference now. A result without a unit is the
/// caller's to read.
pub fn eval_with_units_given(e: &str, lookup: &dyn Fn(&str) -> Result<Value, DocError>) -> Option<Value> {
    let unknown = Defaults { len: f64::NAN, area: f64::NAN, vol: f64::NAN, ..Defaults::default() };
    // A count that is 0 now, and so 0 in every unit, can be another number later: the first of
    // these that `e` works out with (`w / (n - 1)` has no value at 1, whatever its units).
    for count in [1.0, 0.5, 2.0] {
        let counted = |name: &str| lookup(name).map(|v| if v.unitless() && v.v == 0.0 { Value::num(count) } else { v });
        if eval_with(e, &counted).is_ok() {
            eval_with_defaults(e, &counted, unknown).ok()?;
            break;
        }
    }
    eval_with_defaults(e, lookup, unknown).ok()
}

/// Is the expression a bare number without a unit, like `20`, `-1.5` or `2,5`? A leading `=` only marks
/// a formula (#4681), so `=20` is the same bare number.
/// Whether `e` reads a bare number as a length (`w - 0.15`, not `0.5 * Thickness`): its value
/// changes with the unit such numbers are read in. One that doesn't evaluate (an empty one) reads none.
pub fn reads_bare_length(e: &str, lookup: &dyn Fn(&str) -> Result<Value, DocError>) -> bool {
    if is_literal(e) {
        return false;
    }
    let at = |len: f64| eval_with_defaults(e, lookup, Defaults { len, ..Defaults::default() }).map(|v| v.v);
    matches!((at(1.0), at(2.0)), (Ok(a), Ok(b)) if a != b)
}

pub fn is_bare_number(s: &str) -> bool {
    // One number token, as the lexer reads it, so a decimal comma (`2,5`) and a mixed number
    // (`2 1/8`) count like `2.5` and `2.125`.
    is_literal(s) && lex(s).is_ok_and(|toks| matches!(toks.as_slice(), [Tok::Num(_)] | [Tok::Op('-' | '+'), Tok::Num(_)]))
}

/// The millimetres a bare length is in each unit a design can be in (`document.units`).
const DESIGN_UNIT_SCALES: [f64; 5] = [1.0, 10.0, 1000.0, INCH_MM, FOOT_MM];

/// Whether the value of `e` depends on which of the units a design can be in reads its bare
/// numbers (`w / max(h, 1)` with lengths `w` and `h`), or has no value in one of them.
pub fn differs_between_design_units(e: &str, lookup: &dyn Fn(&str) -> Result<Value, DocError>) -> bool {
    let at = |len: f64| eval_with_defaults(e, lookup, Defaults { len, ..Defaults::default() }).ok().map(|v| v.v);
    let first = at(1.0);
    first.is_none() || DESIGN_UNIT_SCALES.iter().any(|len| at(*len) != first)
}

/// Whether `e` is a length that is the same whatever unit the design is in, for every value of the
/// parameters. Unlike [`eval_with_units_given`] this doesn't let a count pass that is 0 now:
/// `w + if(gt(n, 100), 1, 0)` adds a number without a unit, whatever `n` is. A `0` written out needs
/// no unit.
pub fn length_needs_no_unit(e: &str, lookup: &dyn Fn(&str) -> Result<Value, DocError>) -> bool {
    let refused = Defaults { len: f64::INFINITY, area: f64::INFINITY, vol: f64::INFINITY, ..Defaults::default() };
    let given = |e: &str| eval_with_defaults(e, lookup, refused).is_ok_and(|v| v.kind() == Some(Kind::Length));
    given(e) || with_unit_on_zeros(e).is_some_and(|e| given(&e))
}

/// `s` with `mm` after each bare `0` that is not in a product, or `None` when it has none.
fn with_unit_on_zeros(s: &str) -> Option<String> {
    let spans = lex_spans(s).ok()?;
    let token = |k: usize| spans.get(k).map(|x| &x.0);
    let scaling = |t: Option<&Tok>| matches!(t, Some(Tok::Op('*' | '/' | '^' | '%')));
    let mut out = String::with_capacity(s.len() + 8);
    let mut last = 0;
    for (i, (t, _, end)) in spans.iter().enumerate() {
        let has_unit = matches!(token(i + 1), Some(Tok::Id(id)) if unit_info(id).is_some());
        if matches!(t, Tok::Num(v) if *v == 0.0) && !has_unit && !scaling(token(i + 1)) && !scaling(i.checked_sub(1).and_then(token)) {
            out.push_str(s.get(last..*end)?);
            out.push_str(" mm");
            last = *end;
        }
    }
    out.push_str(s.get(last..)?);
    (last > 0).then_some(out)
}

/// The length `s`, whose bare numbers are in `unit` (`scale` mm), written so that it is the same in
/// every design unit: each length parameter as a number of `unit`s, and the whole in `unit`.
/// `max(w, 1/4)` is `(max((w / 1 mm), 1/4)) * 1 mm`. For a formula in which a unit has no place;
/// `None` where this can't be done either (it has a unit, or an area or a volume parameter).
pub fn in_numbers_of(s: &str, unit: &str, scale: f64, lookup: &dyn Fn(&str) -> Result<Value, DocError>) -> Option<String> {
    let spans = lex_spans(s).ok()?;
    let mut out = String::from("(");
    let mut last = 0;
    for (i, (t, start, end)) in spans.iter().enumerate() {
        let next = spans.get(i + 1).map(|x| &x.0);
        match t {
            Tok::Op('.' | '=') => return None,
            Tok::Num(_) if matches!(next, Some(Tok::Id(_))) => return None,
            Tok::Id(name) if !matches!(next, Some(Tok::Op('('))) => match lookup(name).ok().map(|v| v.kind()) {
                Some(Some(Kind::Length)) => {
                    out.push_str(s.get(last..*start)?);
                    out.push_str(&format!("({} / 1 {unit})", s.get(*start..*end)?));
                    last = *end;
                }
                // A count, an angle, or a constant.
                Some(Some(Kind::Unitless | Kind::Angle)) | None => {}
                Some(_) => return None,
            },
            _ => {}
        }
    }
    out.push_str(s.get(last..)?);
    out.push_str(&format!(") * 1 {unit}"));
    let read = |e: &str, len: f64| {
        let d = Defaults { len, ..Defaults::default() };
        eval_with_defaults(e, lookup, d).and_then(|v| v.to_kind_in(Kind::Length, d)).ok()
    };
    let (was, now) = (read(s, scale)?, read(&out, 1.0)?);
    (length_needs_no_unit(&out, lookup) && (now - was).abs() <= 1e-9 * was.abs().max(1.0)).then_some(out)
}

/// `s` with `unit` written after each bare number that is added to or taken from something
/// (`w + 1` as `w + 1 mm`, and a fraction as one, `w + 1/8 mm`), so that it
/// keeps the length it has when a design's units read a bare number as another unit. A number that scales (`2 * w`, `w * -2`) is left alone. `None` when
/// a bare number would stay that neither scales nor got the unit (`max(w, 1)`), and unless the
/// result reads the same in every unit a design can be in, as `s` does with a bare number read
/// as `scale` millimetres.
pub fn with_unit_on_added_numbers(s: &str, unit: &str, scale: f64, lookup: &dyn Fn(&str) -> Result<Value, DocError>) -> Option<String> {
    let spans = lex_spans(s).ok()?;
    let token = |k: usize| spans.get(k).map(|x| &x.0);
    let additive = |t: Option<&Tok>| matches!(t, Some(Tok::Op('+' | '-')));
    let scaling = |t: Option<&Tok>| matches!(t, Some(Tok::Op('*' | '/' | '^')));
    let edge = |t: Option<&Tok>, close: bool| match t {
        None => true,
        Some(Tok::Op('+' | '-')) => true,
        Some(Tok::Op(c)) => *c == if close { ')' } else { '(' },
        _ => false,
    };
    let mut out = String::with_capacity(s.len() + 8);
    let mut last = 0;
    for (i, (t, _, end)) in spans.iter().enumerate() {
        // A number with its unit (`1 mm`) keeps it.
        if !matches!(t, Tok::Num(_)) || matches!(token(i + 1), Some(Tok::Id(id)) if unit_info(id).is_some()) {
            continue;
        }
        // The token before the number, past a sign of its own (`w * -2`).
        let mut k = i.checked_sub(1);
        while let Some(j) = k
            && additive(token(j))
            && j.checked_sub(1).is_some_and(|b| scaling(token(b)))
        {
            k = j.checked_sub(1);
        }
        let prev = k.and_then(token);
        // `1/8` is one number before a unit, as sizes are written.
        let fraction = matches!((token(i + 1), token(i + 2)), (Some(Tok::Op('/')), Some(Tok::Num(_))));
        let after = if fraction { i + 3 } else { i + 1 };
        if let (true, Some((.., end))) = (fraction, spans.get(i + 2))
            && (additive(prev) || additive(token(after)))
            && edge(prev, false)
            && edge(token(after), true)
        {
            out.push_str(s.get(last..*end)?);
            out.push(' ');
            out.push_str(unit);
            last = *end;
            continue;
        }
        let next = token(i + 1);
        if (additive(prev) || additive(next)) && edge(prev, false) && edge(next, true) {
            out.push_str(s.get(last..*end)?);
            out.push(' ');
            out.push_str(unit);
            last = *end;
        } else if !(scaling(prev) || scaling(next)) {
            return None;
        }
    }
    if last == 0 {
        return None;
    }
    out.push_str(s.get(last..)?);
    let read = |e: &str, len: f64| {
        let d = Defaults { len, ..Defaults::default() };
        eval_with_defaults(e, lookup, d).and_then(|v| v.to_kind_in(Kind::Length, d)).ok()
    };
    let was = read(s, scale)?;
    let same = |x: f64| x.is_finite() && (x - was).abs() <= 1e-9 * was.abs().max(1.0);
    DESIGN_UNIT_SCALES.iter().all(|len| read(&out, *len).is_some_and(same)).then_some(out)
}

/// Length `s` with `unit` (`scale` mm) written after as few of its bare numbers as it takes for it to mean the
/// same in every unit a design can be in, whatever its parameters are ([`eval_with_units_given`]): `max(w, 1)`
/// as `max(w, 1 in)`, `w + 2 * 3` as `w + 2 in * 3`. `None` when no choice of them does (`w % n`), and for
/// more than six bare numbers, as every choice is tried.
pub fn with_unit_on_bare_lengths(s: &str, unit: &str, scale: f64, lookup: &dyn Fn(&str) -> Result<Value, DocError>) -> Option<String> {
    let spans = lex_spans(s).ok()?;
    let has_unit = |i: usize| matches!(spans.get(i + 1), Some((Tok::Id(id), ..)) if unit_info(id).is_some());
    let bare: Vec<usize> = spans.iter().enumerate().filter(|(i, (t, ..))| matches!(t, Tok::Num(_)) && !has_unit(*i)).map(|(_, x)| x.2).collect();
    if bare.len() > 6 {
        return None;
    }
    let read = Defaults { len: scale, area: scale * scale, vol: scale * scale * scale, ..Defaults::default() };
    let was = eval_with_defaults(s, lookup, read).and_then(|v| v.to_kind_in(Kind::Length, read)).ok()?;
    let mut choices: Vec<u32> = (1..1 << bare.len()).collect();
    choices.sort_by_key(|choice| choice.count_ones());
    // The powers of a unit follow an exponent: `2 in^n` is a length only while `n` is 1. So a choice must
    // be the length `s` is at other counts too, wherever `s` is one there.
    let holds = |out: &str| {
        [(1.0, 1.0), (2.0, 3.0)].into_iter().all(|(by, plus)| {
            let moved = |name: &str| lookup(name).map(|v| if v.unitless() { Value::num(v.v * by + plus) } else { v });
            let length = |e: &str| eval_with_defaults(e, &moved, read).and_then(|v| v.to_kind_in(Kind::Length, read)).ok();
            length(s).is_none_or(|was| length(out).is_some_and(|now| (now - was).abs() <= 1e-9 * was.abs().max(1.0)))
        })
    };
    choices.into_iter().find_map(|choice| {
        let (mut out, mut last) = (String::with_capacity(s.len() + 24), 0);
        for (_, end) in bare.iter().enumerate().filter(|(i, _)| (choice >> i) & 1 == 1) {
            out.push_str(s.get(last..*end)?);
            out.push(' ');
            out.push_str(unit);
            last = *end;
        }
        out.push_str(s.get(last..)?);
        let now = eval_with_units_given(&out, lookup).filter(|v| v.kind() == Some(Kind::Length))?.v;
        ((now - was).abs() <= 1e-9 * was.abs().max(1.0) && holds(&out)).then_some(out)
    })
}

/// Is `s` shaped like a parameter name: a letter or `_`, then letters, digits and `_`? The shape
/// only; whether the name is free or reserved is `Document::param_name_problem`'s business.
pub(crate) fn is_name_shaped(s: &str) -> bool {
    let mut cs = s.chars();
    matches!(cs.next(), Some(c) if c.is_alphabetic() || c == '_') && cs.all(|c| c.is_alphanumeric() || c == '_')
}

/// The spelling of a parameter path. The two coordinate suffixes always
/// belong to sketch points, independent of the contents of a design.
pub(crate) fn parameter_path(s: &str) -> bool {
    !s.ends_with(".x") && !s.ends_with(".y") && s.split('.').all(is_name_shaped)
}

/// A value typed as a definition, `name = expression` (or `#name = expression`, #2371): the name
/// without the `#` and the text after the first `=`, both trimmed (the text may be empty). `None` for anything else, including text whose
/// left side is not shaped like a name (`2 = 3`), which stays an ordinary expression and fails
/// to parse as before. Every value input defines a user parameter this way (#2916, #4071): until
/// `Document::define_inline` stores the parameter, the text evaluates as its expression.
pub fn definition(s: &str) -> Option<(&str, &str)> {
    let (name, rhs) = s.split_once('=')?;
    let name = name.trim();
    let rhs = rhs.trim();
    let name = name.strip_prefix('#').unwrap_or(name);
    // `w == 3` is not a definition: a second `=` would read as a formula marker (#4681).
    (parameter_path(name) && !rhs.starts_with('=')).then_some((name, rhs))
}

/// A sketch diameter taper is the change in diameter over the axial run. Store it as an
/// ordinary angle expression, so older versions also solve it with the correct half-slope.
/// Keep the two numbers separate so the editor can show the ratio as entered.
pub fn diametral_taper_expression(text: &str) -> Option<String> {
    if text.len() > MAX_LEN {
        return None;
    }
    let (diameter, run) = text.split_once(':')?;
    let (diameter, run) = (diameter.trim().replace('−', "-"), run.trim());
    let number = |text: &str| {
        if text.contains(',') {
            // Use the lexer's decimal comma rules, including a leading comma but not a trailing one.
            is_bare_number(text).then_some(())?;
            text.replace(',', ".").parse::<f64>().ok()
        } else {
            text.parse::<f64>().ok()
        }
    };
    let change = number(&diameter)?;
    let length = number(run)?;
    let slope = (change / 2.0) / length;
    if !length.is_finite() || length <= 0.0 || !slope.is_finite() || slope == 0.0 {
        return None;
    }
    let expression = format!("atan2(({diameter}) / 2; ({run}))");
    (expression.len() <= MAX_LEN).then_some(expression)
}

/// Only the literal form written by [`diametral_taper_expression`] is a ratio. Leave general
/// angle formulas, including those with references, editable as formulas.
pub fn diametral_taper_ratio(expression: &str) -> Option<String> {
    let (diameter, run) = expression.strip_prefix("atan2((")?.strip_suffix("))")?.split_once(") / 2; (")?;
    let ratio = format!("{diameter}:{run}");
    (diametral_taper_expression(&ratio)? == expression).then_some(ratio)
}

/// A diameter typed as a definition and kept as a radius, `(name = expression) / 2` (#34233):
/// the definition's name and expression, as [`definition`] gives them. Until
/// `Document::define_inline` stores the parameter, the text evaluates as `(expression) / 2`, and
/// is then kept as `(name) / 2`. `None` for anything else.
pub fn halved_definition(s: &str) -> Option<(&str, &str)> {
    definition_inside(s.trim().strip_prefix('(')?.strip_suffix(") / 2")?)
}

/// A size typed as a definition and kept as the factor that reaches it from a size in mm,
/// `(name = expression) / (40 mm)`, as a Scale to a size keeps it: the definition's name and
/// expression, and the size in mm as written. The expression has its units written out. Until
/// `Document::define_inline` stores the parameter, the text evaluates as `(expression) / (40 mm)`,
/// and is then kept as `(name) / (40 mm)`. `None` for anything else.
pub fn sized_definition(s: &str) -> Option<(&str, &str, &str)> {
    let (inner, over) = s.trim().strip_prefix('(')?.strip_suffix(" mm)")?.rsplit_once(") / (")?;
    over.parse::<f64>().ok()?;
    let (name, rhs) = definition_inside(inner)?;
    Some((name, rhs, over))
}

/// The definition `inner` is, as [`definition`] gives it, where every parenthesis in it closes.
fn definition_inside(inner: &str) -> Option<(&str, &str)> {
    // The parenthesis the text starts with is the one `) / 2` closes. SolidCraft writes that
    // wrapper in ASCII; the typed text inside may use full-width parentheses, which the lexer
    // reads as ASCII ones (`ascii_form`), so they count here too.
    let mut depth = 0usize;
    for c in inner.chars() {
        match ascii_form(c) {
            '(' => depth = depth.saturating_add(1),
            ')' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    if depth != 0 {
        return None;
    }
    definition(inner)
}

/// The expression without the `=` that may mark it as a formula (#4681): `=w / 2` is `w / 2`.
/// The marker is read only at the start, so text that puts an expression inside a larger one
/// (`-(…)`, `(…) / 2`) puts this in.
pub fn without_formula_marker(s: &str) -> &str {
    s.trim_start().strip_prefix('=').unwrap_or(s)
}

/// A coordinate read as a sum, the way a point carried into another frame is written
/// (`crate::map_point_expr`): terms, each a factor and the text it multiplies, and a constant.
/// `2 * s` is 2 times `s`, `-(w / 2)` is -1 times `w / 2`, and `s + 10 mm` is `s` and 10.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Terms {
    pub(crate) terms: Vec<(f64, String)>,
    /// In millimetres for a length, a plain number for a direction.
    pub(crate) constant: f64,
}

type Spanned = (Tok, usize, usize);

/// `s` as [`Terms`]. For a length (`length`) a number with `mm` after it is the constant, and a bare
/// number stays a term: in a sum it is in the design's unit. For a direction a bare number is the
/// constant. Brackets with a sign or nothing in front are read through, so what this is written
/// back as reads the same. Text it cannot read is one term.
pub(crate) fn terms(s: &str, length: bool) -> Terms {
    let whole = || Terms { terms: vec![(1.0, s.trim().to_string())], constant: 0.0 };
    // A definition is read with its name left out: it stays whole.
    if definition(s).is_some() || halved_definition(s).is_some() || sized_definition(s).is_some() {
        return whole();
    }
    let Ok(toks) = lex_spans(s) else { return whole() };
    let mut out = Terms::default();
    if read_terms(s, &toks, 1.0, length, 0, &mut out).is_some() { out } else { whole() }
}

/// Add `toks` (a part of `src`) times `k` to `out`. `None` where it is not an expression.
fn read_terms(src: &str, toks: &[Spanned], k: f64, length: bool, depth: usize, out: &mut Terms) -> Option<()> {
    if depth > MAX_DEPTH {
        out.terms.push((k, spanned_text(src, toks)?));
        return Some(());
    }
    for (sign, piece) in added(toks)? {
        let signs = piece.iter().take_while(|(t, ..)| matches!(t, Tok::Op('+' | '-'))).count();
        let minus = piece.iter().take(signs).filter(|(t, ..)| *t == Tok::Op('-')).count();
        let body = piece.get(signs..)?;
        // A minus in front goes with the term, except before `%`: (-7) % 3 is not -(7 % 3).
        let (k, body) = if at_top(body).any(|t| *t == Tok::Op('%')) {
            (k * sign, piece)
        } else {
            (if minus.is_multiple_of(2) { k * sign } else { -k * sign }, body)
        };
        match body {
            [] => return None,
            [(Tok::Num(v), ..), (Tok::Id(u), ..)] if length && u == "mm" => out.constant += k * v,
            [(Tok::Num(v), ..)] if !length => out.constant += k * v,
            [(Tok::Num(v), ..), (Tok::Op('*'), ..), rest @ ..] if is_operand_toks(rest) => match rest {
                [(Tok::Num(w), ..)] if !length => out.constant += k * v * w,
                _ => read_operand(src, rest, k * v, length, depth, out)?,
            },
            _ if is_operand_toks(body) => read_operand(src, body, k, length, depth, out)?,
            _ => out.terms.push((k, spanned_text(src, body)?)),
        }
    }
    Some(())
}

/// Add one operand (`s`, `f(x)`, `(…)`) times `k` to `out`. Brackets times 1 or -1 are read
/// through, exactly: `-(a + b)` is `-a - b`. Times any other factor they stay one term.
fn read_operand(src: &str, toks: &[Spanned], k: f64, length: bool, depth: usize, out: &mut Terms) -> Option<()> {
    let inner = match toks {
        [(Tok::Op('('), ..), inner @ .., (Tok::Op(')'), ..)] => inner,
        _ => {
            out.terms.push((k, spanned_text(src, toks)?));
            return Some(());
        }
    };
    // `(10)` in a length is in the design's unit, and `10` alone in millimetres: it keeps them.
    let number = matches!(inner, [(Tok::Num(_), ..)] | [(Tok::Op('+' | '-'), ..), (Tok::Num(_), ..)]);
    if length && number {
        out.terms.push((k, spanned_text(src, toks)?));
    } else if k == 1.0 || k == -1.0 {
        let mut read = Terms::default();
        match read_terms(src, inner, k, length, depth + 1, &mut read) {
            Some(()) => {
                out.terms.append(&mut read.terms);
                out.constant += read.constant;
            }
            None => out.terms.push((k, spanned_text(src, toks)?)),
        }
    } else {
        out.terms.push((k, spanned_text(src, inner).or_else(|| spanned_text(src, toks))?));
    }
    Some(())
}

/// The text of `toks`, as written in `src`.
fn spanned_text(src: &str, toks: &[Spanned]) -> Option<String> {
    Some(src.get(toks.first()?.1..toks.last()?.2)?.trim().to_string())
}

/// `toks` cut at each `+` and `-` between terms, with the sign each term is added with. `None`
/// where the brackets don't pair up or a term is missing.
fn added(toks: &[Spanned]) -> Option<Vec<(f64, &[Spanned])>> {
    let mut out = Vec::new();
    let (mut depth, mut start, mut sign) = (0usize, 0usize, 1.0);
    for (i, (t, ..)) in toks.iter().enumerate() {
        match t {
            Tok::Op('(') => depth += 1,
            Tok::Op(')') => depth = depth.checked_sub(1)?,
            // After an operand a sign adds; anywhere else it is the next operand's own.
            Tok::Op(c @ ('+' | '-'))
                if depth == 0
                    && i > start
                    && i.checked_sub(1).and_then(|j| toks.get(j)).is_some_and(|(p, ..)| matches!(p, Tok::Num(_) | Tok::Id(_) | Tok::Op(')'))) =>
            {
                out.push((sign, toks.get(start..i)?));
                sign = if *c == '-' { -1.0 } else { 1.0 };
                start = i + 1;
            }
            _ => {}
        }
    }
    let last = toks.get(start..).filter(|rest| !rest.is_empty() && depth == 0)?;
    out.push((sign, last));
    Some(out)
}

/// The tokens of `toks` outside any brackets.
fn at_top(toks: &[Spanned]) -> impl Iterator<Item = &Tok> {
    let mut depth = 0usize;
    toks.iter().filter_map(move |(t, ..)| {
        let top = depth == 0;
        match t {
            Tok::Op('(') => depth += 1,
            Tok::Op(')') => depth = depth.saturating_sub(1),
            _ => {}
        }
        (top && !matches!(t, Tok::Op('(' | ')'))).then_some(t)
    })
}

/// Whether `toks` is one operand: a number, a name, a call or something in brackets.
fn is_operand_toks(toks: &[Spanned]) -> bool {
    let closes_at_end = |open: usize| {
        let mut depth = 0usize;
        for (i, (t, ..)) in toks.iter().enumerate().skip(open) {
            match t {
                Tok::Op('(') => depth += 1,
                Tok::Op(')') => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        return i + 1 == toks.len();
                    }
                }
                _ => {}
            }
        }
        false
    };
    match toks {
        [(Tok::Num(_) | Tok::Id(_), ..)] => true,
        [(Tok::Id(_), ..), (Tok::Op('('), ..), ..] => closes_at_end(1),
        [(Tok::Op('('), ..), ..] => closes_at_end(0),
        _ => false,
    }
}

/// Whether `s` is one operand, so it needs no brackets after `*` (`2 * s`, `2 * (a + b)`).
pub(crate) fn is_operand(s: &str) -> bool {
    definition(s).is_none() && lex_spans(s).is_ok_and(|toks| is_operand_toks(&toks))
}

/// Whether `s` keeps its meaning with a sign in front of it or after another term (`-s`,
/// `x - w / 2`): no `+`, `-` or `%` outside brackets, and no sign of its own to start with.
pub(crate) fn takes_a_sign(s: &str) -> bool {
    definition(s).is_none()
        && lex_spans(s).is_ok_and(|toks| {
            !matches!(toks.first(), None | Some((Tok::Op('+' | '-'), ..)))
                && added(&toks).is_some_and(|parts| parts.len() == 1)
                && !at_top(&toks).any(|t| *t == Tok::Op('%'))
        })
}

/// The length unit of a design with these units: `mm` unless they name another length unit.
pub fn length_unit_or_mm(units: &str) -> &str {
    let u = units.trim();
    if unit_info(u).is_some_and(|(k, _)| k == Kind::Length) { u } else { "mm" }
}

/// The unit a value of kind `k` shows in for a design in `units`: a length in the design's unit
/// ([`length_unit_or_mm`]), an area or a volume in its square or cube when the table has one
/// (`in²`, `ft³`), and anything else in its kind's default.
pub fn unit_for_design(k: Kind, units: &str) -> String {
    let length = length_unit_or_mm(units);
    let power = match k {
        Kind::Length => return length.into(),
        Kind::Area => "²",
        Kind::Volume => "³",
        _ => return k.default_unit().into(),
    };
    let unit = format!("{length}{power}");
    if unit_info(&unit).is_some_and(|(kind, _)| kind == k) { unit } else { k.default_unit().into() }
}

/// What the parser works with: one value ([`Value`]), or all the values an expression takes
/// over a range of a variable ([`Spread`]). The grammar and the rules for units are the same.
trait Number: Copy + From<Value> {
    fn dims(&self) -> Dims;
    fn neg(self) -> Self;
    /// Feet and the inches written after them.
    fn plus_inches(self, inches: Self) -> Self;
    fn add(self, b: Self, sub: bool, d: Defaults) -> Result<Self, DocError>;
    fn mul(self, b: Self, div: bool) -> Result<Self, DocError>;
    fn modulo(self, b: Self, d: Defaults) -> Result<Self, DocError>;
    fn pow(self, e: Self) -> Result<Self, DocError>;
    fn call(f: &str, args: &[Self], d: Defaults) -> Result<Self, DocError>;
}

impl Number for Value {
    fn dims(&self) -> Dims {
        Value::dims(self)
    }
    fn neg(self) -> Self {
        Value { v: -self.v, ..self }
    }
    fn plus_inches(self, inches: Self) -> Self {
        Value { v: self.v + inches.v, ..self }
    }
    fn add(self, b: Self, sub: bool, d: Defaults) -> Result<Self, DocError> {
        add(self, b, sub, d)
    }
    fn mul(self, b: Self, div: bool) -> Result<Self, DocError> {
        mul(self, b, div)
    }
    fn modulo(self, b: Self, d: Defaults) -> Result<Self, DocError> {
        modulo(self, b, d)
    }
    fn pow(self, e: Self) -> Result<Self, DocError> {
        pow(self, e)
    }
    fn call(f: &str, args: &[Self], d: Defaults) -> Result<Self, DocError> {
        call(f, args, d)
    }
}

struct Parser<'a, N> {
    toks: Vec<Tok>,
    /// Each token's byte range in the source: whether a fraction is written closed up.
    spans: Vec<(usize, usize)>,
    pos: usize,
    lookup: &'a dyn Fn(&str) -> Result<N, DocError>,
    /// The coordinates of points a name with dots reads (`p1.x`), when the expression may
    /// read them (a sketch point's expression may; a parameter's may not).
    members: Option<&'a dyn Fn(&str, &str) -> Result<N, DocError>>,
    depth: usize,
    defaults: Defaults,
    /// An operand read as inches after feet that is not a length: where it starts, its value and
    /// where it ends. It is read next as a factor, and reading it afresh doubled the work at each
    /// level of `0 ft 1 in^(…) / 1 ft`: minutes for a few hundred characters.
    not_inches: Option<(usize, N, usize)>,
}

#[cfg(test)]
thread_local! {
    /// How many operands [`Parser::power`] has read on this thread: a test counts them.
    static OPERANDS_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl<N: Number> Parser<'_, N> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }
    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        self.pos += 1;
        t
    }
    fn enter(&mut self) -> Result<(), DocError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH { Err(DocError::Expr("expression nested too deeply".into())) } else { Ok(()) }
    }
    fn expr(&mut self) -> Result<N, DocError> {
        self.enter()?;
        let mut a = self.term()?;
        while let Some(Tok::Op(c @ ('+' | '-'))) = self.peek().cloned() {
            self.pos += 1;
            let b = self.term()?;
            a = a.add(b, c == '-', self.defaults)?;
        }
        self.depth -= 1;
        Ok(a)
    }
    fn term(&mut self) -> Result<N, DocError> {
        let mut a = self.unary()?;
        loop {
            match self.peek().cloned() {
                Some(Tok::Op('*')) => {
                    self.pos += 1;
                    let b = self.unary()?;
                    a = a.mul(b, false)?;
                }
                Some(Tok::Op('/')) => {
                    self.pos += 1;
                    let b = self.unary()?;
                    a = a.mul(b, true)?;
                }
                Some(Tok::Op('%')) => {
                    self.pos += 1;
                    let b = self.unary()?;
                    a = a.modulo(b, self.defaults)?;
                }
                // Juxtaposition: `10 mm`, `2 width`.
                Some(Tok::Id(_) | Tok::Num(_)) | Some(Tok::Op('(')) => {
                    let b = self.unary()?;
                    a = a.mul(b, false)?;
                }
                _ => return Ok(a),
            }
        }
    }
    fn unary(&mut self) -> Result<N, DocError> {
        self.signed(true)
    }
    /// A signed operand. `glue`: a number takes the unit written after it (not in an exponent).
    fn signed(&mut self, glue: bool) -> Result<N, DocError> {
        match self.peek() {
            Some(Tok::Op('-')) => {
                self.pos += 1;
                self.enter()?;
                let v = self.signed(glue)?;
                self.depth -= 1;
                Ok(v.neg())
            }
            Some(Tok::Op('+')) => {
                self.pos += 1;
                self.enter()?;
                let v = self.signed(glue)?;
                self.depth -= 1;
                Ok(v)
            }
            _ => self.power(glue),
        }
    }
    fn power(&mut self, glue: bool) -> Result<N, DocError> {
        if let Some((start, value, end)) = self.not_inches
            && glue
            && start == self.pos
        {
            self.pos = end;
            return Ok(value);
        }
        #[cfg(test)]
        OPERANDS_READ.with(|n| n.set(n.get() + 1));
        let number = matches!(self.peek(), Some(Tok::Num(_)));
        let at = self.pos;
        let mut base = self.atom()?;
        // A number and the unit after it are one quantity, bound tighter than `*` and `/`:
        // `10 mm / 2 mm` is 5, not (10 mm / 2) mm = 5 mm². The unit keeps its own power
        // (`3 mm^2`). A name that is not a unit (`2 width`) stays an ordinary product.
        if glue && number {
            // A fraction of two numbers before a unit is one value, as sizes are written:
            // `1/2"` and `1/2 in` are half an inch (as the mixed number `2 1/8"` is one value).
            // After a division only written closed up: `1 in / 1/2 in` is 2, but
            // `width / 10 / 2 mm` is (width / 10) / 2 mm.
            if let (Some(Tok::Op('/')), Some(Tok::Num(d))) = (self.peek(), self.toks.get(self.pos + 1))
                && self.unit_at(self.pos + 2)
                && (!self.after_division(at) || self.closed_up(at, self.pos + 1))
            {
                let d = N::from(Value::num(*d));
                self.pos += 2;
                base = base.mul(d, true)?;
            }
            if self.unit_at(self.pos) {
                let feet = matches!(self.peek(), Some(Tok::Id(id)) if is_length_unit(id, FOOT_MM));
                let u = self.power(false)?;
                let whole = base.mul(u, false)?;
                return if feet { self.with_inches(whole) } else { Ok(whole) };
            }
        }
        if let Some(Tok::Op('^')) = self.peek() {
            self.pos += 1;
            self.enter()?;
            // The exponent is a plain number: `2^3 mm` stays 8 mm.
            let e = self.signed(false)?;
            self.depth -= 1;
            return base.pow(e);
        }
        Ok(base)
    }
    /// Feet written with inches after them (`5' 3"`, `5 ft 3 1/2 in`) are one length, as sizes are
    /// said: 5 ft and 3 in, not their product. Anything else after the feet is left to the caller.
    fn with_inches(&mut self, feet: N) -> Result<N, DocError> {
        let start = self.pos;
        if !matches!(feet.dims(), [1, 0, _]) || !matches!(self.toks.get(start), Some(Tok::Num(_))) {
            return Ok(feet);
        }
        let fraction = matches!((self.toks.get(start + 1), self.toks.get(start + 2)), (Some(Tok::Op('/')), Some(Tok::Num(_))));
        if !matches!(self.toks.get(start + if fraction { 3 } else { 1 }), Some(Tok::Id(id)) if is_length_unit(id, INCH_MM)) {
            return Ok(feet);
        }
        let inches = self.power(true)?;
        if !matches!(inches.dims(), [1, 0, _]) {
            // `3 in^2` and the like: not inches to add.
            self.not_inches = Some((start, inches, self.pos));
            self.pos = start;
            return Ok(feet);
        }
        Ok(feet.plus_inches(inches))
    }
    /// Whether the operand starting at token `i` is divided by: a `/` before it, past any signs.
    fn after_division(&self, i: usize) -> bool {
        let mut k = i;
        while k > 0 && matches!(self.toks.get(k - 1), Some(Tok::Op('+' | '-'))) {
            k -= 1;
        }
        k > 0 && matches!(self.toks.get(k - 1), Some(Tok::Op('/')))
    }
    /// Whether tokens `a` to `b` are written without spaces between them.
    fn closed_up(&self, a: usize, b: usize) -> bool {
        (a..b).all(|i| matches!((self.spans.get(i), self.spans.get(i + 1)), (Some(x), Some(y)) if x.1 == y.0))
    }
    /// Whether the token at `i` is a unit name, not called as a function.
    fn unit_at(&self, i: usize) -> bool {
        matches!(self.toks.get(i), Some(Tok::Id(id)) if unit(id).is_some()) && !matches!(self.toks.get(i + 1), Some(Tok::Op('(')))
    }
    fn atom(&mut self) -> Result<N, DocError> {
        match self.next() {
            Some(Tok::Num(v)) => Ok(Value::num(v).into()),
            Some(Tok::Op('(')) => {
                let v = self.expr()?;
                match self.next() {
                    Some(Tok::Op(')')) => Ok(v),
                    _ => Err(DocError::Expr("missing `)`".into())),
                }
            }
            Some(Tok::Id(id)) => {
                if let Some(Tok::Op('(')) = self.peek() {
                    self.pos += 1;
                    let mut args = Vec::new();
                    if !matches!(self.peek(), Some(Tok::Op(')'))) {
                        loop {
                            if args.len() >= MAX_ARGS {
                                return Err(DocError::Expr(format!("too many arguments to `{id}`")));
                            }
                            args.push(self.expr()?);
                            match self.next() {
                                Some(Tok::Op(',')) => continue,
                                Some(Tok::Op(')')) => break,
                                _ => return Err(DocError::Expr(format!("missing `)` after the arguments of `{id}`"))),
                            }
                        }
                    } else {
                        self.pos += 1;
                    }
                    return N::call(&id, &args, self.defaults);
                }
                // A name with dots: the coordinate of a point (`p1.x`). It is read as that
                // whatever the name is, so a point named `pi` is read like any other.
                if matches!(self.peek(), Some(Tok::Op('.'))) {
                    return self.coordinate(id);
                }
                match id.as_str() {
                    "pi" | "PI" => return Ok(Value::num(std::f64::consts::PI).into()),
                    _ => {}
                }
                if let Some(u) = unit(&id) {
                    return Ok(u.into());
                }
                (self.lookup)(&id)
            }
            Some(Tok::Op(c)) => Err(DocError::Expr(format!("unexpected `{c}`"))),
            None => Err(DocError::Expr("unexpected end of expression".into())),
        }
    }
    /// The coordinate of a point: a name with dots (`p1.x`, `l1.start.x`). The name before the
    /// last dot is the point; the one after it is the coordinate (`x` or `y`).
    fn coordinate(&mut self, first: String) -> Result<N, DocError> {
        let Some(members) = self.members else {
            return Err(DocError::Expr("a point's coordinate is only available in a sketch point's expression".into()));
        };
        let mut segments = vec![first];
        while matches!(self.peek(), Some(Tok::Op('.'))) {
            self.pos += 1;
            match self.next() {
                Some(Tok::Id(next)) => segments.push(next),
                _ => return Err(DocError::Expr("a name with dots names a point's coordinate".into())),
            }
        }
        let last = segments.len().saturating_sub(1);
        let member = segments.get(last).cloned().unwrap_or_default();
        let point = segments[..last].join(".");
        members(&point, &member)
    }
}

/// A unit-less number next to a value with these powers, in that value's default unit. 0 is 0 in
/// every unit. A default that is NaN refuses the number ([`eval_with_units_given`]), and one that is
/// infinite refuses a 0 too ([`length_needs_no_unit`]).
fn scale_bare(x: Value, dims: Dims, d: Defaults) -> Result<f64, DocError> {
    match Kind::of_dims(dims) {
        Some(k) if x.unitless() && (x.v != 0.0 || d.scale(k).is_infinite()) => {
            let scale = d.scale(k);
            if !scale.is_finite() { Err(DocError::Expr("a number needs a unit".into())) } else { Ok(x.v * scale) }
        }
        _ => Ok(x.v),
    }
}

fn add(a: Value, b: Value, sub: bool, d: Defaults) -> Result<Value, DocError> {
    let dims = if a.unitless() {
        b.dims()
    } else if b.unitless() || a.same_dims(&b) {
        a.dims()
    } else {
        return Err(DocError::Expr(format!("cannot {} {} and {}", if sub { "subtract" } else { "add" }, a.describe(), b.describe())));
    };
    let (x, y) = (scale_bare(a, dims, d)?, scale_bare(b, dims, d)?);
    Ok(Value::with_dims(if sub { x - y } else { x + y }, dims))
}

/// Unit powers combined power by power with `f`, each within ±16 (checked as a range: `abs` of
/// -128, which 16 × -8 makes, overflows).
fn combine(a: Dims, b: Dims, f: impl Fn(i8, i8) -> Option<i8>) -> Result<Dims, DocError> {
    let mut out = [0; 3];
    for (o, (x, y)) in out.iter_mut().zip(a.into_iter().zip(b)) {
        *o = f(x, y).filter(|p| (-16..=16).contains(p)).ok_or_else(|| DocError::Expr("unit powers too large".into()))?;
    }
    Ok(out)
}

fn mul(a: Value, b: Value, div: bool) -> Result<Value, DocError> {
    if div && b.v == 0.0 {
        return Err(DocError::Expr("division by zero".into()));
    }
    let dims = combine(a.dims(), b.dims(), |x, y| if div { x.checked_sub(y) } else { x.checked_add(y) })?;
    Ok(Value::with_dims(if div { a.v / b.v } else { a.v * b.v }, dims))
}

fn modulo(a: Value, b: Value, d: Defaults) -> Result<Value, DocError> {
    let dims = if a.unitless() { b.dims() } else { a.dims() };
    if !(a.unitless() || b.unitless() || a.same_dims(&b)) {
        return Err(DocError::Expr(format!("cannot take {} modulo {}", a.describe(), b.describe())));
    }
    let (x, y) = (scale_bare(a, dims, d)?, scale_bare(b, dims, d)?);
    if y == 0.0 {
        return Err(DocError::Expr("modulo by zero".into()));
    }
    // Unit conversion leaves the quotient an ulp or two off a whole number (`3 in % 1 in` divides
    // 76.2 mm by 25.4 mm), and the exact remainder is then almost a whole divisor instead of 0. A
    // quotient that close to a whole number is that number, so the remainder is 0. Past 1e12 the
    // quotient has no fraction left to judge, so the exact remainder stands.
    let q = x / y;
    let nearest = q.round();
    if nearest != 0.0 && nearest.abs() < 1e12 && (q - nearest).abs() <= 4.0 * f64::EPSILON * nearest.abs() {
        return Ok(Value::with_dims(0.0, dims));
    }
    Ok(Value::with_dims(x.rem_euclid(y), dims))
}

fn pow(base: Value, e: Value) -> Result<Value, DocError> {
    if !e.unitless() {
        return Err(DocError::Expr(format!("an exponent must be a unit-less number, not {}", e.describe())));
    }
    let n = e.v;
    let k = if (n - n.round()).abs() < 1e-12 && n.abs() < 16.0 { n.round() as i8 } else { 0 };
    if !base.unitless() && k == 0 && n != 0.0 {
        return Err(DocError::Expr("a value with units needs a small whole-number exponent".into()));
    }
    Ok(Value::with_dims(base.v.det_powf(n), combine(base.dims(), [k; 3], i8::checked_mul)?))
}

/// The whole number of quarter turns an angle in radians is, if it is one up to rounding: `90 deg`
/// is stored as a rounded pi/2, so its cosine came out 6.1e-17 instead of 0. Within 4 ulps of the
/// quarter-turn count and below 1e12 quarter turns, where an ulp is still far smaller than a
/// quarter turn; zero is not matched, as a tiny angle's sine is the angle.
fn quarter_turns(a: f64) -> Option<i64> {
    let q = a / std::f64::consts::FRAC_PI_2;
    let n = q.round();
    (n != 0.0 && n.abs() < 1e12 && (q - n).abs() <= 4.0 * f64::EPSILON * n.abs()).then_some(n as i64)
}

/// `x`, or 1 or -1 when it is one of them up to rounding. A ratio of equal lengths written in two
/// units (`76.2 mm / 3 in`) comes out an ulp or two off 1, and `asin` or `acos` of it was refused
/// as outside -1 to 1, or gave an angle of 1e-6 degrees for 0. Within 4 ulps of 1, as the
/// quarter-turn and rounding checks count it; an angle that small is below what a design holds.
fn snap_to_one(x: f64) -> f64 {
    if (x.abs() - 1.0).abs() <= 4.0 * f64::EPSILON { x.signum() } else { x }
}

fn call(f: &str, args: &[Value], d: Defaults) -> Result<Value, DocError> {
    let one = || match args {
        [a] => Ok(*a),
        _ => Err(DocError::Expr(format!("`{f}` takes one argument"))),
    };
    let two = || match args {
        [a, b] => Ok((*a, *b)),
        _ => Err(DocError::Expr(format!("`{f}` takes two arguments"))),
    };
    let rad = |a: Value| match a.kind() {
        Some(Kind::Angle) => Ok(a.v),
        Some(Kind::Unitless) => Ok(a.v * d.ang),
        _ => Err(DocError::Expr(format!("`{f}` needs an angle, not {}", a.describe()))),
    };
    let num = |a: Value| if a.unitless() { Ok(a.v) } else { Err(DocError::Expr(format!("`{f}` needs a unit-less number, not {}", a.describe()))) };
    let same = |a: Value, b: Value| -> Result<(Value, Value), DocError> {
        // Bring a bare number to the other operand's unit (as in `a + b`).
        let z = add(a, Value { v: 0.0, ..b }, false, d)?;
        let w = add(b, Value { v: 0.0, ..a }, false, d)?;
        Ok((z, w))
    };
    let unit_fn = |x: f64, a: Value| Value { v: x, ..a };
    Ok(match f {
        "sin" => {
            let a = rad(one()?)?;
            Value::num(match quarter_turns(a) {
                Some(n) => [0.0, 1.0, 0.0, -1.0][n.rem_euclid(4) as usize],
                None => a.det_sin(),
            })
        }
        "cos" => {
            let a = rad(one()?)?;
            Value::num(match quarter_turns(a) {
                Some(n) => [1.0, 0.0, -1.0, 0.0][n.rem_euclid(4) as usize],
                None => a.det_cos(),
            })
        }
        "tan" => {
            let a = rad(one()?)?;
            // Only a half turn is exact: the tangent of an odd quarter turn is not a number.
            Value::num(match quarter_turns(a) {
                Some(n) if n % 2 == 0 => 0.0,
                _ => a.det_tan(),
            })
        }
        "asin" | "acos" => {
            let x = snap_to_one(num(one()?)?);
            if !(-1.0..=1.0).contains(&x) {
                return Err(DocError::Expr(format!("`{f}` needs a number between -1 and 1")));
            }
            Value::angle(if f == "asin" { x.det_asin() } else { x.det_acos() })
        }
        "atan" => Value::angle(num(one()?)?.det_atan()),
        "atan2" => {
            let (y, x) = two()?;
            let (y, x) = same(y, x)?;
            if !y.same_dims(&x) {
                return Err(DocError::Expr("`atan2` needs two values with the same units".into()));
            }
            Value::angle(y.v.det_atan2(x.v))
        }
        "sqrt" => {
            let a = one()?;
            if a.dims().iter().any(|p| p % 2 != 0) {
                return Err(DocError::Expr("sqrt of an odd power of a unit".into()));
            }
            if a.v < 0.0 {
                return Err(DocError::Expr("sqrt of a negative number".into()));
            }
            Value::with_dims(a.v.sqrt(), a.dims().map(|p| p / 2))
        }
        "abs" => {
            let a = one()?;
            unit_fn(a.v.abs(), a)
        }
        "sign" => {
            let x = one()?.v;
            // `f64::signum` gives 1 for +0 and -1 for -0; the sign of zero is 0.
            Value::num(if x == 0.0 { 0.0 } else { x.signum() })
        }
        "floor" | "ceil" | "round" | "trunc" => {
            let a = one()?;
            // Round in the value's own default unit (round(2.4 in) = 2 in for an inch parameter).
            let scale = scale_bare(Value::num(1.0), a.dims(), d)?;
            let x = if scale != 0.0 { a.v / scale } else { a.v };
            // Unit conversions leave a rounding error of an ulp or two (`3 in / 1 in` is
            // 2.9999999999999996): a value that close to a whole number is that number, so `floor`
            // does not drop to 2. The tolerance is relative to the whole number, so a tiny value
            // never snaps to 0, and it stays under 1/8 so no real fraction is absorbed.
            let nearest = x.round();
            let x = if (x - nearest).abs() <= (4.0 * f64::EPSILON * nearest.abs()).min(0.125) { nearest } else { x };
            let r = match f {
                "floor" => x.floor(),
                "ceil" => x.ceil(),
                "trunc" => x.trunc(),
                _ => x.round(),
            };
            unit_fn(r * if scale != 0.0 { scale } else { 1.0 }, a)
        }
        "exp" => Value::num(num(one()?)?.det_exp()),
        "sinh" => Value::num(num(one()?)?.det_sinh()),
        "cosh" => Value::num(num(one()?)?.det_cosh()),
        "tanh" => Value::num(num(one()?)?.det_tanh()),
        "asinh" => Value::num(num(one()?)?.det_asinh()),
        "acosh" => {
            let x = snap_to_one(num(one()?)?);
            if !(x >= 1.0) {
                return Err(DocError::Expr("`acosh` needs a number of at least 1".into()));
            }
            Value::num(x.det_acosh())
        }
        "atanh" => {
            let x = num(one()?)?;
            if !(x > -1.0 && x < 1.0) {
                return Err(DocError::Expr("`atanh` needs a number between -1 and 1, both excluded".into()));
            }
            Value::num(x.det_atanh())
        }
        "ln" | "log" | "log10" => {
            let x = num(one()?)?;
            if x <= 0.0 {
                return Err(DocError::Expr(format!("`{f}` needs a positive number")));
            }
            Value::num(if f == "ln" { x.det_ln() } else { x.det_log10() })
        }
        "hypot" => {
            let (a, b) = two()?;
            let (a, b) = same(a, b)?;
            if !a.same_dims(&b) {
                return Err(DocError::Expr("`hypot` needs two values with the same units".into()));
            }
            unit_fn(a.v.det_hypot(b.v), a)
        }
        "pow" => {
            let (a, b) = two()?;
            pow(a, b)?
        }
        "mod" => {
            let (a, b) = two()?;
            modulo(a, b, d)?
        }
        "if" => {
            let [c, then, otherwise] = args else { return Err(DocError::Expr("`if` needs three values: if(condition, then, else)".into())) };
            let condition = num(*c)?;
            let (x, y) = same(*then, *otherwise)?;
            if !x.same_dims(&y) {
                return Err(DocError::Expr("`if` needs `then` and `else` with the same units".into()));
            }
            if condition != 0.0 { x } else { y }
        }
        "lt" | "le" | "gt" | "ge" | "eq" | "ne" => {
            let (a, b) = two()?;
            let (a, b) = same(a, b)?;
            if !a.same_dims(&b) {
                return Err(DocError::Expr(format!("`{f}` needs two values with the same units")));
            }
            let equal = (a.v - b.v).abs() <= 1e-9 * a.v.abs().max(b.v.abs()).max(1.0);
            let yes = match f {
                "lt" => a.v < b.v && !equal,
                "le" => a.v < b.v || equal,
                "gt" => a.v > b.v && !equal,
                "ge" => a.v > b.v || equal,
                "eq" => equal,
                _ => !equal,
            };
            Value::num(if yes { 1.0 } else { 0.0 })
        }
        "min" | "max" => {
            let Some(first) = args.first().copied() else { return Err(DocError::Expr(format!("`{f}` needs arguments"))) };
            let mut acc = first;
            for a in args.iter().skip(1) {
                let (x, y) = same(*a, acc)?;
                if !x.same_dims(&y) {
                    return Err(DocError::Expr(format!("`{f}` needs values with the same units")));
                }
                acc = if (f == "min" && x.v < y.v) || (f == "max" && x.v > y.v) { x } else { y };
            }
            acc
        }
        _ => return Err(DocError::Expr(format!("unknown function `{f}`"))),
    })
}

/// Evaluate a count: a unit-less whole number. A value with a unit says how to fix it, and a
/// fraction is refused rather than rounded to a different number of copies.
pub fn eval_count(s: &str, vals: &BTreeMap<String, Value>) -> Result<f64, DocError> {
    let e = s.trim();
    let value = eval_with(e, &|n| vals.get(n).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter `{n}`"))))?;
    if let Some(kind) = value.kind().filter(|kind| *kind != Kind::Unitless) {
        let subject = if vals.contains_key(e) { format!("`{e}`") } else { "this expression".into() };
        let remedy = if vals.contains_key(e) { "set its Unit to none to use it as a count" } else { "use a unit-less expression as a count" };
        return Err(DocError::Expr(format!("{subject} is {} ({}); {remedy}", value.describe(), kind.default_unit())));
    }
    let n = value.to_kind(Kind::Unitless)?;
    // Allow float noise such as `10 / 3 * 3`, never a real fraction.
    if !n.is_finite() || (n - n.round()).abs() > 1e-9 {
        return Err(DocError::Expr(format!("a count must be a whole number; `{e}` is {n}")));
    }
    Ok(n.round())
}

/// Evaluate an expression; `lookup` resolves parameter names. Bare numbers are in the default
/// units (mm, degrees, grams…).
pub fn eval_with(s: &str, lookup: &dyn Fn(&str) -> Result<Value, DocError>) -> Result<Value, DocError> {
    eval_with_defaults(s, lookup, Defaults::default())
}

/// Evaluate an expression with extra local bindings (such as `step` or `t`) resolved before
/// falling back to `lookup`.
pub fn eval_with_vars(s: &str, vars: &[(&str, Value)], lookup: &dyn Fn(&str) -> Result<Value, DocError>) -> Result<Value, DocError> {
    eval_with(s, &|name| {
        if let Some((_, val)) = vars.iter().find(|(k, _)| *k == name) {
            return Ok(*val);
        }
        lookup(name)
    })
}

/// Evaluate an expression whose names with dots read a point's coordinate (`p1.x`):
/// `members` resolves the point's name and the coordinate (`x` or `y`) to its value.
pub fn eval_with_members(
    s: &str,
    lookup: &dyn Fn(&str) -> Result<Value, DocError>,
    members: &dyn Fn(&str, &str) -> Result<Value, DocError>,
) -> Result<Value, DocError> {
    eval_with_defaults_members(s, lookup, Some(members), Defaults::default())
}

/// Evaluate an expression reading bare numbers next to lengths / angles in `defaults`.
pub fn eval_with_defaults(s: &str, lookup: &dyn Fn(&str) -> Result<Value, DocError>, defaults: Defaults) -> Result<Value, DocError> {
    eval_with_defaults_members(s, lookup, None, defaults)
}

/// [`eval_with_defaults`], with the coordinates of points the expression may read.
pub fn eval_with_defaults_members(
    s: &str,
    lookup: &dyn Fn(&str) -> Result<Value, DocError>,
    members: Option<&dyn Fn(&str, &str) -> Result<Value, DocError>>,
    defaults: Defaults,
) -> Result<Value, DocError> {
    let v: Value = parse(s, lookup, members, defaults)?;
    if !v.v.is_finite() {
        return Err(DocError::Expr(format!("`{s}` is not a finite number")));
    }
    Ok(v)
}

/// Every value an expression takes while the names `lookup` resolves are in their ranges, read
/// as [`eval_with_defaults`] reads it.
pub fn eval_spread(s: &str, lookup: &dyn Fn(&str) -> Result<Spread, DocError>, defaults: Defaults) -> Result<Spread, DocError> {
    parse(s, lookup, None, defaults)
}

fn parse<N: Number>(
    s: &str,
    lookup: &dyn Fn(&str) -> Result<N, DocError>,
    members: Option<&dyn Fn(&str, &str) -> Result<N, DocError>>,
    defaults: Defaults,
) -> Result<N, DocError> {
    let (toks, spans): (Vec<Tok>, Vec<(usize, usize)>) = lex_spans(s)?.into_iter().map(|(t, a, b)| (t, (a, b))).unzip();
    if toks.is_empty() {
        if let Some((name, _)) = definition(s) {
            return Err(DocError::Expr(format!("`{name} =` needs a value after the `=`")));
        }
        return Err(DocError::Expr("empty expression".into()));
    }
    let mut p = Parser { toks, spans, pos: 0, lookup, members, depth: 0, defaults, not_inches: None };
    let v = p.expr()?;
    if p.pos < p.toks.len() {
        return Err(DocError::Expr(format!("unexpected input in `{s}`")));
    }
    Ok(v)
}

/// One parameter to evaluate: name, expression and unit (`mm`, `in`, `deg`, empty…).
#[derive(Clone, Debug, PartialEq)]
pub struct ParamDef {
    pub name: String,
    pub expr: String,
    pub unit: String,
}

/// Evaluate all parameters in dependency order: values (mm, rad, g, unit-less…) and errors by
/// name. Circular references are reported with their path (`a → b → a`). `doc_len` is the
/// document's length unit in mm (bare numbers of unit-less-unit parameters next to lengths).
pub fn eval_params(params: &[ParamDef], doc_len: f64) -> (BTreeMap<String, Value>, BTreeMap<String, String>) {
    #[cfg(test)]
    crate::param_lookup_tests::count_definitions(params.len());
    // Each command evaluates the design's parameters (every named feature input is one) several
    // times over, mostly unchanged: the last few results are kept (per thread) for the same
    // definitions, compared in full.
    type Evaluated = (BTreeMap<String, Value>, BTreeMap<String, String>);
    thread_local! {
        static LAST: std::cell::RefCell<Vec<(Vec<ParamDef>, u64, Evaluated)>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    let key = doc_len.to_bits();
    let hit = LAST.with(|last| {
        let mut last = last.borrow_mut();
        if let Some(at) = last.iter().position(|(defs, len, _)| *len == key && defs.as_slice() == params) {
            let entry = last.remove(at);
            let out = entry.2.clone();
            last.push(entry);
            return Some(out);
        }
        // A design built command by command appends literal feature inputs at the end of an
        // otherwise unchanged parameter list. When the prefix had no errors, none of its values
        // can change (no unresolved name could be satisfied by the new inputs), and literal inputs
        // with fresh names evaluate independently in O(added).
        let at = last.iter().position(|(defs, len, (_, errs))| {
            *len == key && errs.is_empty() && !defs.is_empty() && params.len() > defs.len() && params[..defs.len()] == defs[..]
        })?;
        let added = &params[last[at].0.len()..];
        {
            let done = &last[at].2.0;
            let mut seen = std::collections::HashSet::with_capacity(added.len());
            if !added.iter().all(|p| !done.contains_key(&p.name) && seen.insert(p.name.as_str()) && references(&p.expr).is_empty()) {
                return None;
            }
        }
        let mut entry = last.remove(at);
        for p in added {
            match eval_constant(p, doc_len) {
                Ok(v) => {
                    entry.2.0.insert(p.name.clone(), v);
                }
                Err(e) => {
                    let msg = e.to_string();
                    entry.2.1.insert(p.name.clone(), msg.strip_prefix("expression: ").unwrap_or(&msg).to_string());
                }
            }
        }
        entry.0.extend_from_slice(added);
        let out = entry.2.clone();
        last.push(entry);
        Some(out)
    });
    if let Some(out) = hit {
        return out;
    }
    let out = eval_params_uncached(params, doc_len);
    LAST.with(|last| {
        let mut last = last.borrow_mut();
        if last.len() >= 4 {
            last.remove(0);
        }
        last.push((params.to_vec(), key, out.clone()));
    });
    out
}

/// Evaluate all parameters in dependency order, starting from pre-evaluated read-only `driven`
/// values (such as solved driven sketch dimensions, #14426) and `unavailable` errors (such as
/// forward or self-referenced driven dimensions). When both maps are empty, delegates to the
/// cached [`eval_params`] fast path.
pub fn eval_params_with_driven(
    params: &[ParamDef],
    driven: &BTreeMap<String, Value>,
    unavailable: &BTreeMap<String, String>,
    doc_len: f64,
) -> (BTreeMap<String, Value>, BTreeMap<String, String>) {
    if driven.is_empty() && unavailable.is_empty() {
        return eval_params(params, doc_len);
    }
    eval_params_uncached_with(params, driven.clone(), unavailable.clone(), doc_len)
}

/// [`eval_params`], worked out.
fn eval_params_uncached(params: &[ParamDef], doc_len: f64) -> (BTreeMap<String, Value>, BTreeMap<String, String>) {
    eval_params_uncached_with(params, BTreeMap::new(), BTreeMap::new(), doc_len)
}

/// The error `e` of a parameter, as the error of a parameter that reads it quotes it
/// (`` `a` has an error: e ``). `e` may quote the error of what its own parameter reads, and so on
/// down a chain of parameters. Quoted whole each time, the errors of a chain behind one parameter
/// with an error grow with the square of its length: 172 MB for 4,000 parameters. So an error
/// quotes at most [`MAX_QUOTED`] parameters: the nearest ones, `…` for the ones left out, and
/// the last one with its error, which is the one to fix.
fn quoted_error(e: &str) -> std::borrow::Cow<'_, str> {
    const QUOTE: &str = "` has an error: ";
    const LEFT_OUT: &str = "… ";
    // Where each parameter that `e` quotes starts in it, nearest first, and where they end.
    let mut starts = Vec::new();
    let mut at = 0;
    while starts.len() <= MAX_QUOTED
        && let Some(name) = e.get(at..).and_then(|rest| rest.strip_prefix('`'))
        && let Some(end) = name.find(QUOTE)
        && !name.get(..end).is_some_and(|name| name.contains('`'))
    {
        starts.push(at);
        at += 1 + end + QUOTE.len();
    }
    let rest = e.get(at..).unwrap_or_default();
    // The nearest ones that stay: one place is the quoting parameter's, one the last one's.
    let keep = MAX_QUOTED - 2;
    let nearest = e.get(..starts.get(keep).copied().unwrap_or(at)).unwrap_or_default();
    if rest.starts_with(LEFT_OUT) && starts.len() > keep {
        format!("{nearest}{rest}").into()
    } else if !rest.starts_with(LEFT_OUT) && starts.len() >= MAX_QUOTED {
        let last = starts.last().and_then(|last| e.get(*last..)).unwrap_or_default();
        format!("{nearest}{LEFT_OUT}{last}").into()
    } else {
        e.into()
    }
}

/// Most parameters that one parameter's error quotes (`` `a` has an error: `b` has an error: … ``).
const MAX_QUOTED: usize = 8;

/// Evaluate `params` in dependency order, starting from the values `done` and the errors
/// `errors` of names they may read, without the kept results of [`eval_params`].
pub(crate) fn eval_params_uncached_with(
    params: &[ParamDef],
    mut done: BTreeMap<String, Value>,
    mut errors: BTreeMap<String, String>,
    doc_len: f64,
) -> (BTreeMap<String, Value>, BTreeMap<String, String>) {
    #[cfg(test)]
    crate::param_lookup_tests::count_definitions(params.len());
    let index: BTreeMap<&str, &ParamDef> = params.iter().map(|p| (p.name.as_str(), p)).collect();
    /// A parameter being worked out: the parameters its expression reads that are still to be
    /// read, the one being read, and the values of the ones read.
    struct Open<'a> {
        def: &'a ParamDef,
        reads: std::vec::IntoIter<String>,
        reading: String,
        vals: BTreeMap<String, Value>,
    }
    /// What a parameter does about the next one it reads.
    enum Read<'a> {
        Known(Result<Value, DocError>),
        /// It is being worked out itself, at this place of the list: a loop.
        Loop(usize),
        Open(&'a ParamDef),
    }
    fn start(def: &ParamDef) -> Open<'_> {
        Open { def, reads: references(&def.expr).into_iter(), reading: String::new(), vals: BTreeMap::new() }
    }
    let message = |e: &DocError| {
        let msg = e.to_string();
        msg.strip_prefix("expression: ").unwrap_or(&msg).to_string()
    };
    // The parameters being worked out, each read by the one before it, and each one's place in
    // that list by its name. A list rather than calls of a function, so a chain of parameters can
    // be as long as the design holds whichever end of it is listed first (#23823): the calls
    // stopped 512 deep with "parameters nested too deeply".
    let mut open: Vec<Open> = Vec::new();
    let mut place: BTreeMap<&str, usize> = BTreeMap::new();
    for p in params {
        if done.contains_key(&p.name) || errors.contains_key(&p.name) {
            continue;
        }
        let Some(first) = index.get(p.name.as_str()).copied() else { continue };
        place.insert(first.name.as_str(), 0);
        open.push(start(first));
        // What the parameter that the last of `open` reads came to, once it is known.
        let mut read: Option<Result<Value, DocError>> = None;
        while let Some(top) = open.last_mut() {
            match read.take() {
                Some(Ok(v)) => {
                    top.vals.insert(std::mem::take(&mut top.reading), v);
                }
                // What it reads has an error, so it has that error too.
                Some(Err(e)) => {
                    errors.insert(top.def.name.clone(), message(&e));
                    place.remove(top.def.name.as_str());
                    open.pop();
                    read = Some(Err(e));
                    continue;
                }
                None => {}
            }
            let Some(name) = top.reads.next() else {
                // Most parameters are named feature inputs with a literal value ("10 mm"): those
                // are worked out once (per thread) rather than parsed again on every evaluation.
                let r = if top.vals.is_empty() {
                    eval_constant(top.def, doc_len)
                } else {
                    eval_def(top.def, &|n| top.vals.get(n).copied().ok_or_else(|| DocError::Expr(format!("unknown parameter `{n}`"))), doc_len)
                };
                match &r {
                    Ok(v) => {
                        done.insert(top.def.name.clone(), *v);
                    }
                    Err(e) => {
                        errors.insert(top.def.name.clone(), message(e));
                    }
                }
                place.remove(top.def.name.as_str());
                open.pop();
                read = Some(r);
                continue;
            };
            let next = if let Some(v) = done.get(&name) {
                Read::Known(Ok(*v))
            } else if let Some(e) = errors.get(&name) {
                Read::Known(Err(DocError::Expr(format!("`{name}` has an error: {}", quoted_error(e)))))
            } else if let Some(def) = index.get(name.as_str()).copied() {
                place.get(name.as_str()).map_or(Read::Open(def), |at| Read::Loop(*at))
            } else {
                Read::Known(Err(DocError::Expr(format!("unknown parameter `{name}`"))))
            };
            top.reading = name;
            match next {
                Read::Known(r) => read = Some(r),
                Read::Loop(at) => {
                    let names: Vec<&str> = open.iter().skip(at).map(|o| o.def.name.as_str()).collect();
                    read = Some(Err(circular(&names)));
                }
                Read::Open(def) => {
                    place.insert(def.name.as_str(), open.len());
                    open.push(start(def));
                }
            }
        }
    }
    (done, errors)
}

/// The error of a loop of parameters: each of `names` reads the next, and the last reads the first.
fn circular(names: &[&str]) -> DocError {
    /// Most parameters of a loop that its error names one by one (`a → b → a`): as many as were
    /// named when the evaluation stopped 512 parameters deep.
    const MAX_NAMED: usize = 513;
    let first = names.first().copied().unwrap_or_default();
    // Every parameter of a loop keeps this message, so a longer loop names only its start: named
    // whole, the messages of a loop of n parameters would hold n² names.
    let path = if names.len() > MAX_NAMED {
        format!("{} → … → {first} ({} parameters)", names.iter().take(3).copied().collect::<Vec<_>>().join(" → "), names.len())
    } else {
        names.iter().copied().chain([first]).collect::<Vec<_>>().join(" → ")
    };
    let itself = if names.len() == 1 { " (a parameter can't use itself)" } else { "" };
    DocError::Expr(format!("circular reference: {path}{itself}"))
}

/// One parameter's value: its expression in its unit, with the values of the parameters it
/// refers to from `lookup`.
pub fn eval_def(p: &ParamDef, lookup: &dyn Fn(&str) -> Result<Value, DocError>, doc_len: f64) -> Result<Value, DocError> {
    let (kind, _) = unit_info(&p.unit).unwrap_or((Kind::Length, 1.0));
    let defaults = Defaults::for_unit(&p.unit, doc_len);
    let x = eval_with_defaults(&p.expr, lookup, defaults)?.to_kind_in(kind, defaults)?;
    Ok(Value::of_kind(kind, x))
}

/// [`eval_def`] of a parameter whose expression names no other parameter, remembered by its
/// expression, unit and the design's length unit.
fn eval_constant(p: &ParamDef, doc_len: f64) -> Result<Value, DocError> {
    type Seen = std::collections::HashMap<u64, std::collections::HashMap<String, std::collections::HashMap<String, Result<Value, DocError>>>>;
    thread_local! {
        static SEEN: std::cell::RefCell<(Seen, usize)> = std::cell::RefCell::new((std::collections::HashMap::new(), 0));
    }
    let len_bits = doc_len.to_bits();
    if let Some(hit) =
        SEEN.with(|seen| seen.borrow().0.get(&len_bits).and_then(|u| u.get(p.unit.as_str())).and_then(|e| e.get(p.expr.as_str())).cloned())
    {
        return hit;
    }
    let out = eval_def(p, &|n| Err(DocError::Expr(format!("unknown parameter `{n}`"))), doc_len);
    SEEN.with(|seen| {
        let mut seen = seen.borrow_mut();
        if seen.1 >= 1 << 16 {
            seen.0.clear();
            seen.1 = 0;
        }
        if seen.0.entry(len_bits).or_default().entry(p.unit.clone()).or_default().insert(p.expr.clone(), out.clone()).is_none() {
            seen.1 += 1;
        }
    });
    out
}

/// Dependency edges between parameters: (parameter, parameter it references).
pub fn param_edges(params: &[ParamDef]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for p in params {
        for r in references(&p.expr) {
            out.push((p.name.clone(), r));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;

    fn ev(s: &str, k: Kind) -> Result<f64, DocError> {
        let look = |n: &str| match n {
            "width" => Ok(Value::length(40.0)),
            "ang" => Ok(Value::angle(std::f64::consts::FRAC_PI_2)),
            "count" => Ok(Value::num(3.0)),
            _ => Err(DocError::Expr(format!("unknown {n}"))),
        };
        eval_with(s, &look)?.to_kind(k)
    }

    fn def(n: &str, e: &str, u: &str) -> ParamDef {
        ParamDef { name: n.into(), expr: e.into(), unit: u.into() }
    }

    /// What an expression means without the design's unit, whatever the values are: a number that
    /// makes no difference now (`max(w, 1)`, the branch not taken, two lengths compared first)
    /// still needs its unit, and a count, a factor and a 0 don't.
    #[test]
    fn units_are_given_or_not_whatever_the_values_are() {
        let look = |name: &str| match name {
            "w" => Ok(Value::length(10.0)),
            "v" => Ok(Value::length(5.0)),
            "n" => Ok(Value::num(0.0)),
            _ => Err(DocError::Expr(format!("unknown parameter `{name}`"))),
        };
        for (e, want) in [("w + 1 mm", 11.0), ("2 * w", 20.0), ("max(w, 0)", 10.0), ("if(gt(w, 0), w, 0)", 10.0), ("pow(w / 1 mm, 2) * 1 mm", 100.0)]
        {
            assert_eq!(eval_with_units_given(e, &look), Some(Value::length(want)), "{e}");
        }
        assert_eq!(eval_with_units_given("n + 1", &look), Some(Value::num(1.0)));
        // No value where the count is 1: that says nothing of the units (#39398).
        assert_eq!(eval_with_units_given("w / (n - 1)^2", &look), Some(Value::length(10.0)));
        for e in [
            "w / (n - 1)^2 + 1",
            "w + 1",
            "max(w, 1)",
            "if(gt(w, 3), w, 0)",
            "if(gt(w, v), w, if(gt(v, 3), 0, w))",
            "if(1, w, 7)",
            "w + n",
            "sqrt(w * w + 1)",
            "w % 3",
            "round(w)",
        ] {
            assert_eq!(eval_with_units_given(e, &look), None, "{e}");
        }
    }

    /// A length that is the same in every design unit is so for every value of the parameters: a
    /// number without a unit added only for some of them (`n` past 100, or not 0) still needs one.
    #[test]
    fn a_length_needs_no_unit_only_when_no_value_brings_one_in() {
        let look = |name: &str| match name {
            "w" => Ok(Value::length(10.0)),
            "n" => Ok(Value::num(0.0)),
            "a" => Ok(Value::with_dims(4.0, [2, 0, 0])),
            _ => Err(DocError::Expr(format!("unknown parameter `{name}`"))),
        };
        for e in ["w", "2 * w", "w + 1 mm", "max(w, 0)", "if(gt(w, 0), w, 0)", "if(gt(n, 100), w, 2 * w)", "w * sin(30)", "(n / 8) * 1 in", "sqrt(a)"]
        {
            assert!(length_needs_no_unit(e, &look), "{e}");
        }
        for e in [
            "w + 1",
            "w + n",
            "w + if(gt(n, 100), 1, 0)",
            "w + max(n - 100, 0) / 8",
            "w + floor(n / 100)",
            "max(w, 1)",
            "round(w)",
            "sqrt(a + n)",
            "n",
            "7",
        ] {
            assert!(!length_needs_no_unit(e, &look), "{e}");
        }
        // In a formula with no place for the unit the lengths become numbers instead.
        for (e, want) in [
            ("max(w, 1/4)", Some("(max((w / 1 mm), 1/4)) * 1 mm")),
            ("w + if(gt(n, 100), 1, 0)", Some("((w / 1 mm) + if(gt(n, 100), 1, 0)) * 1 mm")),
            ("round(w)", Some("(round((w / 1 mm))) * 1 mm")),
            ("max(w, 1 in)", None),
            ("sqrt(a + 1)", None),
        ] {
            assert_eq!(in_numbers_of(e, "mm", 1.0, &look).as_deref(), want, "{e}");
        }
        let inches = in_numbers_of("w + if(gt(n, 100), 1, 0)", "in", INCH_MM, &look).unwrap();
        let past = |name: &str| if name == "n" { Ok(Value::num(101.0)) } else { look(name) };
        assert!((eval_with(&inches, &past).unwrap().v - 35.4).abs() < 1e-9, "{inches}");
    }

    /// The unit goes where a bare number is a length: into an argument, a product and a branch, and nowhere when
    /// no place makes it mean the same in every unit.
    #[test]
    fn a_unit_is_written_on_the_bare_numbers_that_are_lengths() {
        let look = |name: &str| match name {
            "w" => Ok(Value::length(10.0)),
            "n" => Ok(Value::num(3.0)),
            _ => Err(DocError::Expr(format!("unknown parameter `{name}`"))),
        };
        for (e, want) in [
            ("max(w, 1)", Some("max(w, 1 in)")),
            ("w + 2*3", Some("w + 2 in*3")),
            ("w*2+1/2", Some("w*2+1 in/2")),
            ("w + 1/4/2", Some("w + 1 in/4/2")),
            ("if(gt(w, 1), w, 2)", Some("if(gt(w, 1 in), w, 2 in)")),
            ("if(gt(n, 2), 4, w)", Some("if(gt(n, 2), 4 in, w)")),
            ("max(w, 3 mm) + 1", Some("max(w, 3 mm) + 1 in")),
            ("w + n", None),
            ("round(w)", None),
            ("sqrt(w * w + 1)", None),
            ("w * w + 1", None),
            ("(1/4)", Some("(1 in/4)")),
            ("w + 1*1*1*1*1*1*1", None),
        ] {
            assert_eq!(with_unit_on_bare_lengths(e, "in", INCH_MM, &look).as_deref(), want, "{e}");
        }
        // `2 in^n` is a length only while `n` is 1: it would be an area at 2.
        let once = |name: &str| if name == "n" { Ok(Value::num(1.0)) } else { look(name) };
        for (e, want) in [
            ("w + 2^n", None),
            ("max(w, pow(2, n))", None),
            ("w + 3 * 2^n", Some("w + 3 in * 2^n")),
            ("w + n * 2", Some("w + n * 2 in")),
            // The unit is on the whole power here, 4 in: nothing in it can change.
            ("w + 2^2", Some("w + 2^2 in")),
        ] {
            assert_eq!(with_unit_on_bare_lengths(e, "in", INCH_MM, &once).as_deref(), want, "{e}");
        }
    }

    /// `Kind::ALL` lists every kind once: a new kind fails to build in this match, which counts
    /// them, so it can't be left out of `ALL` (where `of_dims` would never find it).
    #[test]
    fn every_kind_is_listed_once() {
        let kinds = |k: Kind| match k {
            Kind::Length | Kind::Angle | Kind::Unitless | Kind::Mass | Kind::Volume | Kind::Area => 6,
        };
        assert_eq!(Kind::ALL.len(), kinds(Kind::Length));
        for k in Kind::ALL {
            assert_eq!(Kind::ALL.iter().filter(|x| **x == k).count(), 1, "{k:?}");
            assert_eq!(Kind::of_dims(k.dims()), Some(k), "{k:?}");
        }
    }

    #[test]
    fn if_picks_a_branch_and_comparisons_give_one_or_zero() {
        assert_eq!(ev("if(1, 5, 7)", Kind::Unitless).unwrap(), 5.0);
        assert_eq!(ev("if(0, 5, 7)", Kind::Unitless).unwrap(), 7.0);
        assert_eq!(ev("if(gt(width, 30 mm), 1 mm, 2 mm)", Kind::Length).unwrap(), 1.0);
        assert_eq!(ev("if(lt(width, 30 mm), 1 mm, 2 mm)", Kind::Length).unwrap(), 2.0);
        assert_eq!(ev("lt(1 cm, 11 mm) + ge(10 mm, 1 cm) + eq(0.1 + 0.2, 0.3) + ne(1, 2)", Kind::Unitless).unwrap(), 4.0);
        assert_eq!(ev("le(2, 2) + gt(2, 2)", Kind::Unitless).unwrap(), 1.0);
        for bad in ["if(1, 2)", "if(1 mm, 2, 3)", "lt(1 mm, 2 deg)", "lt(1)", "eq(1, 2, 3)"] {
            assert!(ev(bad, Kind::Unitless).is_err(), "{bad}");
        }
    }

    /// A comparison typed as an operator is refused with the functions that compare and choose,
    /// so the refusal does not read as "expressions cannot compare".
    #[test]
    fn a_comparison_operator_is_refused_with_the_functions_that_compare() {
        let comparisons =
            ["if(width > 30 mm, 1, 2)", "width < 3 mm", "width >= 3 mm", "width <> 3 mm", "width == 40 mm", "==40", "!count", "width != 3 mm"];
        for bad in comparisons {
            let e = ev(bad, Kind::Unitless).unwrap_err().to_string();
            assert!(e.contains("gt(a, b)") && e.contains("if(condition, then, else)"), "{bad}: {e}");
            // Whole words: `ne` must not pass because the refusal says "unexpected".
            let words: Vec<&str> = e.split(|c: char| !c.is_ascii_alphanumeric()).collect();
            for f in ["gt", "lt", "ge", "le", "eq", "ne", "if"] {
                assert!(words.contains(&f), "{bad}: the hint does not name `{f}`: {e}");
                assert!(FUNCTIONS.iter().any(|(n, _)| *n == f), "the hint names `{f}`, which is no function");
            }
        }
        // Any other stray character, and a single `=` (more often meant as "set" than as
        // "compare"), keep the short refusal.
        for (bad, refusal) in [("1 $ 2", "unexpected `$`"), ("2 = 3", "unexpected `=`")] {
            let e = ev(bad, Kind::Unitless).unwrap_err().to_string();
            assert!(e.ends_with(refusal), "{bad}: {e}");
        }
    }

    #[test]
    fn a_thousands_separator_is_refused_not_read_as_another_number() {
        // A space inside the digits is a product (`2 3` is 6), which reads 0 for `1 000` and 1000
        // for `2 500`; a point after a decimal comma multiplies by a fraction (`1,000.5` is 0.5).
        // Full-width digits are the digits they look like, in either group: `２ 500` was read as a
        // product (1000), `2 ５００` was refused.
        for typed in [
            "1 000",
            "2 500",
            "12 345",
            "1 000 mm",
            "1\u{a0}000",
            "1\u{3000}000",
            "width + 1 000",
            "max(1 000, 5)",
            "\u{ff12} 500",
            "2 \u{ff15}\u{ff10}\u{ff10}",
            "\u{ff11}\u{ff12} 345",
        ] {
            let why = thousands_separator(typed).unwrap_or_default();
            assert!(why.contains("multiplies") && why.contains("write the digits without a space"), "{typed}: {why}");
        }
        let why = thousands_separator("1 000").unwrap_or_default();
        assert!(why.contains("`1 000` multiplies 1 by 000 (0)"), "{why}");
        let why = thousands_separator("2 500").unwrap_or_default();
        assert!(why.contains("`2 500` multiplies 2 by 500 (1000)"), "{why}");
        for typed in ["1,000.5", "1,234.5", "1e3.5", "2,5.5 mm"] {
            let why = thousands_separator(typed).unwrap_or_default();
            assert!(why.contains("one decimal mark"), "{typed}: {why}");
        }
        // A saved design holds some of these: they evaluate as they always did.
        for (saved, value) in [("1 000", 0.0), ("2 500", 1000.0), ("3 125", 375.0), ("1,000.5", 0.5)] {
            assert_eq!(ev(saved, Kind::Unitless).ok(), Some(value), "{saved}");
        }
        let why = thousands_separator("2 500.5 mm").unwrap_or_default();
        assert!(why.contains("for 2500.5"), "{why}");
        // What was a product on purpose stays one.
        for (typed, value) in [
            ("2 3", 6.0),
            ("10 5", 50.0),
            ("1 1000", 1000.0),
            ("1000 000", 0.0),
            ("2 * 500", 1000.0),
            ("1 / 000.5", 2.0),
            ("2 007/8", 2.875),
            ("1,000", 1.0),
            ("1.000", 1.0),
        ] {
            assert_eq!(ev(typed, Kind::Unitless).ok(), Some(value), "{typed}");
            assert_eq!(thousands_separator(typed), None, "{typed}");
        }
    }

    #[test]
    fn a_decimal_comma_outside_parentheses() {
        // #1347: a comma between digits is a decimal comma where it cannot separate arguments.
        assert_eq!(ev("2,5", Kind::Unitless).unwrap(), 2.5);
        assert_eq!(ev("2,5 mm", Kind::Length).unwrap(), 2.5);
        assert_eq!(ev("12,75mm + 0,25", Kind::Length).unwrap(), 13.0);
        assert_eq!(ev("width / 2,5", Kind::Length).unwrap(), 16.0);
        assert!((ev("1,5e3 mm", Kind::Length).unwrap() - 1500.0).abs() < 1e-9);
        assert!((ev("22,5 deg", Kind::Angle).unwrap() - 22.5f64.to_radians()).abs() < 1e-12);
        // Inside parentheses a comma still separates a function's arguments.
        assert_eq!(ev("max(1,2)", Kind::Unitless).unwrap(), 2.0);
        assert_eq!(ev("max(1 mm, 3, 2)", Kind::Length).unwrap(), 3.0);
        // Plain parentheses have no arguments to separate (#9408), also inside a call.
        assert_eq!(ev("(2,5)", Kind::Unitless).unwrap(), 2.5);
        assert_eq!(ev("-(width-0,5)/2", Kind::Length).unwrap(), -19.75);
        assert_eq!(ev("(,5)", Kind::Unitless).unwrap(), 0.5);
        assert_eq!(ev("(2 1/8,5)", Kind::Unitless).unwrap(), 2.0 / 8.5);
        assert_eq!(ev("max((1,5), 1)", Kind::Unitless).unwrap(), 1.5);
        assert_eq!(ev("(max(1,2))", Kind::Unitless).unwrap(), 2.0);
        // Not between two digits, or a second comma: still an error.
        for bad in ["2,", "2 ,5", "2, 5", "1,5,3", "1.5,3", ",5,3", ",5.3", "width ,5", "(1) ,5"] {
            assert!(ev(bad, Kind::Unitless).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_leading_decimal_comma_is_a_number() {
        // #2966: `,5` is 0,5 where `.5` would be a number: at the start or after an operator.
        assert_eq!(ev(",5", Kind::Unitless).unwrap(), 0.5);
        assert_eq!(ev(",5 mm", Kind::Length).unwrap(), 0.5);
        assert_eq!(ev("-,5", Kind::Unitless).unwrap(), -0.5);
        assert_eq!(ev("2*,5", Kind::Unitless).unwrap(), 1.0);
        assert_eq!(ev("width - ,25", Kind::Length).unwrap(), 39.75);
        // Function arguments are still separated by commas.
        assert_eq!(ev("max(1,5)", Kind::Unitless).unwrap(), 5.0);
        assert_eq!(ev("max(,5; 2)", Kind::Unitless).ok(), None, "inside parentheses a comma is a separator");
    }

    #[test]
    fn full_width_digits_and_operators_read_as_ascii() {
        // #25525: Japanese, Chinese and Korean input methods type full-width digits and symbols.
        assert_eq!(ev("５", Kind::Unitless).unwrap(), 5.0);
        assert_eq!(ev("１２．５ mm", Kind::Length).unwrap(), 12.5);
        assert_eq!(ev("１２，５ mm", Kind::Length).unwrap(), 12.5);
        assert_eq!(ev("（１＋２）＊３", Kind::Unitless).unwrap(), 9.0);
        assert_eq!(ev("width／２－１", Kind::Length).unwrap(), 19.0);
        assert_eq!(ev("２＾３ ％ ５", Kind::Unitless).unwrap(), 3.0);
        assert_eq!(ev("max（１，２）", Kind::Unitless).unwrap(), 2.0);
        assert_eq!(ev("２　１／８ in", Kind::Length).unwrap(), 2.125 * 25.4);
        assert!((ev("１e３ mm", Kind::Length).unwrap() - 1000.0).abs() < 1e-9);
        assert!(is_bare_number("－１２．５"));
        assert!(is_literal("１２．５ mm"));
        // Names and units keep their rules: full-width letters are no unit, and a full-width
        // digit in a name stays the name's, kept as typed when the expression is renamed.
        assert!(ev("５ ｍｍ", Kind::Length).is_err());
        assert_eq!(references("w１＋１"), vec!["w１".to_string()]);
        assert_eq!(rename_reference("width＋１．５", "width", "w"), "w＋１．５");
    }

    #[test]
    fn inch_and_foot_marks() {
        // #1502: `1"` in a millimetre design is an inch, `2'` two feet, straight or as primes.
        assert_eq!(ev("1\"", Kind::Length).unwrap(), 25.4);
        assert_eq!(ev("1″", Kind::Length).unwrap(), 25.4);
        assert_eq!(ev("2'", Kind::Length).unwrap(), 609.6);
        assert_eq!(ev("2′", Kind::Length).unwrap(), 609.6);
        assert_eq!(ev("1/2\"", Kind::Length).unwrap(), 12.7);
        assert_eq!(ev("width + 1\"", Kind::Length).unwrap(), 65.4);
        assert_eq!(ev("2' + 3\"", Kind::Length).unwrap(), 685.8);
        // A mark alone is its unit alone, as `in` is.
        assert_eq!(ev("\"", Kind::Length).ok(), ev("in", Kind::Length).ok());
    }

    #[test]
    fn mixed_numbers() {
        // #1802: `2 1/8"` is 2.125 in, as imperial sizes are written, not 2 × 1/8 in.
        assert_eq!(ev("2 1/8\"", Kind::Length).unwrap(), 2.125 * 25.4);
        assert_eq!(ev("2 1/8 in", Kind::Length).unwrap(), 2.125 * 25.4);
        assert_eq!(ev("3 7/16\"", Kind::Length).unwrap(), 3.4375 * 25.4);
        assert_eq!(ev("10 1/2mm", Kind::Length).unwrap(), 10.5);
        assert_eq!(ev("width + 1 1/2", Kind::Length).unwrap(), 41.5);
        assert_eq!(ev("max(2 1/8, 3)", Kind::Unitless).unwrap(), 3.0);
        // Inside parentheses a comma after the fraction separates arguments; outside, a comma
        // between digits is a decimal comma, which continues the number (as before).
        assert_eq!(ev("max(2 1/8,1)", Kind::Unitless).unwrap(), 2.125);
        assert_eq!(ev("2 1/8,5", Kind::Unitless).unwrap(), 2.0 / 8.5);
        // Long numerators and denominators are compared as digits, not as rounded floats.
        assert!((ev("2 9007199254740992/9007199254740993", Kind::Unitless).unwrap() - 3.0).abs() < 1e-12);
        assert_eq!(ev("2 007/8", Kind::Unitless).unwrap(), 2.875);
        assert_eq!(ev("-2 1/4", Kind::Unitless).unwrap(), -2.25);
        // Not a proper fraction of whole numbers after a whole number: as before.
        for (s, v) in [("2 3/2", 3.0), ("2.5 1/2", 1.25), ("2 1/8.5", 2.0 / 8.5), ("2 1 / 8", 0.25), ("2 1/0", f64::INFINITY), ("1/8", 0.125)] {
            assert_eq!(ev(s, Kind::Unitless).ok(), Some(v).filter(|v| v.is_finite()), "{s}");
        }
    }

    #[test]
    fn a_number_and_its_unit_are_one_quantity() {
        // `10 mm / 2 mm` divides by 2 mm; it is not `(10 mm / 2) mm`, a value in mm².
        assert_eq!(ev("10 mm / 2 mm", Kind::Unitless).unwrap(), 5.0);
        assert_eq!(ev("10mm/2mm", Kind::Unitless).unwrap(), 5.0);
        assert_eq!(ev("width / 4 mm", Kind::Unitless).unwrap(), 10.0);
        assert_eq!(ev("6 mm / 2 mm * 3", Kind::Unitless).unwrap(), 9.0);
        assert!((ev("90 deg / 1 rad", Kind::Unitless).unwrap() - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        assert!((ev("(ang - 30 deg) / 1 rad * width", Kind::Length).unwrap() - 40.0 * 60f64.to_radians()).abs() < 1e-12);
        assert_eq!(ev("1 in / 1 mm", Kind::Unitless).unwrap(), 25.4);
        assert_eq!(ev("2 1/2 in / 1 in", Kind::Unitless).unwrap(), 2.5);
        assert_eq!(ev("1\" / 1 mm", Kind::Unitless).unwrap(), 25.4);
        assert_eq!(ev("-10 mm / 2 mm", Kind::Unitless).unwrap(), -5.0);
        // A fraction of numbers right before a unit stays one value: half an inch.
        assert_eq!(ev("1/2 in", Kind::Length).unwrap(), 12.7);
        assert_eq!(ev("width + 3/4\"", Kind::Length).unwrap(), 40.0 + 0.75 * 25.4);
        assert_eq!(ev("1 in / 1/2 in", Kind::Unitless).unwrap(), 2.0);
        assert_eq!(ev("10 / 2 mm", Kind::Length).unwrap(), 5.0);
        // After a division, a spaced-out `/` divides again: (width / 10) / 2 mm.
        assert_eq!(ev("width / 10 / 2 mm", Kind::Unitless).unwrap(), 2.0);
        assert_eq!(ev("width / -10 / 2 mm", Kind::Unitless).unwrap(), -2.0);
        assert_eq!(ev("width / 10/2 mm", Kind::Unitless).unwrap(), 8.0);
        // The unit keeps its own power, and an exponent stays a plain number.
        assert_eq!(ev("sqrt(9 mm^2)", Kind::Length).unwrap(), 3.0);
        assert_eq!(ev("8 mm^3 / 2 mm^2", Kind::Length).unwrap(), 4.0);
        assert_eq!(ev("2^3 mm", Kind::Length).unwrap(), 8.0);
        // A number next to a name that is not a unit is a product, as before.
        assert_eq!(ev("2 width", Kind::Length).unwrap(), 80.0);
        // Unchanged: a unit alone, and a unit after a parenthesis.
        assert_eq!(ev("width / mm", Kind::Unitless).unwrap(), 40.0);
        assert_eq!(ev("(10 / 2) mm", Kind::Length).unwrap(), 5.0);
    }

    #[test]
    fn a_zero_exponent_cancels_every_unit() {
        let lookup = |n: &str| match n {
            "width" => Ok(Value::length(40.0)),
            "count" => Ok(Value::num(3.0)),
            _ => Err(DocError::Expr(format!("unknown {n}"))),
        };
        for expression in [
            "(2 mm)^0",
            "(2 deg)^0",
            "(2 kg)^0",
            "(2 mm^2)^0",
            "(2 mm^3)^0",
            "(2 kg / (1 mm)^3)^0",
            "pow(2 mm, 0)",
            "pow(2 kg, -0)",
            "width^(count - 3)",
            "2 mm^0",
        ] {
            let expected = if expression == "2 mm^0" { 2.0 } else { 1.0 };
            assert_eq!(eval_with(expression, &lookup).unwrap(), Value::num(expected), "{expression}");
        }
        for expression in ["width^0.5", "width^1e-13", "width^-1e-13", "width^16", "width^-16", "width^(1/0)"] {
            assert!(eval_with(expression, &lookup).is_err(), "{expression}");
        }
    }

    #[test]
    fn arithmetic_and_units() {
        assert_eq!(ev("10", Kind::Length).unwrap(), 10.0);
        assert!((ev("90 deg", Kind::Angle).unwrap() - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        assert_eq!(ev("10 mm", Kind::Length).unwrap(), 10.0);
        assert_eq!(ev("1 in", Kind::Length).unwrap(), 25.4);
        assert_eq!(ev("2 cm + 5", Kind::Length).unwrap(), 25.0);
        assert_eq!(ev("width / 2 + 1", Kind::Length).unwrap(), 21.0);
        assert_eq!(ev("width * count", Kind::Length).unwrap(), 120.0);
        assert_eq!(ev("-(2+3)*2^2", Kind::Unitless).unwrap(), -20.0);
        assert!((ev("45", Kind::Angle).unwrap() - std::f64::consts::FRAC_PI_4).abs() < 1e-12);
        assert!((ev("ang / 2", Kind::Angle).unwrap() - std::f64::consts::FRAC_PI_4).abs() < 1e-12);
        assert!((ev("ang + 90", Kind::Angle).unwrap() - std::f64::consts::PI).abs() < 1e-12);
        assert!((ev("sqrt((3 mm) ^ 2 + (4 mm) ^ 2)", Kind::Length).unwrap() - 5.0).abs() < 1e-12);
        assert!((ev("sin(30)", Kind::Unitless).unwrap() - 0.5).abs() < 1e-12);
        assert!((ev("2*pi", Kind::Unitless).unwrap() - std::f64::consts::TAU).abs() < 1e-12);
        assert_eq!(ev("max(1 mm, 3, 2)", Kind::Length).unwrap(), 3.0);
        assert_eq!(ev("min(1 in, 30 mm)", Kind::Length).unwrap(), 25.4);
        assert_eq!(ev("1e-3 m", Kind::Length).unwrap(), 1.0);
        assert_eq!(ev("1 ft - 1 in", Kind::Length).unwrap(), 304.8 - 25.4);
        assert!((ev("atan2(1 mm, 1 mm)", Kind::Angle).unwrap() - std::f64::consts::FRAC_PI_4).abs() < 1e-12);
        assert!((ev("atan2(1; 1)", Kind::Angle).unwrap() - std::f64::consts::FRAC_PI_4).abs() < 1e-12);
        assert!((ev("exp(ln(5))", Kind::Unitless).unwrap() - 5.0).abs() < 1e-12);
        assert!((ev("log(1000)", Kind::Unitless).unwrap() - 3.0).abs() < 1e-12);
        // Hyperbolic functions (#9332): their definitions in exp, identities and inverses.
        assert!((ev("cosh(1.5) - (exp(1.5) + exp(-1.5)) / 2", Kind::Unitless).unwrap()).abs() < 1e-12);
        assert!((ev("sinh(1.5) - (exp(1.5) - exp(-1.5)) / 2", Kind::Unitless).unwrap()).abs() < 1e-12);
        assert!((ev("tanh(0.7) - sinh(0.7) / cosh(0.7)", Kind::Unitless).unwrap()).abs() < 1e-12);
        assert!((ev("cosh(2) ^ 2 - sinh(2) ^ 2", Kind::Unitless).unwrap() - 1.0).abs() < 1e-12);
        assert!((ev("asinh(sinh(1.25))", Kind::Unitless).unwrap() - 1.25).abs() < 1e-12);
        assert!((ev("acosh(cosh(1.25))", Kind::Unitless).unwrap() - 1.25).abs() < 1e-12);
        assert!((ev("atanh(tanh(0.5))", Kind::Unitless).unwrap() - 0.5).abs() < 1e-12);
        assert_eq!(ev("cosh(0) + sinh(0) + tanh(0) + asinh(0) + acosh(1) + atanh(0)", Kind::Unitless).unwrap(), 1.0);
        assert_eq!(ev("floor(2.7) + ceil(0.2) + round(1.5) + abs(-1)", Kind::Unitless).unwrap(), 6.0);
        assert!((ev("1 rad", Kind::Angle).unwrap() - 1.0).abs() < 1e-12);
        assert!((ev("acos(0)", Kind::Angle).unwrap() - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        assert_eq!(ev("2 × 3 ÷ 4 − 1", Kind::Unitless).unwrap(), 0.5);
        assert_eq!(ev("hypot(3 mm, 4 mm)", Kind::Length).unwrap(), 5.0);
        assert_eq!(ev("7 % 4", Kind::Unitless).unwrap(), 3.0);
        assert_eq!(ev("width^2 / width", Kind::Length).unwrap(), 40.0);
    }

    /// The hyperbolic functions (#9332) take a unit-less number, and the inverses refuse what lies
    /// outside their domain, as `asin` and `ln` do.
    #[test]
    fn hyperbolic_functions_refuse_units_and_numbers_outside_their_domain() {
        for (e, says) in [
            ("cosh(2 mm)", "`cosh` needs a unit-less number"),
            ("tanh(30 deg)", "`tanh` needs a unit-less number"),
            ("acosh(0.5)", "`acosh` needs a number of at least 1"),
            ("atanh(1)", "`atanh` needs a number between -1 and 1"),
            ("atanh(-1.5)", "`atanh` needs a number between -1 and 1"),
        ] {
            let err = ev(e, Kind::Unitless).map(|v| v.to_string()).unwrap_or_else(|e| e.to_string());
            assert!(err.contains(says), "{e}: {err}");
        }
    }

    /// `sign(0)` is 0, not 1 (Rust's `signum` takes the sign bit, so it calls zero positive).
    #[test]
    fn sign_of_zero_is_zero() {
        for (e, want) in
            [("sign(0)", 0.0), ("sign(-0)", 0.0), ("sign(0 mm)", 0.0), ("sign(5)", 1.0), ("sign(-2 mm)", -1.0), ("sign(width - 40)", 0.0)]
        {
            assert_eq!(ev(e, Kind::Unitless).unwrap(), want, "{e}");
        }
    }

    /// `floor`, `ceil`, `trunc` and `round` work on the number a person typed, not on float noise:
    /// `3 in / 1 in` is 2.9999999999999996 in floats, and `floor` of it must still be 3.
    #[test]
    fn rounding_functions_ignore_float_noise() {
        for (e, want) in [("floor(3 in / 1 in)", 3.0), ("ceil(3 in / 1 in)", 3.0), ("trunc(3 in / 1 in)", 3.0), ("floor(-3 in / 1 in)", -3.0)] {
            assert_eq!(ev(e, Kind::Unitless).unwrap(), want, "{e}");
        }
        let d = Defaults { len: 25.4, ang: std::f64::consts::PI / 180.0, ..Defaults::default() };
        let look = |_: &str| Err(DocError::Expr("no parameters".into()));
        for e in ["floor(3 in)", "ceil(3 in)", "trunc(3 in)", "round(3 in)"] {
            let got = eval_with_defaults(e, &look, d).unwrap().to_kind_in(Kind::Length, d).unwrap();
            assert!((got - 76.2).abs() < 1e-9, "{e} gave {got}");
        }
        let got = eval_with_defaults("floor(30 deg)", &look, Defaults::default()).unwrap().to_kind(Kind::Angle).unwrap();
        assert!((got - 30f64.to_radians()).abs() < 1e-9, "floor(30 deg) gave {got}");
        // A real fraction still rounds the way its name says, however small, and large values keep working.
        for (e, want) in [
            ("floor(2.9999)", 2.0),
            ("ceil(3.0001)", 4.0),
            ("floor(100.99999995)", 100.0),
            ("ceil(100.00000005)", 101.0),
            ("floor(1000000000.7)", 1_000_000_000.0),
            ("ceil(1000000000.7)", 1_000_000_001.0),
            ("trunc(1000000000.7)", 1_000_000_000.0),
            ("round(1000000000.7)", 1_000_000_001.0),
            ("ceil(1e-16)", 1.0),
            ("floor(-1e-16)", -1.0),
            ("trunc(1e-16)", 0.0),
            ("trunc(-1e-16)", 0.0),
            ("round(1e-16)", 0.0),
            ("round(-1e-16)", 0.0),
            ("floor(1000000000000000.5)", 1_000_000_000_000_000.0),
        ] {
            assert_eq!(ev(e, Kind::Unitless).unwrap(), want, "{e}");
        }
    }

    /// A count from a length (`(L - 20) / 210`, the 210 read as unit-less) names the fix (#5901).
    #[test]
    fn a_length_where_a_count_is_expected_says_to_divide_by_a_length() {
        let e = ev("width / 2", Kind::Unitless).unwrap_err().to_string();
        assert!(e.contains("expected a unit-less number, got a length") && e.contains("divide by a length"), "{e}");
        assert_eq!(ev("floor(width / (6 mm))", Kind::Unitless).unwrap(), 6.0);
        let e = ev("45 deg", Kind::Unitless).unwrap_err().to_string();
        assert!(!e.contains("divide"), "{e}");
    }

    /// A squared or higher-dimension length where a length is expected names the fix (#17257).
    #[test]
    fn a_squared_length_where_a_length_is_expected_says_to_divide_by_a_length() {
        let e = ev("width * width", Kind::Length).unwrap_err().to_string();
        assert!(
            e.contains("expected a length, got an area")
                && e.contains("divide by a length, e.g. `(L * L) / (1 mm)`, or set the parameter's Unit to none in Parameters"),
            "{e}"
        );
        let e = ev("width ^ 3", Kind::Length).unwrap_err().to_string();
        assert!(e.contains("expected a length, got a volume") && e.contains("divide by a length"), "{e}");
        let e = ev("45 deg", Kind::Length).unwrap_err().to_string();
        assert!(!e.contains("divide"), "{e}");
    }

    #[test]
    fn errors() {
        assert!(ev("width + ang", Kind::Length).is_err());
        let e = ev("10 mm + 5 deg", Kind::Length).unwrap_err().to_string();
        assert!(e.contains("cannot add a length and an angle"), "{e}");
        assert!(ev("width * width", Kind::Length).unwrap_err().to_string().contains("expected a length"));
        assert!(ev("nope", Kind::Length).is_err());
        assert!(ev("(1", Kind::Length).is_err());
        assert!(ev("1 / 0", Kind::Length).is_err());
        assert!(ev("", Kind::Length).is_err());
        assert!(ev("1 $ 2", Kind::Length).is_err());
        assert!(ev("sqrt(-1)", Kind::Unitless).is_err());
        assert!(ev("asin(2)", Kind::Angle).is_err());
        assert!(ev("ln(0)", Kind::Unitless).is_err());
        assert!(ev("sin(1 mm)", Kind::Unitless).is_err());
        assert!(ev("atan2(1 mm, 1 deg)", Kind::Angle).is_err());
        assert!(ev("10 ^ 400", Kind::Unitless).is_err());
        assert!(ev("width ^ 1.5", Kind::Unitless).is_err());
        assert!(ev("max()", Kind::Unitless).is_err());
        assert!(ev("frob(1)", Kind::Unitless).is_err());
        let deep = "(".repeat(500) + "1" + &")".repeat(500);
        assert!(ev(&deep, Kind::Length).is_err());
        assert!(ev(&"-".repeat(500), Kind::Length).is_err());
        assert!(ev(&"+".repeat(500), Kind::Length).is_err());
        assert!(ev(&"width*".repeat(100), Kind::Length).is_err());
        assert!(ev(&("2^".repeat(200) + "2"), Kind::Unitless).is_err());
        // A power of 16 times -8 is -128, whose `abs` overflows: refused, not a panic.
        assert!(ev("((1 mm)^15 * 1 mm) ^ -8", Kind::Unitless).is_err());
        assert!(ev("((1 mm)^15 * 1 mm) ^ 8", Kind::Unitless).is_err());
    }

    /// A value's mass power (#4811) is carried through arithmetic and checked like the others: a
    /// mass beside a length is refused wherever two values must have the same units.
    #[test]
    fn a_mass_power_is_carried_and_checked() {
        let look = |n: &str| match n {
            "mass" => Ok(Value::mass(50.0)),
            "w" => Ok(Value::length(10.0)),
            _ => Err(DocError::Expr(format!("unknown {n}"))),
        };
        // (Bare numbers beside a mass are read in its kind's unit, which the kinds bring.)
        let ev = |s: &str| eval_with(s, &look);
        assert_eq!(ev("mass * 2 + mass").unwrap(), Value::mass(150.0));
        assert_eq!(ev("max(mass, 2 * mass)").unwrap(), Value::mass(100.0));
        assert_eq!(ev("abs(-mass)").unwrap(), Value::mass(50.0));
        assert_eq!(ev("(mass + mass / 5) % mass").unwrap(), Value::mass(10.0));
        assert_eq!(ev("sqrt(mass * mass)").unwrap(), Value::mass(50.0));
        assert_eq!(ev("mass / mass").unwrap(), Value::num(1.0));
        assert_eq!(ev("mass / w^3").unwrap(), Value { v: 0.05, len: -3, ang: 0, mass: 1 });
        assert_eq!(ev("mass / w^3").unwrap().describe(), "a value in length^-3·mass");
        assert_eq!(ev("mass * w").unwrap().describe(), "a value in length·mass");
        // Every operation that needs matching units refuses a mass beside a length.
        for bad in [
            "mass + w",
            "w - mass",
            "mass % w",
            "mod(w, mass)",
            "atan2(mass, w)",
            "hypot(w, mass)",
            "min(mass, w)",
            "max(w, mass)",
            "sin(mass)",
            "cos(mass)",
            "tan(mass)",
            "asin(mass)",
            "acos(mass)",
            "atan(mass)",
            "exp(mass)",
            "ln(mass)",
            "log(mass)",
            "log10(mass)",
            "sqrt(mass)",
            "sqrt(mass * w * w)",
            "mass ^ 0.5",
            "2 ^ mass",
            "pow(w, mass)",
        ] {
            assert!(ev(bad).is_err(), "{bad}");
        }
        for k in [Kind::Length, Kind::Angle, Kind::Unitless] {
            let e = ev("mass").unwrap().to_kind(k).unwrap_err().to_string();
            assert!(e.contains(&format!("expected {}", kind_word(k))), "{e}");
        }
        // A mass's power stays within ±16, as the others do.
        assert_eq!(ev("mass ^ 15 / mass ^ 15").unwrap(), Value::num(1.0));
        assert!(ev("mass ^ 15 * mass * mass").is_err());
        assert!(ev("1 / mass ^ 15 / mass / mass").is_err());
    }

    /// Mass, volume and area are kinds (#4811): a length³ is a volume and a length² an area. A
    /// value converts only to its own kind, and a bare number beside one of them, or as one, is
    /// read in the parameter's unit for that kind (grams, mm³ and mm² when it has none).
    #[test]
    fn mass_volume_and_area_are_kinds() {
        let look = |n: &str| match n {
            "mass" => Ok(Value::mass(50.0)),
            "w" => Ok(Value::length(10.0)),
            _ => Err(DocError::Expr(format!("unknown {n}"))),
        };
        let ev = |s: &str, k: Kind| eval_with(s, &look).and_then(|v| v.to_kind(k));
        assert_eq!(ev("mass", Kind::Mass).unwrap(), 50.0);
        assert_eq!(ev("w^3", Kind::Volume).unwrap(), 1000.0);
        assert_eq!(ev("w * w * 2", Kind::Area).unwrap(), 200.0);
        assert_eq!(ev("w^3 / w", Kind::Area).unwrap(), 100.0);
        assert_eq!(ev("sqrt(w^2 * 4)", Kind::Length).unwrap(), 20.0);
        assert_eq!(ev("(2 mm)^3 + 5", Kind::Volume).unwrap(), 13.0, "a bare number beside a volume is mm³");
        assert_eq!(ev("w^2 + 5", Kind::Area).unwrap(), 105.0);
        // A bare mass is in kilograms, the unit a mass shows in.
        assert_eq!(ev("3", Kind::Mass).unwrap(), 3000.0);
        assert_eq!(ev("mass + 1", Kind::Mass).unwrap(), 1050.0);
        assert_eq!(ev("mass % 0.03125", Kind::Mass).unwrap(), 18.75);
        assert_eq!(ev("round(mass * 30)", Kind::Mass).unwrap(), 2000.0, "rounded in kilograms: 1.5 kg to 2 kg");
        // Each converts only to its own kind, and the error says what it got.
        for (s, k, got) in [
            ("mass", Kind::Length, "a mass"),
            ("w^3", Kind::Length, "a volume"),
            ("w^2", Kind::Volume, "an area"),
            ("w", Kind::Area, "a length"),
            ("w^3", Kind::Unitless, "a volume"),
            ("mass * w", Kind::Mass, "a value in length·mass"),
        ] {
            let e = ev(s, k).unwrap_err().to_string();
            assert!(e.contains(&format!("expected {}, got {got}", kind_word(k))), "{s}: {e}");
        }
        for k in Kind::ALL {
            assert_eq!(Value::of_kind(k, 1.5).kind(), Some(k), "{k:?}");
            assert_eq!(Value::of_kind(k, 1.5).to_kind(k).unwrap(), 1.5, "{k:?}");
        }
        // In a gram parameter (and cm³, cm²), bare numbers are in its unit.
        let d = Defaults { mass: 1.0, vol: 1000.0, area: 100.0, ..Defaults::default() };
        let in_d = |s: &str, k: Kind| eval_with_defaults(s, &look, d).and_then(|v| v.to_kind_in(k, d));
        assert_eq!(in_d("2", Kind::Mass).unwrap(), 2.0);
        assert_eq!(in_d("mass + 1", Kind::Mass).unwrap(), 51.0);
        assert_eq!(in_d("max(mass, 60)", Kind::Mass).unwrap(), 60.0);
        assert_eq!(in_d("round(mass / 3)", Kind::Mass).unwrap(), 17.0, "rounded in grams");
        assert_eq!(in_d("w^3 + 2", Kind::Volume).unwrap(), 3000.0);
        assert_eq!(in_d("w^2 + 2", Kind::Area).unwrap(), 300.0);
        assert_eq!(in_d("w + 1", Kind::Length).unwrap(), 11.0, "a length keeps its own");
        // A value is shown in a unit of its own kind only.
        assert_eq!(value_in_unit(Value::mass(500.0), "deg"), 500.0);
        assert_eq!(value_in_unit(Value::length(500.0), "cm"), 50.0);
    }

    /// Mass, volume and area units (#4811), with superscripts for the powers (`cm^3` works too).
    #[test]
    fn mass_volume_and_area_units() {
        let near = |s: &str, k: Kind, want: f64| {
            let got = ev(s, k).unwrap_or(f64::NAN);
            assert!((got - want).abs() <= 1e-12 * want.abs().max(1.0), "{s}: {got}, not {want}");
        };
        near("50 g", Kind::Mass, 50.0);
        near("0.5 kg", Kind::Mass, 500.0);
        near("1 lb", Kind::Mass, 453.592_37);
        near("1 kg + 500 g", Kind::Mass, 1500.0);
        near("max(1 kg, 900 g)", Kind::Mass, 1000.0);
        near("min(1 lb, 500 g)", Kind::Mass, 453.592_37);
        near("2 * 1,5 kg", Kind::Mass, 3000.0);
        near("500 ml", Kind::Volume, 500_000.0);
        near("1 ml - 1 cm³", Kind::Volume, 0.0);
        near("2 cm³", Kind::Volume, 2000.0);
        near("2 cm^3", Kind::Volume, 2000.0);
        near("1 m³", Kind::Volume, 1e9);
        near("3 mm³ + 2", Kind::Volume, 5.0);
        near("10 cm * 10 cm * 10 cm", Kind::Volume, 1e6);
        near("1.5 m²", Kind::Area, 1.5e6);
        near("3 cm²", Kind::Area, 300.0);
        near("2mm²", Kind::Area, 2.0);
        near("1 m² / 1 m", Kind::Length, 1000.0);
        near("sqrt(4 cm²)", Kind::Length, 20.0);
        near("1 m³ / 1 m²", Kind::Length, 1000.0);
        // A density times a volume is a mass: steel, 7.85 g/cm³, in a 10 mm cube.
        near("7.85 g/cm^3 * (10 mm)^3", Kind::Mass, 7.85);
        near("7.85 g/cm³ * 1 cm³", Kind::Mass, 7.85);
        assert_eq!(eval_with("7.85 g/cm³", &|_| Err(DocError::Expr("none".into()))).unwrap().describe(), "a value in length^-3·mass");
        assert!(is_literal("50 g") && is_literal("-2 m²") && !is_bare_number("50 g"));
        assert_eq!(references("2 g + kg * lb + g2"), ["g2"]);
        // Shown in a unit of their kind.
        assert!((value_in_unit(Value::mass(500.0), "kg") - 0.5).abs() < 1e-12);
        assert!((value_in_unit(Value::mass(453.592_37), "lb") - 1.0).abs() < 1e-12);
        assert_eq!(value_in_unit(Value::of_kind(Kind::Volume, 2e9), "m³"), 2.0);
        assert_eq!(value_in_unit(Value::of_kind(Kind::Area, 300.0), "cm²"), 3.0);
        assert_eq!(value_in_unit(Value::mass(500.0), "mm³"), 500.0);
        assert_eq!(unit_info("kg"), Some((Kind::Mass, 1000.0)));
        assert_eq!(Kind::from_unit("m²"), Kind::Area);
        assert_eq!((Kind::Mass.default_unit(), Kind::Volume.default_unit(), Kind::Area.default_unit()), ("kg", "mm³", "mm²"));
        // A kind's default unit is one of its own, and a bare number of that kind is read in it:
        // what a value shows as and what a bare number means agree (`3` for a mass is 3 kg).
        for k in Kind::ALL {
            let (unit_kind, size) = unit_info(k.default_unit()).unwrap_or((Kind::Unitless, f64::NAN));
            assert_eq!((unit_kind, size), (k, Defaults::default().scale(k)), "{k:?}");
        }
        // An unknown unit is refused naming every unit there is.
        assert_eq!((unit_problem("kg"), unit_problem(""), unit_problem("degrees")), (None, None, None));
        let why = unit_problem("m3").unwrap_or_default();
        assert!(why.starts_with("unknown unit `m3` (") && why.ends_with(" or none)"), "{why}");
        assert!(UNITS.iter().all(|(name, _, _)| why.split(['(', ',', ' ', ')']).any(|word| word == *name)), "{why}");
    }

    /// A mass, volume or area unit is refused wherever its value would meet a value of another
    /// kind, operation by operation.
    #[test]
    fn mass_volume_and_area_units_refuse_other_kinds() {
        for bad in [
            "1 g + 1 mm",
            "1 g - 1 mm",
            "1 g % 1 mm",
            "mod(1 g, 1 mm)",
            "atan2(1 g, 1 mm)",
            "hypot(1 g, 1 mm)",
            "min(1 g, 1 mm)",
            "max(1 mm, 1 kg)",
            "1 g + 1 deg",
            "1 ml + 1 mm²",
            "1 mm² + 1 mm",
            "1 m³ + 1 kg",
            "sin(1 g)",
            "cos(1 ml)",
            "tan(1 m²)",
            "asin(1 g)",
            "acos(1 g)",
            "atan(1 g)",
            "exp(1 g)",
            "ln(1 kg)",
            "log(1 lb)",
            "log10(1 g)",
            "sqrt(1 g)",
            "sqrt(1 ml)",
            "1 g ^ 0.5",
            "2 ^ (1 g)",
            "pow(2, 1 ml)",
            "(1 kg)^9 * (1 kg)^8",
        ] {
            assert!(eval_with(bad, &|_| Err(DocError::Expr("none".into()))).is_err(), "{bad}");
        }
        for (s, k, got) in [
            ("1 g", Kind::Length, "a mass"),
            ("1 g * 1 mm", Kind::Length, "a value in length·mass"),
            ("1 ml", Kind::Length, "a volume"),
            ("1 mm²", Kind::Volume, "an area"),
            ("1 m²", Kind::Length, "an area"),
            ("1 kg", Kind::Angle, "a mass"),
            ("1 kg", Kind::Unitless, "a mass"),
            ("1 mm", Kind::Mass, "a length"),
        ] {
            let e = ev(s, k).unwrap_err().to_string();
            assert!(e.contains(&format!("expected {}, got {got}", kind_word(k))), "{s}: {e}");
        }
    }

    /// A count takes none of the new kinds, and says which it was given.
    #[test]
    fn a_count_refuses_a_mass_a_volume_and_an_area() {
        let vals = BTreeMap::from([("weight".to_string(), Value::mass(50.0)), ("copies".to_string(), Value::num(3.0))]);
        assert_eq!(eval_count("copies * 2", &vals).unwrap(), 6.0);
        for (s, says) in [
            ("weight", "`weight` is a mass (kg); set its Unit to none"),
            ("2 kg", "this expression is a mass (kg)"),
            ("(2 mm)^3", "this expression is a volume (mm³)"),
            ("2 mm * 2 mm", "this expression is an area (mm²)"),
        ] {
            let e = eval_count(s, &vals).unwrap_err().to_string();
            assert!(e.contains(says), "{s}: {e}");
        }
    }

    /// In a mass, volume or area parameter, bare numbers are in its unit (#4811).
    #[test]
    fn parameters_in_mass_volume_and_area_units() {
        let p = vec![
            def("mass", "2", "kg"),
            def("half", "mass / 2 + 1", "kg"),
            def("r", "round(2.4 kg)", "kg"),
            def("grams", "mass", "g"),
            def("v", "5", "cm³"),
            def("box", "(1 cm)^3 + 1", "cm³"),
            def("a", "2", "m²"),
            def("pounds", "1", "lb"),
            def("bad", "mass + 1 mm", "kg"),
            def("wrong", "1 kg", "mm"),
        ];
        let (v, e) = eval_params(&p, 1.0);
        assert_eq!(v["mass"], Value::mass(2000.0));
        assert_eq!(v["half"], Value::mass(2000.0), "1 kg + 1 kg");
        assert_eq!(v["r"], Value::mass(2000.0), "rounded in kilograms");
        assert_eq!(v["grams"], Value::mass(2000.0));
        assert_eq!(v["v"], Value::of_kind(Kind::Volume, 5000.0));
        assert_eq!(v["box"], Value::of_kind(Kind::Volume, 2000.0));
        assert_eq!(v["a"], Value::of_kind(Kind::Area, 2e6));
        assert_eq!(v["pounds"], Value::mass(453.592_37));
        assert!(e["bad"].contains("cannot add a mass and a length"), "{}", e["bad"]);
        assert!(e["wrong"].contains("expected a length, got a mass"), "{}", e["wrong"]);
        assert_eq!(value_in_unit(v["half"], "kg"), 2.0);
    }

    /// Hostile input never panics: random strings over the expression alphabet.
    #[test]
    fn fuzz_never_panics() {
        let alphabet: Vec<char> = "0123456789.eE+-*/^(),;% abcdmnpitrsgxwkl_°×÷−µ²³\u{0}\u{7f}é\"'".chars().collect();
        let words = [
            "width", "sin(", "atan2(", "mm", "deg", "pi", "1e308", "1e-400", "(", ")", "^", "max(", "in", "count", ",", "g", "kg", "lb", "ml", "cm³",
            "m²", "mm³",
        ];
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..20_000 {
            let n = (rnd() % 40) as usize;
            let mut s = String::new();
            for _ in 0..n {
                if rnd() % 4 == 0 {
                    s.push_str(words[(rnd() % words.len() as u64) as usize]);
                } else {
                    s.push(alphabet[(rnd() % alphabet.len() as u64) as usize]);
                }
            }
            for k in Kind::ALL {
                let _ = ev(&s, k);
            }
            let _ = references(&s);
            let _ = rename_reference(&s, "width", "w2");
            let _ = rename_word(&s, "mm", "mm_param");
            let _ = is_literal(&s);
        }
    }

    #[test]
    fn params_in_order_with_cycles() {
        let p = vec![def("b", "a * 2", "mm"), def("a", "10 mm", "mm"), def("x", "y", "mm"), def("y", "z + 1", "mm"), def("z", "x", "mm")];
        let (v, e) = eval_params(&p, 1.0);
        assert_eq!(v.get("b").unwrap().v, 20.0);
        assert!(e.contains_key("x") && e.contains_key("y") && e.contains_key("z"));
        assert!(e["x"].contains("circular reference: x → y → z → x"), "{}", e["x"]);
        assert_eq!(references("2*width + sin(ang) + 3 mm + pi"), vec!["width".to_string(), "ang".to_string()]);
        let (_, e) = eval_params(&[def("s", "s", "mm")], 1.0);
        assert!(e["s"].contains("s → s"));
    }

    /// A parameter that reads one with an error quotes that error, and so on down a chain. A long
    /// chain's errors name the nearest parameters and the last one, not every parameter between:
    /// quoted whole each time, the errors of these 4,000 parameters took 172 MB.
    #[test]
    fn a_long_chain_behind_an_error_names_its_nearest_parameters_and_the_last() {
        let chain = |n: u32| -> Vec<ParamDef> {
            (0..n).map(|i| def(&format!("p{i}"), &i.checked_sub(1).map_or("nosuch".to_string(), |d| format!("p{d}")), "mm")).collect()
        };
        let cause = "`p0` has an error: unknown parameter `nosuch`";
        let quoted = |from: u32, to: u32| (to..=from).rev().map(|i| format!("`p{i}` has an error: ")).collect::<String>();
        let (_, errors) = eval_params(&chain(9), 1.0);
        assert_eq!(errors["p0"], "unknown parameter `nosuch`");
        assert_eq!(errors["p3"], format!("{}{cause}", quoted(2, 1)));
        assert_eq!(errors["p8"], format!("{}{cause}", quoted(7, 1)), "eight parameters are quoted whole");
        let (values, errors) = eval_params(&chain(4000), 1.0);
        assert!(values.is_empty());
        assert_eq!(errors["p9"], format!("{}… {cause}", quoted(8, 2)));
        assert_eq!(errors["p3999"], format!("{}… {cause}", quoted(3998, 3992)));
        assert!(errors.values().all(|e| e.len() < 250), "{:?}", errors.values().map(String::len).max());
    }

    /// A chain of parameters comes to the same values whichever end of it is listed first, however
    /// long it is (#23823): listed from the end that reads the rest, it stopped 512 parameters
    /// deep with "parameters nested too deeply". A loop that long says so in a short message.
    #[test]
    fn a_long_chain_of_parameters_evaluates_whichever_end_is_listed_first() {
        let n = 20_000_u32;
        let chain: Vec<ParamDef> =
            (0..n).map(|i| def(&format!("p{i}"), &if i + 1 < n { format!("p{} + 1 mm", i + 1) } else { "1 mm".to_string() }, "mm")).collect();
        let (values, errors) = eval_params(&chain, 1.0);
        assert_eq!(errors.iter().next(), None);
        assert_eq!(values.get("p0").map(|v| v.v), Some(f64::from(n)));
        let from_the_other_end: Vec<ParamDef> = chain.iter().rev().cloned().collect();
        assert_eq!(eval_params(&from_the_other_end, 1.0), (values, errors));
        let mut looped = chain;
        if let Some(last) = looped.last_mut() {
            last.expr = "p0".to_string();
        }
        let (values, errors) = eval_params(&looped, 1.0);
        assert!(values.is_empty());
        assert_eq!(errors.len(), looped.len());
        assert_eq!(errors["p7"], format!("circular reference: p0 → p1 → p2 → … → p0 ({n} parameters)"));
        // A loop as long as the old depth still names every parameter of it.
        let short: Vec<ParamDef> = (0..513).map(|i| def(&format!("q{i}"), &format!("q{}", (i + 1) % 513), "mm")).collect();
        let (_, errors) = eval_params(&short, 1.0);
        let path: Vec<String> = (0..=513).map(|i| format!("q{}", i % 513)).collect();
        assert_eq!(errors["q9"], format!("circular reference: {}", path.join(" → ")));
    }

    #[test]
    fn parameter_units() {
        let p = vec![
            def("a", "2", "in"),
            def("b", "a + 1", "in"),
            def("c", "b", "mm"),
            def("t", "0.5", "rad"),
            def("u", "t + 1", "rad"),
            def("k", "3", ""),
            def("bad", "a + t", "mm"),
            def("mixed", "1 in + 2", "mm"),
        ];
        let (v, e) = eval_params(&p, 1.0);
        assert!((v["a"].v - 50.8).abs() < 1e-9);
        assert!((v["b"].v - 76.2).abs() < 1e-9);
        assert!((v["c"].v - 76.2).abs() < 1e-9);
        assert!((v["u"].v - 1.5).abs() < 1e-12);
        assert_eq!(v["k"], Value::num(3.0));
        assert!(e["bad"].contains("cannot add"));
        assert!((v["mixed"].v - 27.4).abs() < 1e-9);
        assert!((value_in_unit(v["b"], "in") - 3.0).abs() < 1e-12);
        assert!((value_in_unit(Value::angle(std::f64::consts::PI), "deg") - 180.0).abs() < 1e-9);
    }

    #[test]
    fn qualified_parameters_are_single_references_but_point_coordinates_are_not() {
        let e = "servo.width + 2 * servo.mounting.hole + .5 mm + servo.width";
        assert_eq!(references(e), ["servo.width", "servo.mounting.hole"]);
        assert!(point_members(e).is_empty());
        assert_eq!(rename_reference(e, "width", "other"), e);
        let mixed = "servo.width + servo.x + line.start.y";
        assert_eq!(references(mixed), ["servo.width"]);
        assert_eq!(point_members(mixed), [("servo".into(), "x".into()), ("line.start".into(), "y".into())]);
        assert_eq!(rename_reference(mixed, "servo.width", "pcb.width"), "pcb.width + servo.x + line.start.y");
        let defs = [def("servo.width", "2.5 cm", "mm"), def("servo.mounting.hole", "1 mm", "mm"), def("answer", e, "mm")];
        let (values, errors) = eval_params(&defs, 1.0);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(values["answer"], Value::length(52.5));
        let cycle = [def("a.width", "b.width", "mm"), def("b.width", "a.width", "mm")];
        assert_eq!(eval_params(&cycle, 1.0).1.len(), 2);
        assert_eq!(definition("servo.width = 1"), Some(("servo.width", "1")));
        for bad in ["servo.", "servo..width", ".servo.width", "servo.missing"] {
            assert!(eval_with(bad, &|_| Err(DocError::Expr("unknown".into()))).is_err());
        }
    }

    #[test]
    fn rename_and_literals() {
        assert_eq!(rename_reference("width*2 + widths + width(1) + sin(width)", "width", "w"), "w*2 + widths + width(1) + sin(w)");
        assert_eq!(rename_reference("10 mm", "mm", "x"), "10 mm");
        // An older build's reading renames a word even where it is now a unit; calls stay.
        assert_eq!(rename_word("10 mm + mm(1) + mms + sin(mm) + 2mm^2", "mm", "mm_param"), "10 mm_param + mm(1) + mms + sin(mm_param) + 2mm_param^2");
        assert_eq!(rename_word("width*2 + width(1)", "width", "w"), rename_reference("width*2 + width(1)", "width", "w"));
        assert_eq!(rename_word("1 $ mm", "mm", "x"), "1 $ mm", "text that doesn't lex is kept");
        assert!(is_literal("20") && is_literal("-1.5 in") && is_literal("3 deg"));
        assert!(!is_literal("d1") && !is_literal("2 * 3") && !is_literal("2 width"));
        assert!(is_bare_number(" -1.5 ") && is_bare_number("+2") && !is_bare_number("20 mm") && !is_bare_number("(2)"));
        // A leading `=` only marks a formula (#4681): `=5` is the bare number `5`, not `==5`.
        assert!(is_bare_number("=5") && is_bare_number(" = -1.5") && !is_bare_number("=5 mm") && !is_bare_number("==5") && !is_bare_number("=d3"));
        assert_eq!((length_unit_or_mm(" in "), length_unit_or_mm("deg"), length_unit_or_mm("")), ("in", "mm", "mm"));
    }

    /// A rename to a name that starts like an exponent (`e3`) keeps a product written without a
    /// sign (`2x`) a product: closed up, `2e3` would read as the number 2000.
    #[test]
    fn a_rename_keeps_the_new_name_apart_from_the_number_before_it() {
        assert_eq!(rename_reference("2x", "x", "e3"), "2 e3");
        assert_eq!(rename_reference("2x + 1.5x", "x", "E3"), "2 E3 + 1.5 E3");
        assert_eq!(rename_reference("2x+1", "x", "e"), "2 e+1");
        assert_eq!(rename_reference("2 1/8x-1", "x", "e"), "2 1/8 e-1");
        assert_eq!(rename_word("2x", "x", "e3"), "2 e3");
        // Nothing would join: a space is there, no number is before it, or the name can't be an exponent.
        assert_eq!(rename_reference("2 x + (2)x + x", "x", "e3"), "2 e3 + (2)e3 + e3");
        assert_eq!(rename_reference("2x + 2x*3", "x", "edge"), "2edge + 2edge*3");
        assert_eq!(rename_reference("2x + 1", "x", "e"), "2e + 1");
        let worth = |s: &str, name: &str| {
            let lookup = |n: &str| if n == name { Ok(Value::num(7.0)) } else { Err(DocError::Expr(format!("unknown parameter `{n}`"))) };
            eval_with(s, &lookup).map(|v| v.v).map_err(|e| e.to_string())
        };
        // Before a sign alone, `e` is no exponent, but a mixed number stops being one there:
        // `2 1/8e+e` is 2 × 1/8 × e + e. A name that stood so still stands so, and a name that
        // did not is kept apart, so each expression keeps its value (#29596 review).
        assert_eq!(rename_reference("2 1/8e+e", "e", "E"), "2 1/8E+E");
        assert_eq!((worth("2 1/8e+e", "e"), worth("2 1/8E+E", "E")), (Ok(8.75), Ok(8.75)));
        assert_eq!(rename_reference("2 1/8x+x", "x", "e"), "2 1/8 e+e");
        assert_eq!((worth("2 1/8x+x", "x"), worth("2 1/8 e+e", "e")), (Ok(21.875), Ok(21.875)));
        assert_eq!(rename_reference("2e+e", "e", "e3"), "2 e3+e3");
        let renames = [
            ("2x", "e3"),
            ("2x + 1", "E3"),
            ("2x+1", "e"),
            ("2x-1", "e"),
            ("2.x", "e3"),
            ("1,5x", "e2"),
            ("2 1/8x", "e3"),
            ("2 1/8x+1", "e"),
            ("2x^2", "e2"),
            ("２x", "e3"),
        ];
        for (typed, to) in renames {
            let renamed = rename_reference(typed, "x", to);
            assert_eq!(worth(&renamed, to), worth(typed, "x"), "{typed} renamed to {renamed}");
            assert!(worth(typed, "x").is_ok(), "{typed}");
        }
    }

    /// `name = expression` splits at the first `=` when the left side is shaped like a name; the
    /// right side is any text, checked by whoever evaluates it.
    #[test]
    fn definitions_split_on_a_name_and_an_equals_sign() {
        let splits = [
            ("w = 20", "w", "20"),
            ("w=20", "w", "20"),
            ("  w  =  20 mm ", "w", "20 mm"),
            ("w = (a + b) / 2", "w", "(a + b) / 2"),
            ("w = 2 * (3 + sin(45 deg))", "w", "2 * (3 + sin(45 deg))"),
            ("w = 1 in - 5.4 mm", "w", "1 in - 5.4 mm"),
            ("_w1 = 1", "_w1", "1"),
            ("szerokość = 20", "szerokość", "20"),
            // A `#` before the name marks it as a new parameter's (#2371).
            ("#w = 20", "w", "20"),
            ("  #w=20 mm", "w", "20 mm"),
            // Reserved names split too: the parameter check names the reason.
            ("mm = 5", "mm", "5"),
            ("w = a = 3", "w", "a = 3"),
            // An empty expression is the caller's error to report.
            ("w =", "w", ""),
            ("w = ", "w", ""),
        ];
        for (text, name, rhs) in splits {
            assert_eq!(definition(text), Some((name, rhs)), "{text:?}");
        }
        for text in [
            "20",
            "20 mm",
            "width / 2",
            "= 20",
            "=",
            "",
            "2w = 3",
            "a b = 3",
            "a-b = 3",
            "w.x = 3",
            "(w) = 3",
            "-w = 3",
            "# = 3",
            "#= 3",
            "##w = 3",
            "# w = 3",
            "#2w = 3",
            "#w",
            "w == 3",
        ] {
            assert_eq!(definition(text), None, "{text:?}");
        }
    }

    /// Until the design stores it, a definition is worth its expression (#4071): the name is
    /// not a reference, it is never a plain number, and it renames like its expression.
    #[test]
    fn a_definition_evaluates_as_its_expression() {
        let look = |n: &str| if n == "a" { Ok(Value::length(4.0)) } else { Err(DocError::Expr(format!("unknown parameter `{n}`"))) };
        let ev = |s: &str| eval_with(s, &look).and_then(|v| v.to_kind(Kind::Length));
        assert_eq!(ev("w = 20").ok(), Some(20.0));
        assert_eq!(ev("#w = a * 2").ok(), Some(8.0));
        assert_eq!(ev("szerokość=1 in").ok(), Some(25.4));
        assert_eq!(references("w = a + b"), ["a", "b"]);
        assert!(references("w = 3").is_empty());
        assert_eq!(rename_reference("w = a * 2", "a", "len"), "w = len * 2");
        assert_eq!(rename_reference("a = a * 2", "a", "len"), "a = len * 2");
        assert!(!is_literal("w = 20") && !is_bare_number("w = 20"));
        assert!(ev("w = w").unwrap_err().to_string().contains("unknown parameter `w`"));
        assert!(ev("w =").unwrap_err().to_string().contains("`w =` needs a value after the `=`"));
        for bad in ["w = = 3", "2 = 3", "w == 3", "w = 3 = 4", "= 5 ="] {
            assert!(ev(bad).is_err(), "{bad}");
        }
        // A diameter definition kept as a radius, `(D = 8) / 2`, is worth half its expression
        // (#34233); only that whole shape, so other text with an `=` inside still fails.
        assert_eq!(ev("(D = 8) / 2").ok(), Some(4.0));
        assert_eq!(ev("(#D = (a + 4)) / 2").ok(), Some(4.0));
        assert_eq!(halved_definition("(D = (a + 4)) / 2"), Some(("D", "(a + 4)")));
        // Full-width parentheses inside count as the lexer reads them, and the slices stay in
        // the text as typed.
        assert_eq!(halved_definition("(D = (8\u{FF09}) / 2"), Some(("D", "(8\u{FF09}")));
        assert_eq!(ev("(D = (8\u{FF09}) / 2").ok(), Some(4.0));
        assert_eq!(halved_definition("(D = \u{FF08}8\u{FF09}) / 2"), Some(("D", "\u{FF08}8\u{FF09}")));
        assert_eq!(ev("(D = \u{FF08}a + 4\u{FF09}) / 2").ok(), Some(4.0));
        assert_eq!(references("(D = a * 2) / 2"), ["a"]);
        assert_eq!(rename_reference("(a = a * 2) / 2", "a", "len"), "(a = len * 2) / 2");
        // A size kept as a factor, with its units written out: 100 mm over 40 mm is 2.5.
        let factor = |s: &str| eval_with(s, &look).and_then(|v| v.to_kind(Kind::Unitless));
        assert_eq!(factor("(D = 100 mm) / (40 mm)").ok(), Some(2.5));
        assert_eq!(sized_definition("(D = (a + 4) * 1 mm) / (40 mm)"), Some(("D", "(a + 4) * 1 mm", "40")));
        assert_eq!(references("(D = a * 2) / (40 mm)"), ["a"]);
        for bad in ["(D = 100 mm) / (a mm)", "(D = 100 mm) / (40 in)", "(D = 1) + (2 mm) / (40 mm)", "(2 = 8 mm) / (40 mm)"] {
            assert!(sized_definition(bad).is_none() && factor(bad).is_err(), "{bad}");
        }
        for bad in ["(D = 8) / 3", "(D = 8) + (1) / 2", "2 * (D = 8) / 2", "(2 = 8) / 2", "(D == 8) / 2"] {
            assert!(halved_definition(bad).is_none() && ev(bad).is_err(), "{bad}");
        }
    }

    /// A micrometre typed with the Greek letter mu (U+03BC) is the same unit as with the micro sign
    /// (U+00B5): both spell `um`.
    #[test]
    fn a_micrometre_is_the_same_with_either_mu() {
        for (e, want) in [("5 \u{3bc}m", 0.005), ("5 \u{b5}m", 0.005), ("5\u{3bc}m + 1 um", 0.006), ("1 mm / 1 \u{3bc}m", 1000.0)] {
            let v = eval_with(e, &|_| Err(DocError::Expr("no names".into()))).unwrap();
            let got = if v.kind() == Some(Kind::Length) { v.v } else { v.to_kind(Kind::Unitless).unwrap() };
            assert!((got - want).abs() < 1e-12, "{e}: {got}");
        }
        assert_eq!(unit_info("\u{3bc}m"), unit_info("um"));
        assert_eq!(reserved_kind("\u{3bc}m"), Some("unit"));
    }

    /// A reserved name is refused by saying what kind of word it is.
    #[test]
    fn a_reserved_name_is_refused_by_its_kind() {
        assert_eq!(
            (reserved_kind("mm"), reserved_kind("deg"), reserved_kind("pi"), reserved_kind("sin"), reserved_kind("width")),
            (Some("unit"), Some("unit"), Some("constant"), Some("function"), None)
        );
        let problem = |n: &str| crate::Document::param_name_problem(n).unwrap_or_default();
        assert_eq!(problem("mm"), "`mm` is a unit name, so it cannot be a parameter name");
        assert_eq!(problem("sin"), "`sin` is a function name, so it cannot be a parameter name");
        assert_eq!(problem("pi"), "`pi` is a constant, so it cannot be a parameter name");
        assert_eq!(crate::Document::param_name_problem("width"), None);
        assert!(problem("2w").contains("not a valid parameter name"));
        // Every unit is reserved (#4811), its superscripts too; the words left out on purpose
        // stay free for parameters.
        for (u, _, _) in UNITS {
            assert_eq!(reserved_kind(u), Some("unit"), "{u}");
        }
        assert_eq!(problem("g"), "`g` is a unit name, so it cannot be a parameter name");
        assert_eq!(problem("cm³"), "`cm³` is a unit name, so it cannot be a parameter name");
        for free in ["l", "L", "t", "m2", "m3", "cm3", "oz", "cl", "mg", "cc", "tonne", "G", "KG", "g_param", "mm³_param"] {
            assert_eq!(crate::Document::param_name_problem(free), None, "{free}");
        }
    }

    /// The kept answers of `references` and `eval_params` never stand for different input: an
    /// edited expression, unit or design length unit gives its own values.
    #[test]
    fn kept_parameter_values_follow_every_change() {
        assert_eq!(references("width * 2 + 3 mm"), vec!["width".to_string()]);
        assert_eq!(references("width * 2 + 3 mm"), vec!["width".to_string()]);
        assert!(references("10 mm").is_empty());
        let mm = |v: &BTreeMap<String, Value>, n: &str| v.get(n).map(|x| x.v);
        let mut defs = vec![def("a", "10 mm", "mm"), def("b", "a * 2", "mm"), def("c", "5", "mm")];
        let (first, _) = eval_params(&defs, 1.0);
        assert_eq!((mm(&first, "a"), mm(&first, "b"), mm(&first, "c")), (Some(10.0), Some(20.0), Some(5.0)));
        defs[0].expr = "12 mm".into();
        let (edited, _) = eval_params(&defs, 1.0);
        assert_eq!((mm(&edited, "a"), mm(&edited, "b")), (Some(12.0), Some(24.0)));
        defs[0].expr = "10 mm".into();
        assert_eq!(eval_params(&defs, 1.0).0, first, "back as it was");
        // Whatever changes, the kept answer is the one worked out afresh.
        for (unit, expr, len) in [("mm", "5", 25.4), ("", "5", 25.4), ("in", "5", 1.0), ("deg", "5", 1.0), ("", "5", 1.0)] {
            defs[2].unit = unit.into();
            defs[2].expr = expr.into();
            assert_eq!(eval_params(&defs, len), eval_params_uncached(&defs, len), "{unit} {expr} {len}");
        }
        defs[2].expr = "bad +".into();
        assert!(eval_params(&defs, 1.0).1.contains_key("c"));
    }

    /// #10747: reported numbers are the shortest decimals that read back after rounding off
    /// the last few bits (12 significant digits); stored values keep full precision.
    #[test]
    fn round_reported_reads_as_a_person_would() {
        for (noisy, read) in [
            (30f64.to_radians().to_degrees(), 30.0),
            (0.1 + 0.2, 0.3),
            (3.0 * 25.4, 76.2),
            (1.2 * 25.4, 30.48),
            (29.999999999999996, 30.0),
            (0.30000000000000004, 0.3),
            (-0.1 - 0.2, -0.3),
        ] {
            assert_eq!(round_reported(noisy), read, "{noisy}");
        }
        // A number with real digits of its own keeps them up to 12 significant digits.
        assert_eq!(round_reported(1.234567890123), 1.23456789012);
        assert_eq!(round_reported(1.0000000000001), 1.0);
        // Zero and non-finite values pass through.
        assert_eq!(round_reported(0.0), 0.0);
        // A negative zero is reported as a plain zero.
        assert!(round_reported(-0.0).is_sign_positive());
        assert!(round_reported(f64::INFINITY).is_infinite());
        assert!(round_reported(f64::NAN).is_nan());
    }

    /// #10747: `value` means millimetres and degrees in every reply.
    #[test]
    fn reported_value_is_mm_and_degrees() {
        assert_eq!(reported_value(Value::length(50.8)), 50.8);
        assert_eq!(round_reported(reported_value(Value::angle(30f64.to_radians()))), 30.0);
        assert_eq!(reported_value(Value::num(4.0)), 4.0);
    }

    #[test]
    fn inverse_trig_of_a_ratio_that_is_one_up_to_rounding_is_the_edge() {
        let look = |_: &str| Err(DocError::Expr("no parameters".into()));
        let deg = |e: &str| eval_with(e, &look).unwrap().v.to_degrees();
        let near = |e: &str, want: f64| assert!((deg(e) - want).abs() < 1e-9, "{e} gave {} degrees", deg(e));
        // 3 in is 76.19999999999999 mm: each ratio is an ulp or two off 1.
        near("asin(76.2 mm / 3 in)", 90.0);
        near("asin(3 in / 76.2 mm)", 90.0);
        near("asin(-76.2 mm / 3 in)", -90.0);
        near("acos(76.2 mm / 3 in)", 0.0);
        near("acos(3 in / 76.2 mm)", 0.0);
        near("acos(-76.2 mm / 3 in)", 180.0);
        assert_eq!(eval_with("acosh(3 in / 76.2 mm)", &look).unwrap().v, 0.0);
        // A real step outside, or a small one inside, is still what it was.
        for e in ["asin(1.000000001)", "acos(-1.000000001)", "acosh(0.999999999)"] {
            assert!(eval_with(e, &look).is_err(), "{e}");
        }
        assert!(deg("acos(0.999999)") > 0.0);
    }

    /// `sin`, `cos` and `tan` at a whole number of quarter turns are exact: a quarter turn as radians
    /// is a rounded pi/2, so `cos(90 deg)` was 6.1e-17 and `sin(180 deg)` 1.2e-16, and `ceil` of
    /// either was 1.
    #[test]
    fn trig_at_a_quarter_turn_is_exact() {
        let look = |_: &str| Err(DocError::Expr("no parameters".into()));
        let val = |e: &str| eval_with(e, &look).unwrap().v;
        for (e, want) in [
            ("sin(0 deg)", 0.0),
            ("sin(90 deg)", 1.0),
            ("sin(180 deg)", 0.0),
            ("sin(180°)", 0.0),
            ("sin(270 deg)", -1.0),
            ("sin(360 deg)", 0.0),
            ("sin(-90 deg)", -1.0),
            ("sin(-180 deg)", 0.0),
            ("sin(180)", 0.0),
            ("sin(1 rad * pi)", 0.0),
            ("cos(0 deg)", 1.0),
            ("cos(90 deg)", 0.0),
            ("cos(180 deg)", -1.0),
            ("cos(270 deg)", 0.0),
            ("cos(360 deg)", 1.0),
            ("cos(-90 deg)", 0.0),
            ("cos(pi / 2 * 1 rad)", 0.0),
            ("cos(1 rad * pi)", -1.0),
            ("sin(720 deg)", 0.0),
            ("sin(450 deg)", 1.0),
            ("sin(36000 deg)", 0.0),
            ("tan(0 deg)", 0.0),
            ("tan(180 deg)", 0.0),
            ("tan(-360 deg)", 0.0),
            ("ceil(sin(180 deg))", 0.0),
            ("ceil(cos(90 deg))", 0.0),
            ("floor(sin(-180 deg))", 0.0),
        ] {
            assert_eq!(val(e), want, "{e}");
        }
        // Any other angle keeps the library result, including one a hair off a quarter turn and
        // an angle too large for a quarter turn to be told from its neighbours.
        for (e, x) in [
            ("sin(30 deg)", 30f64.to_radians().det_sin()),
            ("cos(60 deg)", 60f64.to_radians().det_cos()),
            ("tan(45 deg)", 45f64.to_radians().det_tan()),
            ("sin(180.0000001 deg)", 180.0000001f64.to_radians().det_sin()),
            ("cos(89.9999 deg)", 89.9999f64.to_radians().det_cos()),
            ("sin(1e-20 deg)", 1e-20f64.to_radians().det_sin()),
            ("tan(90 deg)", 90f64.to_radians().det_tan()),
            ("tan(270 deg)", 270f64.to_radians().det_tan()),
            ("sin(1e15 deg)", 1e15f64.to_radians().det_sin()),
        ] {
            assert_eq!(val(e), x, "{e}");
        }
    }

    /// `mod` of a value by a whole-number fraction of itself is 0 even when unit conversion leaves
    /// the quotient an ulp or two off: `3 in % 1 in` is 25.39999999999999 mm without that.
    #[test]
    fn mod_ignores_float_noise_in_the_quotient() {
        let look = |_: &str| Err(DocError::Expr("no parameters".into()));
        let rem = |e: &str| eval_with(e, &look).unwrap().v;
        for e in [
            "3 in % 1 in",
            "mod(3 in, 0.5 in)",
            "mod(-3 in, 1 in)",
            "mod(76.2 mm, 1 in)",
            "mod(0.3, 0.1)",
            "mod(1, 0.1)",
            "mod(7 mm, 0.7 mm)",
            "mod(0.9 rad, 0.3 rad)",
            "mod(3 in, -1 in)",
        ] {
            assert_eq!(rem(e), 0.0, "{e}");
        }
        // A real remainder is untouched, including a tiny one and one against a huge quotient.
        for (e, want) in [
            ("mod(7, 3)", 1.0),
            ("mod(-1, 3)", 2.0),
            ("mod(5, -3)", 2.0),
            ("mod(3.0000001, 1)", 3.0000001 % 1.0),
            ("mod(1e20, 3)", 1e20_f64.rem_euclid(3.0)),
            ("mod(2.5 in, 1 in)", 12.7),
            ("mod(1e-9, 3)", 1e-9),
        ] {
            assert!((rem(e) - want).abs() < 1e-9 * want.abs().max(1.0), "{e} gave {}", rem(e));
        }
    }

    /// Feet followed by inches that come to no length are read once more as a product. Nested,
    /// each level did both readings afresh, so the work doubled with every level.
    #[test]
    fn nested_feet_and_inches_are_read_once_a_level() {
        let no_names = |_: &str| Err(DocError::Expr("no names".into()));
        let nested = |levels: usize| (0..levels).fold("0".to_string(), |s, _| format!("0 ft 1 in^({s}) / 1 ft"));
        let operands = |levels: usize| {
            OPERANDS_READ.with(|n| n.set(0));
            assert!(eval_with(&nested(levels), &no_names).unwrap().unitless());
            OPERANDS_READ.with(|n| n.get())
        };
        // The small sizes first: read twice a level, 28 levels would not end.
        let (few, some) = (operands(7), operands(14));
        assert!(few > 0 && some <= 2 * few && operands(28) <= 4 * few, "{few}, {some}");
        // As before: a power of an inch multiplies, a length adds.
        for (text, value) in [("5 ft 3 in", 1600.2), ("5 ft 3 1/2 in", 1612.9), ("2 ft 3 in^2 / 1 in^2", 1828.8), ("-1 ft 6 in", -457.2)] {
            assert!((eval_with(text, &no_names).unwrap().v - value).abs() < 1e-9, "{text}");
        }
        // The operand after the feet is read once, so a name in it is looked up once.
        let asked = std::cell::Cell::new(0);
        let two = |_: &str| {
            asked.set(asked.get() + 1);
            Ok(Value::num(2.0))
        };
        assert!(eval_with("1 ft 1 in^w", &two).is_ok());
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn feet_and_inches_written_together_are_one_length() {
        // `5'3"` is 5 ft 3 in, as such sizes are written; it used to multiply the two lengths.
        let inch = 25.4;
        for (s, inches) in [
            ("5'3\"", 63.0),
            ("5' 3\"", 63.0),
            ("5 ft 3 in", 63.0),
            ("5 ft 3 inch", 63.0),
            ("5 ft 3 1/2 inch", 63.5),
            ("5 ft 1/2 inch", 60.5),
            ("5′3″", 63.0),
            ("5' 3 1/2\"", 63.5),
            ("5' 1/2\"", 60.5),
            ("-5'3\"", -63.0),
            ("2 * 5'3\"", 126.0),
            ("5'3\" + 1\"", 64.0),
            ("1 1/2' 6\"", 24.0),
        ] {
            let v = ev(s, Kind::Length).unwrap_or_else(|e| panic!("{s}: {e}"));
            assert!((v - inches * inch).abs() < 1e-9, "{s} is {v}");
        }
        assert!((ev("5'3\" / 1\"", Kind::Unitless).unwrap() - 63.0).abs() < 1e-9);
        // Unchanged: a sign between them subtracts, a bare number or another unit after the feet
        // multiplies, and inches with a power are an area.
        assert!((ev("5' - 3\"", Kind::Length).unwrap() - 57.0 * inch).abs() < 1e-9);
        assert_eq!(ev("5' 3", Kind::Length).unwrap(), 5.0 * 304.8 * 3.0);
        assert_eq!(ev("5' 3 mm", Kind::Length).ok(), None);
        assert_eq!(eval_with("5' 3\"^2", &|_| Err(DocError::Expr(String::new()))).unwrap().len, 3);
    }
}
